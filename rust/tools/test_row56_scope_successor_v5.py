"""Offline checks for the revalidated namespace successor; no launcher execution."""

import hashlib
import json
import unittest
from dataclasses import replace
from pathlib import Path

import prepare_row56_successor_packet_v4 as preparer_v4
import prepare_row56_successor_packet_v5 as preparer_v5
import row56_successor_custody_v4 as custody_v4
import row56_successor_custody_v5 as custody_v5
import row56_successor_operator_v4 as operator_v4
import row56_successor_operator_v5 as operator_v5
from test_row56_capacity_successor_v4 import ledger, observed_size_ledger, valid_state

TOOLS = Path(__file__).resolve().parent
CURRENT_SCOPE = "bed06ffd38575fb884d7e406c5359b2cd82ac390d67cfdc3c9306369ba1376d2"


def digest(raw: bytes) -> str:
    """Hash source or fixture bytes only."""
    return hashlib.sha256(raw).hexdigest()


class ScopeSuccessorTests(unittest.TestCase):
    """Retain the exact prior constraints when adopting the reviewed current scope."""

    def test_source_delta_is_version_and_scope_only(self) -> None:
        """Compare every candidate source with its immutable v4 predecessor."""
        for name in (
            "row56_successor_custody",
            "row56_one_shot_marker",
            "row56_successor_operator",
            "prepare_row56_successor_packet",
        ):
            expected = (TOOLS / f"{name}_v4.py").read_text().replace("v4", "v5")
            # update only the pinned scope and derived source identities
            if name == "row56_successor_operator":
                expected = expected.replace(operator_v4.SCOPE_SHA, CURRENT_SCOPE)
                expected = expected.replace(
                    operator_v4.BOOTSTRAP_SHA, operator_v5.BOOTSTRAP_SHA
                )
            if name == "prepare_row56_successor_packet":
                expected = expected.replace(
                    preparer_v4.OPERATOR_SHA, preparer_v5.OPERATOR_SHA
                )
            self.assertEqual((TOOLS / f"{name}_v5.py").read_text(), expected)

    def test_new_packet_retains_the_single_physical_marker(self) -> None:
        """Keep the v3 state directory and marker shared across all successors."""
        self.assertEqual(operator_v5.STATE, operator_v4.STATE)
        self.assertEqual(custody_v5.MARKER_NAME, custody_v4.MARKER_NAME)
        self.assertEqual(custody_v5.PRIOR_PACKET_SHA256, custody_v4.PRIOR_PACKET_SHA256)
        self.assertEqual(custody_v5.LEDGER_MAX_BYTES, 64 * 1024 * 1024)
        self.assertEqual(
            custody_v5.LEDGER_LINE_MAX_BYTES, custody_v4.LEDGER_LINE_MAX_BYTES
        )
        self.assertEqual(custody_v5.LEDGER_MAX_RECORDS, custody_v4.LEDGER_MAX_RECORDS)
        self.assertNotEqual(custody_v5.PRELAUNCH_KEY, custody_v4.PRELAUNCH_KEY)
        self.assertNotEqual(custody_v5.TERMINAL_KEY, custody_v4.TERMINAL_KEY)

    def test_exact_source_binding_preserves_scope_and_target(self) -> None:
        """Require a new source-bound packet without changing target or image."""
        self.assertEqual(
            digest((TOOLS / "row56_successor_operator_v5.py").read_bytes()),
            preparer_v5.OPERATOR_SHA,
        )
        self.assertEqual(
            digest(preparer_v5.bootstrap_source(preparer_v5.REPO).encode()),
            operator_v5.BOOTSTRAP_SHA,
        )
        self.assertEqual(operator_v5.SCOPE_SHA, CURRENT_SCOPE)
        self.assertEqual(operator_v5.IMAGE_SHA, operator_v4.IMAGE_SHA)
        self.assertEqual(operator_v5.SOURCE_SHA, operator_v4.SOURCE_SHA)
        pins = {
            key: operator_v5.BASE_PINS.get(key, "d" * 64)
            for key in operator_v5.SOURCE_FILES
        }
        packet = json.loads(operator_v5.frozen_packet(pins))
        self.assertEqual(packet["scope_sha256"], CURRENT_SCOPE)
        self.assertEqual(packet["row"], 56)
        self.assertEqual(
            packet["read_mode"], "literal-no-follow-no-content-no-other-row"
        )
        self.assertFalse(packet["authority"])
        self.assertFalse(packet["execution_authorized"])

    def test_prior_approval_never_transfers(self) -> None:
        """A v4 approval cannot satisfy the new exact v5 approval record."""
        state = valid_state(custody_v5)
        packet_sha = digest(state.packet)
        self.assertNotEqual(
            custody_v5.approval_evidence(packet_sha),
            custody_v4.approval_evidence(packet_sha),
        )
        rows = [json.loads(line) for line in state.ledger.splitlines()]
        for row in rows:
            steering = row.get("steering")
            # replace only the synthetic current grant with the prior version
            if (
                isinstance(steering, dict)
                and steering.get("idempotencyKey") == custody_v5.PRELAUNCH_KEY
            ):
                row["evidence"] = custody_v4.approval_evidence(packet_sha)
                steering["evidence"] = row["evidence"]
        with self.assertRaises(custody_v5.CustodyRejected):
            custody_v5.prepare_successor_custody(replace(state, ledger=ledger(rows)))

    def test_observed_history_remains_inside_the_reviewed_bound(self) -> None:
        """Validate the synthetic observed history without granting real authority."""
        state = valid_state(custody_v5)
        prepared = custody_v5.prepare_successor_custody(
            replace(state, ledger=observed_size_ledger(state))
        )
        self.assertFalse(prepared.authority_granted)
        self.assertFalse(prepared.host_authorized)
        self.assertFalse(prepared.marker_write_authorized)


if __name__ == "__main__":
    unittest.main()
