#!/usr/bin/env python3
"""Verify real schedule-to-slot Rust composition without mounting the job."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
HELD_CHECK = JOBS / "forecast_slot_pipeline_check.py"
PINS = JOBS / "forecast_schedule_held_slot_pins.json"
ADDED_MODULES = (
    "forecast_candidate_telemetry",
    "forecast_historical_factors",
    "forecast_historical_sample_preparation",
    "forecast_historical_sample_weight",
    "forecast_historical_scheduled_pair",
    "forecast_schedule_held_slot",
    "forecast_schedule_historical_slot",
    "forecast_schedule_report_selection",
    "forecast_schedule_slot_mode",
    "forecast_worker_input",
)


def verify_pins() -> None:
    """Require exact transitive Rust ancestry and tool identity before and after."""
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # verify the same source identities used by both build profiles
    for name, digest in expected.items():
        with (ROOT / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        assert actual == digest, f"scheduled-slot input changed: {name}"


def write_crate(path: Path, generated: Path, modules: tuple[str, ...]) -> None:
    """Install the actual crate ancestry only in the isolated scratch tree."""
    members = "\n".join(
        f'#[path = "{JOBS / (name + ".rs")}"] pub mod {name};' for name in modules
    )
    path.write_text(
        "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
        # before mounting the two independently frozen formatter imports need one owner
        '#![allow(clippy::duplicate_mod, reason = "test composition of pinned frozen formatter imports")]\n'
        f'#[path = "{generated}"] mod generated;\n'
        "pub mod contract { pub use super::generated::*; }\n"
        f"pub mod jobs {{ {members} }}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def check() -> None:
    """Build the full module graph and run only the new real integration fixtures."""
    verify_pins()
    config = runpy.run_path(str(HELD_CHECK))
    run = config["run"]
    rust = config["RUST"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(
        rust / "rustfmt",
        "--check",
        "--edition=2024",
        JOBS / "forecast_schedule_held_slot.rs",
        JOBS / "forecast_schedule_held_slot_tests.rs",
    )
    with tempfile.TemporaryDirectory(
        prefix="held-schedule-slot-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "held_schedule_slot.rs"
        target = crate.with_suffix("")
        write_crate(crate, config["GENERATED"], (*config["MODULES"], *ADDED_MODULES))
        # lint production-shaped as well as test-only parts of the composed graph
        for flags in ((), ("--test",)):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                target,
            )
        # validate real builders, historical evaluation, report policy and telemetry in both profiles
        for level in ("0", "3"):
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                target,
            )
            output = run(
                target, "jobs::forecast_schedule_held_slot::tests::", "--test-threads=1"
            )
            assert "4 passed; 0 failed" in output, output
    verify_pins()
    print(
        "held schedule-to-slot integration: 4 debug and 4 optimized tests; actual ancestry, Clippy, rustfmt and Ruff passed"
    )


if __name__ == "__main__":
    # refuse to load the helper before the exact ancestry identities are checked
    verify_pins()
    config = runpy.run_path(str(HELD_CHECK))
    subprocess.run(
        [
            *config["ISOLATION"],
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
