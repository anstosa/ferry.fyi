#!/usr/bin/env python3
"""Check sealed scheduler worker composition without a physical runtime."""

from __future__ import annotations

import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from current_scheduler_job_sink_check import (
    ROOT,
    RUST,
    extract_admin_operation_contract,
    passed_tests,
    run,
)

SRC = ROOT / "rust/src"
JOBS = SRC / "jobs"
PERSISTENCE = SRC / "persistence"
CONTRACT = SRC / "contract"
WORKER = JOBS / "current_scheduler_worker.rs"
WORKER_TESTS = JOBS / "current_scheduler_worker_tests.rs"
SINK_TESTS = JOBS / "current_scheduler_job_sink_tests.rs"
MODULES = [
    "schedule",
    "ownership",
    "admin_operation",
    "admin_operation_acquisition",
    "admin_operation_run",
    "ad_exposure_cleanup",
    "ad_exposure_cleanup_async",
    "automatic_leaderboard_cleanup",
    "supporter_entitlement_reconcile",
    "supporter_provider_action_window_cleanup",
    "supporter_provider_action_window_cleanup_async",
    "supporter_recovery_scheduled_actual",
    "wsf_seed",
    "push_queue_submit",
    "wsf_short_refresh",
    "wsf_notifying_refresh",
    "wsf_long_refresh",
    "wsf_schedule_refresh",
    "wsf_normal_route_vessels",
    "current_scheduler_registrations",
    "current_scheduler_clock",
    "current_scheduler_queue",
    "current_scheduler_startup",
    "current_scheduler_owner_dispatch",
    "current_scheduler_direct_jobs",
    "current_scheduler_job_sink",
    "current_scheduler_direct_dispatch",
    "wsf_admitted_notifying_body",
    "wsf_admitted_short_body",
    "wsf_admitted_long_child",
    "wsf_admitted_schedule_child",
    "wsf_admitted_startup_children",
    "wsf_admitted_standalone_bodies",
    "wsf_admitted_registry_dispatch",
    "capacity_observation_retention",
    "admitted_capacity_observation_retention",
    "camera_detection_projection",
    "camera_line_detection_refresh",
    "camera_line_detection_command_adapter",
    "camera_frame_header_observation",
    "camera_frame_status_tracker",
    "camera_line_detection_transport",
    "admitted_camera_line_detection_refresh",
    "public_camera_line_detection_cache",
    "javascript_object_key_order",
    "clear_wsf_memory_cache",
    "admitted_clear_wsf_memory_cache",
    "demand_event_refresh",
    "admitted_demand_event_refresh",
    "fare_catalog_refresh",
    "admitted_fare_catalog_refresh",
    "google_routes_usage_export",
    "admitted_google_routes_usage_export",
    "leaderboard_rebuild",
    "admitted_leaderboard_rebuild",
    "tide_forecast_refresh",
    "admitted_tide_forecast_refresh",
    "weather_forecast_refresh",
    "admitted_weather_forecast_refresh",
    "admitted_supporter_reconcile_actual",
    "admitted_supporter_action_window_cleanup",
    "openai_camera_refresh",
    "openai_camera_frame",
    "openai_camera_lane",
    "openai_camera_round",
    "openai_camera_batch",
    "openai_camera_signature",
    "openai_camera_tail",
    "openai_camera_run",
    "openai_camera_scheduled_driver",
    "openai_camera_scheduled_join",
    "openai_camera_scheduled_composition",
    "admitted_openai_camera_refresh",
    "admitted_registry_dispatch",
    "current_scheduler_worker",
]


def write_harness(root: Path, admin: Path) -> None:
    """write the bounded actual actor graph used by this worker"""
    modules = "".join(
        f'#[path = r"{JOBS / f"{name}.rs"}"] pub mod {name};\n' for name in MODULES
    )
    reexports = ", ".join(MODULES)
    root.write_text(
        f'#[path = r"{CONTRACT / "source_graph.rs"}"] pub mod contract;\n'
        "pub mod api {"
        f'#[path = r"{admin}"] pub mod admin_operations_route;'
        f'#[path = r"{SRC / "api/camera_line_detection.rs"}"] '
        "pub mod camera_line_detection;}\n"
        "pub mod http {"
        f'#[path = r"{SRC / "http/http_date.rs"}"] pub mod http_date;'
        "}\n"
        "pub mod persistence {"
        f'#[path = r"{PERSISTENCE / "admin_operation_sql.rs"}"] '
        "pub mod admin_operation_sql;"
        f'#[path = r"{PERSISTENCE / "supporter_reconcile_lease.rs"}"] '
        "pub mod supporter_reconcile_lease;"
        f'#[path = r"{PERSISTENCE / "revenuecat_webhook_processor.rs"}"] '
        "pub mod revenuecat_webhook_processor;"
        f'#[path = r"{PERSISTENCE / "supporter_pending_recovery.rs"}"] '
        "pub mod supporter_pending_recovery;"
        f'#[path = r"{PERSISTENCE / "ad_exposure_cleanup_sql.rs"}"] '
        "pub mod ad_exposure_cleanup_sql;"
        f'#[path = r"{PERSISTENCE / "supporter_provider_action_window_cleanup_sql.rs"}"] '
        "pub mod supporter_provider_action_window_cleanup_sql;"
        "}\n"
        f"{modules}"
        f"pub mod jobs {{ pub use crate::{{{reexports}}}; }}\n",
        encoding="utf-8",
    )


def check() -> None:
    """format, typecheck, and run only inert worker behavior"""
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        WORKER,
        WORKER_TESTS,
        SINK_TESTS,
    )
    source = WORKER.read_text(encoding="utf-8")
    # worker composition cannot own clocks, timers, threads, or physical runtime startup
    for forbidden in (
        "std::thread",
        "tokio::spawn",
        "sleep(",
        "set_timeout",
        "acquire_admin_operation_lease",
    ):
        if forbidden in source:
            raise RuntimeError(f"worker owns forbidden runtime primitive: {forbidden}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-current-scheduler-worker-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin_operation_name.rs"
        harness = scratch / "worker_harness.rs"
        scalar = scratch / "libjs_number_text.rlib"
        metadata = scratch / "worker.rmeta"
        binary = scratch / "worker-tests"
        admin.write_text(
            extract_admin_operation_contract(
                (SRC / "api/admin_operations_route.rs").read_text(encoding="utf-8")
            ),
            encoding="utf-8",
        )
        write_harness(harness, admin)
        run(
            RUST / "rustc",
            "--edition=2024",
            "--crate-name=js_number_text",
            "--crate-type=rlib",
            "-Dwarnings",
            ROOT / "rust/spikes/js_number_text.rs",
            "-o",
            scalar,
        )
        common = (
            "--edition=2024",
            "--extern",
            f"js_number_text={scalar}",
            harness,
        )
        # allow only dead code caused by intentionally absent physical actor consumers
        run(
            RUST / "clippy-driver",
            *common,
            "--crate-type=rlib",
            "-Dwarnings",
            "-Adead_code",
            "--emit=metadata",
            "-o",
            metadata,
        )
        run(
            RUST / "rustc",
            *common,
            "--test",
            "--cap-lints=allow",
            "-C",
            "opt-level=0",
            "-o",
            binary,
        )
        output = run(
            binary,
            "current_scheduler_worker::tests::",
            "--test-threads=1",
        )
        count = passed_tests(output, "current scheduler worker")
        if count != 7:
            raise RuntimeError(f"current scheduler worker test count changed: {count}")
    print(
        "current scheduler worker: 7 inert source, ownership, busy and registry tests passed"
    )


if __name__ == "__main__":
    check()
