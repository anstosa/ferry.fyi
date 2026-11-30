"""In-memory tests for the P2 row 56 successor custody state machine."""

from __future__ import annotations

import copy
import hashlib
import json
import unittest
from dataclasses import replace
from typing import Any

import row56_successor_custody as custody


# encode deterministic json bytes
def _json_bytes(value: dict[str, Any]) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8")


# create one accepted annotation
def _record(key: str, evidence: str) -> dict[str, Any]:
    return {
        "event": "steering_accepted",
        "goalId": custody.GOAL_ID,
        "evidence": evidence,
        "steering": {
            "kind": "annotate_ledger",
            "source": "cli",
            "targetGoalIds": [custody.GOAL_ID],
            "idempotencyKey": key,
            "evidence": evidence,
        },
    }


# encode ordered mock ledger records
def _ledger(records: list[dict[str, Any]]) -> bytes:
    # preserve record order
    return b"\n".join(_json_bytes(record) for record in records) + b"\n"


# build exact successor packet bytes
def _packet(prior_terminal_evidence: str) -> bytes:
    prior_marker = f"{custody.PRIOR_PACKET_SHA256}\n".encode("ascii")
    packet = {
        "schema": custody.PACKET_SCHEMA,
        "purpose": custody.PURPOSE,
        "goalId": custody.GOAL_ID,
        "row": 56,
        "readMode": "synthetic-literal-only",
        "runtimeInvocation": False,
        "hostInvocation": False,
        "permissionsBehavior": "none",
        "lineage": {
            "priorPacketSha256": custody.PRIOR_PACKET_SHA256,
            "priorMarkerName": custody.PRIOR_MARKER_NAME,
            "priorMarkerSha256": hashlib.sha256(prior_marker).hexdigest(),
            "priorTerminalIdempotencyKey": custody.PRIOR_TERMINAL_KEY,
            "priorTerminalEvidenceSha256": hashlib.sha256(
                prior_terminal_evidence.encode("utf-8")
            ).hexdigest(),
        },
        "custody": {
            "prelaunchIdempotencyKey": custody.PRELAUNCH_KEY,
            "terminalIdempotencyKey": custody.TERMINAL_KEY,
            "exclusiveMarkerName": custody.MARKER_NAME,
            "authorityModel": "exact-current-user-affirmative-record-v1",
        },
    }
    return _json_bytes(packet)


# assemble a valid private state
def _valid_state() -> tuple[custody.CustodyInput, str, str]:
    prior_terminal_evidence = (
        f"terminal-native-metadata-map:{custody.PRIOR_PACKET_SHA256}; "
        "metadata-held code=33 row=56"
    )
    packet = _packet(prior_terminal_evidence)
    packet_sha256 = hashlib.sha256(packet).hexdigest()
    approval = custody.approval_evidence(packet_sha256)
    records = [
        {"event": "unrelated", "goalId": "G000"},
        _record(
            custody.PRIOR_PRELAUNCH_KEY,
            f"historical-approval:{custody.PRIOR_PACKET_SHA256}",
        ),
        _record(custody.PRIOR_TERMINAL_KEY, prior_terminal_evidence),
        _record(custody.PRELAUNCH_KEY, approval),
    ]
    state = custody.CustodyInput(
        packet=packet,
        ledger=_ledger(records),
        prior_marker=f"{custody.PRIOR_PACKET_SHA256}\n".encode("ascii"),
        successor_marker=None,
    )
    return state, prior_terminal_evidence, approval


