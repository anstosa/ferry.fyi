"""Fail-closed intake for opaque A0 package-layout evidence."""

from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass
from typing import Any, Literal

GOAL_ID = "G003-p2-close-all-route-job-effect-schema"
TERMINAL_KEY = "p2-a0-row56-literal-diagnostic-v5-terminal"
HELD_REQUEST_SCHEMA = "ferry-p2-a0-parent-physical-request-v1"
OBSERVATION_CATEGORY = "unsafe-literal-known-relative"

TERMINAL_RECORD_MAX_BYTES = 64 * 1024
HELD_REQUEST_MAX_BYTES = 64 * 1024
PUBLISHED_RECEIPT_MAX_BYTES = 64 * 1024
PUBLISHED_RECEIPT_SHA256 = (
    "f592b502b37d36e551890a56c304f74ee3bb87838baf2a0897c69a615539a521"
)
TERMINAL_RECORD_SHA256 = (
    "9c7b0ae7135628354546d9f853ee9814aafd3b0a260f2b3d85a238ecd7b875f1"
)
TERMINAL_EVIDENCE_SHA256 = (
    "bd551ae40134c294983a82ba2c3b6f1d6430233896523210eff3450ea6bd0bd5"
)
LAUNCH_COMMAND_SHA256 = (
    "d2048a09d9c7d48e90f44e51417c653b70fefdc3f821897e48db1f37e8d3f522"
)
HELD_REQUEST_SHA256 = "70ba42b4461011b9d4c896562f75963c8486e6c9ebefefeada1d1a6559dc296e"
LISTED_TARGET_SOURCE_SHA256 = (
    "6a5630178ac5c015479981d03c31e797b968fa6362c948bc3be4ef535006ffee"
)
OBSERVATION_SOURCE_SHA256 = (
    "ea27713d8765ae05e0f62168addf65dbfbe28614da0712e84f5810e40f963f37"
)
LISTED_TARGET_ROLE_ORDINAL = 49
OBSERVATION_ROLE_ORDINAL = 56

MISSING_REQUIREMENTS = (
    "installed-package-provenance-and-canonical-identity",
    "current-joint-canonical-metadata-full-map",
    "pre-entry-actual-loader-identity",
    "separate-acceptance-operation-approval",
)


@dataclass(frozen=True, slots=True)
class PackageLayoutEvidence:
    """Opaque evidence that remains held and cannot authorize A0 work."""

    category: str | None
    terminal_record_sha256: str | None
    terminal_evidence_sha256: str | None
    launch_command_sha256: str | None
    held_request_sha256: str | None
    listed_target_source_sha256: str | None
    observation_source_sha256: str | None
    listed_target_role_ordinal: int | None
    observation_role_ordinal: int | None
    published_package_receipt_sha256: str | None

    # expose the fixed custody state
    @property
    def status(self) -> Literal["held"]:
        """Keep evidence intake in the held state."""
        return "held"

    # deny authority independently of supplied evidence
    @property
    def authority(self) -> Literal[False]:
        """Never grant authority from source evidence."""
        return False

    # deny operation independently of supplied evidence
    @property
    def execution_authorized(self) -> Literal[False]:
        """Never authorize execution from source evidence."""
        return False

    # deny readiness independently of supplied evidence
    @property
    def a0_ready(self) -> Literal[False]:
        """Never mark A0 ready from source evidence."""
        return False

    # retain the unverified package boundary
    @property
    def package_mapping_verified(self) -> Literal[False]:
        """Keep installed package mapping unverified."""
        return False

    # distinguish a recorded public research receipt from installed proof
    @property
    def published_package_evidence_matched(self) -> bool:
        """Recognize the pinned receipt, not independently verify its signature."""
        return self.published_package_receipt_sha256 == PUBLISHED_RECEIPT_SHA256

    # retain the unverified metadata boundary
    @property
    def joint_metadata_full_map_verified(self) -> Literal[False]:
        """Keep current joint metadata and full-map verification absent."""
        return False

    # retain the unverified startup boundary
    @property
    def pre_entry_loader_identity_verified(self) -> Literal[False]:
        """Keep pre-entry actual-loader identity unverified."""
        return False

    # enumerate every unsatisfied boundary
    @property
    def missing_requirements(self) -> tuple[str, ...]:
        """Keep installed and operational requirements independent of research."""
        # retain missing public provenance until the exact receipt is matched
        if not self.published_package_evidence_matched:
            return (
                "recorded-published-package-artifact-mapping",
                *MISSING_REQUIREMENTS,
            )
        return MISSING_REQUIREMENTS


# hash caller-owned bytes without interpreting them
def _sha256(value: bytes) -> str:
    return hashlib.sha256(value).hexdigest()


# parse only an exact pinned object
def _pinned_object(
    value: bytes,
    *,
    maximum: int,
    expected_sha256: str,
) -> dict[str, Any] | None:
    # reject alternate input types and unbounded packets
    if not isinstance(value, bytes) or not value or len(value) > maximum:
        return None
    # reject every byte sequence except the reviewed artifact
    if _sha256(value) != expected_sha256:
        return None
    # decode the already hash-pinned byte sequence
    try:
        parsed = json.loads(value)
    except (UnicodeDecodeError, json.JSONDecodeError):
        return None
    # retain an object-only envelope
    if not isinstance(parsed, dict):
        return None
    return parsed


# create the single fail-closed result
def _held_evidence() -> PackageLayoutEvidence:
    return PackageLayoutEvidence(
        category=None,
        terminal_record_sha256=None,
        terminal_evidence_sha256=None,
        launch_command_sha256=None,
        held_request_sha256=None,
        listed_target_source_sha256=None,
        observation_source_sha256=None,
        listed_target_role_ordinal=None,
        observation_role_ordinal=None,
        published_package_receipt_sha256=None,
    )


