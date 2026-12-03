#!/usr/bin/env python3
"""Verify pure historical candidate composition against actual TypeScript factors."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical candidate factor oracle begin"
ORACLE_END = "forecast historical candidate factor oracle end"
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
    ROOT
    / "rust/src/jobs/forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    ROOT
    / "rust/src/jobs/forecast_peak_calibration.rs": "70603a6ba5b2c78663f2ecc432cd83686473913c3e51b965dc1d56b6df28effa",
    ROOT
    / "rust/src/jobs/forecast_historical_numeric_pipeline.rs": "d3b0c5a7d1c4f5ea18dcc0c7adb9e81c54a67358d27f30be5d6d68add6eaffa3",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_history.rs": "77119893b0ac43d06b6c7271323be6e89a8aa2100792b9d007dba9250dfbbb32",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_signal.rs": "ac86ff87112e7d362ff86ab766087f72e59fe80532b966d9f7bc29ad87f030fb",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_cohorts.rs": "c702c5e4cfae1ccd12546cc3d8f020b65e0c9e47f0d9b4e6424167baefdaa51f",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_adjustment.rs": "99bf82b9a6a84e864e08f26d2851c03bbfd35f1770fa333266f741330e5f0020",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]


def environment(scratch: Path) -> dict[str, str]:
    """Return a minimal secret-free environment rooted in bounded scratch."""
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
        "XDG_CACHE_HOME": str(cache),
    }


def run(*command: object, environment_values: dict[str, str]) -> str:
    """Run one pinned no-network process and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env=environment_values,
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


def passed_tests(output: str, suite: str) -> int:
    """Return one nonzero exact passing count from Rust output."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an empty or missing filter is not evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} summary missing or empty:\n{output}")
    return int(match.group(1))


def extract_rust_protocol(output: str) -> str:
    """Extract the marker-delimited Rust factor protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust candidate factor oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require exact early-exit and post-numeric factor composition order."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "empty before candidate": "ifnormalized_samples.is_empty(){returnOk(None);}let(adjustment,numeric_context,factor_context)=matchdemand_shock",
        "full adjustment": "letadjustment=get_demand_shock_adjustment(",
        "candidate adjustment present": "adjustment:Some(ForecastHeldDemandShockAdjustment{occupied_share_delta:adjustment.occupied_share_delta,})",
        "numeric before historical factors": '.expect("nonemptynormalizedsamplesretainanumericestimate");letmutfactors=historical_factors(numeric)',
        "historical before demand suffix": "HistoricalFactors)?;//demandfactorsfolloweveryalready-derivedbaselinefactorinsourceorderiflet",
        "ordered suffix": "factors.extend(get_demand_shock_factors(",
        "exact output adjustment": "demand_shock_adjustment:adjustment,factors,numeric,",
        "shared rounding": "js_round(occupied_share_delta*target_total_capacity,0)",
        "shared number spelling": "js_number_text::number_to_string(vehicles)?",
    }
    # each anchor protects a composition boundary with externally visible order
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"historical candidate composition drifted: {label}")
    if "ForecastRoundedNumberTextPort" in compact:
        raise RuntimeError(
            "historical candidate composition regained a formatting port"
        )


def verify_typescript_shape() -> None:
    """Pin actual post-normalization estimate and factor derivation order."""
    source = "".join(
        (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8").split()
    )
    obligations = {
        "empty before normalization": "if(isEmpty(samples)){returnnull;}constnormalizedSamples=samples.map(",
        "adjustment after normalization": "constdemandShockAdjustment=routeContext.demandShock?getDemandShockAdjustment({",
        "adjustment before numeric": "constestimationSamples=demandShockAdjustment?shiftCapacitySamplesForDemand(",
        "final calibration before output": "constcandidateCalibration={...demandCapacity.calibration,fullProbability:candidateFullProbability,fullRisk:getFullRisk(candidateFullProbability),};",
        "historical factors from final calibration": "...getHistoricalForecastFactors({calibration:candidateCalibration,",
        "demand factors after historical": "...(demandShockAdjustment&&routeContext.demandShock?getDemandShockFactors(",
        "zero suppression": "if(adjustment.occupiedShareDelta===0){returnfactors;}",
        "inclusive component threshold": "Math.abs(recentRegime.occupiedShareDelta)>=0.01",
    }
    # source drift stops the extracted actual-factor oracle before compilation
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"historical candidate TypeScript drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert AST extraction of exact TypeScript factor functions."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

// parse pinned sources without loading application imports
const parse = (path) => ts.createSourceFile(
  path, fs.readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
const forecastFile = parse("server/lib/forecast.ts");
const mathFile = parse("shared/lib/math.ts");

// extract one unambiguous top-level variable declaration
const declarationSource = (sourceFile, name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  if (matches.length !== 1) throw new Error(`candidate declaration drifted: ${name}`);
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const source = [
  declarationSource(mathFile, "round"),
  declarationSource(forecastFile, "formatDemandVehicleDelta"),
  declarationSource(forecastFile, "getDemandShockFactors"),
  "module.exports = { getDemandShockFactors };",
].join("\n");
const transpiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
// syntax diagnostics reject partial or incompatible extraction
if (transpiled.diagnostics?.length) {
  throw new Error(ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
    getCanonicalFileName: (fileName) => fileName,
    getCurrentDirectory: () => process.cwd(),
    getNewLine: () => "\n",
  }));
}
const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, { module: moduleRecord, exports: moduleRecord.exports });
const { getDemandShockFactors } = moduleRecord.exports;

