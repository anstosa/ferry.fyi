"""Bounded offline checks for non-authorizing package-layout evidence."""

from __future__ import annotations

import dataclasses
import json
import unittest
from pathlib import Path

import a0_package_layout_evidence as evidence

TOOLS = Path(__file__).resolve().parent
REPO = TOOLS.parents[1]
HELD_REQUEST = (
    REPO / ".omx/performance/backend/rust-rewrite-20261113/p2/"
    "compiled-default-a0-launch-review-v1/held-parent-physical-request-v1.json"
)
LEDGER = REPO / ".omx/ultragoal/ledger.jsonl"
PUBLISHED_RECEIPT = (
    REPO / ".omx/performance/backend/rust-rewrite-20261113/p2/"
    "a0-package-layout-public-provenance-v1.json"
)
LEDGER_MAX_BYTES = 64 * 1024 * 1024
LEDGER_LINE_MAX_BYTES = 256 * 1024


# load the exact reviewed request inside its fixed byte ceiling
def held_request_bytes() -> bytes:
    raw = HELD_REQUEST.read_bytes()
    # retain the source intake ceiling in the fixture
    if len(raw) > evidence.HELD_REQUEST_MAX_BYTES:
        raise AssertionError("held request exceeds fixture bound")
    return raw


# locate one exact terminal record with bounded streaming
def terminal_record_bytes() -> bytes:
    # refuse an unexpectedly expanded durable history
    if LEDGER.stat().st_size > LEDGER_MAX_BYTES:
        raise AssertionError("ledger exceeds fixture bound")
    matches: list[bytes] = []
    needle = evidence.TERMINAL_KEY.encode("utf-8")
    with LEDGER.open("rb") as stream:
        # inspect framed records without loading the history
        for line in stream:
            # retain the reviewed per-record ceiling
            if len(line) > LEDGER_LINE_MAX_BYTES:
                raise AssertionError("ledger record exceeds fixture bound")
            # retain only the exact-key candidate
            if needle in line:
                matches.append(line)
    if len(matches) != 1:
        raise AssertionError("expected one terminal record")
    return matches[0]


