"""Offline fixtures for the bounded row-56 capacity successor proposal."""

from __future__ import annotations

import hashlib
import json
import unittest
from dataclasses import replace
from pathlib import Path
from typing import Any

import prepare_row56_successor_packet_v4 as preparer_v4
import row56_one_shot_marker as marker_v3
import row56_one_shot_marker_v4 as marker_v4
import row56_successor_custody as custody_v3
import row56_successor_custody_v4 as custody_v4
import row56_successor_operator_v4 as operator_v4

TOOLS = Path(__file__).resolve().parent
OBSERVED_LEDGER_BYTES = 30_376_862
OBSERVED_LEDGER_RECORDS = 1_136
V3_CUSTODY_SHA256 = "fa58aa84256065316ea01dc942448007ad91205ab0530be9c58ab7e4714f3555"
V3_MARKER_SHA256 = "c7abc23e0d62c972a841bc54e07b84d705faed8ab96e6370053f4bd1e87445c1"
V3_OPERATOR_SHA256 = "bcaa30385115f030ef2717ee89a0a1336761ea24c3b7716b8b73ced950a72f5b"
V3_PREPARER_SHA256 = "e2d792ae2cd72d7b6f6f524517907b8d00be9cda4eb2ed2977e87b8aec18dc33"


def json_bytes(value: dict[str, Any]) -> bytes:
    """Encode one deterministic synthetic object."""
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8")


def record(module: Any, key: str, evidence: str) -> dict[str, Any]:
    """Build one accepted annotation envelope without touching a real ledger."""
    return {
        "event": "steering_accepted",
        "goalId": module.GOAL_ID,
        "evidence": evidence,
        "steering": {
            "kind": "annotate_ledger",
            "source": "cli",
            "targetGoalIds": [module.GOAL_ID],
            "idempotencyKey": key,
            "evidence": evidence,
        },
    }


def ledger(rows: list[dict[str, Any]]) -> bytes:
    """Frame ordered synthetic records as JSON lines."""
    # encode every supplied source row
    return b"\n".join(json_bytes(row) for row in rows) + b"\n"


def packet(module: Any, prior_terminal_evidence: str) -> bytes:
    """Build the exact pure custody packet for one candidate module."""
    prior_marker = f"{module.PRIOR_PACKET_SHA256}\n".encode("ascii")
    return json_bytes(
        {
            "schema": module.PACKET_SCHEMA,
            "purpose": module.PURPOSE,
            "goalId": module.GOAL_ID,
            "row": 56,
            "readMode": "synthetic-literal-only",
            "runtimeInvocation": False,
            "hostInvocation": False,
            "permissionsBehavior": "none",
            "lineage": {
                "priorPacketSha256": module.PRIOR_PACKET_SHA256,
                "priorMarkerName": module.PRIOR_MARKER_NAME,
                "priorMarkerSha256": hashlib.sha256(prior_marker).hexdigest(),
                "priorTerminalIdempotencyKey": module.PRIOR_TERMINAL_KEY,
                "priorTerminalEvidenceSha256": hashlib.sha256(
                    prior_terminal_evidence.encode("utf-8")
                ).hexdigest(),
            },
            "custody": {
                "prelaunchIdempotencyKey": module.PRELAUNCH_KEY,
                "terminalIdempotencyKey": module.TERMINAL_KEY,
                "exclusiveMarkerName": module.MARKER_NAME,
                "authorityModel": "exact-current-user-affirmative-record-v1",
            },
        }
    )


