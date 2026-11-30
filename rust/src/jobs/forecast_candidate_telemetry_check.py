#!/usr/bin/env python3
"""Verify held aggregate candidate telemetry against the original TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = JOBS / "forecast_candidate_telemetry.rs"
TESTS = JOBS / "forecast_candidate_telemetry_tests.rs"
FIXTURE = JOBS / "forecast_candidate_telemetry_node_fixture.cjs"
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
ORACLE_BEGIN = "forecast candidate telemetry oracle begin"
ORACLE_END = "forecast candidate telemetry oracle end"
MODULES = (
    "forecast_coherence",
    "forecast_demand_shock_adjustment",
    "forecast_demand_shock_cohorts",
    "forecast_demand_shock_history",
    "forecast_demand_shock_signal",
    "forecast_historical_candidate_composition",
    "forecast_historical_capacity_statistics",
    "forecast_historical_numeric_pipeline",
    "forecast_peak_calibration",
    "forecast_slot_finalization",
    "forecast_candidate_telemetry",
)
PINNED = {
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
    GENERATED: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    JOBS
    / "forecast_coherence.rs": "c6eb2bf2ffa17e7949ff1a2f9948e1e868460049ffa9e5986b6b471ae22120b8",
    JOBS
    / "forecast_demand_shock_adjustment.rs": "99bf82b9a6a84e864e08f26d2851c03bbfd35f1770fa333266f741330e5f0020",
    JOBS
    / "forecast_demand_shock_cohorts.rs": "c702c5e4cfae1ccd12546cc3d8f020b65e0c9e47f0d9b4e6424167baefdaa51f",
    JOBS
    / "forecast_demand_shock_history.rs": "77119893b0ac43d06b6c7271323be6e89a8aa2100792b9d007dba9250dfbbb32",
    JOBS
    / "forecast_demand_shock_signal.rs": "ac86ff87112e7d362ff86ab766087f72e59fe80532b966d9f7bc29ad87f030fb",
    JOBS
    / "forecast_historical_candidate_composition.rs": "3d3a795ab7d81ada71b47044881004e34933a1136ed9ed4f6b6c127c402a3a35",
    JOBS
    / "forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    JOBS
    / "forecast_historical_numeric_pipeline.rs": "d3b0c5a7d1c4f5ea18dcc0c7adb9e81c54a67358d27f30be5d6d68add6eaffa3",
    JOBS
    / "forecast_peak_calibration.rs": "70603a6ba5b2c78663f2ecc432cd83686473913c3e51b965dc1d56b6df28effa",
    JOBS
    / "forecast_slot_finalization.rs": "3b763599d1dd9ff91e535b5a3bca2e8c4a975c74cac9562c9a71757b406c6e72",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    MODULE: "4b2b53032d61c3f264a2b7c44e44ea4cd2c134b45d100a8a4f9a79cf1aea7c6f",
    TESTS: "7ee622b1a772d61142c1fc4d5ab69c8e99bd0f2091f0849b6fdb2b883695cd92",
    FIXTURE: "fc623bd45aa7c86fa755608e94a4d1949f6ffffcdd0976d8419cb675468d3bda",
}
ISOLATION = [
    "/usr/bin/bwrap",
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
]


def digest(path: Path) -> str:
    """Return one exact validation input identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Fail closed before and after executing validation."""
    # every dependency and owned source must retain its reviewed identity
    for path, expected in PINNED.items():
        actual = digest(path)
        if actual != expected:
            raise RuntimeError(f"validation input drifted: {path}: {actual}")


def run(*command: object, environment: dict[str, str]) -> str:
    """Run one command with complete captured failure diagnostics."""
    arguments = [str(value) for value in command]
    result = subprocess.run(
        arguments,
        cwd=ROOT,
        env=environment,
        check=False,
        capture_output=True,
        text=True,
    )
    # one failed child invalidates the complete proof
    if result.returncode != 0:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"
        )
    return result.stdout


def protocol(output: str) -> str:
    """Extract exact marker-delimited Rust differential bytes."""
    # missing or repeated markers cannot prove the requested test executed once
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"telemetry oracle markers invalid:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def passed(output: str, suite: str) -> None:
    """Require exactly one passing selected test and no ignored failures."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # the exact filter must select one and only one owned test
    if match is None or int(match.group(1)) != 1:
        raise RuntimeError(f"{suite} selected-test summary missing:\n{output}")


