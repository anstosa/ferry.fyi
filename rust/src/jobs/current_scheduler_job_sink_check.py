#!/usr/bin/env python3
"""Compile and run the isolated current-scheduler job-sink contract tests."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
TOOL_HASHES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
ENVIRONMENT = {
    "HOME": "/tmp/current-scheduler-job-sink-home",
    "LC_ALL": "C",
    "PATH": f"{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
}


def run(*command: object) -> str:
    """Run one pinned no-network process and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env=ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics rather than obscuring compiler or test failures
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_admin_operation_contract(source: str) -> str:
    """Extract the reviewed operation enum without compiling unrelated HTTP code."""
    start_marker = "/// every current operation registry key"
    end_marker = "/// exact operation lease status vocabulary"
    # reject a moved or duplicated boundary rather than compiling a partial enum
    if source.count(start_marker) != 1 or source.count(end_marker) != 1:
        raise RuntimeError("admin operation contract boundary drifted")
    start = source.index(start_marker)
    end = source.index(end_marker)
    return source[start:end]


def passed_tests(output: str, suite: str) -> int:
    """Return a nonzero exact passing count from one Rust test summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # a successful empty filter is not validation evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} test summary missing or empty:\n{output}")
    return int(match.group(1))


def main() -> None:
    """Format, lint, compile and execute only the scheduler sink integration surface."""
    # stop before execution if any pinned compiler tool was replaced
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # the first mismatch invalidates the local evidence chain
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    owner_source = jobs / "current_scheduler_owner_dispatch.rs"
    owner_tests = jobs / "current_scheduler_owner_dispatch_tests.rs"
    direct_source = jobs / "current_scheduler_direct_jobs.rs"
    sink_source = jobs / "current_scheduler_job_sink.rs"
    sink_tests = jobs / "current_scheduler_job_sink_tests.rs"
    startup_children_source = jobs / "wsf_admitted_startup_children.rs"
    startup_children_tests = jobs / "wsf_admitted_startup_children_tests.rs"
    long_child_source = jobs / "wsf_admitted_long_child.rs"
    notifying_body_source = jobs / "wsf_admitted_notifying_body.rs"
    schedule_child_source = jobs / "wsf_admitted_schedule_child.rs"
    short_body_source = jobs / "wsf_admitted_short_body.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        owner_source,
        owner_tests,
        direct_source,
        sink_source,
        sink_tests,
        startup_children_source,
        startup_children_tests,
        long_child_source,
        notifying_body_source,
        schedule_child_source,
        short_body_source,
    )

    # keep generated sources, metadata and binaries on bounded tmpfs only
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-current-scheduler-job-sink-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        harness = scratch / "current_scheduler_job_sink_harness.rs"
        binary = scratch / "current-scheduler-job-sink-tests"
        copied_short_body = scratch / "wsf_admitted_short_body.rs"
        copied_startup_children = scratch / "wsf_admitted_startup_children.rs"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        omitted_reason = (
            'reason = "the sink-only harness omits the exact async short consumer"'
        )
        short_body_text = short_body_source.read_text(encoding="utf-8")
        # suppress only move-only permits whose actual consumer is outside this sink graph
        for marker in (
            "pub struct WsfAdmittedScheduledAsyncShortPermit",
            "impl WsfAdmittedScheduledAsyncShortPermit",
            "pub struct WsfAdmittedManualAsyncShortPermit",
            "impl WsfAdmittedManualAsyncShortPermit",
        ):
            short_body_text = short_body_text.replace(
                marker, f"#[expect(dead_code, {omitted_reason})]\n{marker}", 1
            )
        copied_short_body.write_text(short_body_text, encoding="utf-8")
        startup_text = startup_children_source.read_text(encoding="utf-8")
        # suppress only the permit whose actual consumer is outside this sink graph
        for marker in (
            "pub struct WsfStartupAsyncShortReady",
            "impl WsfStartupAsyncShortReady",
        ):
            startup_text = startup_text.replace(
                marker, f"#[expect(dead_code, {omitted_reason})]\n{marker}", 1
            )
        copied_startup_children.write_text(startup_text, encoding="utf-8")
        modules = [
            "schedule",
            "ownership",
            "admin_operation",
            "admin_operation_acquisition",
            "admin_operation_run",
            "ad_exposure_cleanup",
            "automatic_leaderboard_cleanup",
            "supporter_entitlement_reconcile",
            "supporter_provider_action_window_cleanup",
            "wsf_seed",
            "push_queue_submit",
            "wsf_short_refresh",
            "wsf_notifying_refresh",
            "wsf_long_refresh",
            "wsf_schedule_refresh",
            "current_scheduler_registrations",
            "current_scheduler_clock",
            "current_scheduler_queue",
            "current_scheduler_startup",
            "current_scheduler_owner_dispatch",
            "current_scheduler_direct_jobs",
            "current_scheduler_job_sink",
            "wsf_admitted_notifying_body",
            "wsf_admitted_short_body",
            "wsf_admitted_long_child",
            "wsf_admitted_schedule_child",
            "wsf_admitted_startup_children",
        ]
        copied_modules = {
            "wsf_admitted_short_body": copied_short_body,
            "wsf_admitted_startup_children": copied_startup_children,
        }
        module_text = "".join(
            f'#[path = r"{copied_modules.get(name, jobs / f"{name}.rs")}"]\n'
            f"pub mod {name};\n"
            for name in modules
        )
        reexports = ", ".join(modules)
        harness.write_text(
            "pub mod api {\n"
            f'    #[path = r"{admin_contract}"]\n'
            "    pub mod admin_operations_route;\n"
            "}\n"
            "pub mod persistence {\n"
            f'    #[path = r"{sql_source}"]\n'
            "    pub mod admin_operation_sql;\n"
            "}\n"
            "pub mod openai_camera_refresh {\n"
            "    pub const OPENAI_CAMERA_SLOT_MS: i64 = 5 * 60 * 1_000;\n"
            "    pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS: i64 = 10_000;\n"
            "}\n"
            f"{module_text}"
            "pub mod jobs {\n"
            f"    pub use crate::{{{reexports}}};\n"
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "current-scheduler-job-sink.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        sink_output = run(
            binary,
            "current_scheduler_job_sink::tests::",
            "--skip",
            "current_scheduler_job_sink::tests::startup_children_tests::",
        )
        startup_children_output = run(
            binary,
            "current_scheduler_job_sink::tests::startup_children_tests::",
        )
        owner_output = run(binary, "current_scheduler_owner_dispatch::tests::")
        registration_output = run(binary, "current_scheduler_registrations::tests::")

    sink_count = passed_tests(sink_output, "current scheduler job sink")
    startup_children_count = passed_tests(
        startup_children_output, "admitted WSF startup children"
    )
    owner_count = passed_tests(owner_output, "current scheduler owner dispatch")
    registration_count = passed_tests(
        registration_output, "current scheduler registrations"
    )
    # pin the six original sink cases plus eight admitted WSF body integrations
    if sink_count != 14:
        raise RuntimeError(f"current scheduler job sink count changed: {sink_count}")
    # pin the concrete asynchronous startup composition independently from the original sink suite
    if startup_children_count != 9:
        raise RuntimeError(
            f"admitted WSF startup children count changed: {startup_children_count}"
        )
    # preserve the existing complete dispatcher regression suite as one pinned prerequisite
    if owner_count != 8:
        raise RuntimeError(
            f"current scheduler owner dispatch count changed: {owner_count}"
        )
    # pin every current source registration and cadence fixture alongside sink behavior
    if registration_count != 5:
        raise RuntimeError(
            f"current scheduler registration count changed: {registration_count}"
        )
    print(
        "current scheduler job sink: "
        f"{sink_count} isolated integration tests passed; "
        f"{startup_children_count} concrete WSF startup-child integrations; "
        f"{owner_count} sealed dispatcher and {registration_count} registration/cadence "
        "regression tests passed "
        "(no timers, database, providers, credentials or network)"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
