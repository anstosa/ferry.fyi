#!/usr/bin/env python3
"""Compare isolated Rust demand-shock history with actual TypeScript and Luxon."""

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
ORACLE_BEGIN = "forecast demand shock history oracle begin"
ORACLE_END = "forecast demand shock history oracle end"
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
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    ROOT
    / "server/lib/forecastDemandShock.ts": "a7d89d65abf2630ed5c348b07a684f023fc2aae94c4365f042b34c72ee77599f",
    ROOT
    / "server/lib/forecastDaypart.ts": "70e7a1e9a6ac5ade6f92baf91fa31496a694c15db0ce4581dc291924212f1aca",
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
    "HOME": "/dev/shm/forecast-demand-shock-history-home",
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
    # missing markers indicate harness drift rather than a semantic mismatch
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
    """Reject timezone guesses, strict-ID imports and reordered comparable rows."""
    text = source.read_text(encoding="utf-8")
    forbidden = (
        "isDemandShockEligible",
        "sort_unstable",
        "total_cmp",
        "chrono::",
        "use chrono",
        "America/Los_Angeles",
        "REFERENCE_HALF_LIFE",
        "REGIME",
        "Signal",
    )
    # reject the first scope or parity bypass
    for snippet in forbidden:
        # every forbidden primitive changes the isolated index contract
        if snippet in text:
            raise RuntimeError(
                f"demand-shock history source bypassed boundary: {snippet}"
            )
    required = (
        "Self::Int4(value)",
        "get_adjusted_departure_time(crossing)",
        "rows.sort_by",
        "direction_key_for_crossing(row.crossing)",
        "direction_bucket_key_for_crossing",
        "as_of - FINALIZATION_LAG_SECONDS",
        "crossing.departure_time != target.departure_time",
        "!crossing.is_cancelled",
        "crossing.total_capacity > 0.0",
        "for offset in -2..=2",
        "anchor_time: f64",
        "project_bucket(anchor_time",
        "anchor_bucket.hour.wrapping_offset(offset)",
        "for &row_index in range",
        "if end_index <= start_index",
        "DemandShockHistoryError::NaNAdjustedDepartureTime",
        "DemandShockHistoryError::ProjectionIdentityMismatch",
    )
    # require every order, filtering and authority invariant
    for snippet in required:
        # reject the first missing structural invariant
        if snippet not in text:
            raise RuntimeError(f"demand-shock history invariant drifted: {snippet}")
    comparable = text.split("pub fn get_comparable_demand_rows", 1)[1].split(
        "/// project one source timestamp", 1
    )[0]
    # comparable offsets concatenate bucket ranges and never globally sort them
    if ".sort" in comparable:
        raise RuntimeError("comparable demand rows introduced a global merge or sort")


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
    source = jobs / "forecast_demand_shock_history.rs"
    tests = jobs / "forecast_demand_shock_history_tests.rs"
    oracle = jobs / "forecast_demand_shock_history_oracle.cjs"
    checker = jobs / "forecast_demand_shock_history_check.py"
    verify_source_shape(source)
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    run(RUFF, "check", "--no-cache", checker)
    typescript_protocol = run(NODE, oracle, "--emit").strip()
    # exact closed fixture count guards against a partial source extraction
    if len(typescript_protocol.splitlines()) != 19:
        raise RuntimeError("TypeScript demand-shock history protocol count drifted")

    # keep harnesses, compiler metadata and binaries on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-demand-shock-history-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "forecast_demand_shock_history_harness.rs"
        debug_binary = scratch / "forecast-demand-shock-history-debug"
        optimized_binary = scratch / "forecast-demand-shock-history-optimized"
        harness.write_text(
            f'#[path = r"{source}"]\n'
            "pub mod forecast_demand_shock_history;\n"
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
            scratch / "forecast-demand-shock-history.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        rust_environment = BASE_ENVIRONMENT | {
            "FORECAST_DEMAND_SHOCK_HISTORY_EMIT_ORACLE": "1"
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
        # both compiler modes must match the extracted TypeScript and Luxon protocol
        if (
            debug_protocol != typescript_protocol
            or optimized_protocol != typescript_protocol
        ):
            raise RuntimeError(
                "forecast demand-shock history differential mismatch\n"
                f"--- TypeScript ---\n{typescript_protocol}\n"
                f"--- debug Rust ---\n{debug_protocol}\n"
                f"--- optimized Rust ---\n{optimized_protocol}\n"
            )
        debug_output = run(debug_binary)
        optimized_output = run(optimized_binary)

    counts = (
        passed_tests(debug_output, "debug demand-shock history"),
        passed_tests(optimized_output, "optimized demand-shock history"),
    )
    # exact counts cover Pacific boundaries, fold, ranges, IDs and NaN admission
    if counts != (10, 10):
        raise RuntimeError(f"demand-shock history test counts changed: {counts}")
    print(
        "forecast demand-shock history: exact TypeScript/Luxon AST boundaries and "
        "19 differential cases, plus 10 debug + 10 optimized Rust tests passed "
        "(no runtime, DB, provider, network, credential or state I/O)"
    )


# execute only through the explicit isolated checker
if __name__ == "__main__":
    main()
