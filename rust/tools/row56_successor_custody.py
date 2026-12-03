"""Pure synthetic custody checks for the P2 row 56 successor attempt."""

from __future__ import annotations

import hashlib
import io
import json
from dataclasses import dataclass, field
from typing import Any

GOAL_ID = "G003-p2-close-all-route-job-effect-schema"
PURPOSE = "p2-a0-row56-literal-diagnostic-v3"
PACKET_SCHEMA = "ferry-p2-row56-literal-diagnostic-successor-v3"
PRELAUNCH_KEY = "p2-a0-row56-literal-diagnostic-v3-prelaunch"
TERMINAL_KEY = "p2-a0-row56-literal-diagnostic-v3-terminal"
MARKER_NAME = "row56-literal-diagnostic-v3-attempt.started"

PRIOR_PACKET_SHA256 = "abbb2bb19b91d2b6f71bd2513734528db034b1c3daef27340727ac071e094650"
PRIOR_PRELAUNCH_KEY = "p2-a0-native-metadata-map-prelaunch"
PRIOR_TERMINAL_KEY = "p2-a0-native-metadata-map-terminal"
PRIOR_MARKER_NAME = (
    "compiled-default-a0-parent-native-metadata-v1/native-metadata-map-attempt.started"
)

PACKET_MAX_BYTES = 64 * 1024
# match the previously reviewed envelope with headroom above the 13.5 MB history
LEDGER_MAX_BYTES = 16 * 1024 * 1024
LEDGER_LINE_MAX_BYTES = 256 * 1024
LEDGER_MAX_RECORDS = 32_768

_PACKET_KEYS = {
    "schema",
    "purpose",
    "goalId",
    "row",
    "readMode",
    "runtimeInvocation",
    "hostInvocation",
    "permissionsBehavior",
    "lineage",
    "custody",
}
_LINEAGE_KEYS = {
    "priorPacketSha256",
    "priorMarkerName",
    "priorMarkerSha256",
    "priorTerminalIdempotencyKey",
    "priorTerminalEvidenceSha256",
}
_CUSTODY_KEYS = {
    "prelaunchIdempotencyKey",
    "terminalIdempotencyKey",
    "exclusiveMarkerName",
    "authorityModel",
}


class CustodyRejected(ValueError):
    """Reject a synthetic state without granting runtime authority."""

    # retain stable failure codes
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


@dataclass(frozen=True)
class CustodyInput:
    """Caller-owned bytes representing the complete synthetic preflight state."""

    packet: bytes
    ledger: bytes
    prior_marker: bytes | None
    successor_marker: bytes | None


@dataclass(frozen=True)
class PreparedCustody:
    """A pure receipt that deliberately carries no execution authority."""

    state: str
    purpose: str
    packet_sha256: str
    prior_terminal_index: int
    approval_index: int
    exclusive_marker_name: str
    exclusive_marker_bytes: bytes
    authority_granted: bool = field(default=False, init=False)
    runtime_authorized: bool = field(default=False, init=False)
    host_authorized: bool = field(default=False, init=False)
    permissions_authorized: bool = field(default=False, init=False)
    marker_write_authorized: bool = field(default=False, init=False)
    o_excl_write_implemented: bool = field(default=False, init=False)


# hash caller-owned bytes
def _sha256(value: bytes) -> str:
    return hashlib.sha256(value).hexdigest()


# reject nonstandard constants
def _reject_constant(_value: str) -> None:
    raise CustodyRejected("json-nonstandard-constant")


# reject duplicate object keys
def _unique_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    # inspect every source key
    for key, value in pairs:
        # fail closed on duplicates
        if key in result:
            raise CustodyRejected("json-duplicate-key")
        result[key] = value
    return result


# parse strict bounded json
def _strict_json(value: bytes, *, label: str, maximum: int) -> dict[str, Any]:
    # enforce the byte boundary first
    if not value or len(value) > maximum:
        raise CustodyRejected(f"{label}-size")
    # require exact utf8
    try:
        text = value.decode("utf-8", errors="strict")
    except UnicodeDecodeError as error:
        raise CustodyRejected(f"{label}-utf8") from error
    # parse without lossy extensions
    try:
        parsed = json.loads(
            text,
            object_pairs_hook=_unique_object,
            parse_constant=_reject_constant,
        )
    except CustodyRejected:
        raise
    except (TypeError, ValueError, json.JSONDecodeError) as error:
        raise CustodyRejected(f"{label}-json") from error
    # require an object envelope
    if not isinstance(parsed, dict):
        raise CustodyRejected(f"{label}-object")
    return parsed


