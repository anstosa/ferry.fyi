#!/usr/bin/env python3
"""Compile and run isolated admitted tide forecast tests."""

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
    """Format, lint, compile and run tide actor and core tests."""
    # replaced compiler tools invalidate evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    jobs = ROOT / "rust/src/jobs"
    core = jobs / "tide_forecast_refresh.rs"
    actor = jobs / "admitted_tide_forecast_refresh.rs"
    tests = jobs / "admitted_tide_forecast_refresh_tests.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", core, actor, tests)
    # generated artifacts remain on tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admitted-tide-"
    ) as directory:
        scratch = Path(directory)
        admin = scratch / "admin.rs"
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        admin.write_text(
            extract_admin_operation_contract(
                (ROOT / "rust/src/api/admin_operations_route.rs").read_text()
            ),
            encoding="utf-8",
        )
        modules = [
            "schedule",
            "ownership",
            "admin_operation",
            "admin_operation_acquisition",
            "admin_operation_run",
            "tide_forecast_refresh",
            "admitted_tide_forecast_refresh",
        ]
        module_text = "".join(
            f'#[path = r"{jobs / (name + ".rs")}"]\npub mod {name};\n'
            for name in modules
        )
        harness.write_text(
            "pub mod api {\n"
            f'#[path = r"{admin}"] pub mod admin_operations_route;\n'
            "}\n"
            "pub mod openai_camera_refresh { pub const OPENAI_CAMERA_SLOT_MS:i64=300000; pub const OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS:i64=10000; }\n"
            f"{module_text}"
            "pub mod persistence {\n"
            f'#[path = r"{ROOT / "rust/src/persistence/admin_operation_sql.rs"}"] pub mod admin_operation_sql;\n'
            "}\n"
            "pub mod jobs { pub use crate::{" + ",".join(modules) + "}; "
            "pub use crate::tide_forecast_refresh::TideForecastRefreshGeneration; }\n"
            "pub const PUBLIC_TIDE_GENERATION_REEXPORT: "
            "Option<jobs::TideForecastRefreshGeneration> = None;\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "test.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        core_output = run(
            binary,
            "tide_forecast_refresh::tests::",
            "--skip",
            "admitted_tide_forecast_refresh::tests::",
        )
        actor_output = run(
            binary,
            "admitted_tide_forecast_refresh::tests::",
        )
    core_count = passed_tests(core_output, "tide forecast core")
    actor_count = passed_tests(actor_output, "admitted tide forecast")
    # pin existing source fixtures
    if core_count != 8:
        raise RuntimeError(f"tide core test count changed: {core_count}")
    # every actor lifecycle case must execute in the isolated harness
    if actor_count != 6:
        raise RuntimeError(f"admitted tide test count changed: {actor_count}")
    print(
        f"admitted tide forecast compiled; {core_count} core and {actor_count} actor tests passed "
        "(no providers, database, timers or network)"
    )


# execute only as the checker
if __name__ == "__main__":
    main()