class Row56SuccessorCustodyTests(unittest.TestCase):
    # verify the sole prepared transition
    def test_prepares_non_authorizing_receipt(self) -> None:
        state, _terminal, _approval = _valid_state()

        prepared = custody.prepare_successor_custody(state)

        self.assertEqual(prepared.state, "preflight-validated-no-authority")
        self.assertEqual(
            prepared.packet_sha256, hashlib.sha256(state.packet).hexdigest()
        )
        self.assertEqual(prepared.prior_terminal_index, 2)
        self.assertEqual(prepared.approval_index, 3)
        self.assertEqual(prepared.exclusive_marker_name, custody.MARKER_NAME)
        self.assertEqual(
            custody.PRIOR_MARKER_NAME,
            "compiled-default-a0-parent-native-metadata-v1/"
            "native-metadata-map-attempt.started",
        )
        self.assertEqual(
            prepared.exclusive_marker_bytes,
            f"{prepared.packet_sha256}\n".encode("ascii"),
        )
        self.assertFalse(prepared.authority_granted)
        self.assertFalse(prepared.runtime_authorized)
        self.assertFalse(prepared.host_authorized)
        self.assertFalse(prepared.permissions_authorized)
        self.assertFalse(prepared.marker_write_authorized)
        self.assertFalse(prepared.o_excl_write_implemented)
        with self.assertRaisesRegex(TypeError, "init=False"):
            replace(prepared, authority_granted=True)

    # exercise the realistic bounded history shape without reading any real ledger
    def test_larger_synthetic_history_has_headroom_for_lineage_checks(self) -> None:
        state, _terminal, _approval = _valid_state()
        filler = _ledger([{"event": "synthetic-unrelated", "data": "x" * 240_000}])
        record_count = 57
        history = filler * record_count + state.ledger
        self.assertGreater(len(history), 13_500_000)
        self.assertLess(len(history), custody.LEDGER_MAX_BYTES)
        prepared = custody.prepare_successor_custody(replace(state, ledger=history))
        self.assertEqual(prepared.prior_terminal_index, record_count + 2)
        self.assertEqual(prepared.approval_index, record_count + 3)
        self.assertFalse(prepared.host_authorized)

    # reject either spent successor signal
    def test_rejects_successor_replay(self) -> None:
        state, _terminal, _approval = _valid_state()
        marker_state = custody.CustodyInput(
            packet=state.packet,
            ledger=state.ledger,
            prior_marker=state.prior_marker,
            successor_marker=b"already-spent\n",
        )
        with self.assertRaisesRegex(custody.CustodyRejected, "successor-marker-spent"):
            custody.prepare_successor_custody(marker_state)

        terminal_record = _record(custody.TERMINAL_KEY, "already-terminal")
        terminal_state = custody.CustodyInput(
            packet=state.packet,
            ledger=state.ledger + _ledger([terminal_record]),
            prior_marker=state.prior_marker,
            successor_marker=None,
        )
        with self.assertRaisesRegex(
            custody.CustodyRejected, "successor-terminal-spent"
        ):
            custody.prepare_successor_custody(terminal_state)

    # reject duplicate and reused authority keys
    def test_rejects_duplicate_or_reused_authority(self) -> None:
        state, _terminal, approval = _valid_state()
        duplicate = custody.CustodyInput(
            packet=state.packet,
            ledger=state.ledger + _ledger([_record(custody.PRELAUNCH_KEY, approval)]),
            prior_marker=state.prior_marker,
            successor_marker=None,
        )
        with self.assertRaisesRegex(custody.CustodyRejected, "approval-count"):
            custody.prepare_successor_custody(duplicate)

        reused_records = [
            _record(
                custody.PRIOR_TERMINAL_KEY,
                f"terminal:{custody.PRIOR_PACKET_SHA256}",
            ),
            _record(custody.PRIOR_PRELAUNCH_KEY, approval),
        ]
        reused = custody.CustodyInput(
            packet=state.packet,
            ledger=_ledger(reused_records),
            prior_marker=state.prior_marker,
            successor_marker=None,
        )
        with self.assertRaisesRegex(
            custody.CustodyRejected, "authority-reused-old-key"
        ):
            custody.prepare_successor_custody(reused)

    # bind approval to exact raw packet bytes
    def test_rejects_bad_packet_digest(self) -> None:
        state, _terminal, _approval = _valid_state()
        changed = custody.CustodyInput(
            packet=state.packet + b"\n",
            ledger=state.ledger,
            prior_marker=state.prior_marker,
            successor_marker=None,
        )

        with self.assertRaisesRegex(
            custody.CustodyRejected, "authority-exact-evidence"
        ):
            custody.prepare_successor_custody(changed)

    # reject duplicate packet or ledger keys
    def test_rejects_duplicate_json_keys(self) -> None:
        state, _terminal, _approval = _valid_state()
        duplicate_packet = state.packet[:-1] + b',"row":56}'
        with self.assertRaisesRegex(custody.CustodyRejected, "json-duplicate-key"):
            custody.prepare_successor_custody(
                custody.CustodyInput(
                    packet=duplicate_packet,
                    ledger=state.ledger,
                    prior_marker=state.prior_marker,
                    successor_marker=None,
                )
            )

        duplicate_record = (
            b'{"event":"steering_accepted","event":"steering_accepted"}\n'
        )
        with self.assertRaisesRegex(custody.CustodyRejected, "json-duplicate-key"):
            custody.prepare_successor_custody(
                custody.CustodyInput(
                    packet=state.packet,
                    ledger=state.ledger + duplicate_record,
                    prior_marker=state.prior_marker,
                    successor_marker=None,
                )
            )

    # require lineage before new approval
    def test_rejects_reordered_records(self) -> None:
        state, prior_terminal_evidence, approval = _valid_state()
        reordered = custody.CustodyInput(
            packet=state.packet,
            ledger=_ledger(
                [
                    _record(custody.PRELAUNCH_KEY, approval),
                    _record(custody.PRIOR_TERMINAL_KEY, prior_terminal_evidence),
                ]
            ),
            prior_marker=state.prior_marker,
            successor_marker=None,
        )

        with self.assertRaisesRegex(custody.CustodyRejected, "approval-order"):
            custody.prepare_successor_custody(reordered)

    # reject unknown or incomplete authority envelopes
    def test_rejects_unknown_or_missing_authority(self) -> None:
        state, prior_terminal_evidence, approval = _valid_state()
        invalid_records: list[dict[str, Any]] = []

        missing_source = _record(custody.PRELAUNCH_KEY, approval)
        del missing_source["steering"]["source"]
        invalid_records.append(missing_source)

        unknown_source = _record(custody.PRELAUNCH_KEY, approval)
        unknown_source["steering"]["source"] = "hook"
        invalid_records.append(unknown_source)

        missing_target = _record(custody.PRELAUNCH_KEY, approval)
        del missing_target["steering"]["targetGoalIds"]
        invalid_records.append(missing_target)

        wrong_event = _record(custody.PRELAUNCH_KEY, approval)
        wrong_event["event"] = "steering_requested"
        invalid_records.append(wrong_event)

        # exercise each invalid authority form
        for invalid in invalid_records:
            bad_state = custody.CustodyInput(
                packet=state.packet,
                ledger=_ledger(
                    [
                        _record(custody.PRIOR_TERMINAL_KEY, prior_terminal_evidence),
                        invalid,
                    ]
                ),
                prior_marker=state.prior_marker,
                successor_marker=None,
            )
            with (
                self.subTest(invalid=invalid),
                self.assertRaises(custody.CustodyRejected),
            ):
                custody.prepare_successor_custody(bad_state)

    # bind old marker and terminal as lineage
    def test_rejects_bad_lineage(self) -> None:
        state, _terminal, _approval = _valid_state()
        bad_marker = custody.CustodyInput(
            packet=state.packet,
            ledger=state.ledger,
            prior_marker=b"wrong\n",
            successor_marker=None,
        )
        with self.assertRaisesRegex(custody.CustodyRejected, "lineage-marker-content"):
            custody.prepare_successor_custody(bad_marker)

        records = state.ledger.replace(b"metadata-held", b"metadata-failed")
        bad_terminal = custody.CustodyInput(
            packet=state.packet,
            ledger=records,
            prior_marker=state.prior_marker,
            successor_marker=None,
        )
        with self.assertRaisesRegex(custody.CustodyRejected, "lineage-terminal-digest"):
            custody.prepare_successor_custody(bad_terminal)

    # reject packet scope or behavior expansion
    def test_rejects_packet_contract_expansion(self) -> None:
        state, _terminal, _approval = _valid_state()
        base = json.loads(state.packet)
        variants: list[dict[str, Any]] = []

        runtime = copy.deepcopy(base)
        runtime["runtimeInvocation"] = True
        variants.append(runtime)

        permission = copy.deepcopy(base)
        permission["permissionsBehavior"] = "inspect"
        variants.append(permission)

        authority = copy.deepcopy(base)
        authority["custody"]["authorityModel"] = "old-terminal"
        variants.append(authority)

        unknown = copy.deepcopy(base)
        unknown["extra"] = True
        variants.append(unknown)

        # exercise each forbidden expansion
        for packet in variants:
            bad_state = custody.CustodyInput(
                packet=_json_bytes(packet),
                ledger=state.ledger,
                prior_marker=state.prior_marker,
                successor_marker=None,
            )
            with (
                self.subTest(packet=packet),
                self.assertRaises(custody.CustodyRejected),
            ):
                custody.prepare_successor_custody(bad_state)

    # require the row to be an exact integer
    def test_rejects_float_row(self) -> None:
        state, _terminal, _approval = _valid_state()
        packet = json.loads(state.packet)
        packet["row"] = 56.0

        with self.assertRaisesRegex(custody.CustodyRejected, "packet-target"):
            custody.prepare_successor_custody(
                custody.CustodyInput(
                    packet=_json_bytes(packet),
                    ledger=state.ledger,
                    prior_marker=state.prior_marker,
                    successor_marker=None,
                )
            )

    # require complete nonempty ledger framing
    def test_rejects_unterminated_or_blank_ledger_records(self) -> None:
        state, _terminal, _approval = _valid_state()
        unterminated = custody.CustodyInput(
            packet=state.packet,
            ledger=state.ledger[:-1],
            prior_marker=state.prior_marker,
            successor_marker=None,
        )
        with self.assertRaisesRegex(
            custody.CustodyRejected, "ledger-unterminated-tail"
        ):
            custody.prepare_successor_custody(unterminated)

        blank_variants = [
            b"\n" + state.ledger,
            b" \t\n" + state.ledger,
            state.ledger.replace(b"\n", b"\n\n", 1),
            state.ledger + b"\n",
        ]
        # reject leading interstitial and trailing blanks
        for ledger in blank_variants:
            blank = custody.CustodyInput(
                packet=state.packet,
                ledger=ledger,
                prior_marker=state.prior_marker,
                successor_marker=None,
            )
            with (
                self.subTest(ledger=ledger),
                self.assertRaisesRegex(custody.CustodyRejected, "ledger-empty-record"),
            ):
                custody.prepare_successor_custody(blank)

    # enforce bounded parser inputs
    def test_rejects_oversized_or_nonstandard_input(self) -> None:
        state, _terminal, _approval = _valid_state()
        oversized = custody.CustodyInput(
            packet=b"{" + (b" " * custody.PACKET_MAX_BYTES) + b"}",
            ledger=state.ledger,
            prior_marker=state.prior_marker,
            successor_marker=None,
        )
        with self.assertRaisesRegex(custody.CustodyRejected, "packet-size"):
            custody.prepare_successor_custody(oversized)

        nan_packet = state.packet.replace(b'"row":56', b'"row":NaN')
        with self.assertRaisesRegex(
            custody.CustodyRejected, "json-nonstandard-constant"
        ):
            custody.prepare_successor_custody(
                custody.CustodyInput(
                    packet=nan_packet,
                    ledger=state.ledger,
                    prior_marker=state.prior_marker,
                    successor_marker=None,
                )
            )


# run the private in-memory suite
if __name__ == "__main__":
    unittest.main()
