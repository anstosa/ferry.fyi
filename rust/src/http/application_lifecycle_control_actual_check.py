#!/usr/bin/python3
"""Compile the application lifecycle against the actual bounded scheduler source graph."""

from __future__ import annotations

import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
JOBS = Path(__file__).resolve().parent.parent / "jobs"
sys.path.insert(0, str(JOBS))

import scheduler_background_check as background_check


def check() -> None:
    """Compile the actual scheduler/lifecycle seam without a physical runtime."""
    source_path = Path(__file__).with_name("application_lifecycle_control.rs")
    source = source_path.read_text(encoding="utf-8")
    # this controller may name typed ports but cannot own physical runtime mechanisms
    for forbidden in (
        "std::env",
        "std::thread",
        "tokio::",
        "TcpStream",
        "DATABASE_URL",
        "sleep(",
    ):
        # fail when source-only composition grows a forbidden physical dependency
        if forbidden in source:
            raise RuntimeError(f"application lifecycle owns forbidden primitive: {forbidden}")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-application-lifecycle-actual-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin_operation_name.rs"
        harness = scratch / "application_actual.rs"
        scalar = scratch / "libjs_number_text.rlib"
        metadata = scratch / "application.rmeta"
        binary = scratch / "application-tests"
        admin.write_text(
            background_check.extract_admin_operation_contract(
                (background_check.SRC / "api/admin_operations_route.rs").read_text(
                    encoding="utf-8"
                )
            ),
            encoding="utf-8",
        )
        background_check.write_harness(harness, admin)
        harness_source = harness.read_text(encoding="utf-8")
        marker = (
            f'#[path = r"{background_check.SRC / "http/background.rs"}"] '
            "pub mod background;}"
        )
        application_http = (
            f'#[path = r"{background_check.SRC / "http/background.rs"}"] '
            "pub mod background;"
            f'#[path = r"{background_check.SRC / "http/readiness.rs"}"] '
            "pub mod readiness;"
            f'#[path = r"{background_check.SRC / "http/coordinated_readiness.rs"}"] '
            "pub mod coordinated_readiness;"
            f'#[path = r"{background_check.SRC / "http/lifecycle.rs"}"] '
            "pub mod lifecycle;"
            f'#[path = r"{source_path}"] pub mod application_lifecycle_control;}}'
        )
        # the sibling checker deliberately owns the bounded actual scheduler dependency list
        if marker not in harness_source:
            raise RuntimeError("scheduler background HTTP harness marker changed")
        harness.write_text(
            harness_source.replace(marker, application_http), encoding="utf-8"
        )
        background_check.run(
            background_check.RUST / "rustc",
            "--edition=2024",
            "--crate-name=js_number_text",
            "--crate-type=rlib",
            "-Dwarnings",
            background_check.ROOT / "rust/spikes/js_number_text.rs",
            "-o",
            scalar,
        )
        background_check.run(
            background_check.RUST / "clippy-driver",
            "--edition=2024",
            "--extern",
            f"js_number_text={scalar}",
            harness,
            "--crate-type=rlib",
            "-Dwarnings",
            "-Adead_code",
            "--emit=metadata",
            "-o",
            metadata,
        )
        background_check.run(
            background_check.RUST / "rustc",
            "--edition=2024",
            "--extern",
            f"js_number_text={scalar}",
            harness,
            "--test",
            "--cap-lints=allow",
            "-C",
            "opt-level=0",
            "-o",
            binary,
        )
        output = background_check.run(
            binary,
            "http::application_lifecycle_control::tests::",
            "--test-threads=1",
        )
        count = background_check.passed_tests(output, "application lifecycle")
        # keep the expected source-only behavior list explicit
        if count != 6:
            raise RuntimeError(f"application lifecycle test count changed: {count}")
    print("actual scheduler/lifecycle interface compiled; 6 application tests passed")


# execute only when called as the focused checker entry point
if __name__ == "__main__":
    check()