// construct one complete signal while varying factor-visible fields
const signal = (occupiedShareDelta, sampleSize) => ({
  baseOccupiedShare: null,
  effectiveSampleSize: 1,
  occupiedShareDelta,
  observedOccupiedShare: 0,
  rawResidual: occupiedShareDelta,
  referenceOccupiedShare: 0,
  sampleSize,
  targetOccupiedShare: null,
});
// encode factor fields in exact source result order
const factorToken = (factors) => factors.map(
  (factor) => `${factor.label}|${factor.impact}|${factor.detail}`
).join(";;");
const threshold = getDemandShockFactors({
  occupiedShareDelta: 0.02,
  recentRegime: signal(-0.01, 2),
  sameDay: signal(0.01, 3),
}, 1, 10, Number.NaN);
const clamped = getDemandShockFactors({
  occupiedShareDelta: 0.02,
  recentRegime: null,
  sameDay: signal(0.02, 4),
}, 100, 10, 9);
const lines = [
  `zero/positive=${factorToken(getDemandShockFactors({ occupiedShareDelta: 0, recentRegime: null, sameDay: null }, 100, 1, 2))}`,
  `zero/negative=${factorToken(getDemandShockFactors({ occupiedShareDelta: -0, recentRegime: null, sameDay: null }, 100, 1, 2))}`,
  `threshold/order=${factorToken(threshold)}`,
  `negative-horizon=${factorToken(clamped)}`,
];
// a fixed protocol count prevents silent loss of a semantic branch
if (lines.length !== 4) throw new Error("historical candidate factor count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run actual-source, Clippy, debug and optimized comparisons."""
    # replaced tools or frozen authorities invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop at the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_candidate_composition.rs"
    tests = jobs / "forecast_historical_candidate_composition_tests.rs"
    statistics = jobs / "forecast_historical_capacity_statistics.rs"
    peak = jobs / "forecast_peak_calibration.rs"
    numeric = jobs / "forecast_historical_numeric_pipeline.rs"
    history = jobs / "forecast_demand_shock_history.rs"
    signal = jobs / "forecast_demand_shock_signal.rs"
    cohorts = jobs / "forecast_demand_shock_cohorts.rs"
    adjustment = jobs / "forecast_demand_shock_adjustment.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-candidate-"
    ) as directory:
        scratch = Path(directory)
        sandbox_environment = environment(scratch)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            source,
            tests,
            numeric,
            environment_values=sandbox_environment,
        )
        oracle = scratch / "oracle.cjs"
        oracle.write_text(actual_oracle_source(), encoding="utf-8")
        typescript_protocol = run(
            NODE, oracle, environment_values=sandbox_environment
        ).strip()
        harness = scratch / "harness.rs"
        debug_binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{statistics}"] pub mod forecast_historical_capacity_statistics;\n'
            f'    #[path = r"{peak}"] pub mod forecast_peak_calibration;\n'
            f'    #[path = r"{numeric}"] pub mod forecast_historical_numeric_pipeline;\n'
            f'    #[path = r"{history}"] pub mod forecast_demand_shock_history;\n'
            f'    #[path = r"{signal}"] pub mod forecast_demand_shock_signal;\n'
            f'    #[path = r"{cohorts}"] pub mod forecast_demand_shock_cohorts;\n'
            f'    #[path = r"{adjustment}"] pub mod forecast_demand_shock_adjustment;\n'
            f'    #[path = r"{source}"] pub mod forecast_historical_candidate_composition;\n'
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
            environment_values=sandbox_environment,
        )
        run(
            RUST / "rustc",
            *flags,
            "-o",
            debug_binary,
            environment_values=sandbox_environment,
        )
        run(
            RUST / "rustc",
            "-O",
            *flags,
            "-o",
            optimized_binary,
            environment_values=sandbox_environment,
        )
        test_filter = "jobs::forecast_historical_candidate_composition::tests::"
        debug_output = run(
            debug_binary, test_filter, environment_values=sandbox_environment
        )
        optimized_output = run(
            optimized_binary, test_filter, environment_values=sandbox_environment
        )
        oracle_environment = sandbox_environment | {
            "FORECAST_HISTORICAL_CANDIDATE_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_historical_candidate_composition::tests::"
            "closed_factor_oracle_vectors"
        )
        debug_oracle = run(
            debug_binary,
            oracle_test,
            "--exact",
            "--nocapture",
            environment_values=oracle_environment,
        )
        optimized_oracle = run(
            optimized_binary,
            oracle_test,
            "--exact",
            "--nocapture",
            environment_values=oracle_environment,
        )
    rust_count = passed_tests(debug_output, "historical candidate composition")
    optimized_count = passed_tests(
        optimized_output, "optimized historical candidate composition"
    )
    # the exact focused count prevents an empty or broadened filter
    if rust_count != 7:
        raise RuntimeError(f"historical candidate test count changed: {rust_count}")
    # compiler modes must execute the same complete focused suite
    if optimized_count != rust_count:
        raise RuntimeError("optimized historical candidate count differs from debug")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "historical candidate factor oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"historical candidate composition: {rust_count} Rust tests passed in debug "
        "and opt-level=3; 4 actual TypeScript factor vectors matched "
        "(no database, provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
