#!/usr/bin/env python3
"""Verify paired historical sample preparation against actual TypeScript boundaries."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical preparation oracle begin"
ORACLE_END = "forecast historical preparation oracle end"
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
    / "server/models/Crossing.ts": "990666b3cc643c3ab70c7831e68ccf75968b34b1313a97d20d3a556ae0a402d1",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/jobs/forecast_historical_candidates.rs": "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    ROOT
    / "rust/src/jobs/forecast_historical_sample_weight.rs": "f263f0f193f4f43d29755ca787a68aea18541ec0f1a6eeab6e897b8124462a9f",
    ROOT
    / "rust/src/jobs/forecast_historical_sample_weight_tests.rs": "1bdda14a60e905418b773a5f674ddabe66dae6ba0d996c5564c05a7a76a7c8a6",
    ROOT
    / "rust/src/jobs/forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    ROOT
    / "rust/src/jobs/forecast_worker_input.rs": "0c9a29091d717cc14eaa65feacc33f0c991141917e5a1e0fe55e31d3a685bab3",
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
    """Extract the marker-delimited Rust preparation protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust preparation oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require pairing, early exit, lazy cache and accepted normalization."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "paired occurrence": "structForecastHistoricalPreparedOccurrence<'a>{normalized:NormalizedHistoricalCapacitySample,source:ForecastHistoricalComparableOccurrence<'a>,}",
        "raw validation": "letarrival_id=validate_route_id(",
        "nullable capacities": "capacities:ForecastHistoricalRawCapacities",
        "empty before work": "ifcomparable.is_empty(){returnOk(None);}letmutoccurrences",
        "stable order": "for(occurrence_index,source)incomparable.into_iter().enumerate()",
        "raw cache key": "cache.try_get_sample_weight(source.shared().departure_time,",
        "lazy miss": "||{projection.project_weight_crossing(target_departure_time,weight_occurrence)}",
        "typed miss": "ForecastHistoricalSamplePreparationError::WeightProjection{occurrence_index,source,}",
        "accepted weight": "calculate_forecast_historical_sample_weight(",
        "accepted normalization": "letnormalized=normalize_historical_sample(",
        "null arithmetic": "drive_up_capacity:source.raw_capacities().drive_up_capacity.unwrap_or(0.0)",
        "audit capacity from normalization": "target_capacity:target_total_capacity",
        "audit from paired rows": "ForecastHistoricalAuditSampleRef{occurrence}",
        "no detached audit rows": "occurrences:&'a[ForecastHistoricalPreparedOccurrence<'a>]",
    }
    # each anchor protects identity or source-visible effect order
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(
                f"historical preparation implementation drifted: {label}"
            )


