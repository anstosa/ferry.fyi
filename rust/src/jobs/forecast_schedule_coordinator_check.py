#!/usr/bin/env python3
"""Verify the actual held Rust schedule and original TypeScript outer loop."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
PIPELINE_CHECK = JOBS / "forecast_slot_pipeline_check.py"
BRIDGE_CHECK = JOBS / "forecast_schedule_held_slot_check.py"
PINS = JOBS / "forecast_schedule_coordinator_pins.json"
FIXTURE = JOBS / "forecast_schedule_coordinator_node_fixture.cjs"
MODULES = (
    "forecast_exact_cache_identity",
    "forecast_historical_candidates",
    "forecast_schedule_coordinator",
    "forecast_schedule_environment",
    "forecast_schedule_history_inputs",
    "forecast_schedule_read_prepare",
    "forecast_work_schedule_metadata",
)


def verify_pins() -> None:
    """Verify transitive Rust, original TypeScript and tooling before loading helpers."""
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # match exact bytes both before and after the scoped check
    for name, digest in expected.items():
        with (ROOT / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        assert actual == digest, f"schedule coordinator input changed: {name}"


def check() -> None:
    """Compare source-ordered forecast results and compile the real module graph."""
    verify_pins()
    pipeline = runpy.run_path(str(PIPELINE_CHECK))
    bridge = runpy.run_path(str(BRIDGE_CHECK))
    run = pipeline["run"]
    rust = pipeline["RUST"]
    node = pipeline["NODE"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(
        rust / "rustfmt",
        "--check",
        "--edition=2024",
        JOBS / "forecast_schedule_coordinator.rs",
        JOBS / "forecast_schedule_coordinator_tests.rs",
    )
    run(node, "--check", FIXTURE)
    run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    expected = run(node, FIXTURE)
    assert len(expected.splitlines()) == 5
    with tempfile.TemporaryDirectory(
        prefix="held-forecast-schedule-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "forecast_schedule.rs"
        binary = crate.with_suffix("")
        modules = (*pipeline["MODULES"], *bridge["ADDED_MODULES"], *MODULES)
        assert len(modules) == len(set(modules))
        bridge["write_crate"](crate, pipeline["GENERATED"], modules)
        # lint real module ancestry in both ordinary and test forms
        for flags in ((), ("--test",)):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                binary,
            )
        # cover whole-schedule controls and original live-only forecast equivalence in both profiles
        for level in ("0", "3"):
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                binary,
            )
            output = run(
                binary,
                "jobs::forecast_schedule_coordinator::tests::",
                "--test-threads=1",
                "--nocapture",
            )
            assert "3 passed; 0 failed" in output, output
            begin, end = "held schedule oracle begin\n", "held schedule oracle end"
            assert output.count(begin) == output.count(end) == 1, output
            actual = output.split(begin, 1)[1].split(end, 1)[0]
            assert actual == expected, f"Rust:\n{actual}\nTypeScript:\n{expected}"
    verify_pins()
    print(
        "forecast schedule coordinator: actual TS outer loop matches 5 protocol lines; 3 debug and 3 optimized Rust tests and ancestry/lint checks passed"
    )


if __name__ == "__main__":
    # always enter the scrubbed, isolated read-only runtime first
    verify_pins()
    isolation = runpy.run_path(str(PIPELINE_CHECK))["ISOLATION"]
    subprocess.run(
        [
            *isolation,
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
