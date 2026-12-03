#!/usr/bin/env python3
"""Verify scheduled historical preparation and asynchronous slot composition."""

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
    ROOT
    / "server/lib/forecastDemandShock.ts": "a7d89d65abf2630ed5c348b07a684f023fc2aae94c4365f042b34c72ee77599f",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    JOBS
    / "forecast_worker_input.rs": "0c9a29091d717cc14eaa65feacc33f0c991141917e5a1e0fe55e31d3a685bab3",
    JOBS
    / "forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    JOBS
    / "forecast_historical_sample_weight.rs": "f263f0f193f4f43d29755ca787a68aea18541ec0f1a6eeab6e897b8124462a9f",
    JOBS
    / "forecast_historical_sample_preparation.rs": "5cc7f298ea86819dd4a559281fdeab552542c69e179f0c529cfc93833678ebc9",
    JOBS
    / "forecast_peak_calibration.rs": "70603a6ba5b2c78663f2ecc432cd83686473913c3e51b965dc1d56b6df28effa",
    JOBS
    / "forecast_historical_numeric_pipeline.rs": "d3b0c5a7d1c4f5ea18dcc0c7adb9e81c54a67358d27f30be5d6d68add6eaffa3",
    JOBS
    / "forecast_demand_shock_history.rs": "77119893b0ac43d06b6c7271323be6e89a8aa2100792b9d007dba9250dfbbb32",
    JOBS
    / "forecast_demand_shock_signal.rs": "ac86ff87112e7d362ff86ab766087f72e59fe80532b966d9f7bc29ad87f030fb",
    JOBS
    / "forecast_demand_shock_cohorts.rs": "c702c5e4cfae1ccd12546cc3d8f020b65e0c9e47f0d9b4e6424167baefdaa51f",
    JOBS
    / "forecast_demand_shock_adjustment.rs": "99bf82b9a6a84e864e08f26d2851c03bbfd35f1770fa333266f741330e5f0020",
    JOBS
    / "forecast_historical_candidate_composition.rs": "3d3a795ab7d81ada71b47044881004e34933a1136ed9ed4f6b6c127c402a3a35",
    JOBS
    / "forecast_historical_factors.rs": "423f0ed289b1dea4ab78164ae981343bd1ed4a06d7a35e59987c8f33907b7b5e",
    JOBS
    / "forecast_historical_scheduled_pair.rs": "b5845c2b9ed4968b9e8c544575023cdd9aba69b57bd33510a2628801fd7601b0",
    JOBS
    / "forecast_schedule_slot_mode.rs": "385bc89eac12729fc02d9dddb086151feb591b5c472b84a0fc1b370602c0d5d4",
    JOBS
    / "forecast_schedule_slot_mode_node_fixture.cjs": "12a00c344a4b940d9ade39d2b8bb1905a0341b739746083d24902c31dfbc73c1",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
}
ISOLATION = [
    "/usr/bin/timeout",
    "30s",
    "/usr/bin/setpriv",
    "--no-new-privs",
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]


def environment(scratch: Path) -> dict[str, str]:
    """Return a minimal secret-free process environment."""
    home = scratch / "home"
    cache = scratch / "cache"
    home.mkdir()
    cache.mkdir()
    return {
        "HOME": str(home),
        "LC_ALL": "C",
        "NODE_DISABLE_COMPILE_CACHE": "1",
        "NODE_PATH": str(ROOT / "node_modules"),
        "PATH": f"{NODE.parent}:{RUST}:/usr/bin:/bin",
        "PYTHONDONTWRITEBYTECODE": "1",
        "TMPDIR": str(scratch),
        "TZ": "UTC",
        "XDG_CACHE_HOME": str(cache),
    }