# parse bounded ledger records
def _parse_ledger(value: bytes) -> list[dict[str, Any]]:
    # enforce the aggregate boundary
    if not value or len(value) > LEDGER_MAX_BYTES:
        raise CustodyRejected("ledger-size")
    # refuse an unframed final record
    if not value.endswith(b"\n"):
        raise CustodyRejected("ledger-unterminated-tail")
    records: list[dict[str, Any]] = []
    stream = io.BytesIO(value)
    # preserve source order without a line list
    for framed_line in stream:
        # enforce each record boundary
        if len(framed_line) > LEDGER_LINE_MAX_BYTES + 1:
            raise CustodyRejected("ledger-line-size")
        raw_line = framed_line[:-1]
        # normalize a framed crlf record
        if raw_line.endswith(b"\r"):
            raw_line = raw_line[:-1]
        # refuse leading interstitial or trailing blanks
        if not raw_line.strip():
            raise CustodyRejected("ledger-empty-record")
        records.append(
            _strict_json(
                raw_line,
                label="ledger-record",
                maximum=LEDGER_LINE_MAX_BYTES,
            )
        )
        # cap parser work
        if len(records) > LEDGER_MAX_RECORDS:
            raise CustodyRejected("ledger-record-count")
    # require at least one record
    if not records:
        raise CustodyRejected("ledger-empty")
    return records


# read the nested idempotency key
def _record_key(record: dict[str, Any]) -> str | None:
    steering = record.get("steering")
    # treat malformed records as unkeyed
    if not isinstance(steering, dict):
        return None
    key = steering.get("idempotencyKey")
    # accept only textual keys
    if not isinstance(key, str):
        return None
    return key


# read textual evidence
def _record_evidence(record: dict[str, Any]) -> str | None:
    evidence = record.get("evidence")
    # accept only textual evidence
    if not isinstance(evidence, str):
        return None
    return evidence


# require the exact accepted authority envelope
def _validate_accepted_annotation(
    record: dict[str, Any],
    *,
    expected_key: str,
    expected_evidence: str | None,
) -> str:
    # require an accepted user steering record
    if record.get("event") != "steering_accepted":
        raise CustodyRejected("authority-event")
    # bind authority to this goal
    if record.get("goalId") != GOAL_ID:
        raise CustodyRejected("authority-goal")
    steering = record.get("steering")
    # require the complete authority object
    if not isinstance(steering, dict):
        raise CustodyRejected("authority-steering")
    # restrict the authority mechanism
    if steering.get("kind") != "annotate_ledger":
        raise CustodyRejected("authority-kind")
    # require explicit cli custody
    if steering.get("source") != "cli":
        raise CustodyRejected("authority-source")
    # require this goal only
    if steering.get("targetGoalIds") != [GOAL_ID]:
        raise CustodyRejected("authority-targets")
    # bind the exact key
    if steering.get("idempotencyKey") != expected_key:
        raise CustodyRejected("authority-key")
    evidence = _record_evidence(record)
    # require matching evidence copies
    if evidence is None or steering.get("evidence") != evidence:
        raise CustodyRejected("authority-evidence")
    # bind exact approval when requested
    if expected_evidence is not None and evidence != expected_evidence:
        raise CustodyRejected("authority-exact-evidence")
    return evidence


# build the only accepted affirmative record
def approval_evidence(packet_sha256: str) -> str:
    return (
        f"approved-row56-literal-diagnostic-v3:{packet_sha256}; "
        "explicit current user reply \u201cApproved\u201d to this exact row56 literal diagnostic one-shot"
    )


# validate the immutable packet contract
def _validate_packet(packet: dict[str, Any]) -> tuple[dict[str, Any], dict[str, Any]]:
    # reject contract expansion
    if set(packet) != _PACKET_KEYS:
        raise CustodyRejected("packet-keys")
    # bind the distinct successor identity
    if packet.get("schema") != PACKET_SCHEMA or packet.get("purpose") != PURPOSE:
        raise CustodyRejected("packet-identity")
    row = packet.get("row")
    # bind the original goal and exact integer row
    if packet.get("goalId") != GOAL_ID or type(row) is not int or row != 56:
        raise CustodyRejected("packet-target")
    # permit only a literal synthetic read model
    if packet.get("readMode") != "synthetic-literal-only":
        raise CustodyRejected("packet-read-mode")
    # prohibit runtime and host calls
    if (
        packet.get("runtimeInvocation") is not False
        or packet.get("hostInvocation") is not False
    ):
        raise CustodyRejected("packet-invocation")
    # prohibit permissions behavior
    if packet.get("permissionsBehavior") != "none":
        raise CustodyRejected("packet-permissions")
    lineage = packet.get("lineage")
    custody = packet.get("custody")
    # require both exact nested contracts
    if not isinstance(lineage, dict) or set(lineage) != _LINEAGE_KEYS:
        raise CustodyRejected("packet-lineage")
    # reject custody contract expansion
    if not isinstance(custody, dict) or set(custody) != _CUSTODY_KEYS:
        raise CustodyRejected("packet-custody")
    # bind the spent attempt as lineage only
    if lineage.get("priorPacketSha256") != PRIOR_PACKET_SHA256:
        raise CustodyRejected("lineage-packet")
    # bind the old exclusive marker identity
    if lineage.get("priorMarkerName") != PRIOR_MARKER_NAME:
        raise CustodyRejected("lineage-marker-name")
    # bind the old terminal identity
    if lineage.get("priorTerminalIdempotencyKey") != PRIOR_TERMINAL_KEY:
        raise CustodyRejected("lineage-terminal-key")
    # require well-formed lineage digests
    for field_name in ("priorMarkerSha256", "priorTerminalEvidenceSha256"):
        digest = lineage.get(field_name)
        # accept lowercase sha256 only
        if (
            not isinstance(digest, str)
            or len(digest) != 64
            or any(character not in "0123456789abcdef" for character in digest)
        ):
            raise CustodyRejected("lineage-digest")
    # bind the new one-shot identities
    if custody.get("prelaunchIdempotencyKey") != PRELAUNCH_KEY:
        raise CustodyRejected("custody-prelaunch-key")
    # keep terminal separate from prelaunch
    if custody.get("terminalIdempotencyKey") != TERMINAL_KEY:
        raise CustodyRejected("custody-terminal-key")
    # reserve one exclusive marker
    if custody.get("exclusiveMarkerName") != MARKER_NAME:
        raise CustodyRejected("custody-marker-name")
    # require the explicit authority model
    if custody.get("authorityModel") != "exact-current-user-affirmative-record-v1":
        raise CustodyRejected("custody-authority-model")
    return lineage, custody