def valid_state(module: Any) -> Any:
    """Assemble one in-memory state with fresh packet-bound authority."""
    prior_terminal_evidence = (
        f"terminal-native-metadata-map:{module.PRIOR_PACKET_SHA256}; "
        "metadata-held code=33 row=56"
    )
    packet_bytes = packet(module, prior_terminal_evidence)
    packet_sha256 = hashlib.sha256(packet_bytes).hexdigest()
    approval = module.approval_evidence(packet_sha256)
    rows = [
        {"event": "unrelated", "goalId": "G000"},
        record(
            module,
            module.PRIOR_PRELAUNCH_KEY,
            f"historical-approval:{module.PRIOR_PACKET_SHA256}",
        ),
        record(module, module.PRIOR_TERMINAL_KEY, prior_terminal_evidence),
        record(module, module.PRELAUNCH_KEY, approval),
    ]
    return module.CustodyInput(
        packet=packet_bytes,
        ledger=ledger(rows),
        prior_marker=f"{module.PRIOR_PACKET_SHA256}\n".encode("ascii"),
        successor_marker=None,
    )


def observed_size_ledger(state: Any) -> bytes:
    """Fabricate the observed byte and record counts entirely in memory."""
    filler_records = OBSERVED_LEDGER_RECORDS - 4
    empty_filler = json_bytes({"event": "synthetic-unrelated", "data": ""}) + b"\n"
    payload_bytes = OBSERVED_LEDGER_BYTES - len(state.ledger) - (
        len(empty_filler) * filler_records
    )
    # distribute the payload while retaining the observed maximum-line envelope
    per_record, remainder = divmod(payload_bytes, filler_records)
    if per_record + len(empty_filler) > 45_642:
        raise AssertionError("synthetic record exceeds observed line bound")
    first = (
        json_bytes(
            {"event": "synthetic-unrelated", "data": "x" * (per_record + remainder)}
        )
        + b"\n"
    )
    regular = (
        json_bytes({"event": "synthetic-unrelated", "data": "x" * per_record})
        + b"\n"
    )
    value = first + (regular * (filler_records - 1)) + state.ledger
    if len(value) != OBSERVED_LEDGER_BYTES:
        raise AssertionError("synthetic ledger size mismatch")
    return value


