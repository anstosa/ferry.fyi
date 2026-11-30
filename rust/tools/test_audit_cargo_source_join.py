"""Test the in-memory join of verified Cargo source receipts."""

import copy
import hashlib
import unittest

import audit_cargo_source_join as audit

ALPHA = "a" * 64
BETA = "b" * 64
GAMMA = "c" * 64
INDEX_ROW = "d" * 64
DECLARATIONS = "e" * 64
MISSING = object()
ROOT_NAME = "ferry-fixture"
ROOT_VERSION = "0.0.0"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MANIFEST = b"""[package]
name = "ferry-fixture"
version = "0.0.0"
edition = "2024"
publish = false

[features]
production = []
"""
LOCK_OBJECTS = {
    ("alpha", "1.2.3"): ALPHA,
    ("beta", "2.0.0"): BETA,
}


# hash exact evidence bytes like the independent stage reader
def digest(raw):
    return hashlib.sha256(raw).hexdigest()


# render a v4 lock with one local fixture root and exact registry objects
def lock_bytes(objects):
    rows = [
        (
            f'version = 4\n\n[[package]]\nname = "{ROOT_NAME}"\n'
            f'version = "{ROOT_VERSION}"\n'
        )
    ]
    # retain each synthetic registry package once with its exact checksum
    for (name, version), checksum in sorted(objects.items()):
        rows.append(
            f'\n[[package]]\nname = "{name}"\nversion = "{version}"\n'
            f'source = "{REGISTRY}"\nchecksum = "{checksum}"\n'
        )
    return "".join(rows).encode("ascii")


LOCK = lock_bytes(LOCK_OBJECTS)


# model one archive projected by the declaration-checked stage reader
def archive(name, version, checksum, rust_version=MISSING):
    manifest = {}
    # distinguish an absent manifest field from an explicit null value
    if rust_version is not MISSING:
        manifest["rust_version"] = rust_version
    return {
        "name": name,
        "version": version,
        "archive_sha256": checksum,
        "manifest": manifest,
    }


# model the minimum complete stage receipt consumed by the join
def stage_receipt(archives):
    return {
        "schema": "ferry-p3-cargo-stage-verification-v1",
        "archive_checksums_verified": True,
        "production_admission_authorized": False,
        "license_review_complete": False,
        "build_performed": False,
        "locked_objects": 2,
        "manifest_sha256": digest(MANIFEST),
        "lock_sha256": digest(LOCK),
        "archives": archives,
        "declared_metadata": {
            "receipt_sha256": DECLARATIONS,
            "matching_archives": len(archives),
        },
    }


# model one checksum-bound selected version from the native sparse cache
def selected(version, checksum, rust_version, *, yanked=False):
    return {
        "version": version,
        "archive_sha256": checksum,
        "index_row_sha256": INDEX_ROW,
        "rust_version": rust_version,
        "yanked": yanked,
    }


# model the exact native sparse selection for both locked packages
def sparse_receipt():
    return {
        "schema": "ferry-p3-cargo-sparse-cache-verification-v1",
        "index_checksums_verified": True,
        "production_admission_authorized": False,
        "locked_objects": 2,
        "files": [
            {
                "name": "alpha",
                "locked_versions": [selected("1.2.3", ALPHA, "1.85.0")],
            },
            {
                "name": "beta",
                "locked_versions": [selected("2.0.0", BETA, "99.0", yanked=True)],
            },
        ],
    }


# invoke the join against exact candidate manifest and lock bytes
def reconcile(stage, sparse, *, manifest=MANIFEST, lock=LOCK):
    return audit.reconcile(stage, sparse, manifest=manifest, lock=lock)