def write_crate(path: Path) -> None:
    """Compile the owned module under actual generated and job ancestry."""
    modules = "\n".join(
        f'#[path = "{JOBS / (name + ".rs")}"] pub mod {name};' for name in MODULES
    )
    path.write_text(
        "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
        f'#[path = "{GENERATED}"] mod generated;\n'
        "mod contract { pub use crate::generated::*; }\n"
        f"mod jobs {{ {modules} }}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def verify_source_shape() -> None:
    """Reject counter narrowing, provider work, or approximate numeric behavior."""
    source = "".join(MODULE.read_text(encoding="utf-8").split())
    required = {
        "canonical history": "Option<&ForecastHistoricalCandidateEstimate>",
        "canonical result": "&FinalizedForecastSlot<CrossingEstimate>",
        "recent presence": "ifletSome(recent_regime)=adjustment.and_then(",
        "same-day presence": "ifletSome(same_day)=adjustment.and_then(",
        "strict adjustment": ".filter(|value|value.occupied_share_delta!=0.0)",
        "absolute spaces": "(adjustment.occupied_share_delta*total_capacity).abs()",
        "max semantics": "javascript_math_max(telemetry.max_absolute_spaces,absolute_spaces)",
        "epsilon cap": "component_total.abs()>MAX_COMBINED_DELTA+f64::EPSILON",
        "before bin": "probability_before[get_probability_bin(result.pre_coherence_probability)]",
        "nullish after": "result.estimate.full_probability.unwrap_or(0.0)",
    }
    # every anchor protects an observable original telemetry branch
    for label, snippet in required.items():
        if snippet not in source:
            raise RuntimeError(f"candidate telemetry shape drifted: {label}")
    forbidden = ("std::net", "std::process", "unsafe", "tokio", "usize;4", "saturating")
    # this pure aggregate slice cannot own runtime effects or integer counter semantics
    for snippet in forbidden:
        if snippet in source:
            raise RuntimeError(f"candidate telemetry widened scope: {snippet}")


def check() -> None:
    """Run differential, focused tests and static checks on private tmpfs."""
    verify_pins()
    verify_source_shape()
    with tempfile.TemporaryDirectory(
        prefix="forecast-telemetry-", dir="/dev/shm"
    ) as scratch:
        folder = Path(scratch)
        environment = {
            "FORECAST_CANDIDATE_TELEMETRY_EMIT_ORACLE": "1",
            "HOME": str(folder),
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "PATH": f"{NODE.parent}:{RUST}:/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TMPDIR": str(folder),
            "TZ": "UTC",
        }
        crate = folder / "candidate_telemetry.rs"
        binary = folder / "candidate_telemetry"
        write_crate(crate)
        expected = run(NODE, FIXTURE, environment=environment).strip()
        if len(expected.splitlines()) != 10:
            raise RuntimeError(f"actual TypeScript corpus changed:\n{expected}")
        run(NODE, "--check", FIXTURE, environment=environment)
        run(
            NODE,
            ROOT / "node_modules/prettier/bin/prettier.cjs",
            "--check",
            FIXTURE,
            environment=environment,
        )
        run(
            RUST / "rustfmt",
            "--edition",
            "2024",
            "--check",
            MODULE,
            TESTS,
            environment=environment,
        )
        run(RUFF, "check", "--no-cache", __file__, environment=environment)
        run(RUFF, "format", "--no-cache", "--check", __file__, environment=environment)
        # validate ordinary and test ancestry without executing accepted dependency tests
        for flags in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                crate,
                "-Dwarnings",
                "--emit=metadata",
                "-o",
                binary,
                environment=environment,
            )
        # debug and optimized builds must emit the exact TypeScript bytes
        for level in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                binary,
                environment=environment,
            )
            differential = run(
                binary,
                "--exact",
                "jobs::forecast_candidate_telemetry::tests::candidate_telemetry_differential",
                "--nocapture",
                "--test-threads=1",
                environment=environment,
            )
            passed(differential, f"optimized={level} differential")
            if protocol(differential) != expected:
                raise RuntimeError(
                    f"optimized={level} telemetry differs from TypeScript"
                )
            accumulation = run(
                binary,
                "--exact",
                "jobs::forecast_candidate_telemetry::tests::telemetry_accumulates_without_resetting_unowned_counts",
                "--test-threads=1",
                environment=environment,
            )
            passed(accumulation, f"optimized={level} accumulation")
    verify_pins()
    print(
        "forecast candidate telemetry: 10 exact TypeScript cases and 2+2 focused "
        "Rust tests passed; actual ancestry, Clippy, rustfmt, Ruff, Node and Prettier passed"
    )


if __name__ == "__main__":
    # enter a read-only root and no-network child before creating scratch artifacts
    subprocess.run(
        [
            *ISOLATION,
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "PYTHONDONTWRITEBYTECODE=1",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys;runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