def verify_typescript_shape() -> None:
    """Pin actual already-comparable, cache, normalize and audit sequencing."""
    source = "".join(
        (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8").split()
    )
    obligations = {
        "already comparable mode": "constcomparableCrossings=areCrossingsComparable?crossings:",
        "weight before guard": "constsamples:HistoricalSample[]=comparableCrossings.map((crossing)=>({crossing,driveUpCapacity:crossing.driveUpCapacity,reservableCapacity:crossing.reservableCapacity,weight:getSampleWeight(",
        "empty guard": "if(isEmpty(samples)){returnnull;}",
        "normalize after guard": "constnormalizedSamples=samples.map((sample)=>{",
        "accepted normalization": "returnnormalizeHistoricalSample(sample,targetTotalCapacity);",
        "audit after normalize": "if(routeContext.onInputAudit){routeContext.onInputAudit({",
        "paired audit index": "constcrossing=comparableCrossings[index];",
        "audit ID collapse": "id:crossingId??null",
        "adjustment after audit": "constdemandShockAdjustment=routeContext.demandShock?",
        "raw cache key": "constcacheKey=crossing.departureTime;constcachedWeight=route.sampleWeightCache?.get(cacheKey);",
        "cache before projection": "if(cachedWeight!==undefined){returncachedWeight;}constcrossingTime=DateTime.fromSeconds(",
    }
    # source drift stops actual normalization evidence before compilation
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"historical preparation TypeScript drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert extraction of exact TypeScript normalization and JS cache identity."""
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
  if (matches.length !== 1) throw new Error(`historical preparation declaration drifted: ${name}`);
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const extracted = [
  declarationSource(mathFile, "round"),
  declarationSource(mathFile, "constrain"),
  declarationSource(forecastFile, "normalizeHistoricalSample"),
  "module.exports = { normalizeHistoricalSample };",
].join("\n");
const transpiled = ts.transpileModule(extracted, {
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
const { normalizeHistoricalSample } = moduleRecord.exports;

// encode exact binary64 output while normalizing NaN payloads
const numberToken = (value) => {
  if (Number.isNaN(value)) return "nan";
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
const crossing = {
  arrivalId: 14,
  departureId: 5,
  departureTime: 123,
  driveUpCapacity: 50,
  hasReservations: true,
  id: 7,
  reservableCapacity: 20,
  totalCapacity: 100,
};
const normalized = normalizeHistoricalSample({
  crossing,
  driveUpCapacity: crossing.driveUpCapacity,
  reservableCapacity: crossing.reservableCapacity,
  weight: 1.2375,
}, 120);
const nullCrossing = {
  arrivalId: 14,
  departureId: 5,
  departureTime: 124,
  driveUpCapacity: null,
  hasReservations: false,
  id: null,
  reservableCapacity: null,
  totalCapacity: null,
};
const nullNormalized = normalizeHistoricalSample({
  crossing: nullCrossing,
  driveUpCapacity: nullCrossing.driveUpCapacity,
  reservableCapacity: nullCrossing.reservableCapacity,
  weight: 1.2375,
}, 120);
const audit = {
  arrivalId: crossing.arrivalId,
  departureId: crossing.departureId,
  id: crossing.id ?? null,
  driveUpCapacity: crossing.driveUpCapacity,
  normalizedDriveUpCapacity: normalized.driveUpCapacity,
  normalizedReservableCapacity: normalized.reservableCapacity,
  reservableCapacity: crossing.reservableCapacity,
  totalCapacity: crossing.totalCapacity,
  weight: normalized.weight,
};

// exercise the actual JavaScript SameValueZero Map identity used by the pinned source
const cache = new Map();
let projections = 0;
const cachedWeight = (key) => {
  const cached = cache.get(key);
  if (cached !== undefined) return cached;
  projections += 1;
  cache.set(key, 1.2375);
  return 1.2375;
};
const cachedSamples = [cachedWeight(0), cachedWeight(-0)];
const lines = [
  `normalized=drive=${numberToken(normalized.driveUpCapacity)};reserve=${numberToken(normalized.reservableCapacity)};weight=${numberToken(normalized.weight)}`,
  `audit=arrival=Int4(${audit.arrivalId});departure=Int4(${audit.departureId});id=Number(${audit.id.toFixed(1)});raw-drive=${numberToken(audit.driveUpCapacity)};raw-reserve=${numberToken(audit.reservableCapacity)};total=${numberToken(audit.totalCapacity)}`,
  `nullable=raw-drive=${nullCrossing.driveUpCapacity === null ? "null" : numberToken(nullCrossing.driveUpCapacity)};raw-reserve=${nullCrossing.reservableCapacity === null ? "null" : numberToken(nullCrossing.reservableCapacity)};total=${nullCrossing.totalCapacity === null ? "null" : numberToken(nullCrossing.totalCapacity)};normalized-drive=${numberToken(nullNormalized.driveUpCapacity)};normalized-reserve=${numberToken(nullNormalized.reservableCapacity)}`,
  `cache=entries=${cache.size};projections=${projections};samples=${cachedSamples.length}`,
];
// a fixed protocol count prevents silent loss of a preparation branch
if (lines.length !== 4) throw new Error("historical preparation oracle count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run actual-source, dependency, Clippy, debug and optimized checks."""
    # replaced tools or frozen authorities invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop at the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_sample_preparation.rs"
    tests = jobs / "forecast_historical_sample_preparation_tests.rs"
    weight = jobs / "forecast_historical_sample_weight.rs"
    statistics = jobs / "forecast_historical_capacity_statistics.rs"
    live_crossing = jobs / "forecast_live_crossing.rs"
    worker_input = jobs / "forecast_worker_input.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-preparation-"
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
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{live_crossing}"] pub mod forecast_live_crossing;\n'
            f'    #[path = r"{worker_input}"] pub mod forecast_worker_input;\n'
            f'    #[path = r"{statistics}"] pub mod forecast_historical_capacity_statistics;\n'
            f'    #[path = r"{weight}"] pub mod forecast_historical_sample_weight;\n'
            f'    #[path = r"{source}"] pub mod forecast_historical_sample_preparation;\n'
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
        test_filter = "jobs::forecast_historical_sample_preparation::tests::"
        debug_output = run(
            debug_binary, test_filter, environment_values=sandbox_environment
        )
        optimized_output = run(
            optimized_binary, test_filter, environment_values=sandbox_environment
        )
        weight_filter = "jobs::forecast_historical_sample_weight::tests::"
        debug_weight = run(
            debug_binary, weight_filter, environment_values=sandbox_environment
        )
        optimized_weight = run(
            optimized_binary, weight_filter, environment_values=sandbox_environment
        )
        oracle_environment = sandbox_environment | {
            "FORECAST_HISTORICAL_PREPARATION_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_historical_sample_preparation::tests::closed_oracle_vectors"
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
    rust_count = passed_tests(debug_output, "historical preparation")
    optimized_count = passed_tests(optimized_output, "optimized historical preparation")
    weight_count = passed_tests(debug_weight, "accepted sample weight")
    optimized_weight_count = passed_tests(
        optimized_weight, "optimized accepted sample weight"
    )
    # exact focused counts prevent empty or broadened filters
    if rust_count != 9 or weight_count != 7:
        raise RuntimeError(
            f"historical preparation counts changed: preparation={rust_count}, weight={weight_count}"
        )
    # compiler modes must execute the same complete focused suites
    if optimized_count != rust_count or optimized_weight_count != weight_count:
        raise RuntimeError("optimized historical preparation counts differ from debug")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "historical preparation oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"historical preparation: {rust_count} preparation and {weight_count} accepted "
        "weight tests passed in debug and opt-level=3; 4 actual TypeScript preparation "
        "vectors matched (no database, provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
