#!/usr/bin/env python3
"""Verify forecast environment query shapes and failure order without a database."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
ENV = JOBS / "forecast_slot_pipeline_check.py"
PINS = JOBS / "forecast_schedule_environment_reads_pins.json"
ORACLE = JOBS / "forecast_schedule_environment_reads_node_fixture.cjs"
MODULES = (
    "forecast_capacity_blend",
    "forecast_capacity_reporting",
    "forecast_schedule_environment",
    "forecast_schedule_environment_reads",
    "forecast_schedule_read_prepare",
    "forecast_slot_context",
    "forecast_weather_capacity_adjustment",
)


def verify_pins() -> None:
    """Require original TS, verifier and real Rust dependencies to remain fixed."""
    pins = json.loads(PINS.read_text(encoding="utf-8"))
    # hash the exact input bytes before and after the execution
    for name, expected in pins.items():
        with (ROOT / name).open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        assert actual == expected, f"environment query input changed: {name}"


def write_crate(path: Path, generated: Path) -> None:
    """Connect real modules under their production-shaped crate ancestry."""
    modules = "\n".join(
        f'#[path = "{JOBS / (name + ".rs")}"] pub mod {name};' for name in MODULES
    )
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        f'#[path = "{generated}"] mod generated;\n'
        "pub mod contract { pub use super::generated::*; }\n"
        f"pub mod jobs {{ {modules} }}\nfn main() {{}}\n",
        encoding="utf-8",
    )


def check() -> None:
    """Compare the original model query trace and check typed failures."""
    verify_pins()
    env = runpy.run_path(str(ENV))
    run, rust, node = env["run"], env["RUST"], env["NODE"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--check", "--no-cache", __file__)
    run(
        rust / "rustfmt",
        "--edition",
        "2024",
        "--check",
        JOBS / "forecast_schedule_environment_reads.rs",
        JOBS / "forecast_schedule_environment_reads_tests.rs",
    )
    run(node, "--check", ORACLE)
    run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    expected = run(node, ORACLE)
    assert len(expected.splitlines()) == 5
    with tempfile.TemporaryDirectory(
        prefix="forecast-environment-reads-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "check.rs"
        target = crate.with_suffix("")
        write_crate(crate, env["GENERATED"])
        # validate ordinary and test Rust ancestry before executing any fixtures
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
        # require both optimized and debug output to match original TS query effects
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
                target,
                "jobs::forecast_schedule_environment_reads::tests::",
                "--test-threads=1",
                "--nocapture",
            )
            assert "3 passed; 0 failed" in output, output
            begin, end = (
                "forecast environment queries begin\n",
                "forecast environment queries end",
            )
            assert output.count(begin) == output.count(end) == 1, output
            actual = output.split(begin, 1)[1].split(end, 1)[0]
            assert actual == expected, f"Rust:\n{actual}\nTypeScript:\n{expected}"
    verify_pins()
    print(
        "forecast environment reads: 5 byte-exact original TS query records, 3+3 Rust held tests, actual ancestry/lint passed"
    )


if __name__ == "__main__":
    # execute all query fixtures in the read-only, networkless scratch environment
    verify_pins()
    isolation = runpy.run_path(str(ENV))["ISOLATION"]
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