class CargoSourceJoinTest(unittest.TestCase):
    # compare numeric floors only for prepared archives
    def test_accepts_equivalent_floor_and_ignores_lock_only_policy_metadata(self):
        stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, "1.85")])

        self.assertEqual(
            reconcile(stage, sparse_receipt()),
            {
                "matching_prepared": 1,
                "production_admission_authorized": False,
            },
        )

    # reject inventing or dropping a prepared compiler floor
    def test_rejects_absent_and_explicit_prepared_floor_mismatches(self):
        cases = (
            (MISSING, "1.85"),
            ("1.85", None),
        )
        # exercise both asymmetric absence cases independently
        for packaged, indexed in cases:
            stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, packaged)])
            sparse = sparse_receipt()
            sparse["files"][0]["locked_versions"][0]["rust_version"] = indexed
            with (
                self.subTest(packaged=packaged, indexed=indexed),
                self.assertRaisesRegex(ValueError, "rust-version disagrees"),
            ):
                reconcile(stage, sparse)

    # require the opt-in declaration join and a non-yanked prepared publication
    def test_rejects_legacy_stage_receipt_and_prepared_yank(self):
        stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, "1.85")])
        legacy = copy.deepcopy(stage)
        del legacy["declared_metadata"]
        legacy["archives"][0]["manifest"].pop("rust_version")
        with self.assertRaisesRegex(ValueError, "complete declaration join"):
            reconcile(legacy, sparse_receipt())

        sparse = sparse_receipt()
        sparse["files"][0]["locked_versions"][0]["yanked"] = True
        with self.assertRaisesRegex(ValueError, "native sparse selection is yanked"):
            reconcile(stage, sparse)

    # require a complete duplicate-free sparse projection of the entire lock
    def test_rejects_native_sparse_coverage_and_checksum_drift(self):
        mutations = {}
        missing = sparse_receipt()
        missing["files"].pop()
        mutations["missing"] = missing
        extra = sparse_receipt()
        extra["files"].append(
            {
                "name": "gamma",
                "locked_versions": [selected("3.0.0", GAMMA, "1.85")],
            }
        )
        mutations["extra"] = extra
        duplicate = sparse_receipt()
        duplicate["files"][0]["locked_versions"].append(
            copy.deepcopy(duplicate["files"][0]["locked_versions"][0])
        )
        mutations["duplicate"] = duplicate
        checksum = sparse_receipt()
        checksum["files"][0]["locked_versions"][0]["archive_sha256"] = GAMMA
        mutations["checksum"] = checksum

        stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, "1.85")])
        # reject every incomplete or contradictory native selection
        for label, sparse in mutations.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                reconcile(stage, sparse)

    # bind every prepared row to one declared lock identity and checksum
    def test_rejects_stage_missing_extra_duplicate_and_checksum_drift(self):
        alpha = archive("alpha", "1.2.3", ALPHA, "1.85")
        beta = archive("beta", "2.0.0", BETA, "99.0")
        mutations = {}
        missing = stage_receipt([alpha, beta])
        missing["archives"].pop()
        mutations["missing"] = missing
        extra = stage_receipt([alpha])
        extra["archives"].append(archive("gamma", "3.0.0", GAMMA, "1.85"))
        extra["declared_metadata"]["matching_archives"] = 2
        mutations["extra"] = extra
        duplicate = stage_receipt([alpha, copy.deepcopy(alpha)])
        mutations["duplicate"] = duplicate
        checksum = stage_receipt([archive("alpha", "1.2.3", GAMMA, "1.85")])
        mutations["checksum"] = checksum

        # reject every incomplete or contradictory prepared selection
        for label, stage in mutations.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                reconcile(stage, sparse_receipt())

    # reject a same-count lock replacement hidden outside the prepared subset
    def test_rejects_same_count_unused_lock_replacement(self):
        stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, "1.85")])
        altered_lock = lock_bytes(
            {
                ("alpha", "1.2.3"): ALPHA,
                ("gamma", "3.0.0"): GAMMA,
            }
        )
        sparse = sparse_receipt()
        sparse["files"][1] = {
            "name": "gamma",
            "locked_versions": [selected("3.0.0", GAMMA, "99.0", yanked=True)],
        }

        with self.assertRaisesRegex(
            ValueError, "prepared stage manifest or lock digest mismatch"
        ):
            reconcile(stage, sparse, lock=altered_lock)

    # reject valid manifest bytes that differ from the stage-bound candidate
    def test_rejects_manifest_digest_mismatch(self):
        stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, "1.85")])
        altered_manifest = MANIFEST.replace(
            b"publish = false\n", b'publish = false\ndescription = "drift"\n'
        )

        with self.assertRaisesRegex(
            ValueError, "prepared stage manifest or lock digest mismatch"
        ):
            reconcile(stage, sparse_receipt(), manifest=altered_manifest)

    # refuse injected authority and false verifier-success claims
    def test_rejects_authority_injection_and_failed_verification_flags(self):
        stage_changes = (
            ("production_admission_authorized", True),
            ("license_review_complete", True),
            ("build_performed", True),
            ("archive_checksums_verified", False),
        )
        # keep each invalid stage boundary isolated
        for field, value in stage_changes:
            stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, "1.85")])
            stage[field] = value
            with (
                self.subTest(receipt="stage", field=field),
                self.assertRaisesRegex(ValueError, "prepared stage receipt"),
            ):
                reconcile(stage, sparse_receipt())

        sparse_changes = (
            ("production_admission_authorized", True),
            ("index_checksums_verified", False),
        )
        # keep each invalid sparse boundary isolated
        for field, value in sparse_changes:
            sparse = sparse_receipt()
            sparse[field] = value
            stage = stage_receipt([archive("alpha", "1.2.3", ALPHA, "1.85")])
            with (
                self.subTest(receipt="sparse", field=field),
                self.assertRaisesRegex(ValueError, "native sparse receipt"),
            ):
                reconcile(stage, sparse)


# run without a package test runner or ambient registry state
if __name__ == "__main__":
    unittest.main()
