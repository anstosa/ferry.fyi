#!/usr/bin/env python3
"""Verify static forecast PostgreSQL plans against exact isolated source queries."""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = JOBS / "forecast_postgres_query_pins.json"
ORACLE_BEGIN = "forecast postgres query oracle begin"
ORACLE_END = "forecast postgres query oracle end"
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
BASE_ENVIRONMENT = {
    "HOME": "/dev/shm/forecast-postgres-query-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{NODE.parent}:{RUST}:/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
}


# run one pinned process in a new no-network namespace
def run(*command: object, environment: dict[str, str] | None = None) -> str:
    """Run one isolated command and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env=environment or BASE_ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics from the first failed command
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


# hash one exact file without following inferred authorities
def sha256(path: Path) -> str:
    """Return one file SHA-256 digest."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


# resolve only absolute or repository-relative manifest paths
def resolve_pin(name: str) -> Path:
    """Resolve one closed manifest entry."""
    path = Path(name)
    # relative pins are confined to the repository root
    if not path.is_absolute():
        path = ROOT / path
    return path


# fail when any source, model, migration, dependency or tool changed
def verify_pins() -> None:
    """Verify every closed checker input against its manifest digest."""
    pins = json.loads(PINS.read_text(encoding="utf-8"))
    # stop on the first changed or removed input
    for name, expected in pins.items():
        path = resolve_pin(name)
        if not path.is_file():
            raise RuntimeError(f"missing pinned input: {path}")
        actual = sha256(path)
        # changed inputs require an explicit fixture review
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")


# reject dynamic SQL, implicit columns and runtime side effects
def verify_source_shape(source: Path) -> None:
    """Verify the query builder remains static and I/O-free."""
    text = source.read_text(encoding="utf-8")
    forbidden = (
        "SELECT *",
        "format!(",
        ".parse::<",
        "TcpStream",
        "tokio",
        "sqlx",
        "postgres::",
        "std::process",
        "std::fs",
        "unsafe",
    )
    # every forbidden primitive widens the bounded planning layer
    for snippet in forbidden:
        if snippet in text:
            raise RuntimeError(f"forecast query source bypassed boundary: {snippet}")
    required = (
        "pub struct ForecastPostgresQuery",
        "pub enum ForecastPostgresQueryKind",
        "HistoricalCrossings",
        "HistoryCount",
        "HistoryMinimum",
        "HistoryMaximum",
        "DemandEvents",
        "Calibrations",
        "$1::text::int4",
        "$2::text::int4",
        "$3::int4",
        "$1::text",
        "$2::text",
        'ORDER BY \\"ForecastCalibration\\".\\"year\\" DESC',
        "ForecastPostgresQueryError::NonFinite",
        "value.ceil()",
        "value.floor()",
        '\\"createdAt\\"',
        '\\"updatedAt\\"',
    )
    # require the typed API, full source projections and exact casts
    for snippet in required:
        if snippet not in text:
            raise RuntimeError(f"forecast query invariant drifted: {snippet}")


# extract the marker-delimited Rust differential protocol
def extract_rust_protocol(output: str) -> str:
    """Return the Rust oracle body."""
    # missing markers indicate harness drift
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


# return one exact nonzero Rust test count
def passed_tests(output: str, suite: str) -> int:
    """Read one successful Rust test summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an empty filter is not test evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} summary missing or empty:\n{output}")
    return int(match.group(1))


# run static, differential, debug and optimized validation
def main() -> None:
    """Validate the bounded query builder without database or network access."""
    verify_pins()
    source = JOBS / "forecast_postgres_query.rs"
    tests = JOBS / "forecast_postgres_query_tests.rs"
    fixture = JOBS / "forecast_postgres_query_node_fixture.cjs"
    checker = JOBS / "forecast_postgres_query_check.py"
    prepare = JOBS / "forecast_schedule_read_prepare.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    prettier = ROOT / "node_modules/prettier/bin/prettier.cjs"
    verify_source_shape(source)
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    run(RUFF, "check", "--no-cache", checker)
    run(NODE, "--check", fixture)
    run(NODE, prettier, "--check", fixture)
    node_protocol = run(NODE, fixture, "--emit").strip()
    # a partial extraction cannot satisfy the six-port contract
    if len(node_protocol.splitlines()) != 6:
        raise RuntimeError("Sequelize forecast query protocol count drifted")

    # keep generated harnesses and binaries on bounded temporary memory
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-postgres-query-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "forecast_postgres_query_harness.rs"
        debug_binary = scratch / "forecast-postgres-query-debug"
        optimized_binary = scratch / "forecast-postgres-query-optimized"
        harness.write_text(
            "#![forbid(unsafe_code)]\n"
            "pub mod contract {\n"
            f'    #[path = r"{generated}"]\n'
            "    pub mod generated_schedule;\n"
            "    pub use generated_schedule::*;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{prepare}"]\n'
            "    pub mod forecast_schedule_read_prepare;\n"
            f'    #[path = r"{source}"]\n'
            "    pub mod forecast_postgres_query;\n"
            "}\n"
            f'#[path = r"{tests}"]\n'
            "mod tests;\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "forecast-postgres-query.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        oracle_environment = BASE_ENVIRONMENT | {
            "FORECAST_POSTGRES_QUERY_EMIT_ORACLE": "1"
        }
        debug_oracle = run(
            debug_binary,
            "tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment=oracle_environment,
        )
        optimized_oracle = run(
            optimized_binary,
            "tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment=oracle_environment,
        )
        debug_protocol = extract_rust_protocol(debug_oracle)
        optimized_protocol = extract_rust_protocol(optimized_oracle)
        # both compiler modes must match the real AST and query generator
        if debug_protocol != node_protocol or optimized_protocol != node_protocol:
            raise RuntimeError(
                "forecast PostgreSQL query differential mismatch\n"
                f"--- TypeScript/Sequelize ---\n{node_protocol}\n"
                f"--- debug Rust ---\n{debug_protocol}\n"
                f"--- optimized Rust ---\n{optimized_protocol}\n"
            )
        debug_output = run(debug_binary)
        optimized_output = run(optimized_binary)

    counts = (
        passed_tests(debug_output, "debug forecast PostgreSQL query"),
        passed_tests(optimized_output, "optimized forecast PostgreSQL query"),
    )
    # exact counts cover normal plans, extremes, casts and nonfinite failures
    if counts != (9, 9):
        raise RuntimeError(f"forecast PostgreSQL query test counts changed: {counts}")
    verify_pins()
    print(
        "forecast postgres query: exact TypeScript AST, model/migration and inert "
        "Sequelize PostgreSQL generation matched 6 debug + optimized plans; "
        "9 + 9 Rust tests passed (no DB, network, credential or state I/O)"
    )


# execute only through the explicit isolated checker
if __name__ == "__main__":
    main()
