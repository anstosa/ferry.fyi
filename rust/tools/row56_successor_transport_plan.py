"""Pure dry verification for the held P2 row 56 transport inputs."""

from __future__ import annotations

import hashlib
import stat
from dataclasses import dataclass

from row56_successor_wire import (
    Category,
    DecodedShape,
    WireRejected,
    decode_guarded_shape,
)

SCHEMA = "ferry-p2-row56-successor-transport-plan-v1"
SCOPE = "row-56-no-follow-raw-free"
TARGET_COMPONENTS = ("usr", "lib64", "ld-linux-x86-64.so.2")
RESOLUTION_MODE = "literal-root-no-follow"
BODY_MODE = "metadata-only-no-body"
INPUT_VARIANT = "single-offline-held-image"
WRITE_VARIANT = "none"
EXPORT_VARIANT = "none"

HELD_SOURCE_SHA256 = "4d7e2427b69d46a98eeca7606b66d47ef952035762fabb451152a6d28559aead"
HELD_IMAGE_SHA256 = "0298fcb43b91d9af036fb5928ea3ac13e5b0ba1b838db4e104ec96c432e23f4f"
HELD_IMAGE_BYTES = 15_808
GUARDIAN_SYNTHETIC_PROOF_SHA256 = (
    "0a47c6ed78dba0c9a3c5bbde6c6a1b9a29ef63811da6973372ad8218b018addd"
)

PREEXEC_WINDOW_NS = 1_000_000_000
ACCEPTANCE_WINDOW_NS = 10_000_000_000
GUARDIAN_WORK_WINDOW_NS = 8_000_000_000
GUARDIAN_RESERVE_NS = 2_000_000_000

WIRE_CATEGORIES = (
    "exact",
    "named-path",
    "ancestor-policy",
    "leaf-policy",
    "literal-read",
    "literal-unsafe",
    "unsafe-literal-known-relative",
    "literal-mismatch",
)
WIRE_CONTRACT_SHA256 = (
    "9fc0707a7c76770c10d433531c9abe100e7078912a97f62c3375e6dd586a9ff5"
)


class TransportPlanRejected(ValueError):
    """Reject a dry descriptor without constructing a launch command."""

    # retain stable failure codes
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


@dataclass(frozen=True)
class ArtifactPins:
    """Digest-only identities for the reviewed packet and held candidate."""

    packet_code_sha256: str
    held_source_sha256: str
    held_image_sha256: str
    held_image_bytes: int
    guardian_synthetic_proof_sha256: str


@dataclass(frozen=True)
class RootMountIdentity:
    """Reviewed literal root identity supplied without observing a host."""

    path: str
    mount_id: int
    device_major: int
    device_minor: int
    inode: int
    uid: int
    gid: int
    mode: int
    no_follow: bool


@dataclass(frozen=True)
class ExecutionIdentity:
    """Reviewed caller identity and toolchain pins."""

    uid: int
    gid: int
    mount_namespace: str
    cwd: str
    toolchain_identity: str
    toolchain_sha256: str
    root: RootMountIdentity


@dataclass(frozen=True)
class DeadlinePlan:
    """Absolute reviewed deadlines supplied by the later owner."""

    target_phase_start_ns: int
    preexec_check_deadline_ns: int
    acceptance_deadline_ns: int
    guardian_work_window_ns: int
    guardian_reserve_ns: int


@dataclass(frozen=True)
class TransportPolicy:
    """The sole held one-row scope and inert data-flow variants."""

    scope: str
    row: int
    target_components: tuple[str, ...]
    resolution_mode: str
    body_mode: str
    input_count: int
    input_variant: str
    write_variant: str
    export_variant: str
    wire_contract_sha256: str


@dataclass(frozen=True)
class ReviewedTransportPacket:
    """A reviewed dry packet that is never itself launch authority."""

    schema: str
    artifacts: ArtifactPins
    identity: ExecutionIdentity
    deadlines: DeadlinePlan
    policy: TransportPolicy


@dataclass(frozen=True)
class MockTransportState:
    """Caller-supplied mock observations for exact drift comparison."""

    artifacts: ArtifactPins
    identity: ExecutionIdentity
    checked_ns: int
    input_count: int
    input_variant: str
    write_variant: str
    export_variant: str


