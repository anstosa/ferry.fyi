#!/usr/bin/env python3
"""Verify complete held historical estimator execution against actual TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical held estimator oracle begin"
ORACLE_END = "forecast historical held estimator oracle end"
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
    / "server/lib/forecastDemandShock.ts": "a7d89d65abf2630ed5c348b07a684f023fc2aae94c4365f042b34c72ee77599f",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/jobs/forecast_worker_input.rs": "0c9a29091d717cc14eaa65feacc33f0c991141917e5a1e0fe55e31d3a685bab3",
    ROOT
    / "rust/src/jobs/forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    ROOT
    / "rust/src/jobs/forecast_historical_sample_weight.rs": "f263f0f193f4f43d29755ca787a68aea18541ec0f1a6eeab6e897b8124462a9f",
    ROOT
    / "rust/src/jobs/forecast_historical_sample_preparation.rs": "5cc7f298ea86819dd4a559281fdeab552542c69e179f0c529cfc93833678ebc9",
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
    / "rust/src/jobs/forecast_historical_candidate_composition.rs": "3d3a795ab7d81ada71b47044881004e34933a1136ed9ed4f6b6c127c402a3a35",
    ROOT
    / "rust/src/jobs/forecast_historical_factors.rs": "423f0ed289b1dea4ab78164ae981343bd1ed4a06d7a35e59987c8f33907b7b5e",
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
    """Extract the marker-delimited Rust held-estimator protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust held-estimator oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require preparation, audit, shared target, candidate and factor ordering."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "shared target": "structForecastHistoricalEstimatorTarget<'a>{pubarrival_id:&'astr,pubdeparture_id:&'astr,pubdeparture_time:f64,}",
        "factor-only extras": "structForecastHistoricalEstimatorFactorExtras<'a>{pubholiday_name:Option<&'astr>",
        "prepare first": "letprepared=prepare_historical_samples(",
        "empty before audit": "letSome(prepared)=preparedelse{returnOk(None);};",
        "audit before normalize copy": "ifletSome(audit)=prepared.audit(){audit_sink.emit_historical_audit(audit)",
        "candidate after audit": "letdemand_shock=matchdemand_shock{",
        "target derived once": "arrival_id:target.arrival_id.to_owned(),departure_id:target.departure_id.to_owned(),departure_time:target.departure_time,",
        "audit target derived once": "arrival_id:target.arrival_id,as_of,departure_id:target.departure_id,target_departure_time:target.departure_time,",
        "factor overlap from numeric": "days_until_holiday:numeric.profile.days_until_holiday",
        "complete composition": "compose_historical_candidate(",
        "summary resolved in factor callback": "|numeric|historical_factors(numeric,factor_profile,persisted_full_bias,record_summary)",
        "deferred source errors retained": "letsummary=resolve().map_err(ForecastHistoricalDeferredFactorError::RecordSummary)?;",
        "ordinary factors": "get_historical_forecast_factors(",
    }
    # every anchor protects a source-visible phase or shared identity
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"held historical estimator drifted: {label}")


