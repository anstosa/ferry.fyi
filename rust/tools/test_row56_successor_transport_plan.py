"""Synthetic tests for the inert P2 row 56 transport plan verifier."""

from __future__ import annotations

import unittest
from dataclasses import replace

import row56_successor_transport_plan as transport

PACKET_CODE_SHA256 = "17b64f77f75cce12a49fc0e2072a75c360709e123cefc1f2a501ea1eb91dcc89"
TOOLCHAIN_SHA256 = "4603fcf7eabb05446f2b0c9f80ad5fe07f782560ab1a3fb8cca06ab2965b8379"


# build one exact reviewed packet and mock state
def _valid() -> tuple[transport.ReviewedTransportPacket, transport.MockTransportState]:
    artifacts = transport.ArtifactPins(
        packet_code_sha256=PACKET_CODE_SHA256,
        held_source_sha256=transport.HELD_SOURCE_SHA256,
        held_image_sha256=transport.HELD_IMAGE_SHA256,
        held_image_bytes=transport.HELD_IMAGE_BYTES,
        guardian_synthetic_proof_sha256=transport.GUARDIAN_SYNTHETIC_PROOF_SHA256,
    )
    root = transport.RootMountIdentity(
        path="/",
        mount_id=431,
        device_major=259,
        device_minor=1,
        inode=2,
        uid=0,
        gid=0,
        mode=0o40755,
        no_follow=True,
    )
    identity = transport.ExecutionIdentity(
        uid=1000,
        gid=1000,
        mount_namespace="mnt:[4026533101]",
        cwd="/",
        toolchain_identity="reviewed-direct-exec-toolchain-v1",
        toolchain_sha256=TOOLCHAIN_SHA256,
        root=root,
    )
    start_ns = 45_000_000_000
    deadlines = transport.DeadlinePlan(
        target_phase_start_ns=start_ns,
        preexec_check_deadline_ns=start_ns + transport.PREEXEC_WINDOW_NS,
        acceptance_deadline_ns=start_ns + transport.ACCEPTANCE_WINDOW_NS,
        guardian_work_window_ns=transport.GUARDIAN_WORK_WINDOW_NS,
        guardian_reserve_ns=transport.GUARDIAN_RESERVE_NS,
    )
    policy = transport.TransportPolicy(
        scope=transport.SCOPE,
        row=56,
        target_components=transport.TARGET_COMPONENTS,
        resolution_mode=transport.RESOLUTION_MODE,
        body_mode=transport.BODY_MODE,
        input_count=1,
        input_variant=transport.INPUT_VARIANT,
        write_variant=transport.WRITE_VARIANT,
        export_variant=transport.EXPORT_VARIANT,
        wire_contract_sha256=transport.WIRE_CONTRACT_SHA256,
    )
    packet = transport.ReviewedTransportPacket(
        schema=transport.SCHEMA,
        artifacts=artifacts,
        identity=identity,
        deadlines=deadlines,
        policy=policy,
    )
    state = transport.MockTransportState(
        artifacts=artifacts,
        identity=identity,
        checked_ns=start_ns + 10,
        input_count=1,
        input_variant=transport.INPUT_VARIANT,
        write_variant=transport.WRITE_VARIANT,
        export_variant=transport.EXPORT_VARIANT,
    )
    return packet, state


