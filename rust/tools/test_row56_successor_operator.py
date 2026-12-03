"""Exercise launcher ordering with fake roots and a fake sealed transport."""

import json
import unittest
from contextlib import contextmanager
from types import SimpleNamespace
from typing import NamedTuple
from unittest.mock import patch

import row56_successor_operator as operator
import row56_successor_wire as wire

IMAGE = b"synthetic image identity only"
PACKET = "1" * 64
WIRE = b"D1|row=56|category=unsafe-literal-known-relative|authority=0|ready=0|content=0|installed=1\n"


class Scope:
    """Record only fixture operations and never open a system path."""

    def __init__(self):
        """Inject testable identity and archive state."""
        self.log = []
        self.named = True
        self.retained = True
        self.root_identity = (14, 25, 31)
        self.marker_identity = (10, 20, 30)
        self.spent = False
        self.approved = True
        self.now = 30

    def repository_matches(self):
        """Expose the synthetic repository identity only."""
        return self.retained

    def clock(self):
        """Advance only on a test's explicit instruction."""
        return self.now

    @contextmanager
    def held_custody(self):
        """Track that custody remains held through transport and root close."""
        self.log.append("hold-custody")
        try:
            yield (20, 21, 22)
        finally:
            self.log.append("close-custody")

    def custody_still_named(self, directories):
        """Allow tests to move the successor directory out from under the gate."""
        return directories == (20, 21, 22) and self.named

    @contextmanager
    def held_root(self):
        """Only record one fake root; real root access is never a fixture option."""
        self.log.append("hold-root")
        try:
            yield 50
        finally:
            self.log.append("close-root")

    def root_anchor(self, fd):
        """Expose the mutable fixture root identity but no data bytes."""
        if fd != 50 or not self.spent:
            raise AssertionError("premature root observation")
        self.log.append("root-bookend")
        return self.root_identity

    def check_lease(self, ledger, prior, destination, packet, *, spend):
        """Simulate the already kernel-tested marker gate for order checks."""
        self.log.append("spend" if spend else "verify")
        if (ledger, prior, destination, packet) != (20, 21, 22, PACKET):
            raise AssertionError("fixture custody arguments")
        if spend and not self.approved:
            raise operator.OperatorHold("missing fixture grant")
        self.spent = spend
        return SimpleNamespace(
            packet_sha256=packet,
            marker_spent=spend,
            ledger_bytes=600,
            ledger_records=3,
            marker_identity=self.marker_identity if spend else None,
        )

    def read_snapshot(self, directory, name, size, *, private):
        """Return mock marker material so the same bytes can have a new inode."""
        if (directory, name, size, private) != (
            22,
            self.MARKER_NAME,
            65,
            True,
        ) or not self.spent:
            raise AssertionError("fixture marker check out of custody")
        self.log.append("marker-bookend")
        return (PACKET + "\n").encode(), self.marker_identity

    MARKER_NAME = "row56-literal-diagnostic-v3-attempt.started"


class Completed(NamedTuple):
    """Exact shape of the synthetic transport's terminal record."""

    exit_code: int
    wire: bytes


class Hold(NamedTuple):
    """Exact synthetic transport refusal."""

    code: str


