#!/usr/bin/env python3
"""Verify generated forecast estimate assembly and accepted finalization."""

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
ORACLE_BEGIN = "forecast slot estimate contract oracle begin"
ORACLE_END = "forecast slot estimate contract oracle end"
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
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    JOBS
    / "forecast_capacity_reporting.rs": "cfb6ee93eed28ec8d034adc96b22a74f9b7dd0249ebff61062b3ec914c159d1d",
    JOBS
    / "forecast_capacity_blend.rs": "9a8e145372f2cc25e05a9b03a11d4fe6682099ce93fda27f0a7dba6c5a5c6b1d",
    JOBS
    / "forecast_slot_capacity_stage.rs": "d8797acc902fd5a82d5d57d2702593567a81da455c6b2f3fd4392e6d17768326",
    JOBS
    / "forecast_slot_context.rs": "ce73838c5bea715d38137d63b1f85f5afe9a6c533d3bde90b4d12baa800980b0",
    JOBS
    / "forecast_coherence.rs": "c6eb2bf2ffa17e7949ff1a2f9948e1e868460049ffa9e5986b6b471ae22120b8",
    JOBS
    / "forecast_slot_finalization.rs": "3b763599d1dd9ff91e535b5a3bca2e8c4a975c74cac9562c9a71757b406c6e72",
    JOBS
    / "forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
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
    # preserve complete diagnostics for the first failed proof
    if result.returncode != 0:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{result.stdout}\n"
            f"--- stderr ---\n{result.stderr}"
        )
    return result.stdout


