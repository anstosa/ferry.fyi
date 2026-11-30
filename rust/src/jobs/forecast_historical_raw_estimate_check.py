#!/usr/bin/env python3
"""Verify uncached raw-to-held historical estimation against actual TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical raw estimate oracle begin"
ORACLE_END = "forecast historical raw estimate oracle end"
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
    / "server/scripts/backtestForecasts.ts": "cd844fbf5bd60033a19d665266e7437c8fd3d55a9eb84cab8001d4e2dd4b47a7",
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
    / "rust/src/jobs/forecast_historical_estimator_held.rs": "c7aa7d872c4c78ebd6d7c6c5e58e05c5ef8a0ea96e23a219314be7c395f01da7",
    ROOT
    / "rust/src/jobs/forecast_historical_candidates.rs": "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    ROOT
    / "rust/src/jobs/forecast_historical_direct_selection.rs": "c5b4d628f953990aae2f58629d2ff1a3146148db92cf9404d9266f00973b6cf5",
    ROOT
    / "rust/src/jobs/forecast_historical_raw_estimator_input.rs": "7f3f34b13a3184c9b9f8c9188e6921b0d0c84048c0bcdde1e0d5e74b4d10c6a8",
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
    """Run one pinned no-network process and return standard output."""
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
    # empty or missing filters provide no evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} summary missing or empty:\n{output}")
    return int(match.group(1))


def extract_rust_protocol(output: str) -> str:
    """Extract the marker-delimited Rust raw-estimate protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust raw-estimate oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Pin uncached composition, one profile and late summary resolution."""
    text = source.read_text(encoding="utf-8")
    compact = "".join(text.split())
    # only first-row Cow route identity may detach before occurrence custody moves
    clone_sites = [line.strip() for line in text.splitlines() if ".clone()" in line]
    if clone_sites != [
        "crossing.arrival_id.clone().into_owned(),",
        "crossing.departure_id.clone().into_owned(),",
    ]:
        raise RuntimeError(
            f"raw historical estimate clone custody changed: {clone_sites}"
        )
    forbidden = (
        "ForecastHistoricalSampleWeightCache",
        ".to_owned()",
        "crate::contract::Crossing{",
    )
    # reject caching, canonical copies or duplicate shared rows
    for value in forbidden:
        # stop on the first scope or custody leak
        if value in compact:
            raise RuntimeError(f"raw historical estimate widened custody: {value}")
    obligations = {
        "one profile": "structForecastHistoricalRawEstimateProfile<'a>{",
        "weight pressure": "total_pressure:self.calendar_total_pressure",
        "numeric pressure": "calendar_total_pressure:self.calendar_total_pressure",
        "shared holiday date": "is_date:self.is_holiday_date",
        "explicit text route": "ForecastWorkerRouteIdRef::Text(explicit.arrival_id)",
        "first raw target": "letimplicit_target=occurrences.first().map(|occurrence|{letcrossing=occurrence.shared();",
        "prelude first": "letraw=prepare_historical_raw_estimator_input(",
        "empty stop": "letSome(raw)=rawelse{returnOk(None);};",
        "audit uses now": "audit.then_some(now_epoch_seconds)",
        "implicit no controls": "target.0.as_str(),target.1.as_str(),None,None,None",
        "uncached": "ForecastHistoricalWeightScope::Uncached(weight_target)",
        "late summary": "record_summary:move||deferred_summary.resolve()",
        "held execution": "estimate_historical_held_with_deferred_summary(",
    }
    # every anchor preserves one executable source boundary
    for label, obligation in obligations.items():
        # reject the first missing invariant
        if obligation not in compact:
            raise RuntimeError(f"raw historical estimate drifted: {label}")
    backtest = "".join(
        (ROOT / "server/scripts/backtestForecasts.ts")
        .read_text(encoding="utf-8")
        .split()
    )
    backtest_obligations = (
        "constrouteContext={arrivalId:target.arrivalId,calibration:",
        "departureId:target.departureId,events:demandEvents,};",
        "{...routeContext,onInputAudit:auditBaselineInput}",
        "demandShock:{asOf:asOf.toSeconds(),baselineFullProbability:estimate.fullProbability,history:fullDirectionHistory,}",
    )
    # the actual diagnostic caller keeps explicit route, audit and candidate controls
    for obligation in backtest_obligations:
        # source drift invalidates the wrapper's explicit mode contract
        if obligation not in backtest:
            raise RuntimeError("diagnostic raw historical caller shape changed")
    # the diagnostic caller supplies no per-slot sample weight cache
    if "sampleWeightCache" in backtest[backtest.index("constrouteContext=") :]:
        raise RuntimeError("diagnostic raw historical caller gained a weight cache")


def actual_oracle_source() -> str:
    """Return inert extraction of the actual uncached historical estimator."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const parse = (path) => ts.createSourceFile(
  path, fs.readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