def digest(path: Path) -> str:
    """Return one validation input's SHA-256 digest."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def run(*command: object, env: dict[str, str]) -> str:
    """Run one local no-network command and return standard output."""
    arguments = [str(value) for value in command]
    result = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
    )
    # keep complete diagnostics for the first failed proof
    if result.returncode != 0:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{result.stdout}\n"
            f"--- stderr ---\n{result.stderr}"
        )
    return result.stdout


def passed(output: str, suite: str) -> int:
    """Return one nonzero passing Rust test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an absent or empty result cannot prove the focused suite
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} test summary missing:\n{output}")
    return int(match.group(1))


def verify_source_shape(source: Path) -> None:
    """Require ordered preparation, lazy candidate and exact telemetry custody."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    required = {
        "prepare before mode": "lethistorical=prepare_historical_scheduled_pair(",
        "history failure": ".map_err(ForecastScheduleHistoricalSlotError::HistoricalPreparation)?;",
        "empty histories": "None=>(None,None),",
        "baseline history": "historical:baseline_historical",
        "lazy request": "request:Some(CandidateRequest{continuation,history:candidate_history,})",
        "candidate only in adapter": "Some(continuation)=>Some(continuation.estimate(request.history,self.calendar,self.pow2).map_err(widen_candidate_error)",
        "typed weight error": "ForecastHistoricalScheduledPairError<C::Error,Q::Error>",
        "candidate evidence": "self.evidence.set(Some(historical))",
        "telemetry evidence": "record_candidate(historical.as_ref(),candidate)",
        "accepted mode": "run_forecast_schedule_slot_mode(",
        "typed baseline": "ForecastScheduleHistoricalSlotError::Baseline(error)",
        "typed candidate": "ForecastScheduleHistoricalSlotError::Candidate(error)",
        "typed state": "ForecastScheduleHistoricalSlotError::State(",
        "typed telemetry": "ForecastScheduleHistoricalSlotError::CandidateTelemetry(error)",
    }
    # every anchor protects an externally relevant composition boundary
    for label, snippet in required.items():
        if snippet not in compact:
            raise RuntimeError(f"historical slot composition drifted: {label}")
    preparation = compact.index("lethistorical=prepare_historical_scheduled_pair(")
    baseline_adapter = compact.index("letmutbaseline_adapter=BaselineAdapter{")
    mode = compact.index("run_forecast_schedule_slot_mode(")
    # history must settle before baseline construction and mode dispatch
    if not preparation < baseline_adapter < mode:
        raise RuntimeError("historical slot phase order changed")
    forbidden = (".clone()", "Crossing{", "runDemandShockMode", "tokio", "unsafe")
    # reject duplicate custody, controller scope and runtime dependencies
    for snippet in forbidden:
        if snippet in compact:
            raise RuntimeError(f"historical slot widened scope: {snippet}")


def verify_typescript_shape() -> None:
    """Pin actual baseline/candidate history and slot-build ordering."""
    source = "".join(
        (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8").split()
    )
    required = (
        "constbaselineHistorical=getHistoricalEstimate(",
        "constbaselineResult=awaitbuildSlotForecast({",
        "historical:baselineHistorical,",
        "async()=>{constcandidateHistorical=getHistoricalEstimate(",
        "baselineFullProbability:baselineHistorical?.fullProbability??0,",
        "constcandidateResult=awaitbuildSlotForecast({",
        "historical:candidateHistorical,",
        "recordCandidateTelemetry(telemetry,candidateHistorical,candidateResult,totalCapacity);",
    )
    # actual source must retain every phase used by this composition
    for snippet in required:
        if snippet not in source:
            raise RuntimeError(f"actual historical slot source drifted: {snippet}")
    positions = [source.index(snippet) for snippet in required]
    # the original scheduled slot preserves this exact high-level order
    if positions != sorted(positions):
        raise RuntimeError("actual historical slot order changed")


def main() -> None:
    """Run source, TypeScript, Clippy, debug and optimized composition proofs."""
    # any replaced accepted input invalidates the isolated proof
    for path, expected in PINNED.items():
        if digest(path) != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    source = JOBS / "forecast_schedule_historical_slot.rs"
    tests = JOBS / "forecast_schedule_historical_slot_tests.rs"
    checker = Path(__file__)
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    modules = {
        "forecast_live_crossing": JOBS / "forecast_live_crossing.rs",
        "forecast_worker_input": JOBS / "forecast_worker_input.rs",
        "forecast_historical_capacity_statistics": JOBS
        / "forecast_historical_capacity_statistics.rs",
        "forecast_historical_sample_weight": JOBS
        / "forecast_historical_sample_weight.rs",
        "forecast_historical_sample_preparation": JOBS
        / "forecast_historical_sample_preparation.rs",
        "forecast_peak_calibration": JOBS / "forecast_peak_calibration.rs",
        "forecast_historical_numeric_pipeline": JOBS
        / "forecast_historical_numeric_pipeline.rs",
        "forecast_demand_shock_history": JOBS / "forecast_demand_shock_history.rs",
        "forecast_demand_shock_signal": JOBS / "forecast_demand_shock_signal.rs",
        "forecast_demand_shock_cohorts": JOBS / "forecast_demand_shock_cohorts.rs",
        "forecast_demand_shock_adjustment": JOBS
        / "forecast_demand_shock_adjustment.rs",
        "forecast_historical_candidate_composition": JOBS
        / "forecast_historical_candidate_composition.rs",
        "forecast_historical_factors": JOBS / "forecast_historical_factors.rs",
        "forecast_historical_scheduled_pair": JOBS
        / "forecast_historical_scheduled_pair.rs",
        "forecast_schedule_slot_mode": JOBS / "forecast_schedule_slot_mode.rs",
        "forecast_schedule_historical_slot": source,
    }
    verify_source_shape(source)
    verify_typescript_shape()
    with tempfile.TemporaryDirectory(
        prefix="ferry-forecast-schedule-historical-slot.", dir="/dev/shm"
    ) as directory:
        scratch = Path(directory)
        env = environment(scratch)
        run(RUFF, "format", "--check", "--no-cache", checker, env=env)
        run(RUFF, "check", "--no-cache", checker, env=env)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            source,
            tests,
            env=env,
        )
        fixture_output = run(
            NODE,
            JOBS / "forecast_schedule_slot_mode_node_fixture.cjs",
            env=env,
        ).strip()
        if fixture_output != "actual scheduled forecast slot mode: 5 cases passed":
            raise RuntimeError("actual scheduled slot fixture output changed")
        harness = scratch / "harness.rs"
        module_lines = "".join(
            f'    #[path = r"{path}"] pub mod {name};\n'
            for name, path in modules.items()
        )
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            f"pub mod jobs {{\n{module_lines}}}\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
            env=env,
        )
        binaries = []
        # compile the same complete harness in debug and optimized profiles
        for name, optimization in (("debug", []), ("optimized", ["-O"])):
            binary = scratch / f"tests-{name}"
            run(
                RUST / "rustc",
                *optimization,
                *flags,
                "-o",
                binary,
                env=env,
            )
            binaries.append((name, binary))
        filters = {
            "composition": (
                "jobs::forecast_schedule_historical_slot::tests::",
                6,
            ),
            "scheduled-pair": (
                "jobs::forecast_historical_scheduled_pair::tests::",
                7,
            ),
            "preparation": (
                "jobs::forecast_historical_sample_preparation::tests::",
                9,
            ),
        }
        # require exact focused counts in both compiler profiles
        for profile, binary in binaries:
            for suite, (test_filter, expected) in filters.items():
                count = passed(run(binary, test_filter, env=env), f"{profile} {suite}")
                if count != expected:
                    raise RuntimeError(
                        f"historical slot count changed: {profile} {suite}={count}"
                    )
    print(
        "forecast schedule historical slot: 5 extracted TypeScript cases plus "
        "6 composition, 7 pair and 9 preparation tests passed in debug and opt-level=3 "
        "with Clippy -D warnings (no database, provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
