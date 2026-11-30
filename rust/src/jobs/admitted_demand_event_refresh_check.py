#!/usr/bin/env python3
"""Compile and run the admitted demand-event body in a pinned offline harness."""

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
    "HOME": "/tmp/admitted-demand-event-refresh-home",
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
    # surface complete compiler or test diagnostics on the first failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_admin_operation_contract(source: str) -> str:
    """Extract the reviewed operation enum without unrelated HTTP dependencies."""
    start_marker = "/// every current operation registry key"
    end_marker = "/// exact operation lease status vocabulary"
    # reject moved or duplicated extraction boundaries
    if source.count(start_marker) != 1 or source.count(end_marker) != 1:
        raise RuntimeError("admin operation contract boundary drifted")
    return source[source.index(start_marker) : source.index(end_marker)]


def passed_tests(output: str, suite: str) -> int:
    """Return a nonzero passing count from one Rust test summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # a successful empty filter is not validation evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} test summary missing or empty:\n{output}")
    return int(match.group(1))


def fixture_without_nested_wsf_tests(source: str) -> str:
    """Reuse sink SQL/source helpers without importing the separate WSF test child."""
    nested = (
        '\n#[path = "wsf_admitted_startup_children_tests.rs"]\n'
        "mod startup_children_tests;\n"
    )
    # one exact removal keeps fixture drift fail-closed
    if source.count(nested) != 1:
        raise RuntimeError("scheduler sink fixture child boundary drifted")
    return source.replace(nested, "\n")


def main() -> None:
    """Format, lint, compile and execute only admitted demand-event contracts."""
    # stop if any pinned compiler tool was replaced
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    adapter = jobs / "admitted_demand_event_refresh.rs"
    adapter_tests = jobs / "admitted_demand_event_refresh_tests.rs"
    demand_source = jobs / "demand_event_refresh.rs"
    sink_fixture_source = jobs / "current_scheduler_job_sink_tests.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        adapter,
        adapter_tests,
        demand_source,
    )

    # keep generated fixture, contract, metadata and binary on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-demand-event-refresh-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        fixture = scratch / "demand_fixture.rs"
        harness = scratch / "admitted_demand_event_refresh_harness.rs"
        binary = scratch / "admitted-demand-event-refresh-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        fixture_source = fixture_without_nested_wsf_tests(
            sink_fixture_source.read_text(encoding="utf-8")
        )
        fixture_source = fixture_source.replace(
            "//! Verify sealed scheduler work reaches real lease and direct-helper boundaries without a runtime.\n",
            "//! Verify sealed scheduler work reaches real lease and direct-helper boundaries without a runtime.\n"
            "\n"
            "use crate::api::admin_operations_route::AdminOperationName;\n"
            "use crate::current_scheduler_direct_jobs::CurrentSchedulerDirectJobPorts;\n",
            1,
        )
        fixture.write_text(
            fixture_source
            + "\n"
            + f'#[path = r"{adapter_tests}"]\n'
            + "mod admitted_tests;\n",
            encoding="utf-8",
        )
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
            "demand_event_refresh",
            "admitted_demand_event_refresh",
        ]
        module_text = "".join(
            f'#[path = r"{jobs / f"{name}.rs"}"]\npub mod {name};\n' for name in modules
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
            "pub use current_scheduler_job_sink::*;\n"
            "pub mod jobs {\n"
            f"    pub use crate::{{{reexports}}};\n"
            "}\n"
            f'#[path = r"{fixture}"]\n'
            "mod demand_fixture;\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "admitted-demand-event-refresh.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        adapter_output = run(binary, "demand_fixture::admitted_tests::")
        core_output = run(binary, "demand_event_refresh::tests::")

    adapter_count = passed_tests(adapter_output, "admitted demand-event refresh")
    core_count = passed_tests(core_output, "demand-event core")
    if adapter_count != 6:
        raise RuntimeError(f"admitted demand-event test count changed: {adapter_count}")
    if core_count != 7:
        raise RuntimeError(f"demand-event core test count changed: {core_count}")
    print(
        "admitted demand-event refresh: "
        f"{adapter_count} isolated lifecycle integrations and {core_count} core barrier "
        "tests passed (no timers, live database, providers, credentials or network)"
    )


if __name__ == "__main__":
    main()
