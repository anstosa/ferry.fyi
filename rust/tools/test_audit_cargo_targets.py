"""Cover the locked package and active Cargo feature tree distinction."""

import hashlib
import json
import tomllib
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import audit_cargo_targets as audit

CRATES = {
    "aws-lc-rs": ("1.19.0", "ring-io,ring-sig-verify"),
    "aws-lc-sys": ("0.47.0", ""),
    "jiff": ("0.2.46", "alloc,std,tz-system,tzdb-zoneinfo"),
    "jiff-core": ("0.1.8", "alloc,std"),
    "postgres-protocol": ("0.6.12", ""),
    "rustls": ("0.23.46", "aws_lc_rs,std,tls12"),
    "rustls-webpki": ("0.103.16", "alloc,aws-lc-rs,std"),
    "tokio-postgres": ("0.7.18", "runtime"),
}
MANIFEST = b'[package]\nname = "ferry-fixture"\nversion = "0.0.0"\n[features]\nproduction = []\n'
ROOT = "ferry-fixture v0.0.0 (/scratch/cargo-fixture)|production\n"
CARGO_SHA = "b" * 64
JIFF_ROW = b"jiff v0.2.46|alloc,std,tz-system,tzdb-zoneinfo\n"
CORE_ROW = b"jiff-core v0.1.8|alloc,std\n"


# create a fixture registry record with an opaque pinned checksum
def package(name, version):
    return (
        f'\n[[package]]\nname = "{name}"\nversion = "{version}"\n'
        f'source = "{audit.REGISTRY}"\nchecksum = "{"a" * 64}"\n'
    )


# include a dormant provider in the lock but not in either active tree
def fixture():
    entries = {
        **CRATES,
        "ring": ("0.17.14", ""),
        "openssl-sys": ("0.9.116", ""),
        "wasi": ("0.11.1+wasi-snapshot-preview1", ""),
        "jiff-static": ("0.2.46", ""),
        "jiff-tzdb": ("0.1.10", ""),
        "jiff-tzdb-platform": ("0.1.3", ""),
    }
    base = 'version = 4\n[[package]]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
    lock = base + "".join(
        package(name, version) for name, (version, _) in entries.items()
    )
    lock += package("jiff", "1.0.2")
    tree = ROOT + "".join(
        f"{name} v{version}|{features}\n"
        for name, (version, features) in CRATES.items()
    )
    return lock.encode(), dict.fromkeys(
        ((target, edges) for target in audit.TARGETS for edges in audit.EDGE_SETS),
        tree.encode(),
    )


# bind fixture output bytes to the requested collection arguments
def receipt(lock, trees, manifest=MANIFEST):
    return {
        "schema": 1,
        "cargo_version": "cargo 1.97.1 (fixture)",
        "cargo_sha256": CARGO_SHA,
        "cwd": "/scratch/cargo-fixture",
        "manifest_sha256": hashlib.sha256(manifest).hexdigest(),
        "lock_sha256": hashlib.sha256(lock).hexdigest(),
        "targets": {
            target: {
                edges: {
                    "status": 0,
                    "argv": audit.tree_args(target, "ferry-fixture", edges),
                    "stdout_sha256": hashlib.sha256(trees[target, edges]).hexdigest(),
                }
                for edges in audit.EDGE_SETS
            }
            for target in audit.TARGETS
        },
    }


# run the screen against an explicit fixture manifest and optional old receipt
def screen(lock, trees, manifest=MANIFEST, recorded=None):
    if recorded is None:
        recorded = receipt(lock, trees, manifest)
    return audit.screen(
        manifest, lock, json.dumps(recorded).encode(), trees, cargo_sha256=CARGO_SHA
    )


