"""Cover pure readback of a complete Cargo custody bundle."""

import hashlib
import json
import unittest
from dataclasses import replace
from pathlib import Path
from unittest.mock import patch

import audit_cargo_targets as audit
import cargo_capture_custody as custody
import verify_cargo_capture_custody as readback

MANIFEST = (
    b'[package]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
    b"[features]\nproduction = []\n"
)
REDIRECTED_MANIFEST = (
    b'[package]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
    b'workspace = "../other"\n[features]\nproduction = []\n'
)
LOCK = b'version = 4\n[[package]]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
VERSION = b"cargo 1.97.1 (fixture)\n"


# keep independent expected digests explicit
def digest(raw):
    return hashlib.sha256(raw).hexdigest()


# describe reviewed paths without requiring them to exist
def request():
    return custody.CaptureRequest(
        cwd=Path("/capture/workspace"),
        cargo=Path("/tools/cargo"),
        rustc=Path("/tools/rustc"),
        home=Path("/state/home"),
        cargo_home=Path("/state/cargo-home"),
        tmpdir=Path("/state/temporary"),
        manifest_sha256=digest(MANIFEST),
        lock_sha256=digest(LOCK),
        cargo_sha256=digest(b"reviewed cargo binary"),
        rustc_sha256=digest(b"reviewed rustc binary"),
    )


# derive the producer's ordered, bounded configuration declaration
def config_candidates(expected):
    folders = (expected.cwd, *expected.cwd.parents)
    candidates = []
    # retain Cargo's current and legacy names at each workspace ancestor
    for folder in folders:
        candidates.extend(
            str(folder / ".cargo" / name) for name in ("config", "config.toml")
        )
    # retain both explicit and conventional Cargo-home candidates
    for folder in (expected.cargo_home, expected.home / ".cargo"):
        candidates.extend(str(folder / name) for name in ("config", "config.toml"))
    return candidates


# bind one command record to its untouched streams and expected inputs
def record(argv, completed, inputs):
    return {
        "argv": list(argv),
        "status": completed.status,
        "stdout_sha256": digest(completed.stdout),
        "stderr_sha256": digest(completed.stderr),
        "stdout_bytes": len(completed.stdout),
        "stderr_bytes": len(completed.stderr),
        "input_sha256_before": inputs,
        "input_sha256_after": inputs,
    }


# construct a producer-shaped bundle entirely from in-memory evidence
def valid_bundle():
    expected = request()
    inputs = {
        "manifest": expected.manifest_sha256,
        "lock": expected.lock_sha256,
        "cargo": expected.cargo_sha256,
        "rustc": expected.rustc_sha256,
    }
    version = custody.Completed(0, VERSION, b"version warning\n")
    tree = f"ferry-fixture v0.0.0 ({expected.cwd})|production\n".encode()
    views = {}
    targets = {}
    position = 0
    # preserve the producer's target-major matrix and distinct stderr streams
    for target in audit.TARGETS:
        targets[target] = {}
        # preserve normal and combined edge evidence independently
        for edges in audit.EDGE_SETS:
            position += 1
            completed = custody.Completed(
                0, tree, f"tree warning {position}\n".encode()
            )
            views[target, edges] = completed
            targets[target][edges] = record(
                audit.tree_args(target, "ferry-fixture", edges), completed, inputs
            )
    evidence = {
        "schema": 1,
        "admission_authorized": False,
        "cargo_version": VERSION[:-1].decode(),
        "cwd": str(expected.cwd),
        "manifest_sha256": expected.manifest_sha256,
        "lock_sha256": expected.lock_sha256,
        "cargo_sha256": expected.cargo_sha256,
        "targets": targets,
        "custody": {
            "version": record(("--version",), version, inputs),
            "cargo_path": str(expected.cargo),
            "rustc_path": str(expected.rustc),
            "rustc_sha256": expected.rustc_sha256,
            "configuration": "absent-at-all-probed-paths",
            "config_candidates": config_candidates(expected),
            "environment": dict(custody.clean_environment(expected)),
            "snapshots": "matched-before-and-after-every-command",
            "admission_authorized": False,
        },
    }
    receipt = json.dumps(evidence, sort_keys=True).encode("ascii") + b"\n"
    bundle = custody.Bundle(MANIFEST, LOCK, receipt, version, views)
    return expected, bundle, digest(receipt)


