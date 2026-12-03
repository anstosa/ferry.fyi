#!/usr/bin/env python3
"""check weather and tide PostgreSQL rows against actual TypeScript and Sequelize."""

from __future__ import annotations

import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINS = JOBS / "forecast_postgres_environment_rows_pins.json"


def verify_pins() -> None:
    """Reject replaced tools or source evidence before executing either oracle."""
    pins = json.loads(PINS.read_text(encoding="utf-8"))
    # verify every reviewed file by content rather than path identity
    for relative, expected in pins.items():
        path = Path(relative) if relative.startswith("/") else ROOT / relative
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # stop at the first artifact outside the reviewed evidence set
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned artifact: {path}")


def run(
    scratch: Path, *command: object, environment: dict[str, str] | None = None
) -> str:
    """Run one command with read-only mounts, no network, and tmpfs outputs."""
    arguments = [str(value) for value in command]
    isolated = [
        str(BWRAP),
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/dev/shm",
        "--bind",
        str(scratch),
        str(scratch),
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
    ]
    bounded_environment = {
        "HOME": "/nonexistent",
        "LC_ALL": "C",
        "NODE_DISABLE_COMPILE_CACHE": "1",
        "PATH": f"{RUST}:/usr/bin:/bin",
        "RUST_BACKTRACE": "0",
        "TMPDIR": str(scratch),
        "TZ": "America/Los_Angeles",
    }
    completed = subprocess.run(
        [
            *isolated,
            *(
                f"{key}={value}"
                for key, value in (environment or bounded_environment).items()
            ),
            *arguments,
        ],
        check=False,
        cwd=ROOT,
        env={"PATH": "/usr/bin:/bin"},
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics from the first isolated failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_protocol(output: str) -> str:
    """Extract the one unique marker-delimited Rust comparison protocol."""
    begin = "forecast postgres environment rows oracle begin"
    end = "forecast postgres environment rows oracle end"
    # duplicated or missing markers invalidate the closed oracle run
    if output.count(begin) != 1 or output.count(end) != 1:
        raise RuntimeError(f"environment-row oracle markers missing:\n{output}")
    return output.split(begin, 1)[1].split(end, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Reject ambient dependencies and any order or value interpretation."""
    text = source.read_text(encoding="utf-8")
    forbidden = (
        "std::env",
        "std::fs",
        "std::net",
        "std::process",
        "tokio",
        "serde",
        "unsafe",
        ".filter",
        ".sort",
        "HashMap",
        "unwrap_or",
    )
    # the pure decoder cannot acquire, filter, reorder, or invent values
    for snippet in forbidden:
        # source rows remain the only decoder authority
        if snippet in text:
            raise RuntimeError(
                f"environment-row decoder crossed its boundary: {snippet}"
            )
    required = (
        "pub struct ForecastPostgresWeatherRow",
        "pub struct ForecastPostgresWeatherRuleRow",
        "pub struct ForecastPostgresTideRow",
        "pub fn decode_forecast_postgres_weather_rows",
        "pub fn decode_forecast_postgres_weather_rule_rows",
        "pub fn decode_forecast_postgres_tide_rows",
        "forecast_for_seconds: f64::from(row.forecast_for)",
        "sample_size: f64::from(row.sample_size)",
        "capacity_type: row.capacity_type",
        "weather_bucket: row.weather_bucket",
        "water_level_m: row.water_level_m",
    )
    # require all typed projections and exact integer conversion boundaries
    for snippet in required:
        # the first missing boundary invalidates transport integration
        if snippet not in text:
            raise RuntimeError(f"environment-row decoder invariant drifted: {snippet}")


def harness_source() -> str:
    """Return the narrow crate used for both build profiles."""
    source = JOBS / "forecast_postgres_environment_rows.rs"
    return (
        "#![forbid(unsafe_code)]\n"
        "pub mod jobs {\n"
        "    pub mod forecast_weather_capacity_adjustment {\n"
        "        #[derive(Clone, Copy, Debug, PartialEq)]\n"
        "        pub struct HeldWeatherConditions {\n"
        "            pub cloud_cover_percent: Option<f64>,\n"
        "            pub precipitation_mm: Option<f64>,\n"
        "            pub temperature_c: Option<f64>,\n"
        "            pub wind_gust_kmh: Option<f64>,\n"
        "            pub wind_speed_kmh: Option<f64>,\n"
        "        }\n"
        "        #[derive(Clone, Copy, Debug, PartialEq)]\n"
        "        pub struct HeldWeatherForecastRow {\n"
        "            pub forecast_for_seconds: f64,\n"
        "            pub weather: HeldWeatherConditions,\n"
        "        }\n"
        "    }\n"
        "    pub mod forecast_schedule_environment_reads {\n"
        "        #[derive(Clone, Debug, PartialEq)]\n"
        "        pub struct OwnedWeatherAdjustmentRule {\n"
        "            pub adjustment_spaces: f64,\n"
        "            pub capacity_type: String,\n"
        "            pub is_enabled: bool,\n"
        "            pub max_adjustment_spaces: f64,\n"
        "            pub sample_size: f64,\n"
        "            pub weather_bucket: String,\n"
        "        }\n"
        "        #[derive(Clone, Debug, PartialEq)]\n"
        "        pub struct OwnedTideForecastRow {\n"
        "            pub forecast_for_seconds: f64,\n"
        "            pub station_id: String,\n"
        "            pub water_level_m: Option<f64>,\n"
        "        }\n"
        "    }\n"
        f'    #[path = r"{source}"] pub mod forecast_postgres_environment_rows;\n'
        "}\n"
    )


def main() -> None:
    """Lint, compile, and compare all closed vectors in debug and optimized builds."""
    verify_pins()
    source = JOBS / "forecast_postgres_environment_rows.rs"
    tests = JOBS / "forecast_postgres_environment_rows_tests.rs"
    fixture = JOBS / "forecast_postgres_environment_rows_node_fixture.cjs"
    verify_source_shape(source)

    # keep every compiler and oracle output on the approved memory-backed mount
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-postgres-environment-"
    ) as directory:
        scratch = Path(directory)
        run(scratch, RUFF, "check", "--no-cache", __file__)
        run(scratch, RUFF, "format", "--check", "--no-cache", __file__)
        run(scratch, RUST / "rustfmt", "--edition=2024", "--check", source, tests)
        run(scratch, NODE, "--check", fixture)
        run(scratch, NODE, PRETTIER, "--check", fixture)

        harness = scratch / "forecast_postgres_environment_rows_harness.rs"
        harness.write_text(harness_source(), encoding="utf-8")
        common_flags = ["--edition=2024", "-D", "warnings", harness]
        run(
            scratch,
            RUST / "clippy-driver",
            "--crate-type=lib",
            *common_flags,
            "-o",
            scratch / "libforecast_postgres_environment_rows.rlib",
        )
        run(
            scratch,
            RUST / "clippy-driver",
            "--crate-type=lib",
            *common_flags,
            "-C",
            "opt-level=3",
            "-C",
            "overflow-checks=off",
            "-o",
            scratch / "libforecast_postgres_environment_rows_opt.rlib",
        )

        node_output = run(scratch, NODE, fixture).strip()
        profile_outputs = []
        # compile and run the same tests under debug and release arithmetic profiles
        for profile, flags in (
            ("debug", ["-C", "opt-level=0", "-C", "overflow-checks=on"]),
            ("optimized", ["-C", "opt-level=3", "-C", "overflow-checks=off"]),
        ):
            binary = scratch / f"forecast_postgres_environment_rows_{profile}_tests"
            run(
                scratch,
                RUST / "rustc",
                "--test",
                *common_flags,
                *flags,
                "-o",
                binary,
            )
            output = run(scratch, binary, "--nocapture")
            profile_outputs.append(extract_protocol(output))
        # every Rust profile must match the actual disconnected TS/Sequelize/pg fixture
        for output in profile_outputs:
            # report the first exact protocol mismatch without a fallback oracle
            if output != node_output:
                raise RuntimeError(
                    "environment-row differential mismatch\n"
                    f"--- rust ---\n{output}\n--- node ---\n{node_output}"
                )

    print("forecast postgres environment rows check: passed")


# run only when invoked as the closed validation entry point
if __name__ == "__main__":
    main()
