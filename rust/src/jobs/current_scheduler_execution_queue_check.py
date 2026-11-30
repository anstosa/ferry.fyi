#!/usr/bin/env python3
"""Check typed FIFO custody for actual current-scheduler executions."""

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
from current_scheduler_worker_check import MODULES as WORKER_MODULES

SRC = ROOT / "rust/src"
JOBS = SRC / "jobs"
PERSISTENCE = SRC / "persistence"
CONTRACT = SRC / "contract"
SOURCE = JOBS / "current_scheduler_execution_queue.rs"
TESTS = JOBS / "current_scheduler_execution_queue_tests.rs"
SINK_TESTS = JOBS / "current_scheduler_job_sink_tests.rs"
MODULES = (
    "javascript_object_key_order",
    *WORKER_MODULES,
    "scheduler_owner_control",
    "scheduler_background",
    "current_scheduler_execution_queue",
)


def write_harness(root: Path, admin: Path) -> None:
    """write the existing scheduler graph plus the focused FIFO owner"""
    # mount each source module once in the isolated crate
    modules = "".join(
        f'#[path = r"{JOBS / f"{name}.rs"}"] pub mod {name};\n'
        for name in MODULES
    )
    reexports = ", ".join(MODULES)
    root.write_text(
        "extern crate alloc;\n"
        f'#[path = r"{CONTRACT / "source_graph.rs"}"] pub mod contract;\n'
        "pub mod api {"
        f'#[path = r"{admin}"] pub mod admin_operations_route;'
        f'#[path = r"{SRC / "api/camera_line_detection.rs"}"] '
        "pub mod camera_line_detection;}\n"
        "pub mod http {"
        f'#[path = r"{SRC / "http/http_date.rs"}"] pub mod http_date;'
        f'#[path = r"{SRC / "http/background.rs"}"] pub mod background;'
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
    """format, lint, compile, and run only inert FIFO custody behavior"""
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    source = SOURCE.read_text(encoding="utf-8")
    # this adapter retains typed work but cannot invent clocks, cadence, or physical effects
    for forbidden in (
        "std::thread",
        "tokio::spawn",
        "sleep(",
        "SchedulerMinute",
        "RegistrationTiming",
        "DATABASE_URL",
        "TcpStream",
    ):
        if forbidden in source:
            raise RuntimeError(f"execution queue owns forbidden policy or effect: {forbidden}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-current-scheduler-execution-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin_operation_name.rs"
        harness = scratch / "execution_harness.rs"
        scalar = scratch / "libjs_number_text.rlib"
        metadata = scratch / "execution.rmeta"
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
        # allow only dead code from intentionally absent physical worker consumers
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
        # prove custody semantics are optimization-independent
        for profile, optimization in (("debug", "0"), ("release", "3")):
            binary = scratch / f"execution-tests-{profile}"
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
                "current_scheduler_execution_queue::tests::",
                "--test-threads=1",
            )
            count = passed_tests(output, f"current scheduler execution queue {profile}")
            # test-count drift cannot silently weaken custody coverage
            if count != 4:
                raise RuntimeError(
                    f"current scheduler execution queue {profile} test count changed: {count}"
                )
    print(
        "current scheduler execution queue: 4 FIFO, worker and drain-custody tests passed in debug and release"
    )


if __name__ == "__main__":
    check()