@dataclass(frozen=True)
class DryTransportPlan:
    """An inert verification receipt with no command or authority."""

    schema: str
    scope: str
    packet_code_sha256: str
    held_source_sha256: str
    held_image_sha256: str
    held_image_bytes: int
    guardian_synthetic_proof_sha256: str
    target_phase_start_ns: int
    preexec_check_deadline_ns: int
    acceptance_deadline_ns: int
    wire_contract_sha256: str
    wire_categories: tuple[str, ...]
    authority_granted: bool = False
    execution_authorized: bool = False
    launchable: bool = False
    installed_observation: bool = False
    body_access: bool = False
    writes_planned: bool = False
    exports_planned: bool = False
    host_command: None = None


# require exact integers without bool aliases
def _exact_int(value: object, code: str, *, minimum: int = 0) -> int:
    # reject floats and bools
    if type(value) is not int or value < minimum:
        raise TransportPlanRejected(code)
    return value


# require a lowercase sha256 identity
def _digest(value: object, code: str) -> str:
    # reject malformed digest descriptors
    if (
        not isinstance(value, str)
        or len(value) != 64
        or any(character not in "0123456789abcdef" for character in value)
    ):
        raise TransportPlanRejected(code)
    return value


# require bounded opaque identity text
def _identity_text(value: object, code: str) -> str:
    # reject empty control-bearing identities
    if (
        not isinstance(value, str)
        or not 1 <= len(value) <= 256
        or not value.isprintable()
        or "\x00" in value
    ):
        raise TransportPlanRejected(code)
    return value


# spell the closed discriminator independently
def _wire_record(category: str) -> bytes:
    return (
        f"D1|row=56|category={category}|authority=0|ready=0|content=0|installed=1\n"
    ).encode("ascii")


# verify the existing decoder remains the reviewed contract
def _verify_wire_contract() -> str:
    current_categories = tuple(category.value for category in Category)
    # reject category expansion or reordering
    if current_categories != WIRE_CATEGORIES:
        raise TransportPlanRejected("wire-category-drift")
    records: list[bytes] = []
    # exercise every closed record through the existing decoder
    for category_name in WIRE_CATEGORIES:
        record = _wire_record(category_name)
        # reject decoder disagreement
        try:
            decoded = decode_guarded_shape(stdout=record, stderr=b"", exit_code=0)
        except WireRejected as error:
            raise TransportPlanRejected("wire-decoder-drift") from error
        # require the same non-authorizing category
        if (
            not isinstance(decoded, DecodedShape)
            or decoded.category.value != category_name
        ):
            raise TransportPlanRejected("wire-decoder-drift")
        # preserve the closed bytes for one digest
        records.append(record)
    contract_sha256 = hashlib.sha256(b"".join(records)).hexdigest()
    # bind exact record spelling and ordering
    if contract_sha256 != WIRE_CONTRACT_SHA256:
        raise TransportPlanRejected("wire-contract-drift")
    return contract_sha256


# validate exact artifact identities
def _validate_artifacts(expected: ArtifactPins, observed: ArtifactPins) -> None:
    packet_code_sha256 = _digest(expected.packet_code_sha256, "packet-code-digest")
    held_source_sha256 = _digest(expected.held_source_sha256, "held-source-digest")
    held_image_sha256 = _digest(expected.held_image_sha256, "held-image-digest")
    guardian_sha256 = _digest(
        expected.guardian_synthetic_proof_sha256, "guardian-proof-digest"
    )
    image_bytes = _exact_int(expected.held_image_bytes, "held-image-bytes", minimum=1)
    # require the fixed offline candidate lineage
    if (
        held_source_sha256 != HELD_SOURCE_SHA256
        or held_image_sha256 != HELD_IMAGE_SHA256
        or image_bytes != HELD_IMAGE_BYTES
        or guardian_sha256 != GUARDIAN_SYNTHETIC_PROOF_SHA256
    ):
        raise TransportPlanRejected("held-artifact-lineage")
    # prevent digest-slot aliasing
    if (
        len(
            {
                packet_code_sha256,
                held_source_sha256,
                held_image_sha256,
                guardian_sha256,
            }
        )
        != 4
    ):
        raise TransportPlanRejected("artifact-digest-alias")
    _digest(observed.packet_code_sha256, "artifact-observation-drift")
    _digest(observed.held_source_sha256, "artifact-observation-drift")
    _digest(observed.held_image_sha256, "artifact-observation-drift")
    _digest(observed.guardian_synthetic_proof_sha256, "artifact-observation-drift")
    _exact_int(observed.held_image_bytes, "artifact-observation-drift", minimum=1)
    # reject every observed artifact drift
    if observed != expected:
        raise TransportPlanRejected("artifact-observation-drift")