# verify the exact terminal annotation without transferring its prior approval
def _terminal_annotation_matches(record: dict[str, Any]) -> bool:
    steering = record.get("steering")
    evidence = record.get("evidence")
    # reject alternate record and evidence shapes
    if not isinstance(steering, dict) or not isinstance(evidence, str):
        return False
    after = steering.get("after")
    # reject alternate nested evidence shapes
    if not isinstance(after, dict):
        return False
    return (
        record.get("event") == "steering_accepted"
        and record.get("goalId") == GOAL_ID
        and steering.get("kind") == "annotate_ledger"
        and steering.get("source") == "cli"
        and steering.get("targetGoalIds") == [GOAL_ID]
        and steering.get("idempotencyKey") == TERMINAL_KEY
        and steering.get("evidence") == evidence
        and after.get("evidence") == evidence
        and _sha256(evidence.encode("utf-8")) == TERMINAL_EVIDENCE_SHA256
        and evidence.count(f"category={OBSERVATION_CATEGORY}") == 1
        and evidence.count(LAUNCH_COMMAND_SHA256) == 1
        and evidence.count("installed_observation=true") == 1
        and evidence.count("content_bytes_read=0") == 1
        and evidence.count("target_followed=false") == 1
        and evidence.count("authority=false") == 1
        and evidence.count("a0_ready=false") == 1
    )


# verify only the canonical source relation already listed in the held request
def _held_source_mapping_matches(request: dict[str, Any]) -> bool:
    physical_rows = request.get("physical_rows")
    alias_rows = request.get("alias_rows")
    # reject alternate packet identities and held-state claims
    if (
        request.get("schema") != HELD_REQUEST_SCHEMA
        or request.get("scope") != "cold-parent-fixture-paths-only"
        or request.get("status") != "held-request-not-a-release"
        or request.get("authority") is not False
        or request.get("execution_authorized") is not False
        or request.get("a0_ready") is not False
        or request.get("installed_observed") is not False
        or request.get("whole_runtime_import_closure_verified") is not False
    ):
        return False
    # require the reviewed fixed row collections
    if (
        not isinstance(physical_rows, list)
        or len(physical_rows) != 54
        or not isinstance(alias_rows, list)
        or len(alias_rows) != 5
    ):
        return False
    listed_target = physical_rows[LISTED_TARGET_ROLE_ORDINAL - 1]
    observation = alias_rows[1]
    # reject alternate row encodings
    if not isinstance(listed_target, dict) or not isinstance(observation, dict):
        return False
    listed_target_path = listed_target.get("path")
    proposed_target = observation.get("proposed_physical_target")
    observed_literal = observation.get("expected_literal")
    # bind the fixed role without resolving or normalizing either source value
    if (
        listed_target.get("role") != "native-mapping"
        or listed_target.get("exact_bytes") != 254_864
        or listed_target.get("max_bytes") != 254_864
        or not isinstance(listed_target_path, str)
        or not listed_target_path
        or not isinstance(proposed_target, str)
        or proposed_target != listed_target_path
        or not isinstance(observed_literal, str)
        or not observed_literal
    ):
        return False
    # bind the opaque source rows without exposing their values
    return (
        _canonical_digest(listed_target) == LISTED_TARGET_SOURCE_SHA256
        and _canonical_digest(observation) == OBSERVATION_SOURCE_SHA256
    )


# hash a fixed source row in canonical json form
def _canonical_digest(value: dict[str, Any]) -> str:
    encoded = json.dumps(
        value,
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=True,
    ).encode("utf-8")
    return _sha256(encoded)


# intake exact evidence while preserving every authority boundary
def intake_package_layout_evidence(
    terminal_record: bytes,
    held_request: bytes,
    published_package_receipt: bytes | None = None,
) -> PackageLayoutEvidence:
    """Classify exact package-layout evidence without authorizing any action."""
    terminal = _pinned_object(
        terminal_record,
        maximum=TERMINAL_RECORD_MAX_BYTES,
        expected_sha256=TERMINAL_RECORD_SHA256,
    )
    request = _pinned_object(
        held_request,
        maximum=HELD_REQUEST_MAX_BYTES,
        expected_sha256=HELD_REQUEST_SHA256,
    )
    # hold malformed, changed, or alternate evidence
    if (
        terminal is None
        or request is None
        or not _terminal_annotation_matches(terminal)
        or not _held_source_mapping_matches(request)
    ):
        return _held_evidence()
    # recognize only the fixed recorded research receipt without granting authority
    published = _pinned_object(
        published_package_receipt if published_package_receipt is not None else b"",
        maximum=PUBLISHED_RECEIPT_MAX_BYTES,
        expected_sha256=PUBLISHED_RECEIPT_SHA256,
    )
    return PackageLayoutEvidence(
        category=OBSERVATION_CATEGORY,
        terminal_record_sha256=TERMINAL_RECORD_SHA256,
        terminal_evidence_sha256=TERMINAL_EVIDENCE_SHA256,
        launch_command_sha256=LAUNCH_COMMAND_SHA256,
        held_request_sha256=HELD_REQUEST_SHA256,
        listed_target_source_sha256=LISTED_TARGET_SOURCE_SHA256,
        observation_source_sha256=OBSERVATION_SOURCE_SHA256,
        listed_target_role_ordinal=LISTED_TARGET_ROLE_ORDINAL,
        observation_role_ordinal=OBSERVATION_ROLE_ORDINAL,
        published_package_receipt_sha256=(
            PUBLISHED_RECEIPT_SHA256 if published is not None else None
        ),
    )
