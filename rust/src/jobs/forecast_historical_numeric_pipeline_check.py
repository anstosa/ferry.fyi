#!/usr/bin/env python3
"""Compare the isolated Rust historical numeric stage with exact TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical numeric oracle begin"
ORACLE_END = "forecast historical numeric oracle end"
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
    / "rust/src/jobs/forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    ROOT
    / "rust/src/jobs/forecast_peak_calibration.rs": "70603a6ba5b2c78663f2ecc432cd83686473913c3e51b965dc1d56b6df28effa",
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
    """Extract the marker-delimited Rust oracle protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust numeric oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require composition through the two independently accepted authorities."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "accepted sample": "NormalizedHistoricalCapacitySample",
        "accepted mean": "weighted_mean(&drive_values)",
        "accepted peak": "get_peak_demand_capacity(",
        "normal empty": "returnOk(None)",
        "typed peak hold": "PeakCapacity(ForecastPeakCapacityError)",
        "explicit candidate": "Candidate{adjustment:Option<ForecastHeldDemandShockAdjustment>",
        "candidate zero delta": "adjustment.map_or(0.0,|value|value.occupied_share_delta)",
        "original weight": "forsampleinnormalized_samples{original_weight+=sample.weight;}",
    }
    # every anchor prevents a private statistics fork or fallback estimate
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"historical numeric composition drifted: {label}")


