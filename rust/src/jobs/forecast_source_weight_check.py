#!/usr/bin/env python3
"""Verify route-bound source weights against actual TypeScript and Luxon."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
PIPELINE = JOBS / "forecast_slot_pipeline_check.py"
BRIDGE = JOBS / "forecast_schedule_held_slot_check.py"
COORDINATOR = JOBS / "forecast_schedule_coordinator_check.py"
PINS = JOBS / "forecast_source_weight_pins.json"
FIXTURE = JOBS / "forecast_source_weight_node_fixture.cjs"
BEGIN = "forecast source weight oracle begin\n"
END = "\nforecast source weight oracle end"
TEST_FILTER = "jobs::forecast_source_weight::tests::"


def digest(path: Path) -> str:
    """Return one exact source or tool identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject drift in every compiled module, oracle input and executable."""
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # validate all exact inputs before loading any executable helper
    for name, expected_digest in expected.items():
        path = Path(name) if name.startswith("/") else ROOT / name
        assert digest(path) == expected_digest, f"source weight input changed: {name}"


def check() -> None:
    """Compile actual ancestry and compare final weight bits in both profiles."""
    pipeline = runpy.run_path(str(PIPELINE))
    bridge = runpy.run_path(str(BRIDGE))
    coordinator = runpy.run_path(str(COORDINATOR))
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
        JOBS / "forecast_source_weight.rs",
        JOBS / "forecast_source_weight_tests.rs",
    )
    run(node, "--check", FIXTURE)
    run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    expected = run(node, FIXTURE).splitlines()
    assert len(expected) == len({line.split(";", 1)[0] for line in expected}) == 8
    modules = tuple(
        dict.fromkeys(
            (
                *pipeline["MODULES"],
                *bridge["ADDED_MODULES"],
                *coordinator["MODULES"],
                "forecast_local_calendar",
                "forecast_source_demand_calendar",
                "forecast_source_holiday_profile",
                "forecast_source_profile",
                "forecast_source_weight",
            )
        )
    )
    with tempfile.TemporaryDirectory(
        prefix="forecast-source-weight-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "source_weight.rs"
        binary = crate.with_suffix("")
        bridge["write_crate"](crate, pipeline["GENERATED"], modules)
        with crate.open("a", encoding="utf-8") as harness:
            projection = ROOT / "rust/src/ssr/pacific_projection.rs"
            harness.write(f'\n#[path = "{projection}"] pub mod pacific_projection;\n')
        # production and tests must remain warning-free on the pinned compiler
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
        # require identical final bits from debug and optimized arithmetic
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
            output = run(binary, TEST_FILTER, "--nocapture", "--test-threads=1")
            assert output.count(BEGIN) == output.count(END) == 1, output
            actual = output.split(BEGIN, 1)[1].split(END, 1)[0].splitlines()
            assert actual == expected, (
                f"opt={level}\nexpected {expected!r}\nactual {actual!r}"
            )
            assert "3 passed; 0 failed" in output, output
    verify_pins()
    print(
        "forecast source weight: 8 exact TypeScript/Luxon final weights and "
        "3+3 Rust route/cache/error tests passed"
    )


# enter isolation before loading any helper
if __name__ == "__main__":
    verify_pins()
    pipeline = runpy.run_path(str(PIPELINE))
    subprocess.run(
        [
            *pipeline["ISOLATION"],
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
    verify_pins()
