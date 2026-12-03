#!/usr/bin/env python3
"""Compile admitted manual weather-refresh tests with sealed scheduler fixtures."""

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


def main() -> None:
    """Format, lint, compile and execute admitted and core weather-refresh contracts."""
    # replaced compiler tools invalidate local validation evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop before compilation at the first unrecognized tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    jobs = ROOT / "rust/src/jobs"
    admin_source = ROOT / "rust/src/api/admin_operations_route.rs"
    sql_source = ROOT / "rust/src/persistence/admin_operation_sql.rs"
    sink_source = jobs / "current_scheduler_job_sink.rs"
    sink_tests = jobs / "current_scheduler_job_sink_tests.rs"
    admitted_source = jobs / "admitted_weather_forecast_refresh.rs"
    admitted_tests = jobs / "admitted_weather_forecast_refresh_tests.rs"
    concrete_source = jobs / "weather_forecast_refresh.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        admitted_source,
        admitted_tests,
        concrete_source,
    )

    # generated source, metadata and binaries remain on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-weather-forecast-"
    ) as directory:
        scratch = Path(directory)
        admin_contract = scratch / "admin_operation_name.rs"
        combined_tests = scratch / "current_scheduler_job_sink_tests.rs"
        copied_sink = scratch / "current_scheduler_job_sink.rs"
        harness = scratch / "admitted_weather_forecast_refresh_harness.rs"
        binary = scratch / "admitted-weather-forecast-refresh-tests"
        admin_contract.write_text(
            extract_admin_operation_contract(admin_source.read_text(encoding="utf-8")),
            encoding="utf-8",
        )
        sink_test_text = sink_tests.read_text(encoding="utf-8")
        startup_include = '#[path = "wsf_admitted_startup_children_tests.rs"]'
        # the copied fixture retains existing startup-child tests by absolute path
        if sink_test_text.count(startup_include) != 1:
            raise RuntimeError("scheduler startup-child test include boundary drifted")
        sink_test_text = sink_test_text.replace(
            startup_include,
            f'#[path = r"{jobs / "wsf_admitted_startup_children_tests.rs"}"]',
        )
        combined_tests.write_text(
            sink_test_text + "\n" + admitted_tests.read_text(encoding="utf-8"),
            encoding="utf-8",
        )
        sink_text = sink_source.read_text(encoding="utf-8")
        sink_include = '#[path = "current_scheduler_job_sink_tests.rs"]'
        # the isolated sink copy alone mounts the expanded admitted-weather fixture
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
            "weather_forecast_refresh",
            "admitted_weather_forecast_refresh",
        ]
        # the copied sink is the sole module with an overridden relative test include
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
            scratch / "admitted-weather-forecast-refresh.rmeta",
        )
        run(RUST / "rustc", "-O", *flags, "-o", binary)
        admitted_output = run(
            binary, "current_scheduler_job_sink::tests::admitted_weather_"
        )
        concrete_output = run(binary, "weather_forecast_refresh::tests::")

    admitted_count = passed_tests(admitted_output, "admitted weather forecast refresh")
    concrete_count = passed_tests(concrete_output, "weather forecast refresh core")
    # exact counts protect actor lifecycle and concrete source-parity contracts together
    if (admitted_count, concrete_count) != (8, 9):
        raise RuntimeError(
            "weather forecast refresh test count changed: "
            f"admitted={admitted_count}, concrete={concrete_count}"
        )
    print(
        "admitted manual weather forecast refresh: "
        f"{admitted_count} actor and {concrete_count} core tests passed "
        "(fake provider and store effects only; no database, network, timer, credential or "
        "process I/O)"
    )


# execute only through the explicit isolated validation command
if __name__ == "__main__":
    main()
