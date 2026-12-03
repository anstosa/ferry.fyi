#!/usr/bin/env python3
"""Compare held schedule weather and tide mapping with actual TypeScript."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
MODULE = JOBS / "forecast_schedule_environment.rs"
TESTS = JOBS / "forecast_schedule_environment_tests.rs"
FIXTURE = JOBS / "forecast_schedule_environment_node_fixture.cjs"
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
DEPENDENCIES = (
    JOBS / "forecast_capacity_reporting.rs",
    JOBS / "forecast_capacity_blend.rs",
    JOBS / "forecast_slot_context.rs",
    JOBS / "forecast_weather_capacity_adjustment.rs",
)
BEGIN = "forecast schedule environment oracle begin\n"
END = "\nforecast schedule environment oracle end"
PINNED = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "server/lib/tides/context.ts": "777714b06f9d0a579ef46ac61bca8e8c96d93ba1e1eab2340b5fc425d1f570e5",
    ROOT
    / "server/lib/weather/capacityAdjustment.ts": "4382cdb494921d25d129e74dad9533a9cf98da57279112503a104c7d2e998371",
    GENERATED: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    DEPENDENCIES[0]: "cfb6ee93eed28ec8d034adc96b22a74f9b7dd0249ebff61062b3ec914c159d1d",
    DEPENDENCIES[1]: "9a8e145372f2cc25e05a9b03a11d4fe6682099ce93fda27f0a7dba6c5a5c6b1d",
    DEPENDENCIES[2]: "ce73838c5bea715d38137d63b1f85f5afe9a6c533d3bde90b4d12baa800980b0",
    DEPENDENCIES[3]: "b19614d22a15007269cc4128295fe7bcf09796b6beb42349b7cc88ddeb6fa3d7",
    MODULE: "33df4379c799144239202c9532f341fc10796aa06761332abdfe8141c831911b",
    TESTS: "1b2697d8260264baea6685cb857d9b04f6a0f68c2f7ca16aa129752d8db36558",
    FIXTURE: "d769afc21d7a3bbc3a79bd6111a1d72df27046da6b1502ee5d395ea74af8666e",
}
ISOLATION = [
    BWRAP,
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
    ROOT,
    "--",
    "/usr/bin/env",
    "-i",
    "PATH=/usr/bin:/bin",
    "HOME=/nonexistent",
    "LC_ALL=C",
    "NODE_DISABLE_COMPILE_CACHE=1",
    "PYTHONDONTWRITEBYTECODE=1",
    "TMPDIR=/dev/shm",
    "TZ=UTC",
]


def digest(path: Path) -> str:
    """Return one exact validation input identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Fail closed before or after executing a source authority."""
    # every executable and parsed source must retain its reviewed bytes
    for path, expected in PINNED.items():
        actual = digest(path)
        if actual != expected:
            raise RuntimeError(f"schedule environment input changed: {path}")


def run(*arguments: object) -> str:
    """Run one isolated local command and retain complete failure output."""
    command = [str(argument) for argument in arguments]
    result = subprocess.run(
        command,
        cwd=ROOT,
        env={
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "PATH": "/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TMPDIR": "/dev/shm",
            "TZ": "UTC",
        },
        text=True,
        capture_output=True,
        check=False,
    )
    # show the first exact failing command rather than partial success
    if result.returncode != 0:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(command)}\n"
            f"--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"
        )
    return result.stdout


def write_harness(path: Path) -> None:
    """Bind generated contracts and actual dependencies in crate ancestry."""
    modules = "\n".join(
        f'#[path = "{dependency}"] pub mod {dependency.stem};'
        for dependency in (*DEPENDENCIES, MODULE)
    )
    path.write_text(
        "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
        f'#[path = "{GENERATED}"] mod generated;\n'
        "mod contract { pub use super::generated::*; }\n"
        f"mod jobs {{ {modules} }}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def oracle(output: str) -> str:
    """Extract one exact marker-delimited Rust protocol."""
    # one marker pair proves the selected differential actually ran once
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(f"schedule environment oracle missing:\n{output}")
    return output.split(BEGIN, 1)[1].split(END, 1)[0]


def verify_source_shape() -> None:
    """Reject provider access, linear map lookup, or invented time conversion."""
    source = MODULE.read_text(encoding="utf-8")
    required = (
        "ForecastWeatherAdjustmentIndex",
        "HashMap<&'a str, HashMap<SameValueZeroKey, HeldTideForecastRow<'a>>>",
        "index.forecasts().map(weather_conditions)",
        "get_high_temperature_c(Some(&rows))",
        "get_slot_weather(weather.as_ref(), self.high_temperature_c)",
        "get_slot_tide(departure.as_ref(), arrival.as_ref())",
        "lowest_water_level_m: Some(value.lowest_water_level_m)",
    )
    # each anchor protects a schedule-wide ownership or contract boundary
    for snippet in required:
        if snippet not in source:
            raise RuntimeError(f"schedule environment shape drifted: {snippet}")
    forbidden = (
        "std::process",
        "std::net",
        "tokio",
        "unsafe",
        "DateTime",
        ".sort",
        ".binary_search",
        "findAll",
    )
    # providers, sorting, and time libraries are outside this held slice
    for snippet in forbidden:
        if snippet in source:
            raise RuntimeError(f"schedule environment scope widened: {snippet}")


def check() -> None:
    """Run exact TypeScript differential and focused Rust static checks."""
    verify_pins()
    verify_source_shape()
    run(NODE, "--check", FIXTURE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    expected = run(NODE, FIXTURE).strip()
    if len(expected.splitlines()) != 3:
        raise RuntimeError(f"unexpected TypeScript corpus:\n{expected}")
    with tempfile.TemporaryDirectory(
        prefix="forecast-schedule-environment-", dir="/dev/shm"
    ) as temporary:
        scratch = Path(temporary)
        harness = scratch / "environment.rs"
        binary = scratch / "environment"
        write_harness(harness)
        # ordinary and test ancestry must both remain warning-free
        for flags in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                harness,
                "-o",
                scratch / "environment.rmeta",
            )
        # both compiler profiles must match the same actual TypeScript bytes
        for level in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                harness,
                "-o",
                binary,
            )
            output = run(
                binary,
                "jobs::forecast_schedule_environment::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            if "2 passed; 0 failed" not in output:
                raise RuntimeError(f"focused test summary missing:\n{output}")
            actual = oracle(output)
            if actual != expected:
                raise RuntimeError(
                    f"profile {level} differs\n--- TypeScript ---\n{expected}\n"
                    f"--- Rust ---\n{actual}"
                )
    verify_pins()
    print(
        "forecast schedule environment: 3 exact TypeScript rows and 2+2 Rust tests passed"
    )


if __name__ == "__main__":
    # direct execution always enters a read-only-root no-network sandbox
    subprocess.run(
        [
            *ISOLATION,
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys;runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
        env={"PATH": os.environ.get("PATH", "/usr/bin:/bin")},
    )
