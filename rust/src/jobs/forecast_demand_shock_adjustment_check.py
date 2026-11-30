#!/usr/bin/env python3
"""Compare full Rust demand-shock adjustment composition with exact TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast demand shock adjustment oracle begin"
ORACLE_END = "forecast demand shock adjustment oracle end"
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
    / "server/lib/forecastDemandShock.ts": "a7d89d65abf2630ed5c348b07a684f023fc2aae94c4365f042b34c72ee77599f",
    ROOT
    / "server/lib/forecastDaypart.ts": "70e7a1e9a6ac5ade6f92baf91fa31496a694c15db0ce4581dc291924212f1aca",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_history.rs": "77119893b0ac43d06b6c7271323be6e89a8aa2100792b9d007dba9250dfbbb32",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_signal.rs": "ac86ff87112e7d362ff86ab766087f72e59fe80532b966d9f7bc29ad87f030fb",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_cohorts.rs": "c702c5e4cfae1ccd12546cc3d8f020b65e0c9e47f0d9b4e6424167baefdaa51f",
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


def run(
    *command: object,
    environment_values: dict[str, str],
) -> str:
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
    """Extract the marker-delimited Rust adjustment protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust adjustment oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require exact ordering through the three accepted G008 authorities."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "raw or indexed": "enumDemandShockAdjustmentHistory<'a,'i,I>{Raw(&'a[DemandShockCrossing]),Indexed(&'iDemandShockHistoryIndex<'a,I>),}",
        "four-hour selection": "as_of-SAME_DAY_WINDOW_SECONDS",
        "stable descending": "right.adjusted_departure_time().partial_cmp(&left.adjusted_departure_time())",
        "top five before residual": "selected.truncate(MAX_SAME_DAY_ROWS);letmutsamples",
        "reference per observed anchor": "get_reference_stats(row.adjusted_departure_time()",
        "no backfill": "let(Some(observed_occupied_share),Some(reference))=(observed_occupied_share,reference)else{continue;}",
        "accepted same-day signal": "get_same_day_signal(",
        "accepted recent signal": "get_recent_regime_signal(",
        "accepted combination": "combine_demand_shock_signals(recent_regime,same_day)",
        "early target guard": "letSome(target_capacity)=DemandShockCohortTargetCapacity::new(target_capacity)else{returnOk(combine_demand_shock_signals(None,None));};matchhistory",
    }
    # every ordering anchor prevents later rows from filling selected holes
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"demand-shock adjustment composition drifted: {label}")


def verify_typescript_shape() -> None:
    """Pin actual newest-five, early-exit and composition source order."""
    source = "".join(
        (ROOT / "server/lib/forecastDemandShock.ts").read_text(encoding="utf-8").split()
    )
    obligations = {
        "newest first": ".sort((left,right)=>{returnright.adjustedDepartureTime-left.adjustedDepartureTime;}).slice(0,MAX_SAME_DAY_ROWS).map(",
        "reference anchor": "anchorTime:adjustedDepartureTime",
        "hole filter": ".filter((sample):sampleisSameDaySignalSample=>sample!==null)",
        "early target": "if(input.target.targetCapacity<=0){returncombineDemandShockSignals(null,null);}",
        "recent before same day": "constrecentRegime=getRecentRegimeSignal({...input,history});returncombineDemandShockSignals(recentRegime,getHistorySameDaySignal(",
    }
    # source drift must stop the actual-function oracle before compilation
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"demand-shock adjustment TypeScript drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert AST extraction of exact TypeScript/Luxon adjustment functions."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime } = require("luxon");

