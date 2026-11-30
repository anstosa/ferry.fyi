#!/usr/bin/env python3
"""Compile one held direct Supporter cleanup against real sealed fixtures."""

from __future__ import annotations

import hashlib
import tempfile
from pathlib import Path

from current_scheduler_job_sink_check import (
    ROOT,
    RUST,
    TOOL_HASHES,
    extract_admin_operation_contract,
    passed_tests,
    run,
)


def verify_typescript_source() -> None:
    """Pin the current cadence, tracking, statement and result projection."""
    server = (ROOT / "server/server.ts").read_text(encoding="utf-8")
    supporter = (ROOT / "server/lib/supporter.ts").read_text(encoding="utf-8")
    scheduler = (ROOT / "server/lib/safeScheduledJob.ts").read_text(encoding="utf-8")
    operations = (ROOT / "shared/contracts/backendOperations.ts").read_text(
        encoding="utf-8"
    )
    required_server = [
        "{ minute: 35, second: 30 }",
        'safeScheduledTask("supporter action window cleanup"',
        "serverBackgroundRegistry.runTask(async () =>",
        "await cleanupProviderActionWindows();",
    ]
    required_supporter = [
        'DELETE FROM "ProviderActionWindows"',
        "WHERE ctid IN (",
        "SELECT ctid",
        "WHERE \"fixedWindowStart\" <= NOW() - INTERVAL '10 minutes'",
        "LIMIT 5000",
        "return Number((metadata as { rowCount?: number }).rowCount ?? 0);",
    ]
    required_scheduler = [
        "try {\n    await task();",
        "} catch (error) {",
        "const prefix = isTransientDatabaseError(error)",
        "logger.error(`${prefix} ${name}: ${message}`, getLogError(error));",
    ]
    required_operations = [
        'id: "job.supporter-provider-action-window-cleanup"',
        'cadence: "{ minute: 35, second: 30 }"',
        'timezone: "server local time"',
        'retry: "no automatic retry"',
        "direct hourly callback has no universal registry lease",
    ]
    # fail before compilation on scheduler source drift
    for snippet in required_server:
        # reject the first missing scheduler invariant
        if snippet not in server:
            raise RuntimeError(f"Supporter cleanup scheduler source drifted: {snippet}")
    # fail before compilation on SQL or row-count drift
    for snippet in required_supporter:
        # reject the first missing statement invariant
        if snippet not in supporter:
            raise RuntimeError(f"Supporter cleanup SQL source drifted: {snippet}")
    # fail before compilation on wrapper retry-policy drift
    for snippet in required_scheduler:
        # reject the first missing wrapper invariant
        if snippet not in scheduler:
            raise RuntimeError(f"scheduled wrapper source drifted: {snippet}")
    # fail before compilation on canonical operation drift
    for snippet in required_operations:
        # reject the first missing operation invariant
        if snippet not in operations:
            raise RuntimeError(f"Supporter cleanup operation drifted: {snippet}")


