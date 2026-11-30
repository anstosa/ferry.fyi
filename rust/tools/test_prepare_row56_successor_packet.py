"""Validate the literal bootstrap only against separate generated roots."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import prepare_row56_successor_packet as prepare

ROUTINE = b"import sys\nassert sys.argv[1] == '--verify'\nprint('synthetic routine')\n"
ENV = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}


class BootstrapTests(unittest.TestCase):
    """No actual checkout launcher is put on a command line."""

    def setUp(self):
        """Prepare a same-device disposable replica with benign routine bytes."""
        temp = self.enterContext(
            tempfile.TemporaryDirectory(prefix="ferry-row56-bootstrap-", dir="/dev/shm")
        )
        self.root = Path(temp)
        self.routine = self.root / "rust/tools/row56_successor_operator.py"
        self.packet = (
            self.root
            / ".omx/performance/backend/rust-rewrite-20261113/p2/row56-literal-diagnostic-v3/held-operator-packet-v3.json"
        )
        for path in (self.routine, self.packet):
            path.parent.mkdir(parents=True, exist_ok=True)
        self.source = prepare.bootstrap_source(str(self.root))
        self.routine.write_bytes(ROUTINE)
        self.label = {
            "schema": "ferry-p2-row56-held-operator-packet-v3",
            "sources": {"routine": prepare.digest(ROUTINE)},
            "bootstrap_sha256": prepare.digest(self.source.encode()),
            "authority": False,
            "execution_authorized": False,
        }
        self.packet.write_text(json.dumps(self.label))
        self.packet_sha = prepare.digest(self.packet.read_bytes())

    def run_fake(self, *, mode="--verify", env=ENV, stdout=subprocess.PIPE):
        """Run the exact bootstrap logic only with the replica and noop routine."""
        return subprocess.run(
            (
                "/usr/bin/setpriv",
                "--no-new-privs",
                "--inh-caps=-all",
                prepare.PYTHON,
                "-I",
                "-S",
                "-B",
                "-c",
                self.source,
                prepare.digest(ROUTINE),
                mode,
                self.packet_sha,
            ),
            cwd=self.root,
            env=env,
            stdout=stdout,
            stderr=subprocess.PIPE,
            timeout=5,
            check=False,
        )

    def assert_refused(self, outcome):
        """Require no mocked routine output for any refusal."""
        self.assertEqual(outcome.returncode, 81)
        self.assertFalse(outcome.stdout)
        self.assertFalse(outcome.stderr)

    def test_executes_only_bound_replica_bytes_and_packet(self):
        """Prove the bootstrap positively executes precisely the accepted buffer."""
        outcome = self.run_fake()
        self.assertEqual(
            (outcome.returncode, outcome.stdout, outcome.stderr),
            (0, b"synthetic routine\n", b""),
        )
        self.routine.write_bytes(ROUTINE + b"# edited\n")
        self.assert_refused(self.run_fake())

    def test_packet_bytes_and_bootstrap_digest_mismatch_prevent_evaluation(self):
        """Reject a local packet edit and even its rehashed incompatible bootstrap."""
        self.label["bootstrap_sha256"] = "f" * 64
        self.packet.write_text(json.dumps(self.label))
        self.assert_refused(self.run_fake())
        self.packet_sha = prepare.digest(self.packet.read_bytes())
        self.assert_refused(self.run_fake())

    def test_rejects_environment_argv_and_nonpipe_output_drift(self):
        """No unexpected startup flags are silently cleaned or interpreted."""
        self.assert_refused(self.run_fake(mode="--execute"))
        self.assert_refused(self.run_fake(env={**ENV, "EXTRA": "unexpected"}))
        output = self.root / "capture"
        with output.open("wb") as target:
            self.assert_refused(self.run_fake(stdout=target))
        self.assertEqual(output.stat().st_size, 0)

    def test_rejects_group_vector_drift_before_evaluation(self):
        """Mismatched expected groups are refused without changing process credentials."""
        expected_groups = "(4, 24, 27, 30, 46, 100, 106, 1000)"
        self.assertEqual(self.source.count(expected_groups), 1)
        self.source = self.source.replace(expected_groups, "(1000,)")
        self.label["bootstrap_sha256"] = prepare.digest(self.source.encode())
        self.packet.write_text(json.dumps(self.label))
        self.packet_sha = prepare.digest(self.packet.read_bytes())
        self.assert_refused(self.run_fake())

    def test_packet_and_routine_must_not_be_named_through_aliases(self):
        """Check no-follow traversal for both consumed inputs."""
        packet_backup = self.packet.with_suffix(".original")
        os.rename(self.packet, packet_backup)
        self.packet.symlink_to(packet_backup)
        self.assert_refused(self.run_fake())
        self.packet.unlink()
        os.rename(packet_backup, self.packet)
        code_backup = self.routine.with_suffix(".original")
        os.rename(self.routine, code_backup)
        self.routine.symlink_to(code_backup)
        self.assert_refused(self.run_fake())

    def test_preparation_returns_literal_commands_only_as_held_data(self):
        """Read exact checked-in inputs, never spawn any prepared command."""
        plan = prepare.prepare()
        packet = json.loads(plan["packet_text"])
        self.assertEqual(
            prepare.digest(plan["packet_text"].encode()), plan["packet_sha256"]
        )
        self.assertEqual(packet["bootstrap_sha256"], plan["bootstrap_sha256"])
        self.assertFalse(plan["execution_authorized"])
        self.assertFalse(plan["installed_observation"])
        self.assertIn("--verify", plan["verify_command"])
        self.assertIn("--observe-approved-once", plan["one_shot_command"])
        self.assertEqual(
            prepare.digest(plan["one_shot_command"].encode()),
            plan["one_shot_command_sha256"],
        )
