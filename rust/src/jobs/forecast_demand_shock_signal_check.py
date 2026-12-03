#!/usr/bin/env python3
"""Compare pure Rust demand-shock signal math with exact TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast demand shock signal oracle begin"
ORACLE_END = "forecast demand shock signal oracle end"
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
    / "server/lib/forecastDemandShock.ts": "a7d89d65abf2630ed5c348b07a684f023fc2aae94c4365f042b34c72ee77599f",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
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
        raise RuntimeError(f"Rust demand-shock oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require explicit pow2 custody and all source branch boundaries."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "typed primitive": "traitForecastDemandShockPow2Port",
        "injected primitive": "pow2.pow2(-age_seconds/half_life_seconds)",
        "finite weights": "if!weight.is_finite()||*weight<=0.0{continue;}",
        "stable sort": "selected.sort_by(",
        "top five": "selected.truncate(MAX_SAME_DAY_ROWS)",
        "minimum three": "ifselected.len()<MIN_SAME_DAY_ROWS{returnNone;}",
        "six-hour horizon": "hours_until_target<=SAME_DAY_TARGET_HORIZON_HOURS",
        "strict material threshold": "ifregularized.abs()<MIN_MATERIAL_DELTA",
    }
    # every anchor prevents hidden cohort selection or fallback drift
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"demand-shock signal composition drifted: {label}")
    # the module must not silently choose Rust's non-identical constant-base primitive
    if ".powf(" in compact or ".exp2(" in compact:
        raise RuntimeError("demand-shock signal hid an unproven native pow2 primitive")


def verify_typescript_shape() -> None:
    """Pin the exact TypeScript signal chain and filtering boundaries."""
    source = "".join(
        (ROOT / "server/lib/forecastDemandShock.ts").read_text(encoding="utf-8").split()
    )
    obligations = {
        "half-life validation": "!Number.isFinite(ageSeconds)||!Number.isFinite(halfLifeSeconds)||ageSeconds<0||halfLifeSeconds<=0",
        "effective filter": "if(!Number.isFinite(weight)||weight<=0){return;}",
        "same-day stable selection": ".sort((left,right)=>left.ageMinutes-right.ageMinutes).slice(0,MAX_SAME_DAY_ROWS)",
        "same-day horizon": "hoursUntilTarget>0&&hoursUntilTarget<=SAME_DAY_TARGET_HORIZON_HOURS",
        "asymmetric shrink": "return-MAX_COMBINED_DELTA*magnitude*magnitude",
        "strict material threshold": "Math.abs(regularized)<MIN_MATERIAL_DELTA?0:regularized",
    }
    # source drift must stop the actual-function oracle before compilation
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"demand-shock TypeScript source drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert AST extraction of the exact TypeScript signal functions."""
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
    throw new Error(`demand-shock signal declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const source = [
  declarationSource(mathFile, "constrain"),
  declarationSource(shockFile, "SAME_DAY_HALF_LIFE_SECONDS"),
  declarationSource(shockFile, "SAME_DAY_TARGET_HORIZON_HOURS"),
  declarationSource(shockFile, "MIN_SAME_DAY_ROWS"),
  declarationSource(shockFile, "MAX_SAME_DAY_ROWS"),
  declarationSource(shockFile, "REGIME_SHRINK_PRIOR"),
  declarationSource(shockFile, "SAME_DAY_SHRINK_PRIOR"),
  declarationSource(shockFile, "MAX_REGIME_DELTA"),
  declarationSource(shockFile, "MAX_SAME_DAY_DELTA"),
  declarationSource(shockFile, "MAX_COMBINED_DELTA"),
  declarationSource(shockFile, "MIN_MATERIAL_DELTA"),
  declarationSource(shockFile, "constrainShare"),
  declarationSource(shockFile, "getWeightedMean"),
  declarationSource(shockFile, "getHalfLifeWeight"),
  declarationSource(shockFile, "getEffectiveSampleSize"),
  declarationSource(shockFile, "normalizeOccupiedShare"),
  declarationSource(shockFile, "getIncrementalRegimeSignal"),
  declarationSource(shockFile, "getSameDaySignal"),
  declarationSource(shockFile, "regularizeDemandShockDelta"),
  declarationSource(shockFile, "combineDemandShockSignals"),
  `module.exports = {
    getHalfLifeWeight,
    getEffectiveSampleSize,
    normalizeOccupiedShare,
    getIncrementalRegimeSignal,
    getSameDaySignal,
    regularizeDemandShockDelta,
    combineDemandShockSignals,
  };`,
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

// encode exact binary64 output while normalizing NaN payloads
const numberToken = (value) => {
  if (Number.isNaN(value)) return "nan";
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};
// encode one nullable numeric field
const optionalNumberToken = (value) => value === null ? "null" : numberToken(value);
// encode one complete signal in source field order
const signalToken = (signal) => signal === null ? "null" : [
  `base=${optionalNumberToken(signal.baseOccupiedShare)}`,
  `effective=${numberToken(signal.effectiveSampleSize)}`,
  `delta=${numberToken(signal.occupiedShareDelta)}`,
  `observed=${numberToken(signal.observedOccupiedShare)}`,
  `raw=${numberToken(signal.rawResidual)}`,
  `reference=${numberToken(signal.referenceOccupiedShare)}`,
  `size=${signal.sampleSize}`,
  `target=${optionalNumberToken(signal.targetOccupiedShare)}`,
].join(";");
// build one held same-day residual occurrence
const sameDaySample = (ageMinutes, observedOccupiedShare, referenceOccupiedShare) => ({
  ageMinutes, observedOccupiedShare, referenceOccupiedShare,
});

const regime = helpers.getIncrementalRegimeSignal({
  baseOccupiedShare: 0.4,
  effectiveSampleSize: 4,
  observedOccupiedShare: 0.7,
  referenceOccupiedShare: 0.5,
  sampleSize: 8,
});
const sameDaySamples = [
  sameDaySample(30, 0.8, 0.4),
  sameDaySample(10, 0.7, 0.5),
  sameDaySample(20, 0.6, 0.5),
  sameDaySample(40, 0.9, 0.5),
  sameDaySample(5, 0.4, 0.5),
  sameDaySample(50, 1, 0),
  sameDaySample(Number.NaN, 1, 0),
];
const sameDay = helpers.getSameDaySignal({ hoursUntilTarget: 2, samples: sameDaySamples });
const sameDaySix = helpers.getSameDaySignal({ hoursUntilTarget: 6, samples: sameDaySamples });
const adjustment = helpers.combineDemandShockSignals(regime, sameDay);
const normalized = helpers.normalizeOccupiedShare(
  { driveUpCapacity: 50, reservableCapacity: 25, totalCapacity: 100 },
  200
);
const tied = [
  sameDaySample(10, 0, 0),
  sameDaySample(10, 0, 0),
  sameDaySample(10, 0, 0),
  sameDaySample(10, 0, 0),
  sameDaySample(10, 0, 0),
  sameDaySample(10, 1, 0),
];
const stableTie = helpers.getSameDaySignal({ hoursUntilTarget: 2, samples: tied });
const negative = Array.from({ length: 3 }, () => sameDaySample(0, 0, 1));
const zeroHorizon = helpers.getSameDaySignal({ hoursUntilTarget: 0, samples: negative });
const pastHorizon = helpers.getSameDaySignal({
  hoursUntilTarget: 6.000000000000001,
  samples: sameDaySamples,
});
const capped = helpers.getSameDaySignal({
  hoursUntilTarget: 2,
  samples: Array.from({ length: 5 }, () => sameDaySample(0, 1, 0)),
});
const materialTemplate = {
  baseOccupiedShare: null,
  effectiveSampleSize: 1,
  occupiedShareDelta: 0.01,
  observedOccupiedShare: 0,
  rawResidual: 0,
  referenceOccupiedShare: 0,
  sampleSize: 3,
  targetOccupiedShare: null,
};
const exactMaterial = helpers.combineDemandShockSignals(materialTemplate, null);
const negativeMaterial = helpers.combineDemandShockSignals(
  { ...materialTemplate, occupiedShareDelta: -0.05 },
  null
);
const negativeImmaterial = helpers.combineDemandShockSignals(
  { ...materialTemplate, occupiedShareDelta: -0.049 },
  null
);
const invalidNormalized = helpers.normalizeOccupiedShare(
  { driveUpCapacity: 0, reservableCapacity: null, totalCapacity: 100 },
  0
);
const nanNormalized = helpers.normalizeOccupiedShare(
  { driveUpCapacity: 0, reservableCapacity: null, totalCapacity: Number.NaN },
  100
);
const lines = [
  `supported/half-life=${numberToken(helpers.getHalfLifeWeight(1234, 5678))},${numberToken(helpers.getHalfLifeWeight(90, 90))}`,
  `supported/effective=${numberToken(helpers.getEffectiveSampleSize([1, Number.NaN, -1, 0, Number.POSITIVE_INFINITY, 2]))}`,
  `supported/normalize=${optionalNumberToken(normalized)}`,
  `supported/regime=${signalToken(regime)}`,
  `supported/same-day=${signalToken(sameDay)}`,
  `supported/same-day-six=${signalToken(sameDaySix)}`,
  `supported/combine=delta=${numberToken(adjustment.occupiedShareDelta)};recent=${signalToken(adjustment.recentRegime)};same=${signalToken(adjustment.sameDay)}`,
  `supported/boundaries=tie=${numberToken(stableTie.rawResidual)};zero-horizon=${numberToken(zeroHorizon.occupiedShareDelta)};past-horizon=${numberToken(pastHorizon.occupiedShareDelta)};cap=${numberToken(capped.occupiedShareDelta)};positive-material=${numberToken(exactMaterial.occupiedShareDelta)};negative-material=${numberToken(negativeMaterial.occupiedShareDelta)};negative-immaterial=${numberToken(negativeImmaterial.occupiedShareDelta)};invalid-normalize=${optionalNumberToken(invalidNormalized)};nan-normalize=${optionalNumberToken(nanNormalized)}`,
];
// a fixed protocol count prevents silent loss of a semantic branch
if (lines.length !== 8) throw new Error("demand-shock signal oracle count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def pow2_boundary_oracle_source() -> str:
    """Return exact Node observations for known native Rust one-ULP divergences."""
    return r""""use strict";
const cases = [[1179, 5400], [82, 604800], [7373, 15552000]];
const bytes = new ArrayBuffer(8);
const view = new DataView(bytes);
// emit exact source primitive bits for each diagnostic case
for (const [age, halfLife] of cases) {
  view.setFloat64(0, 2 ** (-age / halfLife), false);
  process.stdout.write(`${view.getBigUint64(0, false).toString(16).padStart(16, "0")}\n`);
}
"""


def verify_pow2_boundary(
    scratch: Path,
    environment_values: dict[str, str],
) -> int:
    """Prove native Rust powf is not a bit-exact substitute for source pow2."""
    node_probe = scratch / "pow2-boundary.cjs"
    node_probe.write_text(pow2_boundary_oracle_source(), encoding="utf-8")
    source_bits = run(
        NODE, node_probe, environment_values=environment_values
    ).splitlines()
    rust_probe = scratch / "pow2-boundary.rs"
    rust_probe.write_text(
        "fn main() {\n"
        "    let arguments = std::env::args().collect::<Vec<_>>();\n"
        '    let age = arguments[1].parse::<f64>().expect("numeric age");\n'
        '    let half_life = arguments[2].parse::<f64>().expect("numeric half-life");\n'
        '    println!("{:016x}", 2.0_f64.powf(-age / half_life).to_bits());\n'
        "}\n",
        encoding="utf-8",
    )
    rust_binary = scratch / "pow2-boundary"
    run(
        RUST / "rustc",
        "--edition=2024",
        "-O",
        "-D",
        "warnings",
        rust_probe,
        "-o",
        rust_binary,
        environment_values=environment_values,
    )
    cases = [(1179, 5400), (82, 604800), (7373, 15552000)]
    native_bits = [
        run(
            rust_binary,
            age,
            half_life,
            environment_values=environment_values,
        ).strip()
        for age, half_life in cases
    ]
    # the pinned diagnostic must retain three observed one-ULP divergences
    if len(source_bits) != len(cases) or len(native_bits) != len(cases):
        raise RuntimeError("pow2 boundary diagnostic count drifted")
    # each case proves both nonidentity and the precise measured primitive gap
    for source, native in zip(source_bits, native_bits, strict=True):
        if source == native or abs(int(source, 16) - int(native, 16)) != 1:
            raise RuntimeError(
                f"pow2 primitive boundary changed: source={source} native={native}"
            )
    return len(cases)


def main() -> None:
    """Run exact actual-source, primitive-boundary and Rust compiler checks."""
    # replaced tools or pinned sources invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop at the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_demand_shock_signal.rs"
    tests = jobs / "forecast_demand_shock_signal_tests.rs"
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-demand-shock-signal-"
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
        boundary_count = verify_pow2_boundary(scratch, sandbox_environment)
        oracle = scratch / "oracle.cjs"
        oracle.write_text(actual_oracle_source(), encoding="utf-8")
        typescript_protocol = run(
            NODE, oracle, environment_values=sandbox_environment
        ).strip()
        harness = scratch / "harness.rs"
        debug_binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{source}"] pub mod forecast_demand_shock_signal;\n',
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
            "forecast_demand_shock_signal::tests::",
            environment_values=sandbox_environment,
        )
        optimized_output = run(
            optimized_binary,
            "forecast_demand_shock_signal::tests::",
            environment_values=sandbox_environment,
        )
        oracle_environment = sandbox_environment | {
            "FORECAST_DEMAND_SHOCK_SIGNAL_EMIT_ORACLE": "1"
        }
        debug_oracle = run(
            debug_binary,
            "forecast_demand_shock_signal::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment_values=oracle_environment,
        )
        optimized_oracle = run(
            optimized_binary,
            "forecast_demand_shock_signal::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            environment_values=oracle_environment,
        )
    rust_count = passed_tests(debug_output, "demand-shock signal")
    optimized_count = passed_tests(optimized_output, "optimized demand-shock signal")
    # the exact focused count prevents an empty or broadened filter
    if rust_count != 7:
        raise RuntimeError(f"demand-shock signal test count changed: {rust_count}")
    # compiler modes must execute the same complete focused suite
    if optimized_count != rust_count:
        raise RuntimeError("optimized demand-shock signal count differs from debug")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # supported vectors must match actual TypeScript in both compiler modes
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "demand-shock signal oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"demand-shock signal: {rust_count} Rust tests passed in debug and "
        f"opt-level=3; 8 exact TypeScript vectors matched; {boundary_count} "
        "native pow2 one-ULP divergences remain explicitly injected (no database, "
        "provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