def main() -> None:
    """Format, lint, compile and run actor, legacy, SQL and sink regressions."""
    # replaced compiler tools invalidate local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first replaced tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    verify_typescript_source()
    jobs = ROOT / "rust/src/jobs"
    persistence = ROOT / "rust/src/persistence"
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sink_source = jobs / "current_scheduler_job_sink.rs"
    sink_tests = jobs / "current_scheduler_job_sink_tests.rs"
    actor = jobs / "supporter_provider_action_window_cleanup_async.rs"
    actor_tests = jobs / "supporter_provider_action_window_cleanup_async_tests.rs"
    core = jobs / "supporter_provider_action_window_cleanup.rs"
    sql = persistence / "supporter_provider_action_window_cleanup_sql.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        actor,
        actor_tests,
        core,
        sql,
        sink_source,
    )
    actor_text = actor.read_text(encoding="utf-8")
    # actor returns an inert command and cannot execute or reacquire external work
    for forbidden in (
        "acquire_admin_operation_lease",
        "cleanup_provider_action_windows(",
        "delete_expired_windows(",
        ".execute(",
        ".start(",
    ):
        # reject the first external effect primitive
        if forbidden in actor_text:
            raise RuntimeError(
                f"async Supporter cleanup contains effect primitive: {forbidden}"
            )

    # copied fixture and compiler artifacts remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-action-window-async-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "supporter_action_window_async_harness.rs"
        debug_binary = scratch / "supporter-action-window-async-debug"
        optimized_binary = scratch / "supporter-action-window-async-optimized"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        sink_test_text = sink_tests.read_text(encoding="utf-8")
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        # preserve nested WSF fixtures through their real absolute path
        if sink_test_text.count(startup_include) != 1:
            raise RuntimeError("scheduler startup-child test include boundary drifted")
        sink_test_text = sink_test_text.replace(
            startup_include,
            f'#[path = r"{jobs / "wsf_admitted_startup_children_tests.rs"}"]',
        )
        combined_tests.write_text(
            sink_test_text + "\n" + actor_tests.read_text(encoding="utf-8"),
            encoding="utf-8",
        )
        sink_text = sink_source.read_text(encoding="utf-8")
        sink_include = '#[path = "current_scheduler_job_sink_tests.rs"]'
        # mount the combined test matrix only in tmpfs
        if sink_text.count(sink_include) != 1:
            raise RuntimeError("scheduler sink test include boundary drifted")
        copied_sink.write_text(
            sink_text.replace(sink_include, f'#[path = r"{combined_tests}"]'),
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
            "supporter_provider_action_window_cleanup_async",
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
        # mount only the explicit real source list
        module_text = "".join(
            f'#[path = r"{copied_sink if name == "current_scheduler_job_sink" else jobs / f"{name}.rs"}"]\n'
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
            f'    #[path = r"{persistence / "admin_operation_sql.rs"}"]\n'
            "    pub mod admin_operation_sql;\n"
            f'    #[path = r"{sql}"]\n'
            "    pub mod supporter_provider_action_window_cleanup_sql;\n"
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
            scratch / "supporter-action-window-async.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        outputs = [
            run(
                debug_binary,
                "current_scheduler_job_sink::tests::async_supporter_action_cleanup_",
            ),
            run(
                optimized_binary,
                "current_scheduler_job_sink::tests::async_supporter_action_cleanup_",
            ),
            run(debug_binary, "supporter_provider_action_window_cleanup::tests::"),
            run(optimized_binary, "supporter_provider_action_window_cleanup::tests::"),
            run(
                debug_binary,
                "persistence::supporter_provider_action_window_cleanup_sql::tests::",
            ),
            run(
                optimized_binary,
                "persistence::supporter_provider_action_window_cleanup_sql::tests::",
            ),
            run(
                debug_binary,
                "current_scheduler_job_sink::tests::direct_sources_execute_existing_helpers_with_exact_lifetime_policies",
            ),
            run(
                optimized_binary,
                "current_scheduler_job_sink::tests::direct_sources_execute_existing_helpers_with_exact_lifetime_policies",
            ),
            run(
                debug_binary,
                "current_scheduler_job_sink::tests::stale_direct_work_stops_before_business_effects",
            ),
            run(
                optimized_binary,
                "current_scheduler_job_sink::tests::stale_direct_work_stops_before_business_effects",
            ),
        ]

    # retain each filtered test count separately
    counts = tuple(
        passed_tests(output, f"Supporter cleanup validation group {index}")
        for index, output in enumerate(outputs)
    )
    # exact counts cover actor, legacy helper, SQL and both direct-work lifecycle regressions
    if counts != (8, 8, 9, 9, 4, 4, 1, 1, 1, 1):
        raise RuntimeError(f"async Supporter cleanup test counts changed: {counts}")
    print(
        "async Supporter action-window cleanup: debug and optimized each passed "
        "8 actor, 9 legacy, 4 SQL and 2 direct-work lifecycle tests "
        "(one inert statement only; no live database, timer, provider, credential or network I/O)"
    )


# execute only through the explicit isolated validation command
if __name__ == "__main__":
    main()