def passed(output: str, suite: str) -> int:
    """Return one nonzero exact Rust passing count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # missing or empty output cannot prove a test suite
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} test summary missing:\n{output}")
    return int(match.group(1))


def protocol(output: str) -> str:
    """Extract the marker-delimited Rust differential protocol."""
    # both markers are required to reject a filtered test
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust estimate-contract markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require exact generated assembly, identity separation and finalization."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    required = {
        "generated estimate": "letestimate=CrossingEstimate{",
        "owned factors": "factors:Some(factors)",
        "confidence": "confidence:Some(generated_confidence(confidence))",
        "probability default": "historical.map_or(0.0,|estimate|estimate.numeric.full_probability)",
        "risk default": "historical.map_or(ForecastFullRisk::Low,|estimate|estimate.numeric.full_risk)",
        "route default": "historical.map_or(ForecastRouteClass::Standard,|estimate|",
        "sample default": "historical.map_or(0.0,|estimate|estimate.numeric.sample_sizeasf64)",
        "source": "source:Some(generated_source(source))",
        "source identity": "ForecastSlotEstimateLive::Reported(_)=>original_signal.as_ref()",
        "suppressed identity": "ForecastSlotEstimateLive::Absent|ForecastSlotEstimateLive::Suppressed(_)=>None",
        "original disruption": "letdisrupted=is_disrupted(original_signal.as_ref())",
        "original cancellation": "letfinal_crossing=live.original().map(|crossing|ForecastFinalCrossing{",
        "constrained rollover": "drive_up_capacity:capacity.constrained.drive_up_capacity",
        "accepted tail": "finalize_forecast_slot(",
        "coherence bridge": "implForecastCoherenceEstimateforCrossingEstimate",
        "final bridge": "implForecastSlotFinalEstimateforCrossingEstimate",
    }
    # each anchor protects one observable assembly contract
    for label, snippet in required.items():
        if snippet not in compact:
            raise RuntimeError(f"forecast estimate contract drifted: {label}")
    # exhaustive mappings must cover every current generated enum variant once
    for enum_name, variants in {
        "ForecastEstimateConfidence": ("Low", "Medium", "High"),
        "ForecastEstimateSource": ("Blended", "Disruption", "Historical", "Live"),
        "ForecastFullRisk": ("Low", "Unlikely", "Likely", "High"),
        "CoherenceFullRisk": ("Low", "Unlikely", "Likely", "High"),
    }.items():
        for variant in variants:
            if f"{enum_name}::{variant}" not in source.read_text(encoding="utf-8"):
                raise RuntimeError(
                    f"forecast estimate enum mapping missing: {enum_name}::{variant}"
                )
    forbidden = (".clone()", "Vec::from", "timetable", "placeholder", "unsafe")
    # reject factor copies and invented estimate sources
    for snippet in forbidden:
        if snippet in compact:
            raise RuntimeError(f"forecast estimate contract widened scope: {snippet}")


def verify_typescript_shape() -> None:
    """Pin actual object assembly and finalization field order."""
    source = "".join(
        (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8").split()
    )
    ordered = (
        "letestimate:CrossingEstimate={",
        "confidence:getConfidence(historical,forecastCrossing,disrupted)",
        "driveUpCapacity:rolloverAdjusted.driveUpCapacity",
        "factors:getOperationalForecastFactors({",
        "fullProbability:historical?.fullProbability??0",
        'fullRisk:historical?.fullRisk??"low"',
        "reservableCapacity:rolloverAdjusted.reservableCapacity",
        'routeClass:historical?.routeClass??"standard"',
        "sampleSize:historical?.sampleSize??0",
        "source:getSource(historical,forecastCrossing,disrupted)",
        "constpreCoherenceProbability=estimate.fullProbability??0",
        "if(reconcile&&!slot.crossing?.isCancelled)",
        "constcoherenceRewritten=",
        "if(slot.crossing?.isCancelled)",
        "estimate.driveUpCapacity=slot.crossing.driveUpCapacity",
        "estimate.reservableCapacity=slot.crossing.reservableCapacity",
    )
    positions = []
    # every source field and tail phase must remain present
    for snippet in ordered:
        if snippet not in source:
            raise RuntimeError(f"actual estimate contract drifted: {snippet}")
        positions.append(source.index(snippet))
    # the actual object and tail preserve this exact order
    if positions != sorted(positions):
        raise RuntimeError("actual estimate contract order changed")


def main() -> None:
    """Run actual-source, lint, debug and optimized contract proofs."""
    # any replaced accepted input invalidates the isolated proof
    for path, expected in PINNED.items():
        if digest(path) != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    source = JOBS / "forecast_slot_estimate_contract.rs"
    tests = JOBS / "forecast_slot_estimate_contract_tests.rs"
    fixture = JOBS / "forecast_slot_estimate_contract_node_fixture.cjs"
    checker = Path(__file__)
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    modules = {
        "forecast_capacity_reporting": JOBS / "forecast_capacity_reporting.rs",
        "forecast_capacity_blend": JOBS / "forecast_capacity_blend.rs",
        "forecast_slot_capacity_stage": JOBS / "forecast_slot_capacity_stage.rs",
        "forecast_slot_context": JOBS / "forecast_slot_context.rs",
        "forecast_coherence": JOBS / "forecast_coherence.rs",
        "forecast_slot_finalization": JOBS / "forecast_slot_finalization.rs",
        "forecast_historical_capacity_statistics": JOBS
        / "forecast_historical_capacity_statistics.rs",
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
        "forecast_slot_estimate_contract": source,
        "forecast_live_crossing": JOBS / "forecast_live_crossing.rs",
    }
    verify_source_shape(source)
    verify_typescript_shape()
    with tempfile.TemporaryDirectory(
        prefix="ferry-forecast-slot-estimate-contract.", dir="/dev/shm"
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
        run(NODE, "--check", fixture, env=env)
        typescript_protocol = run(NODE, fixture, env=env).strip()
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
        # compile the complete contract ancestry in both compiler profiles
        for name, optimization in (("debug", []), ("optimized", ["-O"])):
            binary = scratch / f"tests-{name}"
            run(RUST / "rustc", *optimization, *flags, "-o", binary, env=env)
            binaries.append((name, binary))
        oracle_test = (
            "jobs::forecast_slot_estimate_contract::tests::closed_oracle_vectors"
        )
        protocols = []
        # require all ancestry tests plus the exact contract oracle in both profiles
        for profile, binary in binaries:
            all_output = run(binary, env=env)
            if passed(all_output, profile) != 84:
                raise RuntimeError(
                    f"forecast estimate ancestry count changed: {profile}"
                )
            own_output = run(
                binary,
                "jobs::forecast_slot_estimate_contract::tests::",
                env=env,
            )
            if passed(own_output, f"{profile} contract") != 7:
                raise RuntimeError(
                    f"forecast estimate contract count changed: {profile}"
                )
            protocols.append(
                protocol(run(binary, oracle_test, "--exact", "--nocapture", env=env))
            )
    # actual TypeScript and both Rust profiles must match byte for byte
    if any(value != typescript_protocol for value in protocols):
        raise RuntimeError(
            "forecast estimate contract differential mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{protocols[0]}\n"
            f"--- rust optimized ---\n{protocols[1]}"
        )
    print(
        "forecast slot estimate contract: 5 actual TypeScript vectors matched; "
        "7 focused and 84 ancestry tests passed in debug and opt-level=3 with "
        "Clippy -D warnings (no database, provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
