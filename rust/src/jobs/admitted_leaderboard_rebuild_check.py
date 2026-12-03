#!/usr/bin/env python3
"""Compile the admitted leaderboard read against real source and lease fixtures."""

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
    """Pin the manual route, one read predicate and absence of score mutation."""
    operations = (ROOT / "server/lib/admin/operations.ts").read_text(encoding="utf-8")
    moderation = (ROOT / "server/lib/admin/leaderboardModeration.ts").read_text(
        encoding="utf-8"
    )
    route = (ROOT / "server/controllers/api/admin/leaderboards.ts").read_text(
        encoding="utf-8"
    )
    # these fixed snippets identify the current manual registry body and typed route guard
    required = {
        "operations": [
            '"leaderboard-rebuild": {',
            "await rebuildLeaderboardAggregates();",
            'trigger: "Manual only."',
        ],
        "moderation": [
            "export const rebuildLeaderboardAggregates = async (): Promise<void> => {",
            'await LeaderboardCheckin.count({ where: { subject: { [Op.ne]: "" } } });',
        ],
        "route": [
            'getTarget: () => "operation:leaderboard-rebuild"',
            'if (!isAdminOperationName("leaderboard-rebuild"))',
            'const result = await runAdminOperation("leaderboard-rebuild")',
            "response.status(result.started ? 200 : 409).send(result);",
        ],
    }
    sources = {"operations": operations, "moderation": moderation, "route": route}
    # fail closed on any narrow source-contract drift
    for label, snippets in required.items():
        for snippet in snippets:
            # stop before compilation on the first source mismatch
            if snippet not in sources[label]:
                raise RuntimeError(f"leaderboard {label} source drifted: {snippet}")


def main() -> None:
    """Format, lint, compile and run only leaderboard actor and core contracts."""
    # replaced compiler tools invalidate local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop before compilation at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    verify_typescript_source()
    jobs = ROOT / "rust/src/jobs"
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    sink_source = jobs / "current_scheduler_job_sink.rs"
    sink_tests = jobs / "current_scheduler_job_sink_tests.rs"
    actor = jobs / "admitted_leaderboard_rebuild.rs"
    actor_tests = jobs / "admitted_leaderboard_rebuild_tests.rs"
    core = jobs / "leaderboard_rebuild.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", actor, actor_tests, core)

    # copied fixtures, compiler metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-leaderboard-rebuild-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "admitted_leaderboard_rebuild_harness.rs"
        debug_binary = scratch / "admitted-leaderboard-rebuild-debug"
        optimized_binary = scratch / "admitted-leaderboard-rebuild-optimized"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        sink_test_text = sink_tests.read_text(encoding="utf-8")
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        # retain nested sink tests through their exact absolute path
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
        # the isolated sink copy alone mounts the expanded actor fixtures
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
            "leaderboard_rebuild",
            "admitted_leaderboard_rebuild",
        ]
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
            scratch / "admitted-leaderboard-rebuild.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        debug_actor = run(
            debug_binary,
            "current_scheduler_job_sink::tests::admitted_leaderboard_rebuild_",
        )
        optimized_actor = run(
            optimized_binary,
            "current_scheduler_job_sink::tests::admitted_leaderboard_rebuild_",
        )
        debug_core = run(debug_binary, "leaderboard_rebuild::tests::")
        optimized_core = run(optimized_binary, "leaderboard_rebuild::tests::")

    counts = (
        passed_tests(debug_actor, "debug admitted leaderboard rebuild"),
        passed_tests(optimized_actor, "optimized admitted leaderboard rebuild"),
        passed_tests(debug_core, "debug leaderboard rebuild core"),
        passed_tests(optimized_core, "optimized leaderboard rebuild core"),
    )
    # exact counts pin actor custody and existing source-parity core in both profiles
    if counts != (6, 6, 7, 7):
        raise RuntimeError(f"leaderboard rebuild test counts changed: {counts}")
    print(
        "admitted leaderboard rebuild: 6 actor and 7 core tests passed in debug and "
        "optimized builds (fake held count only; no live database, timer, provider, "
        "credential or network I/O)"
    )


# execute only through the explicit isolated validation command
if __name__ == "__main__":
    main()
