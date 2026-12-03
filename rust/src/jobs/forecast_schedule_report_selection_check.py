#!/usr/bin/env python3
"""Verify scheduled report selection against the actual TypeScript statements."""

from __future__ import annotations

import hashlib
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
CAPACITY = JOBS / "forecast_capacity_reporting.rs"
MODULE = JOBS / "forecast_schedule_report_selection.rs"
TESTS = JOBS / "forecast_schedule_report_selection_tests.rs"
FIXTURE = JOBS / "forecast_schedule_report_selection_node_fixture.cjs"
CHECKER = Path(__file__)
FORECAST = ROOT / "server/lib/forecast.ts"
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
LUXON = ROOT / "node_modules/luxon/build/node/luxon.js"
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
BEGIN = "forecast report selection corpus begin\n"
END = "\nforecast report selection corpus end"
TEST_NAME = (
    "jobs::forecast_schedule_report_selection::tests::"
    "report_selection_differential_corpus"
)
DELTA_TEST_NAME = (
    "jobs::forecast_schedule_report_selection::tests::"
    "report_selection_deltas_are_exclusive"
)
PINNED = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    GENERATED: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    CAPACITY: "cfb6ee93eed28ec8d034adc96b22a74f9b7dd0249ebff61062b3ec914c159d1d",
    MODULE: "cb295f0923d8360157129ee60dc5babdccd7fbfae5099247903a293778755a63",
    TESTS: "78d57170410f48c1125c78af719613901d64f61e98651e022b5cad0fe4b4bc7b",
    FIXTURE: "16f3f03eda331576b12f0c95d5ed3f8d975dfa53efcbdf144c73c51055311e61",
    FORECAST: "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    LUXON: "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ROOT
    / "node_modules/prettier/package.json": "8cb38508278b3e618eb0fc3df5425c48db1f66202b58cfd430f84bb9dc6a9903",
}
ENVIRONMENT = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
ISOLATION = [
    str(BWRAP),
    "--unshare-net",
    "--unshare-pid",
    "--die-with-parent",
    "--ro-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--proc",
    "/proc",
    "--tmpfs",
    "/dev/shm",
    "--tmpfs",
    "/tmp",
    "--chdir",
    str(ROOT),
    "--",
    "/usr/bin/env",
    "-i",
    *[f"{key}={value}" for key, value in ENVIRONMENT.items()],
]


