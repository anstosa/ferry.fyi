"""Verify the replacement candidate changes no operational boundary."""

from __future__ import annotations

import json
import unittest

import a0_clean_fixture_expat_revision as revision


class ExpatRevisionTests(unittest.TestCase):
    # check exact successor changes against the immutable original
    def test_minimal_candidate_delta(self) -> None:
        receipts = revision.load_receipts()
        original = json.loads(receipts["a0-clean-fixture-proposal-v1.json"])
        result = revision.revision(receipts)
        evidence = result.pop("revision")
        self.assertFalse(evidence["signed_archive_body_verified"])
        self.assertFalse(evidence["joint_source_custody_verified"])
        self.assertFalse(evidence["physical_admission"])
        self.assertEqual(evidence["prior_matches_separate_observations"], 54)
        self.assertTrue(evidence["historical_manifest_preserved"])
        self.assertEqual(
            evidence["proposed_sha256"],
            "64849bf7972c50b1d4d9b95682e2624df74e164268a528c22ef05f75a562eb2f",
        )
        self.assertEqual(result["status"], "held-replacement-pin-candidate")
        # restore only the explicitly permitted new fields and compare all other values
        result["schema"] = original["schema"]
        result["status"] = original["status"]
        count = 0
        # restore the proposed source digest in the candidate inventory
        for row in result["historical_source_candidates"]:
            # leave every other source untouched
            if row["path"] == revision.EXPAT:
                self.assertEqual(row["expected_sha256"], evidence["proposed_sha256"])
                row["expected_sha256"] = evidence["historical_sha256"]
                count += 1
        # restore exactly the two derived parent digest entries
        for row in result["parent_layout"]:
            # verify every changed row is owned by the same source
            if row["source_candidate"] == revision.EXPAT:
                self.assertEqual(row["sha256"], evidence["proposed_sha256"])
                row["sha256"] = evidence["historical_sha256"]
                count += 1
        self.assertEqual(count, 3)
        self.assertEqual(result, original)

    # prove every predecessor receipt is an exact fail-closed input
    def test_substituted_receipts_rejected(self) -> None:
        receipts = revision.load_receipts()
        # alter one input at a time
        for path, raw in receipts.items():
            with self.subTest(path=path), self.assertRaises(ValueError):
                revision.revision({**receipts, path: raw + b" "})


# exercise only metadata and controlled input mutations
if __name__ == "__main__":
    unittest.main()