def verify_typescript_shape() -> None:
    """Pin scheduled already-comparable estimator and audit ordering."""
    source = "".join(
        (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8").split()
    )
    obligations = {
        "scheduled comparable": "getHistoricalEstimate(slotTime,comparableCrossings,terminal,now,holidays,totalCapacity,routeContext,true)",
        "candidate comparable": "getHistoricalEstimate(slotTime,comparableCrossings,terminal,now,holidays,totalCapacity,{...routeContext,demandShock:",
        "same cache": "constsampleWeightCache=newMap<number,number>();constrouteContext:",
        "empty before normalize": "if(isEmpty(samples)){returnnull;}constnormalizedSamples=",
        "audit before adjustment": "if(routeContext.onInputAudit){routeContext.onInputAudit(",
        "adjustment after audit": "constdemandShockAdjustment=routeContext.demandShock?",
        "factors after numeric": "...getHistoricalForecastFactors({calibration:candidateCalibration,",
        "fallback summary remains in final factors": "recordSummary:routeContext.recordSummary??getHistoricalRecordSummary(crossings),",
    }
    # source drift stops the actual integrated oracle before compilation
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"held historical estimator TypeScript drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert extraction of the actual integrated TypeScript estimator."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

// parse pinned sources without application imports
const parse = (path) => ts.createSourceFile(
  path, fs.readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
const forecastFile = parse("server/lib/forecast.ts");
const shockFile = parse("server/lib/forecastDemandShock.ts");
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
  if (matches.length !== 1) throw new Error(`held estimator declaration drifted: ${name}`);
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const forecastDeclarations = [
  "FORECAST_COUNT_FORMATTER", "HISTORY_YEAR_SECONDS", "weightedMean", "weightedQuantile",
  "getAvailableCapacity", "normalizeHistoricalSample", "getWeightedShare", "getRouteClass",
  "getFullRisk", "formatForecastCount", "getForecastPlural", "getHistoricalRecordSummary",
  "getHistoricalPatternDetail", "getHistoricalForecastFactors", "getPeakCalibration",
  "splitAvailableCapacity", "getPeakDemandCapacity", "formatDemandVehicleDelta",
  "getDemandShockFactors", "getHistoricalEstimate",
];
const source = [
  declarationSource(mathFile, "round"),
  declarationSource(mathFile, "constrain"),
  declarationSource(shockFile, "MAX_COMBINED_DELTA"),
  declarationSource(shockFile, "regularizeDemandShockProbability"),
  declarationSource(shockFile, "alignDemandShockPointEstimate"),
  declarationSource(shockFile, "shiftCapacityForDemand"),
  declarationSource(shockFile, "shiftCapacitySamplesForDemand"),
  "const isEmpty = (input) => input.length === 0;",
  "const getCachedDemandProfile = () => heldProfile;",
  "const isComparableCrossing = () => { throw new Error('raw filtering was called'); };",
  "const getDemandShockAdjustment = () => ({ occupiedShareDelta: 0, recentRegime: null, sameDay: null });",
  `const getSampleWeight = (_target, crossing, _terminal, _holidays, _profile, route) => {
    const cached = route.sampleWeightCache?.get(crossing.departureTime);
    if (cached !== undefined) return cached;
    weightComputations += 1;
    const weight = 1.2375;
    route.sampleWeightCache?.set(crossing.departureTime, weight);
    return weight;
  };`,
  ...forecastDeclarations.map((name) => declarationSource(forecastFile, name)),
  "module.exports = { getHistoricalEstimate };",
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
const heldProfile = {
  calendar: {
    schoolBreakPressure: 0,
    sportsEventPressure: 0,
    summerWeekendPressure: 0,
    totalPressure: 0,
  },
  daysUntilHoliday: null,
  holidayName: null,
  isHolidayDate: false,
  isHolidayWindow: false,
  schoolBreakName: null,
  sportsTeamName: null,
};
let weightComputations = 0;
const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  Intl,
  heldProfile,
  module: moduleRecord,
  exports: moduleRecord.exports,
  get weightComputations() { return weightComputations; },
  set weightComputations(value) { weightComputations = value; },
});
const { getHistoricalEstimate } = moduleRecord.exports;

// encode exact binary64 output while normalizing NaN payloads
const numberToken = (value) => {
  if (Number.isNaN(value)) return "nan";
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
const factorToken = (factors) => factors.map(
  (factor) => `${factor.label}|${factor.impact}|${factor.detail}`
).join(";;");
const estimateToken = (estimate) => [
  `drive=${numberToken(estimate.driveUpCapacity)}`,
  `reserve=${estimate.reservableCapacity === null ? "null" : numberToken(estimate.reservableCapacity)}`,
  `prob=${numberToken(estimate.fullProbability)}`,
  `risk=${estimate.fullRisk}`,
  `route=${estimate.routeClass}`,
  `size=${estimate.sampleSize}`,
  `weight=${numberToken(estimate.weight)}`,
  `adjustment=${estimate.demandShockAdjustment === undefined ? "absent" : numberToken(estimate.demandShockAdjustment.occupiedShareDelta)}`,
  `factors=${factorToken(estimate.factors)}`,
].join(";");
const crossing = {
  arrivalId: 14,
  departureId: 5,
  departureTime: 123,
  driveUpCapacity: 80,
  hasReservations: false,
  id: 7,
  isCancelled: false,
  reservableCapacity: 20,
  totalCapacity: 100,
};
const slot = { toSeconds: () => 1782158400 };
const now = { toSeconds: () => 1782154800 };
const sampleWeightCache = new Map();
const audits = [];
const onInputAudit = (audit) => {
  const sample = audit.samples[0];
  audits.push(`drive=${numberToken(sample.normalizedDriveUpCapacity)};reserve=${numberToken(sample.normalizedReservableCapacity)};weight=${numberToken(sample.weight)}`);
};
const route = {
  arrivalId: "14",
  departureId: "5",
  onInputAudit,
  recordSummary: { historyYears: 1, totalSailings: 1 },
  sampleWeightCache,
};
const baseline = getHistoricalEstimate(slot, [crossing], null, now, {}, 100, route, true);
const candidate = getHistoricalEstimate(slot, [crossing], null, now, {}, 100, {
  ...route,
  demandShock: { asOf: 1782154800, baselineFullProbability: 0.42, history: [] },
}, true);
const lines = [
  `baseline=${estimateToken(baseline)}`,
  `candidate=${estimateToken(candidate)}`,
  `audit/first=${audits[0]}`,
  `audit/second=${audits[1]}`,
  `cache=entries=${sampleWeightCache.size};projections=${weightComputations}`,
];
// a fixed protocol count prevents silent loss of a held-estimator phase
if (lines.length !== 5) throw new Error("held historical estimator oracle count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run actual-source, Clippy, dependency, debug and optimized checks."""
    # replaced tools or frozen authorities invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop at the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_estimator_held.rs"
    tests = jobs / "forecast_historical_estimator_held_tests.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    modules = {
        "forecast_live_crossing": jobs / "forecast_live_crossing.rs",
        "forecast_worker_input": jobs / "forecast_worker_input.rs",
        "forecast_historical_capacity_statistics": jobs
        / "forecast_historical_capacity_statistics.rs",
        "forecast_historical_sample_weight": jobs
        / "forecast_historical_sample_weight.rs",
        "forecast_historical_sample_preparation": jobs
        / "forecast_historical_sample_preparation.rs",
        "forecast_peak_calibration": jobs / "forecast_peak_calibration.rs",
        "forecast_historical_numeric_pipeline": jobs
        / "forecast_historical_numeric_pipeline.rs",
        "forecast_demand_shock_history": jobs / "forecast_demand_shock_history.rs",
        "forecast_demand_shock_signal": jobs / "forecast_demand_shock_signal.rs",
        "forecast_demand_shock_cohorts": jobs / "forecast_demand_shock_cohorts.rs",
        "forecast_demand_shock_adjustment": jobs
        / "forecast_demand_shock_adjustment.rs",
        "forecast_historical_candidate_composition": jobs
        / "forecast_historical_candidate_composition.rs",
        "forecast_historical_factors": jobs / "forecast_historical_factors.rs",
        "forecast_historical_estimator_held": source,
    }
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-held-"
    ) as directory:
        scratch = Path(directory)
        sandbox_environment = environment(scratch)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            source,
            tests,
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
        filters = {
            "held": "jobs::forecast_historical_estimator_held::tests::",
            "preparation": "jobs::forecast_historical_sample_preparation::tests::",
            "composition": "jobs::forecast_historical_candidate_composition::tests::",
            "factors": "jobs::forecast_historical_factors::tests::",
        }
        debug_outputs = {
            name: run(debug_binary, value, environment_values=sandbox_environment)
            for name, value in filters.items()
        }
        optimized_outputs = {
            name: run(optimized_binary, value, environment_values=sandbox_environment)
            for name, value in filters.items()
        }
        oracle_environment = sandbox_environment | {
            "FORECAST_HISTORICAL_HELD_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_historical_estimator_held::tests::closed_oracle_vectors"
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
    expected_counts = {"held": 9, "preparation": 9, "composition": 7, "factors": 7}
    # exact focused counts prevent empty or broadened filters
    for name, expected in expected_counts.items():
        debug_count = passed_tests(debug_outputs[name], name)
        optimized_count = passed_tests(optimized_outputs[name], f"optimized {name}")
        if debug_count != expected or optimized_count != debug_count:
            raise RuntimeError(
                f"held historical estimator count changed: {name}={debug_count}/{optimized_count}"
            )
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "held historical estimator oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        "held historical estimator: 9 end-to-end plus 22 focused dependency tests "
        "passed in debug and opt-level=3; 5 actual integrated TypeScript vectors matched "
        "(no database, provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