# validate a reviewed literal root descriptor
def _validate_root(root: RootMountIdentity) -> None:
    # require the literal no-follow root
    if root.path != "/" or root.no_follow is not True:
        raise TransportPlanRejected("root-resolution")
    _exact_int(root.mount_id, "root-mount-id", minimum=1)
    _exact_int(root.device_major, "root-device-major")
    _exact_int(root.device_minor, "root-device-minor")
    _exact_int(root.inode, "root-inode", minimum=1)
    uid = _exact_int(root.uid, "root-owner")
    gid = _exact_int(root.gid, "root-owner")
    # require the ordinary root owner
    if uid != 0 or gid != 0:
        raise TransportPlanRejected("root-owner")
    mode = _exact_int(root.mode, "root-mode", minimum=1)
    # require an exact directory mode value
    if not stat.S_ISDIR(mode):
        raise TransportPlanRejected("root-mode")


# validate reviewed and observed identity equality
def _validate_identity(
    expected: ExecutionIdentity, observed: ExecutionIdentity
) -> None:
    expected_uid = _exact_int(expected.uid, "reviewed-account")
    expected_gid = _exact_int(expected.gid, "reviewed-account")
    # require the selected ordinary account
    if expected_uid != 1000 or expected_gid != 1000:
        raise TransportPlanRejected("reviewed-account")
    namespace = _identity_text(expected.mount_namespace, "reviewed-namespace")
    toolchain_identity = _identity_text(
        expected.toolchain_identity, "reviewed-toolchain-identity"
    )
    toolchain_sha256 = _digest(expected.toolchain_sha256, "reviewed-toolchain-digest")
    # require the fixed literal cwd
    if expected.cwd != "/":
        raise TransportPlanRejected("reviewed-cwd")
    _validate_root(expected.root)
    observed_uid = _exact_int(observed.uid, "account-drift")
    observed_gid = _exact_int(observed.gid, "account-drift")
    # reject account drift first
    if observed_uid != expected_uid or observed_gid != expected_gid:
        raise TransportPlanRejected("account-drift")
    observed_namespace = _identity_text(observed.mount_namespace, "namespace-drift")
    # reject namespace drift
    if observed_namespace != namespace:
        raise TransportPlanRejected("namespace-drift")
    # reject cwd drift
    if observed.cwd != expected.cwd:
        raise TransportPlanRejected("cwd-drift")
    observed_toolchain_identity = _identity_text(
        observed.toolchain_identity, "toolchain-drift"
    )
    observed_toolchain_sha256 = _digest(observed.toolchain_sha256, "toolchain-drift")
    # reject toolchain drift
    if (
        observed_toolchain_identity != toolchain_identity
        or observed_toolchain_sha256 != toolchain_sha256
    ):
        raise TransportPlanRejected("toolchain-drift")
    _validate_root(observed.root)
    # reject root mount drift as one identity
    if observed.root != expected.root:
        raise TransportPlanRejected("root-mount-drift")


