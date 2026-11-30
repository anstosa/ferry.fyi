#!/usr/bin/env python3
"""Compile and run the pure admitted camera command adapter offline."""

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
    """Format, lint, compile and execute only inert command-adapter fixtures."""
    # replaced compiler tools invalidate the evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    adapter = jobs / "camera_line_detection_command_adapter.rs"
    adapter_tests = jobs / "camera_line_detection_command_adapter_tests.rs"
    adapter_source = adapter.read_text(encoding="utf-8")
    # unchecked extraction would recreate the owner-loss permission gap
    if "take_command" in adapter_source:
        raise RuntimeError(
            "camera command adapter exposes unchecked command extraction"
        )
    # this boundary may publish intentions but cannot execute runtime work
    for forbidden in (
        "reqwest",
        "TcpStream",
        "std::env",
        "Command::new",
        "fetch(",
        "retry(",
        "tokio",
        "async fn",
    ):
        # reject accidental execution or runtime coupling
        if forbidden in adapter_source:
            raise RuntimeError(
                f"camera command adapter contains forbidden primitive: {forbidden}"
            )
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        adapter,
        adapter_tests,
    )

    # keep extracted authority, fixture and binaries on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-command-adapter-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin.rs"
        fixture = scratch / "fixture.rs"
        harness = scratch / "harness.rs"
        debug_binary = scratch / "camera-command-adapter-debug"
        optimized_binary = scratch / "camera-command-adapter-optimized"
        admin.write_text(
            extract_admin_operation_contract(
                (ROOT / "rust/src/api/admin_operations_route.rs").read_text(
                    encoding="utf-8"
                )
            ),
            encoding="utf-8",
        )
        fixture_source = fixture_without_nested_wsf_tests(
            (jobs / "current_scheduler_job_sink_tests.rs").read_text(encoding="utf-8")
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
            + f'#[path = r"{adapter_tests}"]\n'
            + "mod camera_line_detection_command_adapter_tests;\n",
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
            "camera_detection_projection",
            "camera_line_detection_transport",
            "admitted_camera_line_detection_refresh",
            "public_camera_line_detection_cache",
            "camera_line_detection_command_adapter",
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
            f'#[path = r"{ROOT / "rust/src/contract/mod.rs"}"] pub mod contract_base;\n'
            "pub mod contract {\n"
            "pub use crate::contract_base::*;\n"
            "#[allow(clippy::approx_constant)]\n"
            "pub mod generated_camera_detection_config {\n"
            f'include!(r"{ROOT / "rust/src/contract/generated_camera_detection_config.rs"}");\n'
            "}\n"
            "pub use generated_camera_detection_config::*;\n"
            "}\n"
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
            scratch / "camera-command-adapter.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(
            RUST / "rustc",
            *flags,
            "-C",
            "opt-level=3",
            "-o",
            optimized_binary,
        )
        debug_output = run(
            debug_binary,
            "camera_fixture::camera_line_detection_command_adapter_tests::",
        )
        optimized_output = run(
            optimized_binary,
            "camera_fixture::camera_line_detection_command_adapter_tests::",
        )

    debug_count = passed_tests(debug_output, "camera command adapter debug")
    optimized_count = passed_tests(optimized_output, "camera command adapter optimized")
    # fixed counts keep actor, endpoint, injected and stale boundaries present
    if debug_count != 7 or optimized_count != 7:
        raise RuntimeError(
            "camera command adapter test count changed: "
            f"debug={debug_count}, optimized={optimized_count}"
        )
    print(
        "camera line detection command adapter: "
        f"{debug_count} debug and {optimized_count} optimized tests passed "
        "(real admitted actor and generated catalog; pure image/injected/POST "
        "intentions only; no HTTP, DNS, provider, env, credential, timer, "
        "database or network execution)"
    )


if __name__ == "__main__":
    main()