# mutate a decoded receipt and return its new independently supplied digest
def mutate_receipt(bundle, mutate):
    evidence = json.loads(bundle.receipt)
    mutate(evidence)
    receipt = json.dumps(evidence, sort_keys=True).encode("ascii") + b"\n"
    return replace(bundle, receipt=receipt), digest(receipt)


class CargoCaptureReadbackTest(unittest.TestCase):
    # accept a complete bundle after every named path has become inaccessible
    def test_valid_bundle_is_verified_without_path_io(self):
        expected, bundle, receipt_sha256 = valid_bundle()
        blocked = AssertionError("readback touched a recorded path")
        # prove verification is content-only rather than a late filesystem snapshot
        with (
            patch.object(Path, "open", side_effect=blocked),
            patch.object(Path, "read_bytes", side_effect=blocked),
            patch.object(Path, "lstat", side_effect=blocked),
            patch.object(Path, "stat", side_effect=blocked),
            patch.object(Path, "resolve", side_effect=blocked),
        ):
            result = readback.verify(bundle, expected, receipt_sha256=receipt_sha256)

        self.assertTrue(result["custody_consistent"])
        self.assertFalse(result["admission_authorized"])
        self.assertEqual(set(result["targets"]), set(audit.TARGETS))

    # reject a receipt not bound to the independent handoff digest
    def test_receipt_digest_must_match_independent_value(self):
        expected, bundle, _ = valid_bundle()

        with self.assertRaises(ValueError):
            readback.verify(bundle, expected, receipt_sha256="0" * 64)

    # reject metadata bytes that no longer match the reviewed request
    def test_manifest_and_lock_bytes_must_match_independent_digests(self):
        expected, bundle, receipt_sha256 = valid_bundle()
        mutations = {
            "manifest": replace(bundle, manifest=bundle.manifest + b"# drift\n"),
            "lock": replace(bundle, lock=bundle.lock + b"# drift\n"),
        }
        # exercise both original metadata inputs independently
        for label, altered in mutations.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                readback.verify(altered, expected, receipt_sha256=receipt_sha256)

    # reject changes to any retained original stream despite a stable receipt
    def test_raw_version_tree_and_stderr_mutations_are_rejected(self):
        expected, bundle, receipt_sha256 = valid_bundle()
        first = next(iter(bundle.views))
        mutations = {
            "version stdout": replace(
                bundle, version=replace(bundle.version, stdout=VERSION + b"x")
            ),
            "version stderr": replace(
                bundle, version=replace(bundle.version, stderr=b"different\n")
            ),
            "tree stdout": replace(
                bundle,
                views={
                    **bundle.views,
                    first: replace(bundle.views[first], stdout=b"different\n"),
                },
            ),
            "tree stderr": replace(
                bundle,
                views={
                    **bundle.views,
                    first: replace(bundle.views[first], stderr=b"different\n"),
                },
            ),
        }
        # exercise each retained stream independently
        for label, altered in mutations.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                readback.verify(altered, expected, receipt_sha256=receipt_sha256)

    # reject command, status, length and snapshot record drift
    def test_command_record_fields_are_exact_and_strictly_typed(self):
        expected, bundle, _ = valid_bundle()
        target, edges = audit.TARGETS[0], audit.EDGE_SETS[0]
        mutations = {
            "argv": lambda item: item["targets"][target][edges]["argv"].append(
                "--unexpected"
            ),
            "bool status": lambda item: item["targets"][target][edges].__setitem__(
                "status", False
            ),
            "float length": lambda item: item["targets"][target][edges].__setitem__(
                "stdout_bytes",
                float(item["targets"][target][edges]["stdout_bytes"]),
            ),
            "stderr hash": lambda item: item["targets"][target][edges].__setitem__(
                "stderr_sha256", "0" * 64
            ),
            "before fingerprint": lambda item: item["targets"][target][edges][
                "input_sha256_before"
            ].__setitem__("rustc", "0" * 64),
            "after fingerprint": lambda item: item["custody"]["version"][
                "input_sha256_after"
            ].__setitem__("manifest", "0" * 64),
        }
        # rehash each corrupted receipt so the selected inner check must reject it
        for label, mutate in mutations.items():
            with self.subTest(label=label):
                altered, receipt_sha256 = mutate_receipt(bundle, mutate)
                with self.assertRaises(ValueError):
                    readback.verify(altered, expected, receipt_sha256=receipt_sha256)

    # reject a malformed version even when every recorded byte field matches it
    def test_version_shape_is_checked_after_stream_binding(self):
        expected, bundle, _ = valid_bundle()
        malformed = replace(bundle.version, stdout=b"cargo 1.97.1\ntrailing\n")

        # keep the receipt internally consistent with the malformed original bytes
        def rewrite_version(item):
            item["cargo_version"] = malformed.stdout[:-1].decode()
            item["custody"]["version"]["stdout_sha256"] = digest(malformed.stdout)
            item["custody"]["version"]["stdout_bytes"] = len(malformed.stdout)

        altered, receipt_sha256 = mutate_receipt(bundle, rewrite_version)
        altered = replace(altered, version=malformed)
        with self.assertRaises(ValueError):
            readback.verify(altered, expected, receipt_sha256=receipt_sha256)

    # reject workspace redirection after all manifest fingerprints are updated
    def test_redirected_workspace_is_rejected_as_a_structural_boundary(self):
        expected, bundle, _ = valid_bundle()
        manifest_sha256 = digest(REDIRECTED_MANIFEST)

        # update each claimed manifest snapshot to isolate the redirect check
        def rewrite_manifest(item):
            item["manifest_sha256"] = manifest_sha256
            item["custody"]["version"]["input_sha256_before"]["manifest"] = (
                manifest_sha256
            )
            item["custody"]["version"]["input_sha256_after"]["manifest"] = (
                manifest_sha256
            )
            # update both snapshot positions for every matrix command
            for target in audit.TARGETS:
                # preserve the independent edge records
                for edges in audit.EDGE_SETS:
                    record = item["targets"][target][edges]
                    record["input_sha256_before"]["manifest"] = manifest_sha256
                    record["input_sha256_after"]["manifest"] = manifest_sha256

        altered, receipt_sha256 = mutate_receipt(bundle, rewrite_manifest)
        altered = replace(altered, manifest=REDIRECTED_MANIFEST)
        redirected = replace(expected, manifest_sha256=manifest_sha256)
        with self.assertRaises(ValueError):
            readback.verify(altered, redirected, receipt_sha256=receipt_sha256)

    # reject declarations that could change tool behavior or reviewed scope
    def test_environment_config_paths_tools_and_request_digests_are_exact(self):
        expected, bundle, _ = valid_bundle()
        mutations = {
            "environment": lambda item: item["custody"]["environment"].__setitem__(
                "RUSTC_WRAPPER", "/tools/wrapper"
            ),
            "config order": lambda item: item["custody"]["config_candidates"].reverse(),
            "cargo path": lambda item: item["custody"].__setitem__(
                "cargo_path", "/other/cargo"
            ),
            "cargo digest": lambda item: item.__setitem__("cargo_sha256", "0" * 64),
        }
        # verify receipt declarations against the independent expected request
        for label, mutate in mutations.items():
            with self.subTest(label=label):
                altered, receipt_sha256 = mutate_receipt(bundle, mutate)
                with self.assertRaises(ValueError):
                    readback.verify(altered, expected, receipt_sha256=receipt_sha256)
        wrong_request = replace(expected, lock_sha256="0" * 64)
        with self.assertRaises(ValueError):
            readback.verify(
                bundle, wrong_request, receipt_sha256=digest(bundle.receipt)
            )

    # reject missing or transposed matrix streams before policy screening
    def test_bundle_matrix_must_match_exact_target_and_edge_keys(self):
        expected, bundle, receipt_sha256 = valid_bundle()
        first, second = tuple(bundle.views)[:2]
        missing = replace(
            bundle,
            views={key: value for key, value in bundle.views.items() if key != first},
        )
        swapped_views = dict(bundle.views)
        swapped_views[first], swapped_views[second] = (
            swapped_views[second],
            swapped_views[first],
        )
        swapped = replace(bundle, views=swapped_views)
        # exercise absent and mislabeled raw views independently
        for label, altered in (("missing", missing), ("swapped", swapped)):
            with self.subTest(label=label), self.assertRaises(ValueError):
                readback.verify(altered, expected, receipt_sha256=receipt_sha256)
        target, edges = first
        missing_record, missing_digest = mutate_receipt(
            bundle, lambda item: item["targets"][target].pop(edges)
        )
        with self.assertRaises(ValueError):
            readback.verify(missing_record, expected, receipt_sha256=missing_digest)

    # reject schema widening, duplicate keys and both admission flags
    def test_receipt_schema_is_closed_and_never_authorizes_admission(self):
        expected, bundle, _ = valid_bundle()
        mutations = {
            "unexpected top field": lambda item: item.__setitem__("future", 1),
            "unexpected command field": lambda item: item["custody"][
                "version"
            ].__setitem__("future", 1),
            "bool schema": lambda item: item.__setitem__("schema", True),
            "top admission": lambda item: item.__setitem__(
                "admission_authorized", True
            ),
            "custody admission": lambda item: item["custody"].__setitem__(
                "admission_authorized", True
            ),
        }
        # rehash closed-schema mutations to isolate structural rejection
        for label, mutate in mutations.items():
            with self.subTest(label=label):
                altered, receipt_sha256 = mutate_receipt(bundle, mutate)
                with self.assertRaises(ValueError):
                    readback.verify(altered, expected, receipt_sha256=receipt_sha256)
        duplicate = bundle.receipt.replace(
            b'"schema": 1', b'"schema": 1, "schema": 1', 1
        )
        with self.assertRaises(ValueError):
            readback.verify(
                replace(bundle, receipt=duplicate),
                expected,
                receipt_sha256=digest(duplicate),
            )

    # enforce representative metadata, tree and stderr byte ceilings
    def test_original_streams_remain_bounded(self):
        expected, bundle, receipt_sha256 = valid_bundle()
        first = next(iter(bundle.views))
        mutations = {
            "oversized receipt": replace(
                bundle, receipt=b" " * (audit.MAX_METADATA_INPUT + 1)
            ),
            "oversized version": replace(
                bundle,
                version=replace(
                    bundle.version, stdout=b"x" * custody.MAX_VERSION + b"x\n"
                ),
            ),
            "oversized tree": replace(
                bundle,
                views={
                    **bundle.views,
                    first: replace(
                        bundle.views[first],
                        stdout=b"x" * (audit.MAX_TREE_INPUT + 1),
                    ),
                },
            ),
            "oversized stderr": replace(
                bundle,
                version=replace(bundle.version, stderr=b"x" * (custody.MAX_STDERR + 1)),
            ),
        }
        # use the original digest except where raw receipt bytes themselves changed
        for label, altered in mutations.items():
            supplied = (
                digest(altered.receipt)
                if label == "oversized receipt"
                else receipt_sha256
            )
            with self.subTest(label=label), self.assertRaises(ValueError):
                readback.verify(altered, expected, receipt_sha256=supplied)


# run only when invoked as a standalone unittest module
if __name__ == "__main__":
    unittest.main()