class PackageLayoutEvidenceTests(unittest.TestCase):
    """Prove exact provenance remains opaque, inert, and held."""

    # verify all unsatisfied operation boundaries
    def assert_non_authorizing(
        self,
        result: evidence.PackageLayoutEvidence,
    ) -> None:
        self.assertEqual(result.status, "held")
        self.assertFalse(result.authority)
        self.assertFalse(result.execution_authorized)
        self.assertFalse(result.a0_ready)
        self.assertFalse(result.package_mapping_verified)
        self.assertFalse(result.joint_metadata_full_map_verified)
        self.assertFalse(result.pre_entry_loader_identity_verified)
        # preserve all installed and operational requirements in every result
        self.assertTrue(
            set(evidence.MISSING_REQUIREMENTS) <= set(result.missing_requirements)
        )

    # verify invalid evidence reveals no source association
    def assert_unmatched(
        self,
        result: evidence.PackageLayoutEvidence,
    ) -> None:
        self.assert_non_authorizing(result)
        self.assertIsNone(result.category)
        self.assertIsNone(result.terminal_record_sha256)
        self.assertIsNone(result.held_request_sha256)
        self.assertIsNone(result.listed_target_source_sha256)
        self.assertIsNone(result.observation_source_sha256)
        self.assertIsNone(result.listed_target_role_ordinal)
        self.assertIsNone(result.observation_role_ordinal)
        self.assertIsNone(result.published_package_receipt_sha256)
        self.assertFalse(result.published_package_evidence_matched)

    def test_exact_receipt_and_canonical_source_mapping_remain_held(self) -> None:
        """Bind only reviewed opaque digests and fixed role ordinals."""
        result = evidence.intake_package_layout_evidence(
            terminal_record_bytes(),
            held_request_bytes(),
        )
        self.assert_non_authorizing(result)
        self.assertEqual(result.category, evidence.OBSERVATION_CATEGORY)
        self.assertEqual(
            result.terminal_record_sha256,
            evidence.TERMINAL_RECORD_SHA256,
        )
        self.assertEqual(
            result.terminal_evidence_sha256,
            evidence.TERMINAL_EVIDENCE_SHA256,
        )
        self.assertEqual(
            result.launch_command_sha256,
            evidence.LAUNCH_COMMAND_SHA256,
        )
        self.assertEqual(result.held_request_sha256, evidence.HELD_REQUEST_SHA256)
        self.assertEqual(
            result.listed_target_source_sha256,
            evidence.LISTED_TARGET_SOURCE_SHA256,
        )
        self.assertEqual(
            result.observation_source_sha256,
            evidence.OBSERVATION_SOURCE_SHA256,
        )
        self.assertEqual(result.listed_target_role_ordinal, 49)
        self.assertEqual(result.observation_role_ordinal, 56)

    # verify that recorded public research cannot satisfy installed requirements
    def test_public_research_receipt_is_only_a_recorded_match(self) -> None:
        terminal = terminal_record_bytes()
        request = held_request_bytes()
        with PUBLISHED_RECEIPT.open("rb") as stream:
            receipt = stream.read(evidence.PUBLISHED_RECEIPT_MAX_BYTES + 1)
        exact = evidence.intake_package_layout_evidence(terminal, request, receipt)
        self.assert_non_authorizing(exact)
        self.assertTrue(exact.published_package_evidence_matched)
        self.assertEqual(exact.missing_requirements, evidence.MISSING_REQUIREMENTS)
        # reject absent, altered and oversized public evidence
        for candidate in (None, receipt + b" ", b"x" * 65537):
            with self.subTest(size=len(candidate) if candidate is not None else 0):
                result = evidence.intake_package_layout_evidence(
                    terminal, request, candidate
                )
                self.assert_non_authorizing(result)
                self.assertFalse(result.published_package_evidence_matched)
                self.assertIsNone(result.published_package_receipt_sha256)
                self.assertIn(
                    "recorded-published-package-artifact-mapping",
                    result.missing_requirements,
                )
        self.assert_unmatched(
            evidence.intake_package_layout_evidence(b"{}", request, receipt)
        )

    def test_malformed_changed_other_packet_and_role_stay_unmatched(self) -> None:
        """Reject every source variation instead of using a fallback."""
        terminal = terminal_record_bytes()
        request = held_request_bytes()
        other_packet = json.loads(request)
        other_packet["schema"] = "other-packet"
        other_role = json.loads(request)
        other_role["physical_rows"][48]["role"] = "other-role"
        other_relation = json.loads(request)
        other_relation["alias_rows"][1]["proposed_physical_target"] = "other"
        cases = (
            (b"{", request),
            (terminal + b" ", request),
            (terminal, b"{"),
            (terminal, json.dumps(other_packet).encode("utf-8")),
            (terminal, json.dumps(other_role).encode("utf-8")),
            (terminal, json.dumps(other_relation).encode("utf-8")),
        )
        # verify each rejected variant has the same inert result
        for candidate_terminal, candidate_request in cases:
            with self.subTest(
                terminal_size=len(candidate_terminal),
                request_size=len(candidate_request),
            ):
                self.assert_unmatched(
                    evidence.intake_package_layout_evidence(
                        candidate_terminal,
                        candidate_request,
                    )
                )

    def test_public_result_cannot_carry_authority_or_source_values(self) -> None:
        """Exclude authority fields and raw source values from the receipt."""
        request = json.loads(held_request_bytes())
        result = evidence.intake_package_layout_evidence(
            terminal_record_bytes(),
            held_request_bytes(),
        )
        receipt_fields = {field.name for field in dataclasses.fields(result)}
        self.assertFalse(
            receipt_fields
            & {
                "authority",
                "execution_authorized",
                "a0_ready",
                "path",
                "literal",
                "target",
            }
        )
        source_values = (
            request["physical_rows"][48]["path"],
            request["alias_rows"][1]["path"],
            request["alias_rows"][1]["expected_literal"],
            request["alias_rows"][1]["proposed_physical_target"],
        )
        # ensure the receipt never renders any reviewed source value
        for source_value in source_values:
            self.assertNotIn(source_value, repr(result))
        with self.assertRaises((AttributeError, TypeError)):
            object.__setattr__(result, "authority", True)
        with self.assertRaises(TypeError):
            dataclasses.replace(result, authority=True)
        self.assert_non_authorizing(result)


if __name__ == "__main__":
    unittest.main()
