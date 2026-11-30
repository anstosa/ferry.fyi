#!/usr/bin/env python3
"""Check lock-aware scheduler control without physical sessions, timers, or effects."""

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
CONTROL = JOBS / "scheduler_owner_control.rs"
CONTROL_TESTS = JOBS / "scheduler_owner_control_tests.rs"
MODULES = (
    "schedule",
    "current_scheduler_registrations",
    "current_scheduler_clock",
    "current_scheduler_timezones",
    "ownership",
    "current_scheduler_queue",
    "current_scheduler_startup",
    "current_scheduler_owner_dispatch",
    "scheduler_owner_control",
)


def write_harness(root: Path, admin: Path) -> None:
    """Write the bounded actual ownership and dispatcher graph."""
    # mount timezone tests after their projection dependency while preserving source modules
    modules = "".join(
        f'#[path = r"{JOBS / f"{name}.rs"}"] pub mod {name};\n'
        for name in MODULES
        if name != "current_scheduler_timezones"
    )
    root.write_text(
        "extern crate alloc;\n"
        "pub mod api {"
        f'#[path = r"{admin}"] pub mod admin_operations_route;'
        "}\n"
        f'{modules}'
        f'#[path = r"{JOBS / "current_scheduler_timezones.rs"}"] '
        "pub mod current_scheduler_timezones;\n"
        f'#[path = r"{SRC / "ssr/pacific_projection.rs"}"] '
        "pub mod pacific_projection;\n",
        encoding="utf-8",
    )


def check() -> None:
    """Format, lint, compile and run only inert owner-control behavior."""
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        CONTROL,
        CONTROL_TESTS,
    )
    source = CONTROL.read_text(encoding="utf-8")
    # the controller may name adapter obligations but cannot own runtime primitives
    for forbidden in (
        "std::thread",
        "tokio::",
        "sleep(",
        "set_timeout",
        "DATABASE_URL",
    ):
        if forbidden in source:
            raise RuntimeError(f"controller owns forbidden runtime primitive: {forbidden}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-scheduler-owner-control-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin_operation_name.rs"
        harness = scratch / "scheduler_owner_control_harness.rs"
        metadata = scratch / "scheduler-owner-control.rmeta"
        binary = scratch / "scheduler-owner-control-tests"
        admin.write_text(
            extract_admin_operation_contract(
                (SRC / "api/admin_operations_route.rs").read_text(encoding="utf-8")
            ),
            encoding="utf-8",
        )
        write_harness(harness, admin)
        flags = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            metadata,
        )
        run(RUST / "rustc", *flags, "-o", binary)
        control_output = run(binary, "scheduler_owner_control::tests::")
        dispatch_output = run(binary, "current_scheduler_owner_dispatch::tests::")
        registrations_output = run(binary, "current_scheduler_registrations::tests::")
        control_count = passed_tests(control_output, "scheduler owner control")
        dispatch_count = passed_tests(dispatch_output, "current scheduler owner dispatch")
        registration_count = passed_tests(
            registrations_output, "current scheduler registrations"
        )
        # pin the entire controller contract instead of accepting filtered success
        if control_count != 10:
            raise RuntimeError(f"scheduler owner control test count changed: {control_count}")
        # preserve the exact already-reviewed source ordering and cadence prerequisites
        if dispatch_count != 8 or registration_count != 5:
            raise RuntimeError(
                "scheduler prerequisites changed: "
                f"{dispatch_count} dispatcher, {registration_count} registration"
            )
    print(
        "scheduler owner control: 10 lock/quarantine/loss/stop/drain tests passed; "
        "8 dispatcher and 5 cadence/source regression tests passed "
        "(no physical lock, timer, database, provider, credential or network)"
    )


# execute only as the focused command-line checker
if __name__ == "__main__":
    check()
