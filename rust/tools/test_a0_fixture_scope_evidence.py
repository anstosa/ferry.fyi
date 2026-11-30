"""Regression tests preventing promotion of retired fixture preparation."""

from __future__ import annotations

import unittest

import a0_fixture_scope_evidence as evidence


class FixtureScopeTests(unittest.TestCase):
    # require exact prior evidence and explicit unsatisfied actual gates
    def test_actual_fixture_receipt_only_proves_prior_preparation(self) -> None:
        value = evidence.reconcile(evidence.load_receipts())
        self.assertEqual(value["verified_source_count"], 55)
        self.assertEqual(value["verified_target_content_objects"], 3)
        self.assertTrue(value["verified_previous_fixture_layout"])
        self.assertTrue(value["fresh_same_run_source_and_runtime_custody_required"])
        self.assertTrue(value["requires_separate_target_execution_authorization"])
        # no retired or synthetic evidence establishes the actual A0 result
        for key in (
            "retired_fixture_reusable",
            "compiled_default_output_observed",
            "installed_host_attestation",
            "signed_source_authenticity_verified",
            "whole_host_cap_verified",
            "authority",
            "a0_ready",
        ):
            self.assertIs(value[key], False)

    # reject every historical receipt substitution
    def test_pin_drift_rejected(self) -> None:
        receipts = evidence.load_receipts()
        # every input remains immutable
        for name, raw in receipts.items():
            with self.subTest(name=name), self.assertRaises(ValueError):
                evidence.reconcile({**receipts, name: raw + b" "})


# exercise fixed metadata only
if __name__ == "__main__":
    unittest.main()
