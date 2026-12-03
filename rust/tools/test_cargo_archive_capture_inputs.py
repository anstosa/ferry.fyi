"""Read back the real review schema without materializing real lock bytes."""

import hashlib
import json
import unittest
from dataclasses import replace
from pathlib import Path

from cargo_archive_capture_inputs import (
    CURRENT_REVIEW_SHA256,
    ArchiveRequest,
    ReviewScope,
    bind_lock,
    parse_review,
)

REVIEW = (
    Path(__file__).resolve().parents[2]
    / ".omx/performance/backend/rust-rewrite-20261113/p3"
    / "cargo-current-provider-review-v1.json"
)
SOURCE = "registry+https://github.com/rust-lang/crates.io-index"


# fingerprint the exact local test input
def sha(raw):
    return hashlib.sha256(raw).hexdigest()


# give malformed documents independently matching test hashes
def parse_mutation(doc):
    raw = json.dumps(doc, sort_keys=True, separators=(",", ":")).encode("ascii")
    return parse_review(raw, sha(raw))


class ArchiveCaptureInputsTests(unittest.TestCase):
    # read only the exact current metadata without staging anything
    def test_current_review_has_exact_inert_partitions(self):
        raw = REVIEW.read_bytes()
        scope = parse_review(raw, CURRENT_REVIEW_SHA256)
        self.assertEqual(len(scope.requests), 224)
        self.assertEqual(len(scope.excluded), 61)
        self.assertEqual(sum(row.body_bytes for row in scope.requests), 28_765_546)
        self.assertFalse(
            {(row.name, row.version) for row in scope.requests}
            & {(name, version) for name, version, _ in scope.excluded}
        )
        with self.assertRaises(ValueError):
            parse_review(raw, "0" * 64)

    # a new digest cannot turn authority claims into an accepted scope
    def test_review_rejects_positive_or_renamed_conditions(self):
        raw = REVIEW.read_bytes()
        # separate mutations of the boundary envelope and its condition names
        for key in ("execution_authorized", "production_admission_authorized"):
            with self.subTest(key=key):
                doc = json.loads(raw)
                doc[key] = True
                with self.assertRaises(ValueError):
                    parse_mutation(doc)
        doc = json.loads(raw)
        value = doc["execution_conditions"].pop("operator_authorized_exact_attempt")
        doc["execution_conditions"]["unknown_operator_condition"] = value
        with self.assertRaises(ValueError):
            parse_mutation(doc)

    # reject relabeled archive files and alternate network destinations
    def test_review_never_admits_noncanonical_path(self):
        raw = REVIEW.read_bytes()
        # isolate each invalid file or origin shape
        for field, value in (
            ("filename", "../unrelated.crate"),
            ("url", "https://static.crates.io.example/not-an-archive"),
            ("url", "https://static.crates.io:444/not-an-archive"),
        ):
            with self.subTest(value=value):
                doc = json.loads(raw)
                doc["requests"][0][field] = value
                with self.assertRaises(ValueError):
                    parse_mutation(doc)

    # refuse a changed excluded identity even after both materialized hashes match
    def test_full_lock_partition_mismatch_is_distinct_from_pin_mismatch(self):
        root = b'[package]\nname = "fixture-root"\nversion = "0.0.0"\n[features]\nproduction = []\n'
        package = ArchiveRequest(
            "alpha",
            "1.0.0",
            "alpha-1.0.0.crate",
            "https://static.crates.io/crates/alpha/alpha-1.0.0.crate",
            sha(b"inert archive"),
            13,
        )
        excluded = ("beta", "1.0.0", sha(b"excluded body"))
        lock = (
            'version = 4\n\n[[package]]\nname = "fixture-root"\nversion = "0.0.0"\n'
            f'\n[[package]]\nname = "alpha"\nversion = "1.0.0"\nsource = "{SOURCE}"\nchecksum = "{package.sha256}"\n'
            f'\n[[package]]\nname = "beta"\nversion = "1.0.0"\nsource = "{SOURCE}"\nchecksum = "{excluded[2]}"\n'
        ).encode("ascii")
        scope = ReviewScope(
            (package,), (excluded,), sha(root), sha(lock), sha(b"fixture review")
        )
        self.assertEqual(bind_lock(scope, root, lock).review, scope)
        changed = lock.replace(excluded[2].encode("ascii"), b"a" * 64)
        with self.assertRaisesRegex(ValueError, "review partition does not match"):
            bind_lock(replace(scope, lock_sha256=sha(changed)), root, changed)


# permit direct unittest execution from a trusted tool directory
if __name__ == "__main__":
    unittest.main()