const forecastFile = parse("server/lib/forecast.ts");
const shockFile = parse("server/lib/forecastDemandShock.ts");
const mathFile = parse("shared/lib/math.ts");
// extract one exact unambiguous top-level declaration
const declarationSource = (sourceFile, name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  // ambiguity invalidates the actual-source oracle
  if (matches.length !== 1) throw new Error(`raw estimate declaration drifted: ${name}`);
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};
const declarations = [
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
  `const getCachedDemandProfile = (_slot, _holidays, route) => {
    events.push(\`profile:\${routeToken(route)}@500\`);
    return heldProfile;
  };`,
  "const isComparableCrossing = (_target, crossing) => !crossing.isCancelled;",
  "const getDemandShockAdjustment = () => ({ occupiedShareDelta: 0, recentRegime: null, sameDay: null });",
  `const getSampleWeight = (_target, crossing, _terminal, _holidays, _profile, route) => {
    events.push(\`weight:\${routeToken(route)}:\${crossing.label}\`);
    return 1.2375;
  };`,
  ...declarations.map((name) => declarationSource(forecastFile, name)),
  "module.exports = { getHistoricalEstimate };",
].join("\n");
const transpiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
// syntax diagnostics reject partial extraction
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
let events = [];
const idToken = (value) => `${typeof value === "number" ? "i" : "s"}${value}`;
const routeToken = (route) => `${idToken(route.arrivalId)}>${idToken(route.departureId)}`;
const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  Intl,
  heldProfile,
  module: moduleRecord,
  exports: moduleRecord.exports,
  get events() { return events; },
  set events(value) { events = value; },
  routeToken,
});
const { getHistoricalEstimate } = moduleRecord.exports;
const slot = { toSeconds: () => 500 };
const now = { toSeconds: () => 1000 };
const rows = [
  {
    arrivalId: 14, departureId: 5, departureTime: 100, driveUpCapacity: 80,
    hasReservations: false, id: "cancelled", isCancelled: true, label: "cancelled",
    reservableCapacity: 20, totalCapacity: 100,
  },
  {
    arrivalId: 14, departureId: 5, departureTime: 200, driveUpCapacity: 80,
    hasReservations: false, id: "selected", isCancelled: false, label: "selected",
    reservableCapacity: 20, totalCapacity: 100,
  },
];
// encode exact binary64 output
const numberToken = (value) => {
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
const resultToken = (estimate) =>
  `adjustment=${estimate.demandShockAdjustment !== undefined};prob=${numberToken(estimate.fullProbability)};sample=${estimate.sampleSize};factor=${estimate.factors[0].detail}`;
const execute = (route) => {
  events = [];
  const estimate = getHistoricalEstimate(slot, rows, null, now, {}, 100, route, false);
  return [estimate, events.join(",")];
};
const audit = (value) => events.push(`audit:${value.samples.length}@${value.asOf}`);
const route = { arrivalId: "explicit-a", departureId: "explicit-d", onInputAudit: audit };
const [baseline, baselineEvents] = execute(route);
const [summary, summaryEvents] = execute({
  ...route, recordSummary: { historyYears: 3, totalSailings: 99 },
});
const [candidate, candidateEvents] = execute({
  ...route,
  demandShock: { asOf: 900, baselineFullProbability: 0.42, history: [] },
});
const [implicit, implicitEvents] = execute(undefined);
events = [];
const empty = getHistoricalEstimate(slot, [], null, now, {}, 100, undefined, false);
const emptyEvents = events.join(",");
const lines = [
  `baseline=${resultToken(baseline)};events=${baselineEvents}`,
  `summary=${resultToken(summary)};events=${summaryEvents}`,
  `candidate=${resultToken(candidate)};events=${candidateEvents}`,
  `implicit=${resultToken(implicit)};events=${implicitEvents}`,
  `empty=${Boolean(empty)};events=${emptyEvents}`,
];
// a fixed count prevents silent loss of an execution mode
if (lines.length !== 5) throw new Error("raw historical estimate oracle count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run actual-source, Clippy, dependency, debug and optimized checks."""
    # replaced tools or frozen authorities invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop on the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_raw_estimate.rs"
    tests = jobs / "forecast_historical_raw_estimate_tests.rs"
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
        "forecast_historical_estimator_held": jobs
        / "forecast_historical_estimator_held.rs",
        "forecast_historical_candidates": jobs / "forecast_historical_candidates.rs",
        "forecast_historical_direct_selection": jobs
        / "forecast_historical_direct_selection.rs",
        "forecast_historical_raw_estimator_input": jobs
        / "forecast_historical_raw_estimator_input.rs",
        "forecast_historical_raw_estimate": source,
    }
    verify_source_shape(source)

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-raw-estimate-"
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
        # actual vectors cover baseline, summary, candidate, implicit and empty modes
        if len(typescript_protocol.splitlines()) != 5:
            raise RuntimeError("actual raw historical estimate protocol count changed")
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
            "raw estimate": "jobs::forecast_historical_raw_estimate::tests::",
            "raw input": "jobs::forecast_historical_raw_estimator_input::tests::",
            "held estimate": "jobs::forecast_historical_estimator_held::tests::",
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
            "FORECAST_HISTORICAL_RAW_ESTIMATE_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_historical_raw_estimate::tests::closed_oracle_vectors"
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
    expected_counts = {"raw estimate": 8, "raw input": 8, "held estimate": 9}
    # exact focused counts prevent empty or broadened filters
    for name, expected in expected_counts.items():
        debug_count = passed_tests(debug_outputs[name], name)
        optimized_count = passed_tests(optimized_outputs[name], f"optimized {name}")
        # both compiler modes retain the exact accepted test surface
        if debug_count != expected or optimized_count != debug_count:
            raise RuntimeError(
                f"raw historical estimate test count changed: {name}={debug_count}/{optimized_count}"
            )
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both Rust modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "raw historical estimate oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        "forecast historical raw estimate: 5 actual TypeScript execution vectors and "
        "25 focused Rust tests passed in debug and opt-level=3 (uncached; no database, "
        "provider, worker, credential, network or runtime I/O)"
    )


# execute only through the isolated checker
if __name__ == "__main__":
    main()