# prepare a non-authorizing custody receipt
def prepare_successor_custody(state: CustodyInput) -> PreparedCustody:
    packet = _strict_json(state.packet, label="packet", maximum=PACKET_MAX_BYTES)
    lineage, _custody = _validate_packet(packet)
    packet_sha256 = _sha256(state.packet)
    expected_approval = approval_evidence(packet_sha256)

    # require the exact spent marker bytes
    expected_prior_marker = f"{PRIOR_PACKET_SHA256}\n".encode("ascii")
    prior_marker = state.prior_marker
    if prior_marker != expected_prior_marker:
        raise CustodyRejected("lineage-marker-content")
    # bind the marker through the approved packet
    if _sha256(prior_marker) != lineage["priorMarkerSha256"]:
        raise CustodyRejected("lineage-marker-digest")
    # keep the successor marker exclusive
    if state.successor_marker is not None:
        raise CustodyRejected("successor-marker-spent")

    records = _parse_ledger(state.ledger)
    prior_terminal_matches: list[tuple[int, dict[str, Any]]] = []
    approval_matches: list[tuple[int, dict[str, Any]]] = []

    # inspect relevant ordered records only
    for index, record in enumerate(records):
        key = _record_key(record)
        evidence = _record_evidence(record)
        # collect the historical terminal
        if key == PRIOR_TERMINAL_KEY:
            prior_terminal_matches.append((index, record))
        # reject any spent successor terminal
        if key == TERMINAL_KEY:
            raise CustodyRejected("successor-terminal-spent")
        # collect exact-key or exact-evidence approval candidates
        if key == PRELAUNCH_KEY or evidence == expected_approval:
            approval_matches.append((index, record))
        # reject current authority smuggled under old keys
        if (
            key in {PRIOR_PRELAUNCH_KEY, PRIOR_TERMINAL_KEY}
            and evidence is not None
            and (
                expected_approval == evidence
                or (packet_sha256 in evidence and PURPOSE in evidence)
            )
        ):
            raise CustodyRejected("authority-reused-old-key")

    # require one historical terminal
    if len(prior_terminal_matches) != 1:
        raise CustodyRejected("lineage-terminal-count")
    prior_terminal_index, prior_terminal_record = prior_terminal_matches[0]
    prior_terminal_evidence = _validate_accepted_annotation(
        prior_terminal_record,
        expected_key=PRIOR_TERMINAL_KEY,
        expected_evidence=None,
    )
    # require the historical packet digest in its terminal evidence
    if PRIOR_PACKET_SHA256 not in prior_terminal_evidence:
        raise CustodyRejected("lineage-terminal-packet")
    # bind the historical terminal through the packet
    if (
        _sha256(prior_terminal_evidence.encode("utf-8"))
        != lineage["priorTerminalEvidenceSha256"]
    ):
        raise CustodyRejected("lineage-terminal-digest")

    # require one exact successor approval
    if len(approval_matches) != 1:
        raise CustodyRejected("approval-count")
    approval_index, approval_record = approval_matches[0]
    _validate_accepted_annotation(
        approval_record,
        expected_key=PRELAUNCH_KEY,
        expected_evidence=expected_approval,
    )
    # preserve terminal then approval ordering
    if approval_index <= prior_terminal_index:
        raise CustodyRejected("approval-order")

    return PreparedCustody(
        state="preflight-validated-no-authority",
        purpose=PURPOSE,
        packet_sha256=packet_sha256,
        prior_terminal_index=prior_terminal_index,
        approval_index=approval_index,
        exclusive_marker_name=MARKER_NAME,
        exclusive_marker_bytes=f"{packet_sha256}\n".encode("ascii"),
    )


# refuse direct operational use
def _main() -> int:
    raise CustodyRejected("synthetic-library-only")


# keep imports side effect free
if __name__ == "__main__":
    raise SystemExit(_main())
