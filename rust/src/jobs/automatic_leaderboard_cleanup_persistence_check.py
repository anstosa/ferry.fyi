#!/usr/bin/env python3
"""Exercise the isolated sealed cleanup-to-persistence path without a database."""

from __future__ import annotations

import hashlib
import sys
import tempfile
from pathlib import Path
from types import ModuleType

sys.dont_write_bytecode = True
JOBS = Path(__file__).resolve().parent
NODE_SERVICES = JOBS.parents[2] / "server/services"
BRIDGE = JOBS / "automatic_leaderboard_cleanup_persistence.rs"
BRIDGE_TESTS = JOBS / "automatic_leaderboard_cleanup_persistence_tests.rs"
PREDECESSOR = JOBS / "automatic_leaderboard_cleanup_async_check.py"
PREDECESSOR_SHA256 = "a98a6553deeec034df1d04aad8eeaae667c505c2af52fbfa378442f3ebb55f5f"
ACTOR_SHA256 = "622c815181563891f762ae54d6639b4d27d96a77236f0456b37638e9c3306e72"
ACTOR_TESTS_SHA256 = "a8b54a1160a7e9c02d8293db7bfc26d355c612cbd57478fe215edef4f5aec5db"
BRIDGE_FILTER = "current_scheduler_job_sink::tests::automatic_cleanup_persistence_"
NODE_PINS = {
    NODE_SERVICES
    / "leaderboardAutomaticCandidateReceipts.ts": "87510b02a9bae847d412577ffe3af2ce743bb13f35db63c50812853428860a86",
    NODE_SERVICES
    / "leaderboardAutomaticEnrollment.ts": "2ec197a69a1e72a8eeac41ac17ac8b8aeb580d1f88aa1eb4c2f93bd96749a6e6",
    NODE_SERVICES
    / "leaderboardAutomaticNativeConfig.ts": "cc25b01b46d7dcc0cb3f3b0bcbf4cb30764149cbc9a634d14236856ca171293a",
}


# reuse only the exact previous standalone harness source
def _verified_predecessor() -> ModuleType:
    raw = PREDECESSOR.read_bytes()
    if hashlib.sha256(raw).hexdigest() != PREDECESSOR_SHA256:
        raise RuntimeError("standalone actor harness drifted")
    predecessor = ModuleType("ferry_automatic_cleanup_verified_predecessor")
    predecessor.__file__ = str(PREDECESSOR)
    exec(compile(raw, str(PREDECESSOR), "exec"), predecessor.__dict__)  # noqa: S102
    return predecessor


# add the isolated bridge without changing the normal module graph
def _extend_fixture(scratch: Path, harness: Path, sink_tests: str) -> None:
    with harness.open("a", encoding="utf-8") as source:
        source.write(
            f'#[path = r"{BRIDGE}"] pub mod automatic_leaderboard_cleanup_persistence;\n'
        )
    with (scratch / sink_tests).open("a", encoding="utf-8") as tests:
        tests.write("\n" + BRIDGE_TESTS.read_text(encoding="utf-8"))


# compile and run fake-port coverage with the pinned no-network tool wrapper
def check() -> None:
    predecessor = _verified_predecessor()
    sink = predecessor._support("current_scheduler_job_sink_check")
    worker = predecessor._support("current_scheduler_worker_check")
    predecessor._verify_inputs(
        {
            **sink.TOOL_HASHES,
            **predecessor.PINS,
            **NODE_PINS,
            predecessor.SOURCE: ACTOR_SHA256,
            predecessor.TESTS: ACTOR_TESTS_SHA256,
        }
    )
    run = sink.run
    rust = sink.RUST
    run(rust / "rustfmt", "--edition=2024", "--check", BRIDGE, BRIDGE_TESTS)
    source = BRIDGE.read_text(encoding="utf-8")
    # the composed port must not construct or activate a physical runtime
    for primitive in (
        "std::net",
        "std::process",
        "tokio::",
        "acquire_admin_operation_lease",
    ):
        if primitive in source:
            raise RuntimeError(
                f"cleanup persistence bridge owns forbidden effect: {primitive}"
            )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-automatic-cleanup-persistence-"
    ) as directory:
        scratch = Path(directory)
        harness = predecessor._harness(scratch, sink, worker)
        _extend_fixture(scratch, harness, predecessor.SINK_TESTS.name)
        scalar = scratch / "libjs_number_text.rlib"
        binary = scratch / "cleanup-persistence-tests"
        metadata = scratch / "cleanup-persistence.rmeta"
        run(
            rust / "rustc",
            "--edition=2024",
            "--crate-name=js_number_text",
            "--crate-type=rlib",
            "-Dwarnings",
            predecessor.SCALAR,
            "-o",
            scalar,
        )
        common = ("--edition=2024", "--extern", f"js_number_text={scalar}", harness)
        # allow unrelated dead code only because the full physical consumers are absent
        run(
            rust / "clippy-driver",
            *common,
            "--crate-type=rlib",
            "-Dwarnings",
            "-Adead_code",
            "--emit=metadata",
            "-o",
            metadata,
        )
        metadata.unlink()
        counts = []
        for level in ("0", "2"):
            # reuse one tmpfs binary path across the two modes
            run(
                rust / "rustc",
                *common,
                "--test",
                "--cap-lints=allow",
                "-C",
                f"opt-level={level}",
                "-o",
                binary,
            )
            counts.append(
                tuple(
                    sink.passed_tests(
                        run(binary, test_filter, "--test-threads=1"),
                        f"{test_filter} O{level}",
                    )
                    for test_filter in (
                        BRIDGE_FILTER,
                        predecessor.FILTER,
                        predecessor.LEGACY,
                        "persistence::automatic_enrollment_cleanup::tests::",
                        "persistence::automatic_leaderboard_cleanup_sql::tests::",
                    )
                )
            )
            binary.unlink()
        if counts[0] != counts[1]:
            raise RuntimeError(
                "cleanup persistence fixture counts changed across builds"
            )
    bridge, actor, sync, enrollments, receipts_configs = counts[0]
    print(
        f"automatic cleanup persistence: {bridge} composed, {actor} actor, {sync} sync, "
        f"{enrollments + receipts_configs} persistence tests each at O0 and O2"
    )


if __name__ == "__main__":
    check()
