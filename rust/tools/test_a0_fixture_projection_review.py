"""Synthetic-only exact-byte fixture review tests; never an installed article."""

from __future__ import annotations

import copy
import hashlib
import json
import unittest

import a0_fixture_projection_review as codec

STDOUT = b"""
version = 3
root = "/synthetic-root"
state = "/synthetic-state"
temp = ""
disabled_plugins = []
required_plugins = []
imports = []
oom_score = 0
[grpc]
address = "/synthetic-socket"
tcp_address = ""
tcp_tls_ca = ""
tcp_tls_cert = ""
tcp_tls_key = ""
tcp_tls_common_name = ""
uid = 0
gid = 0
max_recv_message_size = 1
max_send_message_size = 1
[ttrpc]
address = ""
uid = 0
gid = 0
[debug]
address = ""
uid = 0
gid = 0
level = ""
format = ""
[metrics]
address = ""
grpc_histogram = false
[cgroup]
path = ""
[stream_processors]
[plugins."synthetic.plugin"]
value = true
[timeouts]
"synthetic.deadline" = "1s"
"""
RUN = "1" * 64
LAUNCH = "2" * 64


# produce independently supplied synthetic facts, not actual observations
def facts() -> dict:
    objects = []
    # create distinct synthetic source/destination identity facts
    for index, (role, (sha, size)) in enumerate(codec.OBJECTS.items()):
        identity = str(index + 3) * 64
        objects.append(
            {
                "role": role,
                "sha256": sha,
                "size_bytes": size,
                "opening_identity_sha256": identity,
                "closing_identity_sha256": identity,
                "source_bookends_sha256": "7" * 64,
            }
        )
    return {
        "scope": "independent-exact-byte-fixture",
        "run_sha256": RUN,
        "launch_contract_sha256": LAUNCH,
        "custody": {
            "run_sha256": RUN,
            "opened_ns": 10,
            "retired_ns": 30,
            "objects": objects,
            "all_objects_retired": True,
        },
        "process": {
            "pid": 23,
            "start_time_ticks_decimal": "10",
            "pgid": 23,
            "direct_child": True,
            "owned_process_group": True,
            "timing": {
                "started_monotonic_ns": 11,
                "terminal_monotonic_ns": 20,
                "completed_monotonic_ns": 31,
                "deadline_monotonic_ns": 32,
            },
            "exit_status": 0,
            "timed_out": False,
            "stdout_overflow": False,
            "stderr_overflow": False,
            "cleanup": {
                "dual_eof": True,
                "child_reaped": True,
                "process_group_empty": True,
                "pidfd_closed": True,
                "stdout_closed": True,
                "stderr_closed": True,
                "executable_fd_closed": True,
            },
        },
        "streams": {
            "stdout": {
                "size_bytes": len(STDOUT),
                "sha256": hashlib.sha256(STDOUT).hexdigest(),
            },
            "stderr": {"size_bytes": 0, "sha256": hashlib.sha256(b"").hexdigest()},
            "raw_retained": False,
        },
    }


class FixtureProjectionReviewTests(unittest.TestCase):
    # a valid supplied synthetic shape proves no actual capture or compiled equivalence
    def test_review_is_distinct_and_never_authorizing(self) -> None:
        inputs = facts()
        raw = codec.encode(inputs, STDOUT, LAUNCH)
        result = codec.review(raw, copy.deepcopy(inputs), STDOUT, LAUNCH)
        decoded = json.loads(raw)
        self.assertFalse(decoded["authority"])
        self.assertFalse(decoded["a0_ready"])
        self.assertEqual(decoded["candidate_manifest_sha256"], codec.CANDIDATE_SHA)
        self.assertEqual(
            decoded["retired_preparation_sha256"], codec.RETIRED_PREPARATION_SHA
        )
        self.assertEqual(decoded["candidate_architecture"], "x86_64")
        self.assertEqual(decoded["validator_source_sha256"], dict(codec.SOURCES))
        self.assertEqual(result["status"], codec.STATUS)
        self.assertEqual(
            result["reviewed_wire_sha256"], hashlib.sha256(raw).hexdigest()
        )
        # every actual provenance or authority statement remains false
        for key in codec.NEGATIVES:
            self.assertIs(result[key], False)

    # reject alternate installed/synthetic dialects even with valid self hashes
    def test_cross_dialect_and_authority_are_rejected(self) -> None:
        inputs = facts()
        raw = codec.encode(inputs, STDOUT, LAUNCH)
        # mutate the canonical article itself, not the independent facts
        for key, value in (
            ("status", "fingerprint-complete"),
            ("schema", "ferry-p2-a0-synthetic-article-v1"),
            ("scope", "installed-host"),
        ):
            changed = json.loads(raw)
            changed[key] = value
            changed.pop("article_sha256")
            changed["article_sha256"] = hashlib.sha256(
                codec.canonical(changed)
            ).hexdigest()
            with self.subTest(key=key), self.assertRaises(ValueError):
                codec.review(codec.canonical(changed), inputs, STDOUT, LAUNCH)
        changed = json.loads(raw)
        changed["limitations"]["installed_host_attestation"] = True
        with self.assertRaises(ValueError):
            codec.review(codec.canonical(changed), inputs, STDOUT, LAUNCH)

    # require complete fresh-held object and lifecycle facts, not a retired receipt
    def test_missing_drifted_and_retired_custody_rejected(self) -> None:
        variants = []
        missing = facts()
        missing["custody"]["objects"].pop()
        variants.append(missing)
        drifted = facts()
        drifted["custody"]["objects"][1]["closing_identity_sha256"] = "8" * 64
        variants.append(drifted)
        wrong_run = facts()
        wrong_run["custody"]["run_sha256"] = "9" * 64
        variants.append(wrong_run)
        early = facts()
        early["custody"]["retired_ns"] = 19
        variants.append(early)
        incomplete = facts()
        incomplete["process"]["cleanup"]["dual_eof"] = False
        variants.append(incomplete)
        retained = facts()
        retained["streams"]["raw_retained"] = True
        variants.append(retained)
        # the actual old fixture receipt has no same-run custody shape
        old = facts()
        old["custody"] = {"fixture_retired": True, "retained_runtime_bytes": 0}
        variants.append(old)
        # neither historical identity can stand in for a fresh run
        for historical in (codec.RETIRED_PREPARATION_SHA, codec.CANDIDATE_SHA):
            retired_run = facts()
            retired_run["run_sha256"] = historical
            retired_run["custody"]["run_sha256"] = historical
            variants.append(retired_run)
        for index, value in enumerate(variants):
            with self.subTest(index=index), self.assertRaises(ValueError):
                codec.encode(value, STDOUT, LAUNCH)

    # require exact independently supplied launch and stdout bindings
    def test_stream_and_launch_drift_fail_closed(self) -> None:
        inputs = facts()
        with self.assertRaises(ValueError):
            codec.encode(inputs, STDOUT + b" ", LAUNCH)
        with self.assertRaises(ValueError):
            codec.encode(inputs, STDOUT, "0" * 64)
        raw = codec.encode(inputs, STDOUT, LAUNCH)
        with self.assertRaises(ValueError):
            codec.review(raw + b"\n", inputs, STDOUT, LAUNCH)
