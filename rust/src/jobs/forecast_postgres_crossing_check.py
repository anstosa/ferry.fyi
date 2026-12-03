#!/usr/bin/env python3
"""Verify typed PostgreSQL crossing projection against actual source and migrations."""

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
MODULE = JOBS / "forecast_postgres_crossing.rs"
TESTS = JOBS / "forecast_postgres_crossing_tests.rs"
FIXTURE = JOBS / "forecast_postgres_crossing_node_fixture.cjs"
PINS = JOBS / "forecast_postgres_crossing_pins.json"
PINS_SHA256 = "99e1801eca4471db459f2e742f7227c156b49b75b129aaa753b0a09134700d17"
BEGIN = "forecast postgres crossing oracle begin\n"
END = "\nforecast postgres crossing oracle end"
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
        raise RuntimeError("forecast postgres crossing pin manifest drifted")
    expected = json.loads(PINS.read_text(encoding="utf-8"))
    # validate every frozen input before executing a tool or fixture
    for name, expected_digest in expected.items():
        path = Path(name) if name.startswith("/") else ROOT / name
        if digest(path) != expected_digest:
            raise RuntimeError(f"forecast postgres crossing input drifted: {name}")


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
        raise RuntimeError(f"forecast postgres crossing summary missing:\n{output}")
    return int(match.group(1))


def oracle_protocol(output: str) -> str:
    """Extract the exact marker-delimited Rust projection protocol."""
    # reject quiet, renamed or multiply unrelated protocol output
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(f"forecast postgres crossing markers missing:\n{output}")
    return output.split(BEGIN, 1)[1].split(END, 1)[0].strip()


def verify_source_shape() -> None:
    """Require raw custody, fail-closed null checks and stable batch order."""
    compact = "".join(MODULE.read_text(encoding="utf-8").split())
    obligations = {
        "int4 database row": "pubarrival_id:Option<i32>",
        "nonnull audit id": "pubid:i32",
        "typed arrival null": "field:ForecastPostgresCrossingField::ArrivalId",
        "typed departure null": "field:ForecastPostgresCrossingField::DepartureId",
        "typed time null": "field:ForecastPostgresCrossingField::DepartureTime",
        "raw route int4": "arrival_id:ForecastWorkerRawRouteId::Int4(arrival_id)",
        "numeric audit id": "audit_id:ForecastHistoricalAuditId::Number(f64::from(row.id))",
        "raw nullable capacity": "drive_up_capacity:row.drive_up_capacity.map(f64::from)",
        "canonical null arithmetic": "drive_up_capacity:row.drive_up_capacity.map_or(0.0,f64::from)",
        "nullable boolean truthiness": "has_drive_up:row.has_drive_up.unwrap_or(false)",
        "present nullable report": "capacity_report_updated_at:Some(row.capacity_report_updated_at.map(f64::from))",
        "present nullable vessel": "vessel_id:Some(row.vessel_id)",
        "private report field": "capacity_reporting_started_at:row.capacity_reporting_started_at.map(f64::from)",
        "stable source iteration": "for(occurrence_index,row)inrows.into_iter().enumerate()",
        "no sorting": ".sort",
        "no deduplication": ".dedup",
    }
    # pin every positive implementation obligation
    for label, obligation in tuple(obligations.items())[:-2]:
        if obligation not in compact:
            raise RuntimeError(f"forecast postgres crossing drifted: {label}")
    # forbid occurrence mutation after retrieval
    for label, forbidden in tuple(obligations.items())[-2:]:
        if forbidden in compact:
            raise RuntimeError(f"forecast postgres crossing drifted: {label}")


def check() -> None:
    """Run source, formatting, lint, fixture, Clippy and compiler-mode checks."""
    verify_pins()
    verify_source_shape()
    run(RUFF, "check", "--no-cache", Path(__file__))
    run(RUFF, "format", "--no-cache", "--check", Path(__file__))
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    run(NODE, "--check", FIXTURE)
    run(NODE, PRETTIER, "--check", FIXTURE)
    expected_protocol = run(NODE, FIXTURE).strip()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-postgres-crossing-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        debug_binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        generated = ROOT / "rust/src/contract/generated_schedule.rs"
        live_crossing = JOBS / "forecast_live_crossing.rs"
        worker_input = JOBS / "forecast_worker_input.rs"
        statistics = JOBS / "forecast_historical_capacity_statistics.rs"
        weight = JOBS / "forecast_historical_sample_weight.rs"
        preparation = JOBS / "forecast_historical_sample_preparation.rs"
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{live_crossing}"] pub mod forecast_live_crossing;\n'
            f'    #[path = r"{worker_input}"] pub mod forecast_worker_input;\n'
            f'    #[path = r"{statistics}"] pub mod forecast_historical_capacity_statistics;\n'
            f'    #[path = r"{weight}"] pub mod forecast_historical_sample_weight;\n'
            f'    #[path = r"{preparation}"] pub mod forecast_historical_sample_preparation;\n'
            f'    #[path = r"{MODULE}"] pub mod forecast_postgres_crossing;\n'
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
        test_filter = "jobs::forecast_postgres_crossing::tests::"
        debug_output = run(debug_binary, test_filter)
        optimized_output = run(optimized_binary, test_filter)
        oracle_environment = ENVIRONMENT | {
            "FORECAST_POSTGRES_CROSSING_EMIT_ORACLE": "1"
        }
        oracle_test = "jobs::forecast_postgres_crossing::tests::closed_source_protocol"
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
    if debug_count != 6 or optimized_count != debug_count:
        raise RuntimeError(
            "forecast postgres crossing test counts changed: "
            f"debug={debug_count}, optimized={optimized_count}"
        )
    # require actual-source JavaScript parity in both compiler profiles
    if (
        oracle_protocol(debug_oracle) != expected_protocol
        or oracle_protocol(optimized_oracle) != expected_protocol
    ):
        raise RuntimeError(
            "forecast postgres crossing source protocol mismatch\n"
            f"--- expected ---\n{expected_protocol}\n"
            f"--- debug ---\n{oracle_protocol(debug_oracle)}\n"
            f"--- optimized ---\n{oracle_protocol(optimized_oracle)}"
        )
    print(
        "forecast postgres crossing: 6+6 Rust tests and 2 actual "
        "TypeScript/model/migration vectors passed without database, network or secrets"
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