class CapacitySuccessorTests(unittest.TestCase):
    """Prove the proposal changes capacity and identity but not custody behavior."""

    def test_v3_sources_remain_at_reviewed_hashes(self) -> None:
        """Pin the untouched sources from the previous exact review."""
        custody_source = (TOOLS / "row56_successor_custody.py").read_bytes()
        marker_source = (TOOLS / "row56_one_shot_marker.py").read_bytes()
        operator_source = (TOOLS / "row56_successor_operator.py").read_bytes()
        preparer_source = (TOOLS / "prepare_row56_successor_packet.py").read_bytes()
        self.assertEqual(hashlib.sha256(custody_source).hexdigest(), V3_CUSTODY_SHA256)
        self.assertEqual(hashlib.sha256(marker_source).hexdigest(), V3_MARKER_SHA256)
        self.assertEqual(hashlib.sha256(operator_source).hexdigest(), V3_OPERATOR_SHA256)
        self.assertEqual(hashlib.sha256(preparer_source).hexdigest(), V3_PREPARER_SHA256)

    def test_candidate_source_diff_is_exactly_bounded(self) -> None:
        """Reject any candidate drift beyond identity, capacity and import labeling."""
        expected_custody = (TOOLS / "row56_successor_custody.py").read_text()
        replacements = (
            (
                '"""Pure synthetic custody checks for the P2 row 56 successor attempt."""',
                '"""Pure synthetic custody checks for the P2 row 56 capacity successor."""',
            ),
            (
                'PURPOSE = "p2-a0-row56-literal-diagnostic-v3"',
                'PURPOSE = "p2-a0-row56-literal-diagnostic-v4"',
            ),
            (
                'PACKET_SCHEMA = "ferry-p2-row56-literal-diagnostic-successor-v3"',
                'PACKET_SCHEMA = "ferry-p2-row56-literal-diagnostic-successor-v4"',
            ),
            (
                'PRELAUNCH_KEY = "p2-a0-row56-literal-diagnostic-v3-prelaunch"',
                'PRELAUNCH_KEY = "p2-a0-row56-literal-diagnostic-v4-prelaunch"',
            ),
            (
                'TERMINAL_KEY = "p2-a0-row56-literal-diagnostic-v3-terminal"',
                'TERMINAL_KEY = "p2-a0-row56-literal-diagnostic-v4-terminal"',
            ),
            (
                (
                    "# match the previously reviewed envelope with headroom above the 13.5 MB history\n"
                    "LEDGER_MAX_BYTES = 16 * 1024 * 1024"
                ),
                (
                    "# retain bounded headroom above the observed 30.4 mb history\n"
                    "LEDGER_MAX_BYTES = 64 * 1024 * 1024"
                ),
            ),
            (
                "approved-row56-literal-diagnostic-v3:",
                "approved-row56-literal-diagnostic-v4:",
            ),
        )
        # apply every reviewed custody replacement once
        for old, new in replacements:
            self.assertEqual(expected_custody.count(old), 1)
            expected_custody = expected_custody.replace(old, new)
        self.assertEqual(
            (TOOLS / "row56_successor_custody_v4.py").read_text(), expected_custody
        )

        expected_marker = (TOOLS / "row56_one_shot_marker.py").read_text()
        marker_replacements = (
            (
                '"""Durable marker primitives for a separately approved, exact row-56 launch."""',
                '"""Durable marker primitives for a separately approved row-56 v4 candidate."""',
            ),
            (
                "from row56_successor_custody import (",
                "from row56_successor_custody_v4 import (",
            ),
        )
        # apply every reviewed marker replacement once
        for old, new in marker_replacements:
            self.assertEqual(expected_marker.count(old), 1)
            expected_marker = expected_marker.replace(old, new)
        self.assertEqual(
            (TOOLS / "row56_one_shot_marker_v4.py").read_text(), expected_marker
        )

        expected_operator = (TOOLS / "row56_successor_operator.py").read_text()
        operator_replacements = (
            (
                '"""Fixed one-shot launcher for the held row-56 literal diagnostic."""',
                '"""Source-only v4 candidate for the held row-56 literal diagnostic."""',
            ),
            (
                'PACKET = STATE + ("held-operator-packet-v3.json",)',
                'PACKET = STATE + ("held-operator-packet-v4.json",)',
            ),
            (
                'BOOTSTRAP_SHA = "200c6913b86b458579cf0aa174139c6007b8fd948f7426fb36932e0384d33c88"',
                f'BOOTSTRAP_SHA = "{operator_v4.BOOTSTRAP_SHA}"',
            ),
            (
                '"routine": TOOLS + ("row56_successor_operator.py",)',
                '"routine": TOOLS + ("row56_successor_operator_v4.py",)',
            ),
            (
                '"custody": TOOLS + ("row56_successor_custody.py",)',
                '"custody": TOOLS + ("row56_successor_custody_v4.py",)',
            ),
            (
                '"marker": TOOLS + ("row56_one_shot_marker.py",)',
                '"marker": TOOLS + ("row56_one_shot_marker_v4.py",)',
            ),
            (
                '"schema": "ferry-p2-row56-held-operator-packet-v3"',
                '"schema": "ferry-p2-row56-held-operator-packet-v4"',
            ),
            (
                '"purpose": "p2-a0-row56-literal-diagnostic-v3"',
                '"purpose": "p2-a0-row56-literal-diagnostic-v4"',
            ),
            (
                'marker = pinned("marker", {"row56_successor_custody": custody})',
                'marker = pinned("marker", {"row56_successor_custody_v4": custody})',
            ),
        )
        # apply every reviewed operator replacement once
        for old, new in operator_replacements:
            self.assertEqual(expected_operator.count(old), 1)
            expected_operator = expected_operator.replace(old, new)
        self.assertEqual(
            (TOOLS / "row56_successor_operator_v4.py").read_text(),
            expected_operator,
        )

        expected_preparer = (TOOLS / "prepare_row56_successor_packet.py").read_text()
        preparer_replacements = (
            (
                '"""Emit exact held packet and bootstrap identities without starting a launcher."""',
                '"""Emit v4 candidate identities as data without starting a launcher."""',
            ),
            (
                'OPERATOR = HERE / "row56_successor_operator.py"',
                'OPERATOR = HERE / "row56_successor_operator_v4.py"',
            ),
            (
                f'OPERATOR_SHA = "{V3_OPERATOR_SHA256}"',
                f'OPERATOR_SHA = "{preparer_v4.OPERATOR_SHA}"',
            ),
            (
                "name = 'row56_successor_operator.py'",
                "name = 'row56_successor_operator_v4.py'",
            ),
            (
                "'held-operator-packet-v3.json'",
                "'held-operator-packet-v4.json'",
            ),
            (
                "require(label['schema'] == 'ferry-p2-row56-held-operator-packet-v3')",
                "require(label['schema'] == 'ferry-p2-row56-held-operator-packet-v4')",
            ),
            (
                '"schema": "ferry-p2-row56-unapproved-command-preview-v1"',
                '"schema": "ferry-p2-row56-unapproved-command-preview-v4"',
            ),
        )
        # apply every reviewed preparer replacement once
        for old, new in preparer_replacements:
            self.assertEqual(expected_preparer.count(old), 1)
            expected_preparer = expected_preparer.replace(old, new)
        self.assertEqual(
            (TOOLS / "prepare_row56_successor_packet_v4.py").read_text(),
            expected_preparer,
        )

    def test_operator_candidate_is_source_bound_to_shared_custody(self) -> None:
        """Bind v4 source identities while retaining the exact v3 state directory."""
        operator_source = (TOOLS / "row56_successor_operator_v4.py").read_bytes()
        self.assertEqual(
            hashlib.sha256(operator_source).hexdigest(), preparer_v4.OPERATOR_SHA
        )
        bootstrap = preparer_v4.bootstrap_source(preparer_v4.REPO).encode()
        self.assertEqual(hashlib.sha256(bootstrap).hexdigest(), operator_v4.BOOTSTRAP_SHA)
        self.assertEqual(
            operator_v4.STATE,
            operator_v4.P2 + ("row56-literal-diagnostic-v3",),
        )
        self.assertEqual(
            operator_v4.PACKET,
            operator_v4.STATE + ("held-operator-packet-v4.json",),
        )
        self.assertEqual(
            operator_v4.SOURCE_FILES["routine"],
            operator_v4.TOOLS + ("row56_successor_operator_v4.py",),
        )
        self.assertEqual(
            operator_v4.SOURCE_FILES["custody"],
            operator_v4.TOOLS + ("row56_successor_custody_v4.py",),
        )
        self.assertEqual(
            operator_v4.SOURCE_FILES["marker"],
            operator_v4.TOOLS + ("row56_one_shot_marker_v4.py",),
        )
        self.assertIn("'row56-literal-diagnostic-v3'", preparer_v4._BOOTSTRAP)
        self.assertIn("'held-operator-packet-v4.json'", preparer_v4._BOOTSTRAP)

        # assign deterministic synthetic hashes to every source role
        sources = {
            key: operator_v4.BASE_PINS.get(key, "d" * 64)
            for key in operator_v4.SOURCE_FILES
        }
        candidate = json.loads(operator_v4.frozen_packet(sources))
        self.assertEqual(candidate["schema"], "ferry-p2-row56-held-operator-packet-v4")
        self.assertEqual(candidate["purpose"], custody_v4.PURPOSE)
        self.assertEqual(
            candidate["read_mode"], "literal-no-follow-no-content-no-other-row"
        )
        self.assertFalse(candidate["authority"])
        self.assertFalse(candidate["execution_authorized"])
        self.assertEqual(candidate["sources"], sources)

    def test_observed_ledger_is_inside_only_the_new_aggregate_bound(self) -> None:
        """Accept the measured shape in v4 while v3 still fails closed at 16 MiB."""
        state = valid_state(custody_v4)
        measured = observed_size_ledger(state)
        self.assertEqual(measured.count(b"\n"), OBSERVED_LEDGER_RECORDS)
        self.assertGreater(len(measured), custody_v3.LEDGER_MAX_BYTES)
        self.assertLess(len(measured), custody_v4.LEDGER_MAX_BYTES)
        with self.assertRaisesRegex(custody_v3.CustodyRejected, "ledger-size"):
            custody_v3._parse_ledger(measured)
        prepared = custody_v4.prepare_successor_custody(
            replace(state, ledger=measured)
        )
        self.assertEqual(prepared.purpose, custody_v4.PURPOSE)
        self.assertFalse(prepared.authority_granted)
        self.assertFalse(prepared.host_authorized)
        self.assertFalse(prepared.marker_write_authorized)

    def test_v3_approval_cannot_authorize_v4(self) -> None:
        """Require a new v4 key and exact packet-bound v4 evidence."""
        state = valid_state(custody_v4)
        packet_sha256 = hashlib.sha256(state.packet).hexdigest()
        v4_approval = custody_v4.approval_evidence(packet_sha256)
        v3_approval = custody_v3.approval_evidence(packet_sha256)
        self.assertNotEqual(v4_approval, v3_approval)
        # decode each private fixture record
        rows = [json.loads(line) for line in state.ledger.splitlines()]
        # replace only the current approval envelope
        for row in rows:
            steering = row.get("steering")
            # identify the exact candidate key
            if (
                isinstance(steering, dict)
                and steering.get("idempotencyKey") == custody_v4.PRELAUNCH_KEY
            ):
                row["evidence"] = v3_approval
                steering["evidence"] = v3_approval
        with self.assertRaisesRegex(
            custody_v4.CustodyRejected, "authority-exact-evidence"
        ):
            custody_v4.prepare_successor_custody(
                replace(state, ledger=ledger(rows))
            )

        # retire the candidate key without restoring candidate evidence
        for row in rows:
            steering = row.get("steering")
            # move only the now-stale approval record
            if (
                isinstance(steering, dict)
                and steering.get("idempotencyKey") == custody_v4.PRELAUNCH_KEY
            ):
                steering["idempotencyKey"] = custody_v3.PRELAUNCH_KEY
        with self.assertRaisesRegex(custody_v4.CustodyRejected, "approval-count"):
            custody_v4.prepare_successor_custody(replace(state, ledger=ledger(rows)))

    def test_v3_and_v4_share_the_physical_one_shot_name(self) -> None:
        """Keep both generations behind the same exclusive filesystem name."""
        self.assertEqual(custody_v4.MARKER_NAME, custody_v3.MARKER_NAME)
        self.assertEqual(marker_v4.MARKER_NAME, marker_v3.MARKER_NAME)
        self.assertEqual(
            marker_v4.write_new_marker.__code__.co_code,
            marker_v3.write_new_marker.__code__.co_code,
        )
        self.assertEqual(
            marker_v4._check_lease.__code__.co_code,
            marker_v3._check_lease.__code__.co_code,
        )
        self.assertEqual(
            custody_v4.LEDGER_LINE_MAX_BYTES, custody_v3.LEDGER_LINE_MAX_BYTES
        )
        self.assertEqual(custody_v4.LEDGER_MAX_RECORDS, custody_v3.LEDGER_MAX_RECORDS)

    def test_v4_aggregate_bound_remains_fail_closed(self) -> None:
        """Reject one byte beyond the new bound before parsing any records."""
        oversized = b"x" * (custody_v4.LEDGER_MAX_BYTES + 1)
        with self.assertRaisesRegex(custody_v4.CustodyRejected, "ledger-size"):
            custody_v4._parse_ledger(oversized)


# run only the inert fixture suite
if __name__ == "__main__":
    unittest.main()
