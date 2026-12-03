#!/usr/bin/env python3
"""Verify forecast schedule read preparation against exact TypeScript source."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
ORACLE_BEGIN = "forecast schedule read prepare oracle begin"
ORACLE_END = "forecast schedule read prepare oracle end"
PINNED_FILES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
BASE_ENVIRONMENT = {
    "HOME": "/dev/shm/forecast-schedule-read-prepare-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{NODE.parent}:{RUST}:/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
}


def run(*command: object, environment: dict[str, str] | None = None) -> str:
    """Run one pinned no-network process and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env=environment or BASE_ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics for the first failed command
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def extract_rust_protocol(output: str) -> str:
    """Extract the marker-delimited Rust differential protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def passed_tests(output: str, suite: str) -> int:
    """Return one nonzero exact passing count from Rust output."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an empty or missing test filter is not evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} summary missing or empty:\n{output}")
    return int(match.group(1))


def verify_source_shape(source: Path) -> None:
    """Reject bypasses, forged preparation and sequential history observation."""
    text = source.read_text(encoding="utf-8")
    forbidden = (
        "std::thread",
        "tokio",
        "sqlx",
        "chrono",
        "block_on",
        "sort_by",
        "sort_unstable",
        "observe_historical_crossings",
        "24.0 * 60.0 * 60.0 +",
    )
    # reject the first invented runtime, ordering or authority bypass
    for snippet in forbidden:
        # every forbidden primitive changes the bounded design
        if snippet in text:
            raise RuntimeError(
                f"forecast schedule read source bypassed boundary: {snippet}"
            )
    prepared_body = text.split("pub struct PreparedForecastScheduleRead", 1)[1].split(
        "}\n", 1
    )[0]
    # prepared authority must remain sealed behind immutable accessors
    if "pub terminal:" in prepared_body or "pub route:" in prepared_body:
        raise RuntimeError("prepared forecast schedule read authority became forgeable")
    required = (
        "schedule.boundary_slot_times()",
        ".zip(self.slots.last())",
        ".map(|(first, last)| (first.time, last.time))",
        "minus_local_years(first_slot_time, ESTIMATE_COMPOSITE_YEARS)",
        "plus_local_days(historical.prepared.last_slot_time, 1)",
        "port.start_historical_crossings",
        "port.start_route_history_count",
        "port.start_route_history_minimum",
        "port.start_route_history_maximum",
        ".settle_required_historical_reads(",
        "pub async fn observe_historical_forecast_reads",
        "pub async fn observe_demand_events_read",
        "pub async fn observe_forecast_calibrations_read",
        "impl Future<Output = RequiredHistoricalReadSettlement",
        "nested summary aggregation and outer crossing/summary observation semantics",
        "pub enum RemainingHistoricalReadCustody",
        "PortSettlementHandlers",
        'self.parent_sqlstate.as_deref() == Some("42P01")',
        "ForecastCalibrationReadOrder::YearDescending",
        ".or_insert(calibration)",
    )
    # require every order, custody and fail-closed invariant
    for snippet in required:
        # reject the first missing structural invariant
        if snippet not in text:
            raise RuntimeError(f"forecast schedule read invariant drifted: {snippet}")
    # the three terminal observations remain caller-polled rather than blocking
    if text.count(") -> impl Future") != 3 or text.count(".await") != 3:
        raise RuntimeError("forecast schedule async observation boundary changed")


def main() -> None:
    """Run differential, static and optimized isolated validation."""
    # replaced tools or authorities invalidate local evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop on the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")

    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_schedule_read_prepare.rs"
    tests = jobs / "forecast_schedule_read_prepare_tests.rs"
    oracle = jobs / "forecast_schedule_read_prepare_oracle.cjs"
    checker = jobs / "forecast_schedule_read_prepare_check.py"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    run(RUFF, "check", "--no-cache", checker)
    typescript_protocol = run(NODE, oracle, "--emit").strip()
    # exact closed fixture count guards against a partial source extraction
    if len(typescript_protocol.splitlines()) != 10:
        raise RuntimeError("TypeScript forecast schedule read protocol count drifted")

    # keep generated harnesses, metadata and binaries on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-schedule-read-prepare-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "forecast_schedule_read_prepare_harness.rs"
        debug_binary = scratch / "forecast-schedule-read-prepare-debug"
        optimized_binary = scratch / "forecast-schedule-read-prepare-optimized"
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"]\n'
            "    pub mod generated_schedule;\n"
            "    pub use generated_schedule::*;\n"
            "}\n"
            f'#[path = r"{source}"]\n'
            "pub mod forecast_schedule_read_prepare;\n"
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
            scratch / "forecast-schedule-read-prepare.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        rust_environment = BASE_ENVIRONMENT | {
            "FORECAST_SCHEDULE_READ_PREPARE_EMIT_ORACLE": "1"
        }
        debug_oracle = run(
            debug_binary,
            "tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment=rust_environment,
        )
        optimized_oracle = run(
            optimized_binary,
            "tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment=rust_environment,
        )
        debug_protocol = extract_rust_protocol(debug_oracle)
        optimized_protocol = extract_rust_protocol(optimized_oracle)
        # both compiler modes must match the extracted TypeScript protocol
        if (
            debug_protocol != typescript_protocol
            or optimized_protocol != typescript_protocol
        ):
            raise RuntimeError(
                "forecast schedule read differential mismatch\n"
                f"--- TypeScript ---\n{typescript_protocol}\n"
                f"--- debug Rust ---\n{debug_protocol}\n"
                f"--- optimized Rust ---\n{optimized_protocol}\n"
            )
        debug_output = run(debug_binary)
        optimized_output = run(optimized_binary)

    counts = (
        passed_tests(debug_output, "debug forecast schedule read"),
        passed_tests(optimized_output, "optimized forecast schedule read"),
    )
    # exact counts cover preparation, fail-fast custody and optional reads
    if counts != (11, 11):
        raise RuntimeError(f"forecast schedule read test counts changed: {counts}")
    print(
        "forecast schedule read prepare: exact TypeScript AST boundaries and 10 "
        "differential cases, plus 11 debug + 11 optimized Rust tests passed "
        "(no runtime, DB, provider, network, credential or state I/O)"
    )


# execute only through the explicit isolated checker
if __name__ == "__main__":
    main()
