#!/usr/bin/env python3
"""Compare exact TypeScript peak calibration with isolated Rust composition."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast peak calibration oracle begin"
ORACLE_END = "forecast peak calibration oracle end"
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
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
BASE_ENVIRONMENT = {
    "HOME": "/tmp/forecast-peak-calibration-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "NODE_PATH": str(ROOT / "node_modules"),
    "PATH": f"{NODE.parent}:{RUST}:/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
}


def run(*command: object, environment: dict[str, str] | None = None) -> str:
    """Run one pinned no-network process and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env=environment or BASE_ENVIRONMENT,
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
        raise RuntimeError(f"Rust peak oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require composition through the accepted historical statistics authority."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "accepted sample": "NormalizedHistoricalCapacitySample",
        "accepted quantile error": "WeightedQuantileError",
        "accepted route": "get_route_class",
        "accepted share": "get_weighted_share",
        "accepted mean": "weighted_mean",
        "accepted quantile": "weighted_quantile",
        "typed gate": "UnclassifiedQuantileDomain(WeightedQuantileError)",
        "nullable mean": "capacity:mean_capacity",
    }
    # each composition anchor prevents a private statistical fork
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"forecast peak composition drifted: {label}")


def actual_oracle_source() -> str:
    """Return an inert AST extraction of the exact private TypeScript functions."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const mathSource = fs.readFileSync("shared/lib/math.ts", "utf8");
const forecastFile = ts.createSourceFile(
  "forecast.ts", forecastSource, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
const mathFile = ts.createSourceFile(
  "math.ts", mathSource, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);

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
    throw new Error(`forecast peak declaration drifted: ${name}`);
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
  "module.exports = { getPeakCalibration, splitAvailableCapacity, getPeakDemandCapacity };",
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
const helpers = moduleRecord.exports;

// encode exact binary64 outputs while normalizing NaN payloads
const numberToken = (value) => {
  // JavaScript exposes no contractual NaN payload
  if (Number.isNaN(value)) return "nan";
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
const capacityToken = (capacity) =>
  `drive=${numberToken(capacity.driveUpCapacity)};reserve=${
    capacity.reservableCapacity === null
      ? "null"
      : numberToken(capacity.reservableCapacity)
  }`;
const calibrationToken = (calibration) => [
  `pressure=${numberToken(calibration.demandPressure)}`,
  `prob=${numberToken(calibration.fullProbability)}`,
  `risk=${calibration.fullRisk}`,
  `route=${calibration.routeClass}`,
  `peak=${Number(calibration.shouldUsePeakCapacity)}`,
  `full=${numberToken(calibration.weightedFullShare)}`,
  `fullish=${numberToken(calibration.weightedFullishShare)}`,
  `quantile=${numberToken(calibration.weightedQuantile)}`,
].join(";");
const sample = (driveUpCapacity, reservableCapacity, hasReservations, weight) => ({
  driveUpCapacity, reservableCapacity, hasReservations, weight,
});
const profile = () => ({
  calendar: { totalPressure: 0 },
  daysUntilHoliday: null,
  isHolidayDate: false,
  isHolidayWindow: false,
});

const ample = [sample(100, 0, false, 1)];
const mean = { driveUpCapacity: 60, reservableCapacity: null };
const nonPeak = helpers.getPeakDemandCapacity(ample, mean, profile(), 100);
const mixed = [sample(0, 0, false, 1), sample(100, 0, false, 1)];
const mixedPeak = helpers.getPeakDemandCapacity(mixed, mean, profile(), 100);
const split = helpers.splitAvailableCapacity(40, [
  sample(5, 5, false, 1),
  sample(20, 0, false, 3),
]);
const holidayProfile = profile();
holidayProfile.isHolidayDate = true;
holidayProfile.daysUntilHoliday = 1;
holidayProfile.isHolidayWindow = true;
const holiday = helpers.getPeakCalibration(ample, holidayProfile, 100, { fullBias: 100 });
const nanProfile = profile();
nanProfile.calendar.totalPressure = Number.NaN;
const nan = helpers.getPeakCalibration(ample, nanProfile, 100);
const lines = [
  `supported/non-peak=${capacityToken(nonPeak)};${calibrationToken(nonPeak.calibration)}`,
  `supported/mixed-peak=${capacityToken(mixedPeak)};${calibrationToken(mixedPeak.calibration)}`,
  `supported/split=${capacityToken(split)}`,
  `supported/holiday=${calibrationToken(holiday)}`,
  `supported/nan-pressure=${calibrationToken(nan)}`,
];
// a fixed protocol count prevents silent loss of a semantic branch
if (lines.length !== 5) throw new Error("forecast peak oracle count drifted");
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
    source = jobs / "forecast_peak_calibration.rs"
    tests = jobs / "forecast_peak_calibration_tests.rs"
    statistics = jobs / "forecast_historical_capacity_statistics.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-peak-calibration-"
    ) as directory:
        scratch = Path(directory)
        oracle = scratch / "oracle.cjs"
        oracle.write_text(actual_oracle_source(), encoding="utf-8")
        typescript_protocol = run(NODE, oracle).strip()
        harness = scratch / "harness.rs"
        debug_binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            f'#[path = r"{statistics}"] pub mod statistics_root;\n'
            "pub mod jobs {\n"
            "    pub use crate::statistics_root as forecast_historical_capacity_statistics;\n"
            "}\n"
            f'#[path = r"{source}"] pub mod forecast_peak_calibration;\n',
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", debug_binary)
        run(RUST / "rustc", "-O", *flags, "-o", optimized_binary)
        debug_output = run(debug_binary, "forecast_peak_calibration::tests::")
        optimized_output = run(optimized_binary, "forecast_peak_calibration::tests::")
        oracle_environment = BASE_ENVIRONMENT | {
            "FORECAST_PEAK_CALIBRATION_EMIT_ORACLE": "1"
        }
        debug_oracle = run(
            debug_binary,
            "forecast_peak_calibration::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment=oracle_environment,
        )
        optimized_oracle = run(
            optimized_binary,
            "forecast_peak_calibration::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment=oracle_environment,
        )
    rust_count = passed_tests(debug_output, "forecast peak calibration")
    optimized_count = passed_tests(
        optimized_output, "optimized forecast peak calibration"
    )
    if rust_count != 9:
        raise RuntimeError(
            f"forecast peak calibration test count changed: {rust_count}"
        )
    if optimized_count != rust_count:
        raise RuntimeError(
            "optimized forecast peak calibration count differs from debug"
        )
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "forecast peak calibration oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"forecast peak calibration: {rust_count} Rust tests passed in debug and "
        "opt-level=3; 5 actual TypeScript vectors matched (no database, provider, "
        "worker, credential or network)"
    )


if __name__ == "__main__":
    main()