class DispatchTests(unittest.TestCase):
    """No test enters the installed operator's command-line entry."""

    def run_transaction(self, scope, mode, *, image=IMAGE, action=None):
        """Inject test transport and tiny image, never real metadata."""

        def run(data, digest, cutoff, deadline):
            """Check exact wait budget and let each test schedule a mutation."""
            self.assertTrue(scope.spent)
            self.assertEqual(data, IMAGE)
            self.assertEqual(digest, operator.sha(IMAGE))
            self.assertEqual(cutoff, scope.now + operator.PREEXEC_NS)
            self.assertEqual(deadline, scope.now + operator.ACCEPTANCE_NS)
            scope.log.append("sealed-transport")
            return Completed(0, WIRE) if action is None else action(scope, deadline)

        transport = SimpleNamespace(run_sealed=run, Completed=Completed, Hold=Hold)
        with (
            patch.object(operator, "IMAGE_BYTES", len(IMAGE)),
            patch.object(operator, "IMAGE_SHA", operator.sha(IMAGE)),
        ):
            return operator.dispatch(
                mode, PACKET, scope, image, scope, transport, wire, scope.clock
            )

    def test_preview_never_opens_a_root_or_spends(self):
        """Check that offline mode verifies only local held packet evidence."""
        scope = Scope()
        projection, deadline = self.run_transaction(scope, operator.MODE_VERIFY)
        self.assertFalse(projection["installed_observation"])
        self.assertIsNone(deadline)
        self.assertEqual(scope.log, ["hold-custody", "verify", "close-custody"])

    def test_only_spent_custody_allows_observation_order(self):
        """Confirm exact operation order through the final returned category."""
        scope = Scope()
        projection, _deadline = self.run_transaction(scope, operator.MODE_LIVE)
        self.assertEqual(
            projection,
            {
                "status": "literal-classified",
                "category": "unsafe-literal-known-relative",
                "installed_observation": True,
            },
        )
        self.assertEqual(
            scope.log,
            [
                "hold-custody",
                "spend",
                "marker-bookend",
                "marker-bookend",
                "hold-root",
                "root-bookend",
                "marker-bookend",
                "sealed-transport",
                "marker-bookend",
                "root-bookend",
                "close-root",
                "close-custody",
            ],
        )

    def test_image_and_current_grant_fail_before_root_entry(self):
        """Reject an unpinned image before spending and absent grant before a root."""
        scope = Scope()
        with self.assertRaises(operator.OperatorHold):
            self.run_transaction(scope, operator.MODE_LIVE, image=b"changed")
        self.assertEqual(scope.log, [])
        scope.approved = False
        with self.assertRaises(operator.OperatorHold):
            self.run_transaction(scope, operator.MODE_LIVE)
        self.assertNotIn("hold-root", scope.log)
        self.assertNotIn("sealed-transport", scope.log)

    def test_transport_holds_never_claim_installation(self):
        """A reduced transport refusal is not an installed category."""
        scope = Scope()
        result, _deadline = self.run_transaction(
            scope, operator.MODE_LIVE, action=lambda *_: Hold("wire-empty")
        )
        self.assertEqual(
            result, {"status": "transport-held", "installed_observation": False}
        )
        self.assertEqual(scope.log[-2:], ["close-root", "close-custody"])

    def test_marker_root_repo_and_deadline_drift_discard_result(self):
        """Refuse otherwise valid bytes if any closing evidence fails."""
        for variant in ("marker", "root", "repo", "named-dir", "deadline"):
            scope = Scope()

            def drift(ctx, deadline, case=variant):
                """Change only the requested fixture fact after dispatch."""
                if case == "marker":
                    ctx.marker_identity = (70, 80, 90)
                elif case == "root":
                    ctx.root_identity = (110, 120, 130)
                elif case == "repo":
                    ctx.retained = False
                elif case == "named-dir":
                    ctx.named = False
                else:
                    ctx.now = deadline
                return Completed(0, WIRE)

            with (
                self.subTest(variant=variant),
                self.assertRaises(operator.OperatorHold),
            ):
                self.run_transaction(scope, operator.MODE_LIVE, action=drift)
            self.assertEqual(scope.log[-2:], ["close-root", "close-custody"])

    def test_packet_representation_binds_exact_non_authority_scope(self):
        """Require held depth, exact fixed artifact and scope pins without actual reads."""
        synthetic = {
            key: operator.BASE_PINS.get(key, "d" * 64) for key in operator.SOURCE_FILES
        }
        value = json.loads(operator.frozen_packet(synthetic))
        self.assertEqual(value["image_sha256"], operator.IMAGE_SHA)
        self.assertEqual(value["scope_sha256"], operator.SCOPE_SHA)
        self.assertEqual(value["row"], 56)
        self.assertFalse(value["authority"])
        self.assertFalse(value["execution_authorized"])
        synthetic["transport"] = "e" * 64
        with self.assertRaises(operator.OperatorHold):
            operator.frozen_packet(synthetic)