def verify_typescript_shape() -> None:
    """Pin the exact source chain composed by this isolated numeric stage."""
    forecast = "".join(
        (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8").split()
    )
    shock = "".join(
        (ROOT / "server/lib/forecastDemandShock.ts").read_text(encoding="utf-8").split()
    )
    forecast_obligations = {
        "empty null": "if(isEmpty(samples)){returnnull;}",
        "candidate context": "constcandidateFullProbability=routeContext.demandShock?regularizeDemandShockProbability(",
        "zero adjustment": "demandShockAdjustment?.occupiedShareDelta??0",
        "original sample size": "sampleSize:samples.length",
        "original weight": "samples.reduce((total,{weight})=>total+weight,0)",
    }
    shock_obligations = {
        "asymmetric regularization": "occupiedShareDelta>0?linearWeight*(2-linearWeight):linearWeight*linearWeight",
        "drive first": "constdriveUpReduction=Math.min(capacity.driveUpCapacity,occupiedVehicleDelta)",
        "source rounding": "constoccupiedVehicleDelta=Math.round(boundedDelta*targetCapacity)",
        "alignment threshold": "constfirstNonStrictCapacity=Math.floor(targetCapacity*0.02)+1",
    }
    # source drift must stop the actual-function oracle before compilation
    for label, obligation in forecast_obligations.items():
        if obligation not in forecast:
            raise RuntimeError(f"forecast numeric source drifted: {label}")
    # demand-shock source drift has the same fail-closed boundary
    for label, obligation in shock_obligations.items():
        if obligation not in shock:
            raise RuntimeError(f"forecast demand-shock source drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert AST extraction of the exact private TypeScript functions."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

// parse one pinned TypeScript source without loading its imports
const parse = (path) => ts.createSourceFile(
  path,
  fs.readFileSync(path, "utf8"),
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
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
  // missing or duplicate declarations invalidate the oracle
  if (matches.length !== 1) {
    throw new Error(`historical numeric declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const source = [
  declarationSource(mathFile, "constrain"),
  declarationSource(mathFile, "round"),
  declarationSource(forecastFile, "weightedMean"),
  declarationSource(forecastFile, "weightedQuantile"),
  declarationSource(forecastFile, "getAvailableCapacity"),
  declarationSource(forecastFile, "getWeightedShare"),
  declarationSource(forecastFile, "getRouteClass"),
  declarationSource(forecastFile, "getFullRisk"),
  declarationSource(forecastFile, "getPeakCalibration"),
  declarationSource(forecastFile, "splitAvailableCapacity"),
  declarationSource(forecastFile, "getPeakDemandCapacity"),
  declarationSource(shockFile, "MAX_COMBINED_DELTA"),
  declarationSource(shockFile, "regularizeDemandShockProbability"),
  declarationSource(shockFile, "alignDemandShockPointEstimate"),
  declarationSource(shockFile, "shiftCapacityForDemand"),
  declarationSource(shockFile, "shiftCapacitySamplesForDemand"),
  `// compose only the numeric portion after normalized ordered samples
  const numericPipeline = (samples, profile, targetCapacity, persistedCalibration, context) => {
    // empty comparable history is a normal no-estimate result
    if (samples.length === 0) return null;
    const adjustment = context.kind === "candidate" ? context.adjustment : undefined;
    const estimationSamples = adjustment
      ? shiftCapacitySamplesForDemand(samples, adjustment.occupiedShareDelta, targetCapacity)
      : samples;
    const meanCapacity = {
      driveUpCapacity: round(weightedMean(estimationSamples.map(({ driveUpCapacity, weight }) => ({ value: driveUpCapacity, weight })))),
      reservableCapacity: round(weightedMean(estimationSamples.map(({ reservableCapacity, weight }) => ({ value: reservableCapacity ?? 0, weight })))),
    };
    const demandCapacity = getPeakDemandCapacity(
      estimationSamples, meanCapacity, profile, targetCapacity, persistedCalibration
    );
    const candidateFullProbability = context.kind === "candidate"
      ? regularizeDemandShockProbability(
          context.baselineFullProbability,
          demandCapacity.calibration.fullProbability,
          adjustment?.occupiedShareDelta ?? 0
        )
      : demandCapacity.calibration.fullProbability;
    const candidateCalibration = {
      ...demandCapacity.calibration,
      fullProbability: candidateFullProbability,
      fullRisk: getFullRisk(candidateFullProbability),
    };
    const candidateCapacity = adjustment
      ? alignDemandShockPointEstimate(
          demandCapacity, candidateFullProbability, adjustment.occupiedShareDelta, targetCapacity
        )
      : demandCapacity;
    return {
      calibration: candidateCalibration,
      capacity: candidateCapacity,
      fullProbability: candidateFullProbability,
      fullRisk: candidateCalibration.fullRisk,
      routeClass: candidateCalibration.routeClass,
      sampleSize: samples.length,
      weight: round(samples.reduce((total, sample) => total + sample.weight, 0), 2),
    };
  };`,
  "module.exports = { numericPipeline };",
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
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const { numericPipeline } = moduleRecord.exports;

// encode exact binary64 outputs while normalizing NaN payloads
const numberToken = (value) => {
  if (Number.isNaN(value)) return "nan";
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
// encode one complete numeric estimate in source result order
const estimateToken = (estimate) => [
  `drive=${numberToken(estimate.capacity.driveUpCapacity)}`,
  `reserve=${estimate.capacity.reservableCapacity === null ? "null" : numberToken(estimate.capacity.reservableCapacity)}`,
  `prob=${numberToken(estimate.fullProbability)}`,
  `risk=${estimate.fullRisk}`,
  `route=${estimate.routeClass}`,
  `size=${estimate.sampleSize}`,
  `weight=${numberToken(estimate.weight)}`,
  `pressure=${numberToken(estimate.calibration.demandPressure)}`,
  `quantile=${numberToken(estimate.calibration.weightedQuantile)}`,
].join(";");
// build one normalized historical sample
const sample = (driveUpCapacity, reservableCapacity, hasReservations, weight) => ({
  driveUpCapacity, reservableCapacity, hasReservations, weight,
});
// build one neutral demand profile
const profile = () => ({
  calendar: { totalPressure: 0 },
  daysUntilHoliday: null,
  isHolidayDate: false,
  isHolidayWindow: false,
});
const baselineSamples = [
  sample(80, 20, false, 1.005),
  sample(80, 20, false, 2.005),
];
const baseline = numericPipeline(
  baselineSamples, profile(), 100, undefined, { kind: "baseline" }
);
const noAdjustment = numericPipeline(
  baselineSamples,
  profile(),
  100,
  undefined,
  { kind: "candidate", adjustment: undefined, baselineFullProbability: 0.6 }
);
const positive = numericPipeline(
  [sample(60, 20, false, 1)],
  profile(),
  100,
  undefined,
  {
    kind: "candidate",
    adjustment: { occupiedShareDelta: 0.1 },
    baselineFullProbability: 0.1,
  }
);
const negative = numericPipeline(
  [sample(10, 0, false, 1)],
  profile(),
  100,
  undefined,
  {
    kind: "candidate",
    adjustment: { occupiedShareDelta: -0.1 },
    baselineFullProbability: 0.2,
  }
);
const zeroAdjustment = numericPipeline(
  baselineSamples,
  profile(),
  100,
  undefined,
  {
    kind: "candidate",
    adjustment: { occupiedShareDelta: -0 },
    baselineFullProbability: 0.42,
  }
);
const nanProfile = profile();
nanProfile.calendar.totalPressure = Number.NaN;
const nanWithoutAdjustment = numericPipeline(
  [sample(80, 20, false, 1)],
  nanProfile,
  100,
  undefined,
  { kind: "candidate", adjustment: undefined, baselineFullProbability: 0.6 }
);
const cancellation = numericPipeline(
  [
    sample(80, 20, false, 1e16),
    sample(80, 20, false, 1),
    sample(80, 20, false, -1e16),
  ],
  profile(),
  100,
  undefined,
  { kind: "baseline" }
);
const lines = [
  `supported/baseline=${estimateToken(baseline)}`,
  `supported/candidate-no-adjustment=${estimateToken(noAdjustment)}`,
  `supported/positive=${estimateToken(positive)}`,
  `supported/negative=${estimateToken(negative)}`,
  `supported/zero-adjustment=${estimateToken(zeroAdjustment)}`,
  `supported/candidate-nan-no-adjustment=${estimateToken(nanWithoutAdjustment)}`,
  `supported/order-sensitive-weight=${estimateToken(cancellation)}`,
];
// a fixed protocol count prevents silent loss of a semantic branch
if (lines.length !== 7) throw new Error("historical numeric oracle count drifted");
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
    source = jobs / "forecast_historical_numeric_pipeline.rs"
    tests = jobs / "forecast_historical_numeric_pipeline_tests.rs"
    statistics = jobs / "forecast_historical_capacity_statistics.rs"
    peak = jobs / "forecast_peak_calibration.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-numeric-"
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
            f'#[path = r"{statistics}"] pub mod statistics_root;\n'
            f'#[path = r"{peak}"] pub mod peak_root;\n'
            "pub mod jobs {\n"
            "    pub use crate::statistics_root as forecast_historical_capacity_statistics;\n"
            "    pub use crate::peak_root as forecast_peak_calibration;\n"
            "}\n"
            f'#[path = r"{source}"] pub mod pipeline;\n',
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
        debug_output = run(
            debug_binary,
            "pipeline::tests::",
            environment_values=sandbox_environment,
        )
        optimized_output = run(
            optimized_binary,
            "pipeline::tests::",
            environment_values=sandbox_environment,
        )
        oracle_environment = sandbox_environment | {
            "FORECAST_HISTORICAL_NUMERIC_EMIT_ORACLE": "1"
        }
        debug_oracle = run(
            debug_binary,
            "pipeline::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment_values=oracle_environment,
        )
        optimized_oracle = run(
            optimized_binary,
            "pipeline::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment_values=oracle_environment,
        )
    rust_count = passed_tests(debug_output, "historical numeric pipeline")
    optimized_count = passed_tests(
        optimized_output, "optimized historical numeric pipeline"
    )
    # the exact focused count prevents an empty or broadened filter
    if rust_count != 9:
        raise RuntimeError(f"historical numeric test count changed: {rust_count}")
    # compiler modes must execute the same complete focused suite
    if optimized_count != rust_count:
        raise RuntimeError("optimized historical numeric count differs from debug")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "historical numeric oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"historical numeric pipeline: {rust_count} Rust tests passed in debug "
        "and opt-level=3; 7 exact TypeScript vectors matched (no database, "
        "provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
