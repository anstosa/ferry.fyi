#!/usr/bin/env python3
"""Compare exact TypeScript historical capacity statistics with isolated Rust."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical capacity oracle begin"
ORACLE_END = "forecast historical capacity oracle end"
PINNED_FILES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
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
    "HOME": "/tmp/forecast-historical-capacity-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{NODE.parent}:{RUST}:/usr/bin:/bin",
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
    """Extract the marker-delimited Rust fixture protocol."""
    # missing markers indicate harness drift rather than a semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def passed_tests(output: str, suite: str) -> int:
    """Return one nonzero exact passing count from Rust output."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an empty or missing filter is not evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} summary missing or empty:\n{output}")
    return int(match.group(1))


def verify_source_shape(source: Path) -> None:
    """Reject invented NaN ordering and reordered numeric accumulation."""
    text = source.read_text(encoding="utf-8")
    forbidden = (
        "total_cmp",
        "sort_unstable",
        "filter_map",
        "is_finite()) {\n        return Err",
    )
    # reject the first invented ordering or dropped numeric occurrence
    for snippet in forbidden:
        # every forbidden primitive changes the source numeric domain
        if snippet in text:
            raise RuntimeError(
                f"historical capacity source changed numeric semantics: {snippet}"
            )
    required = (
        "WeightedQuantileError::NaNValue",
        "values.iter().position(|entry| entry.value.is_nan())",
        "sorted_values.sort_by",
        "for value in values",
        "for value in &sorted_values",
        "if js_truthy_number(total_weight)",
        "ForecastRouteClass::Reservation",
    )
    # require every domain, order and threshold boundary
    for snippet in required:
        # reject the first missing structural invariant
        if snippet not in text:
            raise RuntimeError(f"historical capacity invariant drifted: {snippet}")


def main() -> None:
    """Run differential, static analysis and optimized isolated regressions."""
    # replaced tools or authorities invalidate local evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop on the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")

    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_capacity_statistics.rs"
    tests = jobs / "forecast_historical_capacity_statistics_tests.rs"
    oracle = jobs / "forecast_historical_capacity_statistics_oracle.cjs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    typescript_lines = run(NODE, oracle, "--emit").strip().splitlines()
    supported_lines = [
        line for line in typescript_lines if line.startswith("supported/")
    ]
    source_only_lines = [
        line for line in typescript_lines if line.startswith("source-only/")
    ]
    # retain 31 portable cases and one explicit NaN source observation
    if len(supported_lines) != 31 or source_only_lines != [
        "source-only/quantile/nan-value=nan"
    ]:
        raise RuntimeError("TypeScript historical capacity protocol count drifted")
    typescript_protocol = "\n".join(supported_lines)

    # keep generated harnesses, metadata and binaries on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-capacity-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "forecast_historical_capacity_harness.rs"
        debug_binary = scratch / "forecast-historical-capacity-debug"
        optimized_binary = scratch / "forecast-historical-capacity-optimized"
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"]\n'
            "    pub mod generated_schedule;\n"
            "    pub use generated_schedule::*;\n"
            "}\n"
            f'#[path = r"{source}"]\n'
            "pub mod forecast_historical_capacity_statistics;\n"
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
            scratch / "forecast-historical-capacity.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        rust_environment = BASE_ENVIRONMENT | {
            "FORECAST_HISTORICAL_CAPACITY_EMIT_ORACLE": "1"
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
        # both compiler modes must match the portable exact TypeScript protocol
        if (
            debug_protocol != typescript_protocol
            or optimized_protocol != typescript_protocol
        ):
            raise RuntimeError(
                "forecast historical capacity differential mismatch\n"
                f"--- TypeScript ---\n{typescript_protocol}\n"
                f"--- debug Rust ---\n{debug_protocol}\n"
                f"--- optimized Rust ---\n{optimized_protocol}\n"
            )
        debug_output = run(debug_binary)
        optimized_output = run(optimized_binary)

    counts = (
        passed_tests(debug_output, "debug historical capacity"),
        passed_tests(optimized_output, "optimized historical capacity"),
    )
    # exact counts cover normalization, order, thresholds and unsupported NaN sorting
    if counts != (8, 8):
        raise RuntimeError(f"historical capacity test counts changed: {counts}")
    print(
        "forecast historical capacity: 31 exact TypeScript differential cases, "
        "1 explicit source-only NaN sort observation and 8 debug + 8 optimized Rust "
        "tests passed (no runtime, DB, provider, network, credential or state I/O)"
    )


# execute only through the explicit isolated checker
if __name__ == "__main__":
    main()