# validate fixed absolute windows without reading a clock
def _validate_deadlines(deadlines: DeadlinePlan, checked_ns: object) -> None:
    start_ns = _exact_int(deadlines.target_phase_start_ns, "deadline-start", minimum=1)
    preexec_ns = _exact_int(
        deadlines.preexec_check_deadline_ns, "deadline-preexec", minimum=1
    )
    acceptance_ns = _exact_int(
        deadlines.acceptance_deadline_ns, "deadline-acceptance", minimum=1
    )
    work_ns = _exact_int(deadlines.guardian_work_window_ns, "deadline-work", minimum=1)
    reserve_ns = _exact_int(
        deadlines.guardian_reserve_ns, "deadline-reserve", minimum=1
    )
    observed_ns = _exact_int(checked_ns, "deadline-check", minimum=1)
    # bind the reviewed one and ten second windows
    if (
        preexec_ns != start_ns + PREEXEC_WINDOW_NS
        or acceptance_ns != start_ns + ACCEPTANCE_WINDOW_NS
        or work_ns != GUARDIAN_WORK_WINDOW_NS
        or reserve_ns != GUARDIAN_RESERVE_NS
        or work_ns + reserve_ns != ACCEPTANCE_WINDOW_NS
    ):
        raise TransportPlanRejected("deadline-plan-drift")
    # require a pre-exec check inside its positive window
    if not start_ns <= observed_ns < preexec_ns:
        raise TransportPlanRejected("deadline-check-late")


# validate the one supported policy and mock variants
def _validate_policy(policy: TransportPolicy, state: MockTransportState) -> None:
    # require the one reviewed row and scope
    if (
        policy.scope != SCOPE
        or type(policy.row) is not int
        or policy.row != 56
        or policy.target_components != TARGET_COMPONENTS
        or policy.resolution_mode != RESOLUTION_MODE
        or policy.body_mode != BODY_MODE
    ):
        raise TransportPlanRejected("selected-scope-drift")
    # require one held input and no writes or exports
    if (
        type(policy.input_count) is not int
        or policy.input_count != 1
        or policy.input_variant != INPUT_VARIANT
        or policy.write_variant != WRITE_VARIANT
        or policy.export_variant != EXPORT_VARIANT
    ):
        raise TransportPlanRejected("reviewed-variant-drift")
    # require the independently fixed closed wire
    if policy.wire_contract_sha256 != WIRE_CONTRACT_SHA256:
        raise TransportPlanRejected("reviewed-wire-drift")
    # reject observed input count or kind drift
    if (
        type(state.input_count) is not int
        or state.input_count != policy.input_count
        or state.input_variant != INPUT_VARIANT
    ):
        raise TransportPlanRejected("input-variant-drift")
    # reject observed writes
    if state.write_variant != WRITE_VARIANT:
        raise TransportPlanRejected("write-variant-drift")
    # reject observed exports
    if state.export_variant != EXPORT_VARIANT:
        raise TransportPlanRejected("export-variant-drift")


# verify descriptors and return only an inert receipt
def verify_transport_plan(
    packet: ReviewedTransportPacket, state: MockTransportState
) -> DryTransportPlan:
    # require the sole packet schema
    if packet.schema != SCHEMA:
        raise TransportPlanRejected("packet-schema")
    _validate_artifacts(packet.artifacts, state.artifacts)
    _validate_identity(packet.identity, state.identity)
    _validate_deadlines(packet.deadlines, state.checked_ns)
    _validate_policy(packet.policy, state)
    wire_contract_sha256 = _verify_wire_contract()
    return DryTransportPlan(
        schema=SCHEMA,
        scope=SCOPE,
        packet_code_sha256=packet.artifacts.packet_code_sha256,
        held_source_sha256=HELD_SOURCE_SHA256,
        held_image_sha256=HELD_IMAGE_SHA256,
        held_image_bytes=HELD_IMAGE_BYTES,
        guardian_synthetic_proof_sha256=GUARDIAN_SYNTHETIC_PROOF_SHA256,
        target_phase_start_ns=packet.deadlines.target_phase_start_ns,
        preexec_check_deadline_ns=packet.deadlines.preexec_check_deadline_ns,
        acceptance_deadline_ns=packet.deadlines.acceptance_deadline_ns,
        wire_contract_sha256=wire_contract_sha256,
        wire_categories=WIRE_CATEGORIES,
    )


# refuse direct operational use
def _main() -> int:
    raise TransportPlanRejected("dry-library-only")


# keep imports side effect free
if __name__ == "__main__":
    raise SystemExit(_main())