class Row56SuccessorTransportPlanTests(unittest.TestCase):
    # return only the closed inert plan
    def test_verifies_exact_held_transport_without_authority(self) -> None:
        packet, state = _valid()

        plan = transport.verify_transport_plan(packet, state)

        self.assertEqual(plan.schema, transport.SCHEMA)
        self.assertEqual(plan.scope, "row-56-no-follow-raw-free")
        self.assertEqual(plan.packet_code_sha256, PACKET_CODE_SHA256)
        self.assertEqual(
            plan.held_source_sha256,
            "4d7e2427b69d46a98eeca7606b66d47ef952035762fabb451152a6d28559aead",
        )
        self.assertEqual(
            plan.held_image_sha256,
            "0298fcb43b91d9af036fb5928ea3ac13e5b0ba1b838db4e104ec96c432e23f4f",
        )
        self.assertEqual(plan.held_image_bytes, 15_808)
        self.assertEqual(
            plan.guardian_synthetic_proof_sha256,
            "0a47c6ed78dba0c9a3c5bbde6c6a1b9a29ef63811da6973372ad8218b018addd",
        )
        self.assertEqual(plan.wire_contract_sha256, transport.WIRE_CONTRACT_SHA256)
        self.assertEqual(plan.wire_categories, transport.WIRE_CATEGORIES)
        self.assertFalse(plan.authority_granted)
        self.assertFalse(plan.execution_authorized)
        self.assertFalse(plan.launchable)
        self.assertFalse(plan.installed_observation)
        self.assertFalse(plan.body_access)
        self.assertFalse(plan.writes_planned)
        self.assertFalse(plan.exports_planned)
        self.assertIsNone(plan.host_command)

    # reject every held artifact drift
    def test_rejects_artifact_drift(self) -> None:
        packet, state = _valid()
        variants = (
            replace(state.artifacts, packet_code_sha256="0" * 64),
            replace(state.artifacts, held_source_sha256="1" * 64),
            replace(state.artifacts, held_image_sha256="2" * 64),
            replace(state.artifacts, held_image_bytes=15_807),
            replace(state.artifacts, guardian_synthetic_proof_sha256="3" * 64),
        )
        # exercise each observed artifact slot
        for artifacts in variants:
            with (
                self.subTest(artifacts=artifacts),
                self.assertRaisesRegex(
                    transport.TransportPlanRejected, "artifact-observation-drift"
                ),
            ):
                transport.verify_transport_plan(
                    packet, replace(state, artifacts=artifacts)
                )

    # reject unreviewed held lineage or digest aliases
    def test_rejects_reviewed_artifact_substitution(self) -> None:
        packet, state = _valid()
        wrong_image = replace(packet.artifacts, held_image_sha256="4" * 64)
        with self.assertRaisesRegex(
            transport.TransportPlanRejected, "held-artifact-lineage"
        ):
            transport.verify_transport_plan(
                replace(packet, artifacts=wrong_image),
                replace(state, artifacts=wrong_image),
            )

        aliased = replace(
            packet.artifacts,
            packet_code_sha256=transport.HELD_SOURCE_SHA256,
        )
        with self.assertRaisesRegex(
            transport.TransportPlanRejected, "artifact-digest-alias"
        ):
            transport.verify_transport_plan(
                replace(packet, artifacts=aliased),
                replace(state, artifacts=aliased),
            )

    # reject namespace account and root mount drift
    def test_rejects_identity_drift(self) -> None:
        packet, state = _valid()
        variants = (
            (
                replace(state.identity, mount_namespace="mnt:[4026533999]"),
                "namespace-drift",
            ),
            (replace(state.identity, uid=1001), "account-drift"),
            (
                replace(
                    state.identity,
                    root=replace(state.identity.root, mount_id=432),
                ),
                "root-mount-drift",
            ),
        )
        # exercise each identity boundary
        for identity, code in variants:
            with (
                self.subTest(code=code),
                self.assertRaisesRegex(transport.TransportPlanRejected, code),
            ):
                transport.verify_transport_plan(
                    packet, replace(state, identity=identity)
                )

    # reject an unsafe reviewed identity itself
    def test_rejects_reviewed_identity_expansion(self) -> None:
        packet, state = _valid()
        variants = (
            (replace(packet.identity, uid=0), "reviewed-account"),
            (replace(packet.identity, cwd="/tmp"), "reviewed-cwd"),
            (
                replace(
                    packet.identity,
                    root=replace(packet.identity.root, no_follow=False),
                ),
                "root-resolution",
            ),
            (
                replace(
                    packet.identity,
                    root=replace(packet.identity.root, path="/candidate"),
                ),
                "root-resolution",
            ),
        )
        # exercise each unsafe reviewed identity
        for identity, code in variants:
            with (
                self.subTest(code=code),
                self.assertRaisesRegex(transport.TransportPlanRejected, code),
            ):
                transport.verify_transport_plan(
                    replace(packet, identity=identity),
                    replace(state, identity=identity),
                )

    # reject toolchain and cwd drift
    def test_rejects_toolchain_or_cwd_drift(self) -> None:
        packet, state = _valid()
        variants = (
            (replace(state.identity, cwd="/tmp"), "cwd-drift"),
            (
                replace(state.identity, toolchain_sha256="5" * 64),
                "toolchain-drift",
            ),
            (
                replace(state.identity, toolchain_identity="other-toolchain"),
                "toolchain-drift",
            ),
        )
        # exercise each execution identity pin
        for identity, code in variants:
            with (
                self.subTest(code=code),
                self.assertRaisesRegex(transport.TransportPlanRejected, code),
            ):
                transport.verify_transport_plan(
                    packet, replace(state, identity=identity)
                )

    # reject changed input write or export variants
    def test_rejects_operational_variants(self) -> None:
        packet, state = _valid()
        variants = (
            (replace(state, input_count=2), "input-variant-drift"),
            (replace(state, input_count=1.0), "input-variant-drift"),
            (replace(state, input_variant="named-image"), "input-variant-drift"),
            (replace(state, write_variant="temporary-file"), "write-variant-drift"),
            (replace(state, export_variant="stdout-image"), "export-variant-drift"),
        )
        # exercise every forbidden operational variant
        for changed, code in variants:
            with (
                self.subTest(code=code),
                self.assertRaisesRegex(transport.TransportPlanRejected, code),
            ):
                transport.verify_transport_plan(packet, changed)

        reviewed_variants = (
            replace(packet.policy, input_count=2),
            replace(packet.policy, input_variant="named-image"),
            replace(packet.policy, write_variant="temporary-file"),
            replace(packet.policy, export_variant="stdout-image"),
        )
        # reject packet-side variant expansion too
        for policy in reviewed_variants:
            with (
                self.subTest(policy=policy),
                self.assertRaisesRegex(
                    transport.TransportPlanRejected, "reviewed-variant-drift"
                ),
            ):
                transport.verify_transport_plan(replace(packet, policy=policy), state)

    # reject any expansion beyond the selected row
    def test_rejects_scope_or_wire_expansion(self) -> None:
        packet, state = _valid()
        variants = (
            replace(packet.policy, scope="all-rows"),
            replace(packet.policy, row=56.0),
            replace(packet.policy, target_components=("usr", "lib64")),
            replace(packet.policy, resolution_mode="follow"),
            replace(packet.policy, body_mode="read-body"),
        )
        # exercise each forbidden scope change
        for policy in variants:
            with (
                self.subTest(policy=policy),
                self.assertRaisesRegex(
                    transport.TransportPlanRejected, "selected-scope-drift"
                ),
            ):
                transport.verify_transport_plan(
                    packet=replace(packet, policy=policy), state=state
                )

        changed_wire = replace(packet.policy, wire_contract_sha256="6" * 64)
        with self.assertRaisesRegex(
            transport.TransportPlanRejected, "reviewed-wire-drift"
        ):
            transport.verify_transport_plan(
                packet=replace(packet, policy=changed_wire), state=state
            )

    # reject deadline drift or a late preexec check
    def test_rejects_deadline_drift(self) -> None:
        packet, state = _valid()
        variants = (
            replace(
                packet.deadlines,
                preexec_check_deadline_ns=packet.deadlines.preexec_check_deadline_ns
                + 1,
            ),
            replace(
                packet.deadlines,
                acceptance_deadline_ns=packet.deadlines.acceptance_deadline_ns + 1,
            ),
            replace(packet.deadlines, guardian_work_window_ns=7_000_000_000),
            replace(packet.deadlines, guardian_reserve_ns=3_000_000_000),
        )
        # exercise each reviewed deadline change
        for deadlines in variants:
            with (
                self.subTest(deadlines=deadlines),
                self.assertRaisesRegex(
                    transport.TransportPlanRejected, "deadline-plan-drift"
                ),
            ):
                transport.verify_transport_plan(
                    replace(packet, deadlines=deadlines), state
                )

        late = replace(state, checked_ns=packet.deadlines.preexec_check_deadline_ns)
        with self.assertRaisesRegex(
            transport.TransportPlanRejected, "deadline-check-late"
        ):
            transport.verify_transport_plan(packet, late)


# run only synthetic descriptor checks
if __name__ == "__main__":
    unittest.main()
