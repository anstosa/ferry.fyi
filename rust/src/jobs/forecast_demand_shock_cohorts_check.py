#!/usr/bin/env python3
"""Compare established Rust demand-shock cohorts with exact TypeScript/Luxon."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast demand shock cohorts oracle begin"
ORACLE_END = "forecast demand shock cohorts oracle end"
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
    / "rust/src/jobs/forecast_demand_shock_history_tests.rs": "1f64a5e15de8b633e293ebba605dd25bdbe992a68f4e59d50e801d377784e7f9",
    ROOT
    / "rust/src/jobs/forecast_demand_shock_signal.rs": "ac86ff87112e7d362ff86ab766087f72e59fe80532b966d9f7bc29ad87f030fb",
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
    """Extract the marker-delimited Rust cohort protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust cohort oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require composition through both accepted G008 sibling authorities."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "accepted normalization": "normalize_occupied_share(",
        "accepted weighted mean": "get_weighted_mean(",
        "accepted effective size": "get_effective_sample_size(",
        "accepted half life": "get_half_life_weight(",
        "accepted incremental signal": "get_incremental_regime_signal(",
        "accepted history anchor": "get_comparable_demand_rows_with_anchor(",
        "pre-bounds identity": "validate_demand_shock_projection_identity(history,calendar)",
        "reference gate": "weighted_shares.len()<MIN_REFERENCE_ROWS||effective_sample_size<MIN_REFERENCE_EFFECTIVE_SIZE||mean.is_none()",
        "recent gate": "weighted_shares.len()<MIN_RECENT_ROWS||effective_sample_size<MIN_RECENT_EFFECTIVE_SIZE||service_dates.len()<MIN_RECENT_SERVICE_DATES||observed_occupied_share.is_none()",
        "bounds-only port": "pubstructDemandShockCohortCalendarObservation{pubrecent_start:f64,pubreference_start:f64,}",
        "as-of-only bounds": "fnobserve_cohort_calendar(&mutself,as_of:f64,)",
    }
    # each anchor prevents a private reducer, projection or threshold fork
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"demand-shock cohort composition drifted: {label}")


def verify_typescript_shape() -> None:
    """Pin the exact TypeScript cohort windows, gates and helper composition."""
    source = "".join(
        (ROOT / "server/lib/forecastDemandShock.ts").read_text(encoding="utf-8").split()
    )
    obligations = {
        "two calendar years": ".minus({years:HISTORY_WINDOW_YEARS}).toSeconds()",
        "twenty-one calendar days": ".minus({days:RECENT_WINDOW_DAYS}).toSeconds()",
        "reference threshold": "weightedShares.length<MIN_REFERENCE_ROWS||effectiveSampleSize<MIN_REFERENCE_EFFECTIVE_SIZE||mean===null",
        "recent threshold": "weightedShares.length<MIN_RECENT_ROWS||effectiveSampleSize<MIN_RECENT_EFFECTIVE_SIZE||serviceDates.size<MIN_RECENT_SERVICE_DATES||observedOccupiedShare===null",
        "month wrap": "returnMath.min(directDistance,12-directDistance)",
        "hour weights": "returndistance===2?0.5:0",
    }
    # source drift must stop the actual-function oracle before compilation
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"demand-shock cohort TypeScript drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert AST extraction of exact TypeScript/Luxon cohort functions."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime } = require("luxon");

