#!/usr/bin/env python3
"""Compile and run admitted camera line-detection refresh tests offline."""

from __future__ import annotations

import hashlib
import tempfile
from pathlib import Path

from admitted_demand_event_refresh_check import (
    ROOT,
    RUST,
    TOOL_HASHES,
    extract_admin_operation_contract,
    fixture_without_nested_wsf_tests,
    passed_tests,
    run,
)


def main() -> None:
    """Format, lint, compile and execute only camera refresh contracts."""
    # replaced compiler tools invalidate evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    jobs = ROOT / "rust/src/jobs"
    actor = jobs / "admitted_camera_line_detection_refresh.rs"
    actor_tests = jobs / "admitted_camera_line_detection_refresh_tests.rs"
    core = jobs / "camera_line_detection_refresh.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", actor, actor_tests, core)
    # generated contracts, fixture and binary remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-camera-line-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin.rs"
        fixture = scratch / "fixture.rs"
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        admin.write_text(
            extract_admin_operation_contract(
                (ROOT / "rust/src/api/admin_operations_route.rs").read_text()
            ),
            encoding="utf-8",
        )
        fixture_source = fixture_without_nested_wsf_tests(
            (jobs / "current_scheduler_job_sink_tests.rs").read_text()
        )
        fixture_source = fixture_source.replace(
            "//! Verify sealed scheduler work reaches real lease and direct-helper boundaries without a runtime.\n",
            "//! Verify sealed scheduler work reaches real lease and direct-helper boundaries without a runtime.\n\n"
            "use crate::api::admin_operations_route::AdminOperationName;\n"
            "use crate::current_scheduler_direct_jobs::CurrentSchedulerDirectJobPorts;\n",
            1,
        )
        fixture.write_text(
            fixture_source
            + "\n"
            + f'#[path = r"{actor_tests}"]\n'
            + "mod admitted_camera_tests;\n",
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
            "camera_line_detection_refresh",
            "admitted_camera_line_detection_refresh",
            "public_camera_line_detection_cache",
        ]
        # only the omitted actual async short owner consumes these private permit methods
        # the complete application checker compiles those methods with their real consumer
        scoped = {}
        omitted_reason = (
            'reason = "focused camera fixture omits actual async short consumer"'
        )
        for module, markers in (
            (
                "wsf_admitted_short_body",
                (
                    "pub struct WsfAdmittedScheduledAsyncShortPermit",
                    "impl WsfAdmittedScheduledAsyncShortPermit",
                    "pub struct WsfAdmittedManualAsyncShortPermit",
                    "impl WsfAdmittedManualAsyncShortPermit",
                ),
            ),
            (
                "wsf_admitted_startup_children",
                (
                    "pub struct WsfStartupAsyncShortReady",
                    "impl WsfStartupAsyncShortReady",
                ),
            ),
        ):
            source = jobs / f"{module}.rs"
            scoped_source = scratch / source.name
            source_text = source.read_text(encoding="utf-8")
            # require each exact source declaration once before applying the fixture-only expectation
            for marker in markers:
                if source_text.count(marker) != 1:
                    raise RuntimeError(
                        f"changed scoped WSF fixture declaration: {marker}"
                    )
                source_text = source_text.replace(
                    marker, f"#[expect(dead_code, {omitted_reason})]\n{marker}", 1
                )
            scoped_source.write_text(source_text, encoding="utf-8")
            scoped[module] = scoped_source
        module_text = "".join(
            f'#[path = r"{scoped.get(name, jobs / f"{name}.rs")}"]\npub mod {name};\n'
            for name in modules
        )
        harness.write_text(
            f'#[path = r"{ROOT / "rust/src/contract/mod.rs"}"] pub mod contract;\n'
            "pub mod api {\n"
            f'#[path = r"{admin}"] pub mod admin_operations_route;\n'
            f'#[path = r"{ROOT / "rust/src/api/camera_line_detection.rs"}"] pub mod camera_line_detection;\n'
            "}\n"
            "pub mod persistence {\n"
            f'#[path = r"{ROOT / "rust/src/persistence/admin_operation_sql.rs"}"] pub mod admin_operation_sql;\n'
            "}\n"
            "pub mod openai_camera_refresh { pub const OPENAI_CAMERA_SLOT_MS:i64=300000; pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS:i64=10000; }\n"
            f"{module_text}"
            "pub use current_scheduler_job_sink::*;\n"
            "pub mod jobs { pub use crate::{" + ",".join(modules) + "}; }\n"
            f'#[path = r"{fixture}"] mod camera_fixture;\n',
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        run(
            RUST / "rustc",
            *flags,
            "-C",
            "opt-level=3",
            "-o",
            optimized_binary,
        )
        actor_output = run(binary, "camera_fixture::admitted_camera_tests::")
        core_output = run(binary, "camera_line_detection_refresh::tests::")
        optimized_actor_output = run(
            optimized_binary, "camera_fixture::admitted_camera_tests::"
        )
        optimized_core_output = run(
            optimized_binary, "camera_line_detection_refresh::tests::"
        )
    actor_count = passed_tests(actor_output, "admitted camera line detection")
    core_count = passed_tests(core_output, "camera line detection core")
    optimized_actor_count = passed_tests(
        optimized_actor_output, "optimized admitted camera line detection"
    )
    optimized_core_count = passed_tests(
        optimized_core_output, "optimized camera line detection core"
    )
    # fixed counts keep filtered tests from silently disappearing
    if actor_count != 13:
        raise RuntimeError(f"admitted camera test count changed: {actor_count}")
    if core_count != 9:
        raise RuntimeError(f"camera line core test count changed: {core_count}")
    if optimized_actor_count != actor_count or optimized_core_count != core_count:
        raise RuntimeError("optimized camera test counts differ from debug")
    print(
        f"admitted camera line detection: {actor_count} actor and {core_count} core tests passed "
        "in debug and opt-level=3 "
        "(no live camera, detector, timer, database, credentials or network)"
    )


if __name__ == "__main__":
    main()
