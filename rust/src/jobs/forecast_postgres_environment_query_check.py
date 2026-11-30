#!/usr/bin/env python3
"""Verify static PostgreSQL environment plans against actual source queries."""

from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = JOBS / "forecast_postgres_environment_query.rs"
TESTS = JOBS / "forecast_postgres_environment_query_tests.rs"
FIXTURE = JOBS / "forecast_postgres_environment_query_node_fixture.cjs"
PINS = JOBS / "forecast_postgres_environment_query_pins.json"
PINS_SHA256 = "627fc8536aa392f978d8d70a01e8d9b2dea216ec91ba601db1d5b9c41aa11b64"
BEGIN = "forecast postgres environment query oracle begin\n"
END = "\nforecast postgres environment query oracle end"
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
    "HOME=/nonexistent",
    "LC_ALL=C",
    "NODE_DISABLE_COMPILE_CACHE=1",
    "PATH=/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE=1",
    "TMPDIR=/dev/shm",
    "TZ=UTC",
]
ENVIRONMENT = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}


def digest(path: Path) -> str:
    """Return one exact source or tool identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject drift in every executable and semantic input."""
    if digest(PINS) != PINS_SHA256:
        raise RuntimeError("forecast environment query pin manifest drifted")
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # validate every frozen input before executing a tool or fixture
    for name, expected_digest in expected.items():
        path = Path(name) if name.startswith("/") else ROOT / name
        if digest(path) != expected_digest:
            raise RuntimeError(f"forecast environment query input drifted: {name}")


def run(*command: object, environment: dict[str, str] | None = None) -> str:
    """Run one pinned process and retain complete failure diagnostics."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        arguments,
        check=False,
        cwd=ROOT,
        env=ENVIRONMENT if environment is None else environment,
        capture_output=True,
        text=True,
    )
    # surface the first exact command failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def passed_tests(output: str) -> int:
    """Return one nonempty exact Rust passing count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # prevent empty filters from masquerading as evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"forecast environment query summary missing:\n{output}")
    return int(match.group(1))


def oracle_protocol(output: str) -> str:
    """Extract the exact marker-delimited Rust query protocol."""
    # reject quiet, renamed or multiply unrelated protocol output
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(f"forecast environment query markers missing:\n{output}")
    return output.split(BEGIN, 1)[1].split(END, 1)[0].strip()


def verify_source_shape() -> None:
    """Require typed static SQL, exact int4 math and no execution boundary."""
    text = MODULE.read_text(encoding="utf-8")
    compact = "".join(text.split())
    required = {
        "weather kind": "ForecastPostgresQueryKind::WeatherForecasts",
        "rules kind": "ForecastPostgresQueryKind::WeatherRules",
        "tide kind": "ForecastPostgresQueryKind::TideForecasts",
        "weather array": 'forecastFor\\"=ANY($2::int4[])',
        "tide array": 'forecastFor\\"=ANY($1::int4[])',
        "indexed cutoff": 'fetchedAt\\">=$1::int4',
        "weather terminal": 'terminalId\\"=$3::text',
        "rules route": 'arrivalId\\"=$1::text',
        "tide terminal": 'terminalId\\"=$2::text',
        "full timestamps": '\\"createdAt\\",\\"updatedAt\\"',
        "fractional cutoff": "letcutoff=value.ceil()",
        "exact membership": "ifvalue.fract()!=0.0",
        "nonfinite failure": "ForecastPostgresEnvironmentQueryError::NonFinite",
        "array bind": "ForecastPostgresBind::Int4Array(hours)",
    }
    # require every positive planning invariant
    for label, obligation in required.items():
        if obligation not in compact:
            raise RuntimeError(f"forecast environment query drifted: {label}")
    forbidden = (
        "SELECT *",
        "ORDER BY",
        "format!(",
        ".sort",
        ".dedup",
        "TcpStream",
        "tokio",
        "sqlx",
        "postgres::",
        "std::process",
        "std::fs",
        "unsafe",
    )
    # reject dynamic SQL, reordering and runtime side effects
    for snippet in forbidden:
        if snippet in text:
            raise RuntimeError(
                f"forecast environment query bypassed boundary: {snippet}"
            )


def verify_port_shape() -> None:
    """Require the compiled shim to match the actual held read requests."""
    port = JOBS / "forecast_schedule_environment_reads.rs"
    compact = "".join(port.read_text(encoding="utf-8").split())
    required = (
        (
            "pubstructScheduleWeatherRowsQuery<'a>{pubterminal_id:&'astr,"
            "pubforecast_hours:&'a[f64],pubfetched_at_gte_seconds:f64,}"
        ),
        (
            "pubstructScheduleWeatherRulesQuery<'a>{pubarrival_id:&'astr,"
            "pubdeparture_id:&'astr,}"
        ),
        (
            "pubstructScheduleTideRowsQuery<'a>{pubterminal_id:&'astr,"
            "pubforecast_hours:&'a[f64],}"
        ),
    )
    # fail when the actual port no longer matches the isolated compile surface
    for obligation in required:
        if obligation not in compact:
            raise RuntimeError("forecast environment read request shape drifted")