class AuditCargoTargetsTest(unittest.TestCase):
    # ensure future deliberate repins cannot leave this exact production check stale
    def test_jiff_screen_pin_matches_the_workspace_candidate(self):
        candidate_path = Path(__file__).resolve().parents[1] / "Cargo.toml"
        manifest = tomllib.loads(candidate_path.read_text(encoding="utf-8"))
        candidate = manifest["workspace"]["dependencies"]["jiff"]
        self.assertEqual(candidate["version"], "=" + audit.VERSION_PINS["jiff"])
        self.assertIs(candidate["default-features"], False)
        self.assertEqual(
            {*candidate["features"], "alloc"}, audit.NORMAL_FEATURES["jiff"]
        )

    # distinguish optional lock entries from activated normal and build units
    def test_inactive_provider_and_repeated_rows(self):
        lock, trees = fixture()
        target = audit.TARGETS[1]
        trees[target, "normal,build"] += (
            b"[build-dependencies]\naws-lc-sys v0.47.0|\n"
            b"aws-lc-sys v0.47.0|build-only-fixture\n"
        )
        result = screen(lock, trees)
        self.assertFalse(result["admission_authorized"])
        for observed in result["targets"].values():
            self.assertEqual(
                observed, {"findings": [], "active_packages": 9, "normal_packages": 9}
            )

    # check the selected patch and reject another active Jiff major on one target
    def test_jiff_version_must_match_exact_candidate(self):
        for selected in ("0.2.43", "0.2.47", "1.0.2"):
            with self.subTest(selected=selected):
                lock, trees = fixture()
                target = audit.TARGETS[1]
                # the fixture already includes the dormant major
                if selected != "1.0.2":
                    lock += package("jiff", selected).encode()
                trees[target, "normal,build"] += JIFF_ROW.replace(
                    b"0.2.46", selected.encode()
                )
                result = screen(lock, trees)["targets"]
                self.assertEqual(result[audit.TARGETS[0]]["findings"], [])
                self.assertEqual(
                    result[target]["findings"], ["duplicate:jiff", "version:jiff"]
                )

    # reject an unrepaired core even when Jiff's own version is correct
    def test_jiff_core_floor_is_enforced_in_the_normal_view(self):
        lock, trees = fixture()
        target = audit.TARGETS[0]
        lock += package("jiff-core", "0.1.7").encode()
        # replace the core on this target without adding another active version
        for edges in audit.EDGE_SETS:
            trees[target, edges] = trees[target, edges].replace(
                CORE_ROW, CORE_ROW.replace(b"0.1.8", b"0.1.7")
            )
        self.assertEqual(
            screen(lock, trees)["targets"][target]["findings"], ["version:jiff-core"]
        )

    # require the exact runtime features per normal row, not their union
    def test_jiff_runtime_context_is_not_assembled_from_two_rows(self):
        lock, trees = fixture()
        target = audit.TARGETS[0]
        split = b"jiff v0.2.46|alloc,std\njiff v0.2.46|tz-system,tzdb-zoneinfo\n"
        trees[target, "normal"] = trees[target, "normal"].replace(JIFF_ROW, split)
        trees[target, "normal,build"] += split
        self.assertEqual(
            screen(lock, trees)["targets"][target]["findings"],
            [
                f"normal:required-feature:jiff/{name}"
                for name in ("alloc", "std", "tz-system", "tzdb-zoneinfo")
            ],
        )

    # a clean build-only occurrence is not a runtime timezone dependency
    def test_jiff_and_core_must_be_present_at_runtime(self):
        lock, trees = fixture()
        target = audit.TARGETS[1]
        trees[target, "normal"] = (
            trees[target, "normal"].replace(JIFF_ROW, b"").replace(CORE_ROW, b"")
        )
        self.assertEqual(
            screen(lock, trees)["targets"][target]["findings"],
            ["normal:missing:jiff", "normal:missing:jiff-core"],
        )

    # allow a smaller independent build context without blessing extra tzdb sources
    def test_narrow_jiff_build_context_is_allowed_but_bundles_are_not(self):
        lock, trees = fixture()
        target = audit.TARGETS[1]
        trees[target, "normal,build"] += (
            b"[build-dependencies]\njiff v0.2.46|alloc,std\njiff-core v0.1.8|alloc\n"
        )
        self.assertEqual(screen(lock, trees)["targets"][target]["findings"], [])
        trees[target, "normal,build"] += (
            b"jiff v0.2.46|default,static,static-tz,tzdb-bundle-always,"
            b"tzdb-bundle-platform,tzdb-concatenated\n"
            b"jiff-core v0.1.8|default,alloc,std\n"
            b"jiff-tzdb v0.1.10|\njiff-static v0.2.46|\njiff-tzdb-platform v0.1.3|\n"
        )
        self.assertEqual(
            screen(lock, trees)["targets"][target]["findings"],
            [
                "forbidden-feature:jiff-core/default",
                "forbidden-feature:jiff/default",
                "forbidden-feature:jiff/static",
                "forbidden-feature:jiff/static-tz",
                "forbidden-feature:jiff/tzdb-bundle-always",
                "forbidden-feature:jiff/tzdb-bundle-platform",
                "forbidden-feature:jiff/tzdb-concatenated",
                "forbidden-package:jiff-static",
                "forbidden-package:jiff-tzdb",
                "forbidden-package:jiff-tzdb-platform",
            ],
        )

    # report only the platform where another crypto provider was reached
    def test_active_ring_and_openssl_are_blocked(self):
        lock, trees = fixture()
        target = audit.TARGETS[1]
        trees[target, "normal,build"] += (
            b"[build-dependencies]\nring v0.17.14|alloc\nopenssl-sys v0.9.116|\n"
        )
        result = screen(lock, trees)["targets"]
        self.assertEqual(result[audit.TARGETS[0]]["findings"], [])
        self.assertEqual(
            result[target]["findings"],
            ["forbidden-package:openssl-sys", "forbidden-package:ring"],
        )

    # enforce per-occurrence provider features even when the version matches
    def test_feature_drift_on_another_occurrence(self):
        lock, trees = fixture()
        target = audit.TARGETS[1]
        trees[target, "normal,build"] += b"rustls v0.23.46|ring,std\n"
        self.assertEqual(
            screen(lock, trees)["targets"][target]["findings"],
            ["forbidden-feature:rustls/ring", "required-feature:rustls/aws_lc_rs"],
        )

    # report missing or duplicate guarded packages and incompatible versions
    def test_required_versions(self):
        lock, trees = fixture()
        target = audit.TARGETS[0]
        lock += package("rustls", "0.23.45").encode()
        # remove a required package from both views
        for edges in audit.EDGE_SETS:
            trees[target, edges] = trees[target, edges].replace(
                b"aws-lc-rs v1.19.0|ring-io,ring-sig-verify\n", b""
            )
        trees[target, "normal,build"] += b"rustls v0.23.45|aws_lc_rs\n"
        self.assertEqual(
            screen(lock, trees)["targets"][target]["findings"],
            ["duplicate:rustls", "missing:aws-lc-rs", "version:rustls"],
        )

    # reject unresolved identities and forged source or checksum records
    def test_locked_identities_required(self):
        lock, trees = fixture()
        for changed_lock in (
            lock.replace(
                audit.REGISTRY.encode(), b"registry+https://example.invalid/index", 1
            ),
            lock.replace(b"a" * 64, b"b" * 63, 1),
            lock + package("ring", "0.17.14").encode(),
        ):
            with self.assertRaisesRegex(ValueError, "source|checksum|identity"):
                screen(changed_lock, trees)
        trees[audit.TARGETS[0], "normal,build"] += b"not-in-lock v0.2.0|\n"
        with self.assertRaisesRegex(ValueError, "not in lock"):
            screen(lock, trees)

    # refuse output not bound to the same frozen command and input bytes
    def test_mismatched_context_rejected(self):
        lock, trees = fixture()
        original = receipt(lock, trees)
        with self.assertRaisesRegex(ValueError, "manifest and lock"):
            screen(lock + b"\n", trees, recorded=original)
        with self.assertRaisesRegex(ValueError, "manifest and lock"):
            screen(lock, trees, manifest=MANIFEST + b"\n", recorded=original)
        for override in (["--all-features"], ["--depth", "1"], ["--edges", "normal"]):
            recorded = receipt(lock, trees)
            recorded["targets"][audit.TARGETS[1]]["normal,build"]["argv"].extend(
                override
            )
            with self.assertRaisesRegex(ValueError, "target receipt"):
                screen(lock, trees, recorded=recorded)
        trees[audit.TARGETS[1], "normal,build"] += b"ring v0.17.14|alloc\n"
        with self.assertRaisesRegex(ValueError, "target receipt"):
            screen(lock, trees, recorded=original)

    # reject truncated, unexpected or non-production output
    def test_malformed_rows_and_selection(self):
        lock, trees = fixture()
        target = audit.TARGETS[1]
        good = trees[target, "normal,build"]
        for raw, diagnostic in (
            (good.rstrip(b"\n"), "incomplete"),
            (b"", "incomplete"),
            (good + b"[dev-dependencies]\n", "invalid Cargo tree row"),
            (good + b"aws-lc-sys v0.47.0| (*)\n", "invalid Cargo tree feature list"),
            (good.replace(b"|production", b"|production,default"), "wrong production"),
            (good.replace(b"|production", b"|"), "wrong production"),
            (good + ROOT.encode(), "unexpected Cargo tree root"),
            (
                good.replace(
                    b"tokio-postgres v0.7.18", b"tokio-postgres v0.7.18 (/other)"
                ),
                "local",
            ),
        ):
            trees[target, "normal,build"] = raw
            with self.assertRaisesRegex(ValueError, diagnostic):
                screen(lock, trees)
        recorded = receipt(lock, trees)
        del trees[target, "normal,build"]
        with self.assertRaisesRegex(ValueError, "both Linux targets"):
            screen(lock, trees, recorded=recorded)

    # a build-only provider is not an adequate runtime provider
    def test_normal_view_is_required(self):
        lock, trees = fixture()
        target = audit.TARGETS[1]
        trees[target, "normal"] = trees[target, "normal"].replace(
            b"aws-lc-sys v0.47.0|\n", b""
        )
        self.assertEqual(
            screen(lock, trees)["targets"][target]["findings"],
            ["normal:missing:aws-lc-sys"],
        )
        trees[target, "normal"] += b"ring v0.17.14|\n"
        with self.assertRaisesRegex(ValueError, "identities disagree"):
            screen(lock, trees)

    # keep the actual normal feature context rather than a package-wide union
    def test_normal_features_required_in_the_combined_view(self):
        lock, trees = fixture()
        key = (audit.TARGETS[1], "normal,build")
        original = trees[key]
        row = b"rustls-webpki v0.103.16|alloc,aws-lc-rs,std\n"
        # match package identities while removing the normal context in three ways
        for replacement in (
            original.replace(row, b"rustls-webpki v0.103.16|alloc,aws-lc-rs\n"),
            original.replace(
                row,
                b"rustls-webpki v0.103.16|alloc,aws-lc-rs\n"
                b"rustls-webpki v0.103.16|std\n",
            ),
            original.replace(b"|production\n", b"|production,extra\n"),
        ):
            trees[key] = replacement
            with self.assertRaisesRegex(ValueError, "feature rows disagree"):
                screen(lock, trees)

    # normalize only the display order inside an otherwise identical feature set
    def test_feature_order_is_not_a_capture_difference(self):
        lock, trees = fixture()
        target = audit.TARGETS[0]
        trees[target, "normal,build"] = trees[target, "normal,build"].replace(
            b"|aws_lc_rs,std,tls12\n", b"|tls12,aws_lc_rs,std\n"
        )
        self.assertEqual(screen(lock, trees)["targets"][target]["findings"], [])

    # allow no staged producer to claim that an empty workspace is production
    def test_no_production_feature_and_duplicate_receipt_key(self):
        lock, trees = fixture()
        with self.assertRaisesRegex(ValueError, "missing named production"):
            screen(lock, trees, manifest=MANIFEST.replace(b"production", b"prototype"))
        raw = json.dumps(receipt(lock, trees)).encode()
        with self.assertRaisesRegex(ValueError, "duplicate receipt key"):
            audit.screen(
                MANIFEST,
                lock,
                b'{"schema": 0, ' + raw[1:],
                trees,
                cargo_sha256=CARGO_SHA,
            )

    # reject a different capture directory or executable identity
    def test_capture_identity_is_bound(self):
        lock, trees = fixture()
        for field, value, diagnostic in (
            ("cargo_sha256", "c" * 64, "executable identity"),
            ("cargo_version", "cargo 1.98.0 (fixture)", "schema or release"),
            ("cwd", "/other/workspace", "unexpected Cargo tree root"),
        ):
            recorded = receipt(lock, trees)
            recorded[field] = value
            with self.assertRaisesRegex(ValueError, diagnostic):
                screen(lock, trees, recorded=recorded)

    # check a full repeated Cargo tree larger than the previous 1 MiB intake
    def test_large_tree_preserves_raw_digest_binding(self):
        lock, trees = fixture()
        key = (audit.TARGETS[1], "normal,build")
        original = trees[key]
        repeats = (2_006_585 - len(original)) // len(CORE_ROW) + 1
        trees[key] += CORE_ROW * repeats
        self.assertGreaterEqual(len(trees[key]), 2_006_585)
        bound = receipt(lock, trees)
        observed = screen(lock, trees, recorded=bound)["targets"][key[0]]
        self.assertEqual(observed["findings"], [])
        self.assertEqual(observed["active_packages"], len(CRATES) + 1)
        # removing one identical row changes the recorded raw capture
        trees[key] = trees[key][: -len(CORE_ROW)]
        with self.assertRaisesRegex(ValueError, "target receipt"):
            screen(lock, trees, recorded=bound)

    # check separate, inclusive budgets without writing multi-megabyte fixtures
    def test_tree_budget_is_inclusive_and_distinct_from_metadata(self):
        lock, trees = fixture()
        key = (audit.TARGETS[0], "normal,build")
        trees[key] += CORE_ROW
        byte_count = len(trees[key])
        with patch.object(audit, "MAX_TREE_INPUT", byte_count):
            self.assertEqual(screen(lock, trees)["targets"][key[0]]["findings"], [])
            trees[key] += b"\n"
            with self.assertRaisesRegex(ValueError, "tree input exceeds limit"):
                screen(lock, trees)
        # metadata still uses the older independent 1 MiB ceiling
        with self.assertRaisesRegex(ValueError, "metadata input exceeds limit"):
            screen(lock, trees, manifest=MANIFEST + b" " * (1024 * 1024))

    # read one byte past a bound to detect oversized evidence without accepting a prefix
    def test_bounded_reader_retains_an_overflow_sentinel(self):
        with TemporaryDirectory() as scratch:
            path = Path(scratch) / "capture"
            path.write_bytes(b"0123456789")
            self.assertEqual(audit.load(path, 4), b"01234")
            self.assertEqual(audit.load(path, 10), b"0123456789")


if __name__ == "__main__":
    unittest.main()
