#!/usr/bin/env python3
"""Compare exact TypeScript historical candidates with isolated Rust."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical candidates oracle begin"
ORACLE_END = "forecast historical candidates oracle end"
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
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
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
    "HOME": "/tmp/forecast-historical-candidates-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{NODE.parent}:{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "America/Los_Angeles",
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
    """Reject timezone guesses, holiday rebinding and full-history query scans."""
    text = source.read_text(encoding="utf-8")
    # runtime algorithms must receive rather than invent local-zone behavior
    for forbidden in (
        "America/Los_Angeles",
        "Pacific/",
        "chrono",
        "time::",
        "date_from_epoch_day",
    ):
        # reject the first local timezone implementation leak
        if forbidden in text:
            raise RuntimeError(
                f"historical candidate source guessed timezone behavior: {forbidden}"
            )
    function_start = text.index("pub fn get_comparable_crossings_from_candidates")
    function_end = text.index("/// project seconds", function_start)
    comparable = text[function_start:function_end]
    # query-time work must stay on at most five indexed hour lists
    for forbidden in (
        "candidates.entries.iter",
        ".filter(",
        "0..candidates.entries.len",
    ):
        # reject the first complete-history query scan
        if forbidden in comparable:
            raise RuntimeError(f"comparable query rescans history: {forbidden}")
    required = [
        "holidays: &'h BTreeSet<ForecastLocalDate>",
        "projection.identity() != candidates.projection_identity",
        "epoch_seconds * 1_000.0",
        "projection.shift_local_days(instant.epoch_millis, offset)",
        "hours.iter_mut().enumerate().take(bucket_count)",
    ]
    # require every held-identity and indexed-query boundary
    for snippet in required:
        # reject the first missing structural invariant
        if snippet not in text:
            raise RuntimeError(f"historical candidate invariant drifted: {snippet}")


def main() -> None:
    """Run exact-source differential, static analysis and optimized regressions."""
    # replaced tools or authorities invalidate local evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as source:
            actual = hashlib.file_digest(source, "sha256").hexdigest()
        # stop on the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")

    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_candidates.rs"
    tests = jobs / "forecast_historical_candidates_tests.rs"
    oracle = jobs / "forecast_historical_candidates_oracle.cjs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    typescript_protocol = run(NODE, oracle, "--emit").strip()
    # the closed matrix has one candidate line, eleven targets and two invalid-now lines
    if len(typescript_protocol.splitlines()) != 14:
        raise RuntimeError("TypeScript historical candidate protocol count drifted")

    # keep generated harnesses, metadata and binaries on bounded tmpfs
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-candidates-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "forecast_historical_candidates_harness.rs"
        debug_binary = scratch / "forecast-historical-candidates-debug"
        optimized_binary = scratch / "forecast-historical-candidates-optimized"
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"]\n'
            "    pub mod generated_schedule;\n"
            "    pub use generated_schedule::*;\n"
            "}\n"
            f'#[path = r"{source}"]\n'
            "pub mod forecast_historical_candidates;\n"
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
            scratch / "forecast-historical-candidates.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        rust_environment = BASE_ENVIRONMENT | {
            "FORECAST_HISTORICAL_CANDIDATES_EMIT_ORACLE": "1"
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
        # both compiler modes must match the same actual TypeScript protocol
        if (
            debug_protocol != typescript_protocol
            or optimized_protocol != typescript_protocol
        ):
            raise RuntimeError(
                "forecast historical candidate differential mismatch\n"
                f"--- TypeScript ---\n{typescript_protocol}\n"
                f"--- debug Rust ---\n{debug_protocol}\n"
                f"--- optimized Rust ---\n{optimized_protocol}\n"
            )
        debug_output = run(debug_binary)
        optimized_output = run(optimized_binary)

    counts = (
        passed_tests(debug_output, "debug historical candidates"),
        passed_tests(optimized_output, "optimized historical candidates"),
    )
    # exact counts include differential, rounding, zone-shift and index safety cases
    if counts != (8, 8):
        raise RuntimeError(f"historical candidate test counts changed: {counts}")
    print(
        "forecast historical candidates: 14 exact TypeScript differential cases and "
        "8 debug + 8 optimized Rust tests passed (stable five-bucket merge; no DB, "
        "provider, calendar service, network, credential or runtime I/O)"
    )


# execute only through the explicit isolated checker
if __name__ == "__main__":
    main()