def check() -> None:
    """Run format, lint, AST, differential and compiler-mode checks."""
    verify_pins()
    verify_source_shape()
    verify_port_shape()
    query = JOBS / "forecast_postgres_query.rs"
    prepare = JOBS / "forecast_schedule_read_prepare.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    run(RUFF, "check", "--no-cache", Path(__file__))
    run(RUFF, "format", "--no-cache", "--check", Path(__file__))
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS, query)
    run(NODE, "--check", FIXTURE)
    run(NODE, PRETTIER, "--check", FIXTURE)
    expected_protocol = run(NODE, FIXTURE, "--emit").strip()
    # require exactly the three source environment queries
    if len(expected_protocol.splitlines()) != 3:
        raise RuntimeError("forecast environment query protocol count drifted")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-postgres-environment-query-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        debug_binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            "#![forbid(unsafe_code)]\n"
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{prepare}"] pub mod forecast_schedule_read_prepare;\n'
            "    pub mod forecast_schedule_environment_reads {\n"
            "        #[derive(Clone, Copy, Debug, PartialEq)]\n"
            "        pub struct ScheduleWeatherRowsQuery<'a> {\n"
            "            pub terminal_id: &'a str,\n"
            "            pub forecast_hours: &'a [f64],\n"
            "            pub fetched_at_gte_seconds: f64,\n"
            "        }\n"
            "        #[derive(Clone, Copy, Debug, Eq, PartialEq)]\n"
            "        pub struct ScheduleWeatherRulesQuery<'a> {\n"
            "            pub arrival_id: &'a str,\n"
            "            pub departure_id: &'a str,\n"
            "        }\n"
            "        #[derive(Clone, Copy, Debug, PartialEq)]\n"
            "        pub struct ScheduleTideRowsQuery<'a> {\n"
            "            pub terminal_id: &'a str,\n"
            "            pub forecast_hours: &'a [f64],\n"
            "        }\n"
            "    }\n"
            f'    #[path = r"{query}"] pub mod forecast_postgres_query;\n'
            f'    #[path = r"{MODULE}"] pub mod forecast_postgres_environment_query;\n'
            "}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        test_filter = "jobs::forecast_postgres_environment_query::tests::"
        debug_output = run(debug_binary, test_filter)
        optimized_output = run(optimized_binary, test_filter)
        oracle_environment = ENVIRONMENT | {
            "FORECAST_POSTGRES_ENVIRONMENT_QUERY_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_postgres_environment_query::tests::closed_oracle_vectors"
        )
        debug_oracle = run(
            debug_binary,
            oracle_test,
            "--exact",
            "--nocapture",
            environment=oracle_environment,
        )
        optimized_oracle = run(
            optimized_binary,
            oracle_test,
            "--exact",
            "--nocapture",
            environment=oracle_environment,
        )
    debug_count = passed_tests(debug_output)
    optimized_count = passed_tests(optimized_output)
    # lock the complete focused suite in both compiler profiles
    if debug_count != 9 or optimized_count != debug_count:
        raise RuntimeError(
            "forecast environment query test counts changed: "
            f"debug={debug_count}, optimized={optimized_count}"
        )
    # require actual AST and Sequelize parity in both compiler profiles
    if (
        oracle_protocol(debug_oracle) != expected_protocol
        or oracle_protocol(optimized_oracle) != expected_protocol
    ):
        raise RuntimeError(
            "forecast environment PostgreSQL differential mismatch\n"
            f"--- expected ---\n{expected_protocol}\n"
            f"--- debug ---\n{oracle_protocol(debug_oracle)}\n"
            f"--- optimized ---\n{oracle_protocol(optimized_oracle)}"
        )
    verify_pins()
    print(
        "forecast postgres environment query: exact TypeScript AST, model/migration "
        "and inert Sequelize generation matched 3 debug + optimized plans; 9 + 9 "
        "Rust tests passed without database, network, credentials or external state"
    )


# enter read-only isolation before executing any pinned tool or fixture
if __name__ == "__main__":
    verify_pins()
    subprocess.run(
        [
            *ISOLATION,
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
        cwd=ROOT,
        env=os.environ | {"PYTHONDONTWRITEBYTECODE": "1"},
    )
    verify_pins()