def digest(path: Path) -> str:
    """Return one exact validation input identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def run(*arguments: object) -> str:
    """Run one local command and return its complete standard output."""
    return subprocess.check_output(
        [str(argument) for argument in arguments],
        cwd=ROOT,
        env=ENVIRONMENT,
        text=True,
    )


def verify_pins() -> None:
    """Fail closed if any compiler, source, dependency, or fixture drifted."""
    # every pinned input must remain byte-identical across the check
    for path, expected in PINNED.items():
        actual = digest(path)
        if actual != expected:
            raise RuntimeError(
                f"validation input changed: {path}: {actual} != {expected}"
            )


def verify_source_shape() -> None:
    """Reject duplicate classification or widened runtime ownership."""
    source = MODULE.read_text(encoding="utf-8")
    required = (
        "select_uninformative_full_live_capacity_classifier(input.gate)",
        "crossing.capacity_report_updated_at.flatten()",
        "crossing.drive_up_capacity.as_js_number()",
        "crossing.reservable_capacity.non_null().unwrap_or(0.0)",
        ">= input.total_capacity",
        "input.gate == CapacityReportingGate::On || input.baseline_historical_present",
        ".is_some_and(f64::is_finite)",
        "ForecastScheduleReportSelection::Suppressed",
    )
    # each anchor protects one original outer-loop decision
    for snippet in required:
        if snippet not in source:
            raise RuntimeError(f"report selection source drifted: {snippet}")
    forbidden = (
        "is_uninformative_full_live_capacity_legacy",
        "is_uninformative_full_live_capacity_stateful",
        "std::net",
        "std::process",
        "tokio",
        "unsafe",
    )
    # this slice must reuse the accepted classifier and remain pure
    for snippet in forbidden:
        if snippet in source:
            raise RuntimeError(f"report selection widened scope: {snippet}")


def write_crate(path: Path) -> None:
    """Create one actual generated-contract ancestry without mounting the module."""
    path.write_text(
        "#![allow(dead_code)]\n"
        "#![forbid(unsafe_code)]\n"
        f'#[path = r"{GENERATED}"] mod generated_schedule;\n'
        "mod contract { pub use crate::generated_schedule::*; }\n"
        "mod jobs {\n"
        f'  #[path = r"{MODULE.with_name("forecast_live_crossing.rs")}"] pub mod forecast_live_crossing;\n'
        f'  #[path = r"{CAPACITY}"] pub mod forecast_capacity_reporting;\n'
        f'  #[path = r"{MODULE}"] pub mod forecast_schedule_report_selection;\n'
        "}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def extract_protocol(output: str) -> list[str]:
    """Return the single complete marker-delimited Rust protocol."""
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(f"report selection markers missing or repeated:\n{output}")
    return output.split(BEGIN, 1)[1].split(END, 1)[0].splitlines()


def verify() -> None:
    """Run exact differential, compile, lint, format, and isolation checks."""
    checker_start = digest(CHECKER)
    verify_pins()
    verify_source_shape()
    run(NODE, "--check", FIXTURE)
    run(NODE, PRETTIER, "--check", FIXTURE)
    run(RUFF, "check", "--no-cache", CHECKER)
    run(RUFF, "format", "--no-cache", "--check", CHECKER)
    run(RUST / "rustfmt", "--edition", "2024", "--check", MODULE, TESTS)
    expected = run(NODE, FIXTURE).splitlines()
    if len(expected) != 23:
        raise RuntimeError(f"actual TypeScript corpus count changed: {len(expected)}")
    with tempfile.TemporaryDirectory(
        prefix="forecast-report-selection-", dir="/dev/shm"
    ) as scratch:
        folder = Path(scratch)
        crate = folder / "crate.rs"
        target = folder / "suite"
        write_crate(crate)
        # ordinary and test ancestry must both remain warning-free
        for flags in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                crate,
                "-Dwarnings",
                "--emit",
                "metadata",
                "-o",
                target,
            )
        # debug and optimized builds must agree with every actual source row
        for optimization in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={optimization}",
                crate,
                "-o",
                target,
            )
            output = run(
                target,
                "--exact",
                TEST_NAME,
                "--nocapture",
                "--test-threads=1",
            )
            if "1 passed; 0 failed" not in output:
                raise RuntimeError(f"focused report test failed:\n{output}")
            actual = extract_protocol(output)
            if actual != expected:
                pairs = list(zip(actual, expected, strict=False))
                raise RuntimeError(
                    f"report selection differential failed at {optimization}: {pairs}"
                )
            delta_output = run(
                target,
                "--exact",
                DELTA_TEST_NAME,
                "--test-threads=1",
            )
            if "1 passed; 0 failed" not in delta_output:
                raise RuntimeError(f"focused telemetry test failed:\n{delta_output}")
    verify_pins()
    if digest(CHECKER) != checker_start:
        raise RuntimeError("checker changed during validation")
    print(
        "forecast schedule report selection: 23 exact TypeScript cases matched "
        "in debug and optimized builds; Clippy, rustfmt, Ruff, Node, Prettier, "
        "read-only root and no-network checks passed"
    )


if __name__ == "__main__":
    # the private flag is accepted only after this checker created the sandbox
    if sys.argv[1:] == ["--isolated"] and os.environ.get("HOME") == "/nonexistent":
        verify()
    else:
        subprocess.run(
            [
                *ISOLATION,
                "/usr/bin/python3",
                "-I",
                "-c",
                "import runpy,sys; runpy.run_path(sys.argv[1])['verify']()",
                str(CHECKER),
            ],
            check=True,
        )
