"""Kernel tests use only temporary bookkeeping trees and fabricated v3 grants."""

import json
import os
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import patch

import row56_one_shot_marker as marker

PACKET_SHA = "f" * 64
PRIOR_EVIDENCE = (
    "approved-native-metadata-map-terminal:"
    "abbb2bb19b91d2b6f71bd2513734528db034b1c3daef27340727ac071e094650; "
    "request 70ba42b4461011b9d4c896562f75963c8486e6c9ebefefeada1d1a6559dc296e; "
    "terminal metadata-held; code=33; row=56; content_bytes_read=0; authority=false; "
    "a0_ready=false; exact wrapper exited 0 with no live handle; "
    "original 65-byte 0600 packet-pinned marker retained"
)


def record(key, evidence):
    """Model the accepted annotation envelope, not a current user reply."""
    return {
        "event": "steering_accepted",
        "goalId": marker.GOAL_ID,
        "evidence": evidence,
        "steering": {
            "kind": "annotate_ledger",
            "source": "cli",
            "idempotencyKey": key,
            "targetGoalIds": [marker.GOAL_ID],
            "evidence": evidence,
            "after": {"evidence": evidence},
        },
    }


class PrivateMarkerTests(unittest.TestCase):
    """Exercise the exact names and kernel exclusivity away from the workspace."""

    def setUp(self):
        """Hold three independent private tmpfs directory descriptors."""
        owners = self.enterContext(ExitStack())
        base = Path(
            owners.enter_context(
                tempfile.TemporaryDirectory(
                    prefix="ferry-row56-marker-", dir="/dev/shm"
                )
            )
        )
        self.directories = []
        for label in ("ledger", "historical", "successor"):
            path = base / label
            path.mkdir(mode=0o700)
            fd = os.open(
                path, os.O_PATH | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
            )
            owners.callback(os.close, fd)
            self.directories.append(fd)
        self.ledger = base / "ledger" / marker.LEDGER
        self.old = base / "historical" / marker.PRIOR_MARKER
        self.new = base / "successor" / marker.MARKER_NAME
        self.old.write_text(marker.PRIOR_PACKET_SHA256 + "\n")
        self.old.chmod(0o600)
        self.historical = record(marker.PRIOR_TERMINAL_KEY, PRIOR_EVIDENCE)
        self.grant = record(marker.PRELAUNCH_KEY, marker.approval_evidence(PACKET_SHA))

    def write(self, *rows):
        """Install only synthetic test rows; never write a workspace record."""
        self.ledger.write_text("".join(json.dumps(row) + "\n" for row in rows))
        self.ledger.chmod(0o600)

    def test_preview_accepts_zero_grants_without_writing(self):
        """A spent historical observation cannot contribute current approval."""
        self.write(self.historical)
        result = marker.check_lease(*self.directories, PACKET_SHA, spend=False)
        self.assertFalse(result.marker_spent)
        self.assertFalse(self.new.exists())
        with self.assertRaises(marker.MarkerHold):
            marker.check_lease(*self.directories, PACKET_SHA, spend=True)
        self.assertFalse(self.new.exists())

    def test_later_complete_grant_spends_exactly_once(self):
        """Verify actual O_EXCL and retained owner-only marker bytes."""
        self.write(self.historical, self.grant)
        with self.assertRaises(marker.MarkerHold):
            marker.check_lease(*self.directories, PACKET_SHA, spend=False)
        result = marker.check_lease(*self.directories, PACKET_SHA, spend=True)
        self.assertTrue(result.marker_spent)
        self.assertEqual(result.marker_identity, marker.shape(self.new.stat()))
        self.assertEqual(self.new.read_bytes(), (PACKET_SHA + "\n").encode())
        self.assertEqual(self.new.stat().st_mode & 0o777, 0o600)
        with self.assertRaises(marker.MarkerHold):
            marker.check_lease(*self.directories, PACKET_SHA, spend=True)

    def test_two_concurrent_spenders_cannot_reuse_the_gate(self):
        """Race two approved fixture calls against one kernel name."""
        self.write(self.historical, self.grant)

        def spend():
            """Return only whether this contender acquired the fixture marker."""
            try:
                return marker.check_lease(
                    *self.directories, PACKET_SHA, spend=True
                ).marker_spent
            except marker.MarkerHold:
                return False

        with ThreadPoolExecutor(max_workers=2) as pool:
            results = [pool.submit(spend), pool.submit(spend)]
            self.assertEqual(sorted(task.result() for task in results), [False, True])

    def test_coincidental_or_malformed_grants_are_not_authority(self):
        """Reject wrong keys, malformed evidence, reorder and any terminal."""
        terminal = record(marker.TERMINAL_KEY, "synthetic end")
        repeated = record(marker.PRELAUNCH_KEY, marker.approval_evidence(PACKET_SHA))
        malformed = record(marker.PRELAUNCH_KEY, marker.approval_evidence(PACKET_SHA))
        malformed["steering"]["after"]["evidence"] = "replaced"
        for rows in (
            (self.grant, self.historical),
            (self.historical, self.grant, repeated),
            (self.historical, malformed),
            (self.historical, self.grant, terminal),
        ):
            self.write(*rows)
            with self.assertRaises(marker.MarkerHold):
                marker.check_lease(*self.directories, PACKET_SHA, spend=True)
            self.assertFalse(self.new.exists())

    def test_lineage_and_new_marker_refuse_symlinks(self):
        """Neither old nor new marker accepts an alias or inferred current grant."""
        self.write(self.historical, self.grant)
        self.new.symlink_to(self.old)
        with self.assertRaises(marker.MarkerHold):
            marker.check_lease(*self.directories, PACKET_SHA, spend=True)
        self.new.unlink()
        saved = self.old.with_name("literal")
        self.old.rename(saved)
        self.old.symlink_to(saved)
        with self.assertRaises(marker.MarkerHold):
            marker.check_lease(*self.directories, PACKET_SHA, spend=True)
        self.assertFalse(self.new.exists())

    def test_ledger_drift_after_spending_keeps_the_marker_but_denies_dispatch(self):
        """An interrupted transition is never treated as a second chance."""
        self.write(self.historical, self.grant)
        real_write = marker.write_new_marker

        def race(directory, signature):
            """Complete one real private write then inject a ledger append."""
            outcome = real_write(directory, signature)
            with self.ledger.open("a") as stream:
                stream.write('{"event":"synthetic-ledger-drift"}\n')
            return outcome

        with (
            patch.object(marker, "write_new_marker", side_effect=race),
            self.assertRaises(marker.MarkerHold),
        ):
            marker.check_lease(*self.directories, PACKET_SHA, spend=True)
        self.assertEqual(self.new.read_bytes(), (PACKET_SHA + "\n").encode())

    def test_cannot_alias_directory_custody(self):
        """Ensure the overlay cannot put the successor beside the old marker."""
        self.write(self.historical, self.grant)
        ledger_fd, old_fd, _new_fd = self.directories
        with self.assertRaises(marker.MarkerHold):
            marker.check_lease(ledger_fd, old_fd, old_fd, PACKET_SHA, spend=True)
        self.assertFalse(self.new.exists())

    def test_same_byte_marker_replacement_is_not_the_spent_inode(self):
        """Detect replacement between a durable write and its closing bookend."""
        self.write(self.historical, self.grant)
        real_write = marker.write_new_marker

        def replace_after_write(directory, signature):
            """Keep the test's first marker and install a different same-byte inode."""
            identity = real_write(directory, signature)
            self.new.rename(self.new.with_suffix(".original"))
            self.new.write_bytes((signature + "\n").encode())
            self.new.chmod(0o600)
            return identity

        with (
            patch.object(marker, "write_new_marker", side_effect=replace_after_write),
            self.assertRaises(marker.MarkerHold),
        ):
            marker.check_lease(*self.directories, PACKET_SHA, spend=True)
        self.assertEqual(self.new.read_bytes(), (PACKET_SHA + "\n").encode())
