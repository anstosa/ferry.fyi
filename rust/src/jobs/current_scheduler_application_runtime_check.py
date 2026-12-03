#!/usr/bin/env python3
"""Check the isolated scheduler application runtime without physical drivers."""

from __future__ import annotations

import runpy
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
sys.path.insert(0, str(SRC / "jobs"))
QUEUE_CHECK = runpy.run_path(
    str(SRC / "jobs/current_scheduler_execution_queue_check.py")
)
SINK_CHECK = runpy.run_path(str(SRC / "jobs/current_scheduler_job_sink_check.py"))
WORKER_CHECK = runpy.run_path(str(SRC / "jobs/current_scheduler_worker_check.py"))
RUST = QUEUE_CHECK["RUST"]
run = SINK_CHECK["run"]
extract_admin_operation_contract = SINK_CHECK["extract_admin_operation_contract"]
passed_tests = SINK_CHECK["passed_tests"]
WORKER_MODULES = WORKER_CHECK["MODULES"]
HTTP = SRC / "http"
JOBS = SRC / "jobs"
PERSISTENCE = SRC / "persistence"
CONTRACT = SRC / "contract"
SOURCE = JOBS / "current_scheduler_application_runtime.rs"
TESTS = JOBS / "current_scheduler_application_runtime_tests.rs"
MODULES = (
    *WORKER_MODULES,
    "scheduler_owner_control",
    "scheduler_background",
    "current_scheduler_execution_queue",
    "current_scheduler_application_drive",
    "current_scheduler_application_runtime",
)


def write_harness(root: Path, admin: Path) -> None:
    """Write only the existing scheduler and lifecycle modules used by the runtime."""
    modules = "".join(
        f'#[path = r"{JOBS / f"{name}.rs"}"] pub mod {name};\n'
        for name in dict.fromkeys(MODULES)
    )
    reexports = ", ".join(dict.fromkeys(MODULES))
    root.write_text(
        "extern crate alloc;\n"
        f'#[path = r"{CONTRACT / "source_graph.rs"}"] pub mod contract;\n'
        "pub mod api {"
        f'#[path = r"{admin}"] pub mod admin_operations_route;'
        f'#[path = r"{SRC / "api/camera_line_detection.rs"}"] '
        "pub mod camera_line_detection;}\n"
        "pub mod http {"
        f'#[path = r"{HTTP / "background.rs"}"] pub mod background;'
        f'#[path = r"{HTTP / "readiness.rs"}"] pub mod readiness;'
        f'#[path = r"{HTTP / "coordinated_readiness.rs"}"] pub mod coordinated_readiness;'
        f'#[path = r"{HTTP / "lifecycle.rs"}"] pub mod lifecycle;'
        f'#[path = r"{HTTP / "http_date.rs"}"] pub mod http_date;'
        f'#[path = r"{HTTP / "application_lifecycle_control.rs"}"] '
        "pub mod application_lifecycle_control;}\n"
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
        "pub mod supporter_provider_action_window_cleanup_sql;}\n"
        f"{modules}"
        f"pub mod jobs {{ pub use crate::{{{reexports}}}; }}\n",
        encoding="utf-8",
    )


def check() -> None:
    """Format, lint, compile and run the five inert application-runtime tests."""
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    source = SOURCE.read_text(encoding="utf-8")
    # this source owner cannot start clocks, tasks, listeners, or physical effects
    for forbidden in (
        "std::thread",
        "tokio::spawn",
        "sleep(",
        "TcpStream",
        "DATABASE_URL",
        "SystemTime",
    ):
        if forbidden in source:
            raise RuntimeError(
                f"scheduler runtime owns forbidden physical effect: {forbidden}"
            )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-current-scheduler-application-runtime-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin_operation_name.rs"
        harness = scratch / "runtime_harness.rs"
        scalar = scratch / "libjs_number_text.rlib"
        metadata = scratch / "runtime.rmeta"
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
        # prove the application boundary is invariant under optimization.
        for profile, optimization in (("debug", "0"), ("release", "3")):
            binary = scratch / f"runtime-tests-{profile}"
            run(
                RUST / "rustc",
                *common,
                "--test",
                "--cap-lints=allow",
                "-C",
                f"opt-level={optimization}",
                "-o",
                binary,
            )
            output = run(
                binary,
                "current_scheduler_application_runtime::tests::",
                "--test-threads=1",
            )
            count = passed_tests(output, f"scheduler application runtime {profile}")
            # test-count drift cannot silently weaken the assembly coverage
            if count != 5:
                raise RuntimeError(
                    f"scheduler application runtime {profile} test count changed: {count}"
                )
    print(
        "scheduler application runtime: 5 source, FIFO, loss and drain tests passed in debug and release"
    )


if __name__ == "__main__":
    check()