// parse one pinned TypeScript source without application imports
const parse = (path) => ts.createSourceFile(
  path, fs.readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
const shockFile = parse("server/lib/forecastDemandShock.ts");
const daypartFile = parse("server/lib/forecastDaypart.ts");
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
  // missing or duplicate declarations invalidate the oracle
  if (matches.length !== 1) throw new Error(`adjustment declaration drifted: ${name}`);
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const constants = [
  "FORECAST_TIME_ZONE", "FINALIZATION_LAG_SECONDS", "RECENT_WINDOW_DAYS",
  "HISTORY_WINDOW_YEARS", "REFERENCE_HALF_LIFE_SECONDS", "RECENT_HALF_LIFE_SECONDS",
  "SAME_DAY_HALF_LIFE_SECONDS", "SAME_DAY_WINDOW_SECONDS",
  "SAME_DAY_TARGET_HORIZON_HOURS", "MIN_REFERENCE_ROWS",
  "MIN_REFERENCE_EFFECTIVE_SIZE", "MIN_RECENT_ROWS", "MIN_RECENT_EFFECTIVE_SIZE",
  "MIN_RECENT_SERVICE_DATES", "MIN_SAME_DAY_ROWS", "MAX_SAME_DAY_ROWS",
  "REGIME_SHRINK_PRIOR", "SAME_DAY_SHRINK_PRIOR", "MAX_REGIME_DELTA",
  "MAX_SAME_DAY_DELTA", "MAX_COMBINED_DELTA", "MIN_MATERIAL_DELTA",
];
const functions = [
  "toPacificTime", "getServiceDate", "constrainShare", "getWeightedMean",
  "getHalfLifeWeight", "getEffectiveSampleSize", "normalizeOccupiedShare",
  "getDemandBucket", "getCircularHourDistance", "getDirectionKey",
  "getDirectionBucketKey", "getTimeStartIndex", "getRowsInTimeRange",
  "getEligibleDirectionRows", "getComparableDemandRows", "getMonthDistance",
  "getHourWeight", "getBaseOccupiedShare", "getReferenceStats",
  "getIncrementalRegimeSignal", "getRecentRegimeSignal", "getSameDaySignal",
  "getHistorySameDaySignal", "isDemandShockHistoryIndex", "getDemandShockHistoryIndex",
  "regularizeDemandShockDelta", "combineDemandShockSignals", "getDemandShockAdjustment",
];
const source = [
  declarationSource(mathFile, "constrain"),
  declarationSource(daypartFile, "getForecastDaypart"),
  ...constants.map((name) => declarationSource(shockFile, name)),
  ...functions.map((name) => declarationSource(shockFile, name)),
  `module.exports = { getHistorySameDaySignal, getDemandShockAdjustment };`,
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
vm.runInNewContext(transpiled.outputText, { DateTime, module: moduleRecord, exports: moduleRecord.exports });
const helpers = moduleRecord.exports;

// encode exact binary64 output while normalizing NaN payloads
const numberToken = (value) => {
  if (Number.isNaN(value)) return "nan";
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
// encode one nullable signal in source field order
const signalToken = (signal) => signal === null ? "null" : [
  `base=${signal.baseOccupiedShare === null ? "null" : numberToken(signal.baseOccupiedShare)}`,
  `effective=${numberToken(signal.effectiveSampleSize)}`,
  `delta=${numberToken(signal.occupiedShareDelta)}`,
  `observed=${numberToken(signal.observedOccupiedShare)}`,
  `raw=${numberToken(signal.rawResidual)}`,
  `reference=${numberToken(signal.referenceOccupiedShare)}`,
  `size=${signal.sampleSize}`,
  `target=${signal.targetOccupiedShare === null ? "null" : numberToken(signal.targetOccupiedShare)}`,
].join(";");
// encode one complete adjustment and retained components
const adjustmentToken = (adjustment) => [
  `delta=${numberToken(adjustment.occupiedShareDelta)}`,
  `recent=${signalToken(adjustment.recentRegime)}`,
  `same=${signalToken(adjustment.sameDay)}`,
].join(";");

const AS_OF = 1782154800;
const TARGET_TIME = 1782234000;
const DAY_SECONDS = 24 * 60 * 60;
const target = { arrivalId: "14", departureId: "5", departureTime: TARGET_TIME, targetCapacity: 1 };
// construct one accepted indexed row with held bucket authority
const row = (time, occupiedShare, bucket, totalCapacity = 1) => ({
  adjustedDepartureTime: time,
  bucket,
  crossing: {
    arrivalId: "14", departureId: "5", departureTime: time,
    driveUpCapacity: totalCapacity * (1 - occupiedShare), isCancelled: false,
    reservableCapacity: 0, totalCapacity,
  },
  month: 6,
});
const buckets = {
  target: { daypart: "morning", hour: 10, serviceDate: "2026-06-23", weekday: 2 },
  midday: { daypart: "midday", hour: 11, serviceDate: "2026-06-22", weekday: 1 },
  morning: { daypart: "morning", hour: 10, serviceDate: "2026-06-22", weekday: 1 },
  older: { daypart: "morning", hour: 9, serviceDate: "2026-06-22", weekday: 1 },
};
const bucketRows = new Map();
// append one row to its exact accepted bucket
const add = (entry) => {
  const key = `5-14:${entry.bucket.weekday}:${entry.bucket.daypart}:${entry.bucket.hour}`;
  const rows = bucketRows.get(key) ?? [];
  rows.push(entry);
  bucketRows.set(key, rows);
};
// create three established exact-half-life reference groups
for (const [ageDays, bucket] of [[180, buckets.target], [360, buckets.midday], [540, buckets.morning]]) {
  for (let index = 0; index < 20; index += 1) add(row(AS_OF - ageDays * DAY_SECONDS, 0.5, bucket));
}
// create the target bucket's exact recent cohort
for (let index = 0; index < 8; index += 1) {
  const ageDays = index < 4 ? 7 : 14;
  add(row(AS_OF - ageDays * DAY_SECONDS, 0.7, {
    ...buckets.target,
    serviceDate: index < 4 ? "2026-06-15" : "2026-06-08",
  }));
}
const sameDayRows = [
  row(AS_OF - 30 * 60, 0.1, buckets.midday),
  row(AS_OF - 60 * 60, 0.1, buckets.midday),
  row(AS_OF - 60 * 60, 1, buckets.midday),
  row(AS_OF - 90 * 60, 0.8, buckets.morning),
  row(AS_OF - 120 * 60, 0.1, buckets.morning),
  row(AS_OF - 150 * 60, 1, buckets.older),
];
for (const entry of sameDayRows) add(entry);
for (const rows of bucketRows.values()) {
  rows.sort((left, right) => left.adjustedDepartureTime - right.adjustedDepartureTime);
}
const directionRows = [...bucketRows.values()].flat().sort(
  (left, right) => left.adjustedDepartureTime - right.adjustedDepartureTime
);
const history = {
  rowsByBucket: bucketRows,
  rowsByDirection: new Map([["5-14", directionRows]]),
};
const baseSamples = [{ driveUpCapacity: 0.6, reservableCapacity: 0, weight: 1 }];
const sameDay = helpers.getHistorySameDaySignal({ asOf: AS_OF, history, target });
const adjustment = helpers.getDemandShockAdjustment({ asOf: AS_OF, baseSamples, history, target });
const lines = [
  `supported/same-day=${signalToken(sameDay)}`,
  `supported/adjustment=${adjustmentToken(adjustment)}`,
];
// a fixed protocol count prevents silent loss of a semantic branch
if (lines.length !== 2) throw new Error("demand-shock adjustment oracle count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run exact actual-source, Clippy, debug and optimized comparisons."""
    # replaced tools or frozen authorities invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop at the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_demand_shock_adjustment.rs"
    tests = jobs / "forecast_demand_shock_adjustment_tests.rs"
    history = jobs / "forecast_demand_shock_history.rs"
    signal = jobs / "forecast_demand_shock_signal.rs"
    cohorts = jobs / "forecast_demand_shock_cohorts.rs"
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-demand-shock-adjustment-"
    ) as directory:
        scratch = Path(directory)
        sandbox_environment = environment(scratch)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            source,
            tests,
            history,
            signal,
            cohorts,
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
            "pub mod jobs {\n"
            f'    #[path = r"{history}"] pub mod forecast_demand_shock_history;\n'
            f'    #[path = r"{signal}"] pub mod forecast_demand_shock_signal;\n'
            f'    #[path = r"{cohorts}"] pub mod forecast_demand_shock_cohorts;\n'
            f'    #[path = r"{source}"] pub mod forecast_demand_shock_adjustment;\n'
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
        test_filter = "jobs::forecast_demand_shock_adjustment::tests::"
        debug_output = run(
            debug_binary, test_filter, environment_values=sandbox_environment
        )
        optimized_output = run(
            optimized_binary, test_filter, environment_values=sandbox_environment
        )
        oracle_environment = sandbox_environment | {
            "FORECAST_DEMAND_SHOCK_ADJUSTMENT_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_demand_shock_adjustment::tests::closed_oracle_vectors"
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
    rust_count = passed_tests(debug_output, "demand-shock adjustment")
    optimized_count = passed_tests(
        optimized_output, "optimized demand-shock adjustment"
    )
    # the exact focused count prevents an empty or broadened filter
    if rust_count != 7:
        raise RuntimeError(f"demand-shock adjustment test count changed: {rust_count}")
    # compiler modes must execute the same complete focused suite
    if optimized_count != rust_count:
        raise RuntimeError("optimized demand-shock adjustment count differs from debug")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "demand-shock adjustment oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"demand-shock adjustment: {rust_count} Rust tests passed in debug and "
        "opt-level=3; 2 complete actual TypeScript/Luxon vectors matched "
        "(no database, provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