// parse one pinned TypeScript source without loading application imports
const parse = (path) => ts.createSourceFile(
  path,
  fs.readFileSync(path, "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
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
  if (matches.length !== 1) {
    throw new Error(`demand-shock cohort declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const source = [
  declarationSource(mathFile, "constrain"),
  declarationSource(daypartFile, "getForecastDaypart"),
  declarationSource(shockFile, "FORECAST_TIME_ZONE"),
  declarationSource(shockFile, "FINALIZATION_LAG_SECONDS"),
  declarationSource(shockFile, "RECENT_WINDOW_DAYS"),
  declarationSource(shockFile, "HISTORY_WINDOW_YEARS"),
  declarationSource(shockFile, "REFERENCE_HALF_LIFE_SECONDS"),
  declarationSource(shockFile, "RECENT_HALF_LIFE_SECONDS"),
  declarationSource(shockFile, "MIN_REFERENCE_ROWS"),
  declarationSource(shockFile, "MIN_REFERENCE_EFFECTIVE_SIZE"),
  declarationSource(shockFile, "MIN_RECENT_ROWS"),
  declarationSource(shockFile, "MIN_RECENT_EFFECTIVE_SIZE"),
  declarationSource(shockFile, "MIN_RECENT_SERVICE_DATES"),
  declarationSource(shockFile, "REGIME_SHRINK_PRIOR"),
  declarationSource(shockFile, "MAX_REGIME_DELTA"),
  declarationSource(shockFile, "toPacificTime"),
  declarationSource(shockFile, "getServiceDate"),
  declarationSource(shockFile, "constrainShare"),
  declarationSource(shockFile, "getWeightedMean"),
  declarationSource(shockFile, "getHalfLifeWeight"),
  declarationSource(shockFile, "getEffectiveSampleSize"),
  declarationSource(shockFile, "normalizeOccupiedShare"),
  declarationSource(shockFile, "getDemandBucket"),
  declarationSource(shockFile, "getCircularHourDistance"),
  declarationSource(shockFile, "getDirectionKey"),
  declarationSource(shockFile, "getDirectionBucketKey"),
  declarationSource(shockFile, "getTimeStartIndex"),
  declarationSource(shockFile, "getRowsInTimeRange"),
  declarationSource(shockFile, "getComparableDemandRows"),
  declarationSource(shockFile, "getMonthDistance"),
  declarationSource(shockFile, "getHourWeight"),
  declarationSource(shockFile, "getBaseOccupiedShare"),
  declarationSource(shockFile, "getReferenceStats"),
  declarationSource(shockFile, "getIncrementalRegimeSignal"),
  declarationSource(shockFile, "getRecentRegimeSignal"),
  `module.exports = { getBaseOccupiedShare, getReferenceStats, getRecentRegimeSignal };`,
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
vm.runInNewContext(transpiled.outputText, {
  DateTime,
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;

// encode exact binary64 output while normalizing NaN payloads
const numberToken = (value) => {
  if (Number.isNaN(value)) return "nan";
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
// encode one established reference result
const referenceToken = (reference) => reference === null ? "null" : [
  `effective=${numberToken(reference.effectiveSampleSize)}`,
  `mean=${numberToken(reference.mean)}`,
  `size=${reference.sampleSize}`,
].join(";");
// encode one recent signal result
const signalToken = (signal) => signal === null ? "null" : [
  `base=${numberToken(signal.baseOccupiedShare)}`,
  `effective=${numberToken(signal.effectiveSampleSize)}`,
  `delta=${numberToken(signal.occupiedShareDelta)}`,
  `observed=${numberToken(signal.observedOccupiedShare)}`,
  `raw=${numberToken(signal.rawResidual)}`,
  `reference=${numberToken(signal.referenceOccupiedShare)}`,
  `size=${signal.sampleSize}`,
  `target=${numberToken(signal.targetOccupiedShare)}`,
].join(";");

const AS_OF = 1782154800;
const TARGET_TIME = 1782234000;
const DAY_SECONDS = 24 * 60 * 60;
const target = {
  arrivalId: "14",
  departureId: "5",
  departureTime: TARGET_TIME,
  targetCapacity: 100,
};
// construct one accepted indexed row with held bucket authority
const row = (time, occupiedShare, serviceDate) => ({
  adjustedDepartureTime: time,
  bucket: { daypart: "morning", hour: 10, serviceDate, weekday: 2 },
  crossing: {
    arrivalId: "14",
    departureId: "5",
    departureTime: time,
    driveUpCapacity: 100 * (1 - occupiedShare),
    isCancelled: false,
    reservableCapacity: 0,
    totalCapacity: 100,
  },
  month: 6,
});
const rows = [];
const referenceAges = [180, 360, 540, 720];
// retain exact source order within each accepted bucket
for (let index = 0; index < 20; index += 1) {
  const ageDays = referenceAges[index % referenceAges.length];
  rows.push(row(AS_OF - ageDays * DAY_SECONDS, 0.5, "2025-01-01"));
}
// retain two exact service dates for the recent gate
for (let index = 0; index < 8; index += 1) {
  const ageDays = index < 4 ? 7 : 14;
  rows.push(row(
    AS_OF - ageDays * DAY_SECONDS,
    0.7,
    index < 4 ? "2026-06-15" : "2026-06-08"
  ));
}
rows.sort((left, right) => left.adjustedDepartureTime - right.adjustedDepartureTime);
const bucketKey = "5-14:2:morning:10";
const history = {
  rowsByBucket: new Map([[bucketKey, rows]]),
  rowsByDirection: new Map([["5-14", rows]]),
};
const baseSamples = [{ driveUpCapacity: 60, reservableCapacity: 0, weight: 1 }];
const reference = helpers.getReferenceStats({
  anchorTime: TARGET_TIME,
  asOf: AS_OF,
  history,
  target,
  targetCapacity: 100,
});
const recent = helpers.getRecentRegimeSignal({
  asOf: AS_OF,
  baseSamples,
  history,
  target,
});

// verify actual Luxon calendar arithmetic delegated by the Rust port
const spring = DateTime.fromISO("2026-03-15T12:00:00", { zone: "America/Los_Angeles" });
const fall = DateTime.fromISO("2026-11-15T12:00:00", { zone: "America/Los_Angeles" });
const leap = DateTime.fromISO("2024-02-29T12:00:00", { zone: "America/Los_Angeles" });
if (spring.toSeconds() - spring.minus({ days: 21 }).toSeconds() !== 1810800) {
  throw new Error("spring Pacific calendar window drifted");
}
if (fall.toSeconds() - fall.minus({ days: 21 }).toSeconds() !== 1818000) {
  throw new Error("fall Pacific calendar window drifted");
}
if (leap.minus({ years: 2 }).toISODate() !== "2022-02-28") {
  throw new Error("leap-year Pacific calendar window drifted");
}

const lines = [
  `supported/base=${numberToken(helpers.getBaseOccupiedShare(baseSamples, 100))}`,
  `supported/reference=${referenceToken(reference)}`,
  `supported/recent=${signalToken(recent)}`,
];
// a fixed protocol count prevents silent loss of a semantic branch
if (lines.length !== 3) throw new Error("demand-shock cohort oracle count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run exact actual-source, sibling drift and Rust compiler checks."""
    # replaced tools or frozen authorities invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop at the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_demand_shock_cohorts.rs"
    tests = jobs / "forecast_demand_shock_cohorts_tests.rs"
    history = jobs / "forecast_demand_shock_history.rs"
    signal = jobs / "forecast_demand_shock_signal.rs"
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-demand-shock-cohorts-"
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
            f'    #[path = r"{source}"] pub mod forecast_demand_shock_cohorts;\n'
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
        test_filter = "jobs::forecast_demand_shock_cohorts::tests::"
        debug_output = run(
            debug_binary,
            test_filter,
            environment_values=sandbox_environment,
        )
        optimized_output = run(
            optimized_binary,
            test_filter,
            environment_values=sandbox_environment,
        )
        oracle_environment = sandbox_environment | {
            "FORECAST_DEMAND_SHOCK_COHORTS_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_demand_shock_cohorts::tests::closed_oracle_vectors"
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
    rust_count = passed_tests(debug_output, "demand-shock cohorts")
    optimized_count = passed_tests(optimized_output, "optimized demand-shock cohorts")
    # the exact focused count prevents an empty or broadened filter
    if rust_count != 6:
        raise RuntimeError(f"demand-shock cohort test count changed: {rust_count}")
    # compiler modes must execute the same complete focused suite
    if optimized_count != rust_count:
        raise RuntimeError("optimized demand-shock cohort count differs from debug")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "demand-shock cohort oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"demand-shock cohorts: {rust_count} Rust tests passed in debug and "
        "opt-level=3; 3 exact TypeScript/Luxon vectors matched with Pacific DST "
        "and leap-year window assertions (no database, provider, worker, credential "
        "or network)"
    )


if __name__ == "__main__":
    main()
