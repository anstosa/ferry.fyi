#!/usr/bin/env python3
"""Verify Rust historical explanations against actual TypeScript functions."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical factors oracle begin"
ORACLE_END = "forecast historical factors oracle end"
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
    / "server/migrations/20190627021500-create-crossing.js": "f4d12451e6f75ff04e5548637ef947ef625a3eaeb3605caba47453ae8c7c1a57",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/jobs/forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    ROOT
    / "rust/src/jobs/forecast_peak_calibration.rs": "70603a6ba5b2c78663f2ecc432cd83686473913c3e51b965dc1d56b6df28effa",
    ROOT
    / "rust/src/jobs/forecast_historical_numeric_pipeline.rs": "d3b0c5a7d1c4f5ea18dcc0c7adb9e81c54a67358d27f30be5d6d68add6eaffa3",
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
    """Extract the marker-delimited Rust explanation protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust historical factor oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Require exact admitted counts, final calibration and source factor order."""
    compact = "".join(source.read_text(encoding="utf-8").split())
    obligations = {
        "safe count": "ifvalue<=MAX_SAFE_INTEGER{Some(Self(value))}else{None}",
        "raw count before scan": "lettotal_sailings=ForecastHistoricalCount::from_usize(departure_times.len()).ok_or(",
        "empty raw summary": "ifdeparture_times.is_empty(){returnOk(zero_record_summary());}",
        "missing range": "let(Some(earliest),Some(latest))=(earliest_departure,latest_departure)else{",
        "final calibration route": "matchnumeric.calibration.route_class",
        "final calibration risk": "numeric.calibration.full_risk!=ForecastFullRisk::Low",
        "historical first": "letmutfactors=vec![ForecastFactor{detail:get_historical_pattern_detail(",
        "school before summer": "ifprofile.school_break_pressure>0.0{",
        "summer before sports": "ifprofile.summer_weekend_pressure>0.0{",
        "holiday priority": "ifprofile.is_holiday_date||profile.days_until_holiday==Some(1.0)",
        "bias threshold": "learned_bias>=1.05",
        "peak last": "ifnumeric.calibration.should_use_peak_capacity",
        "grouping": "forgroup_startin(first_group..digits.len()).step_by(3)",
    }
    # every anchor protects output ordering or an admitted numeric boundary
    for label, obligation in obligations.items():
        if obligation not in compact:
            raise RuntimeError(f"historical factor implementation drifted: {label}")


def verify_typescript_shape() -> None:
    """Pin actual summary and historical factor source order."""
    source = "".join(
        (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8").split()
    )
    obligations = {
        "empty raw": "if(isEmpty(crossings)){return{historyYears:0,totalSailings:0};}",
        "range missing": "if(!totalSailings||earliestDeparture===null||latestDeparture===null)",
        "minimum one year": "Math.max(1,Math.ceil((latestDeparture-earliestDeparture)/HISTORY_YEAR_SECONDS))",
        "historical first": "constfactors:ForecastFactor[]=[{detail:getHistoricalPatternDetail(",
        "school": "if(profile.calendar.schoolBreakPressure>0)",
        "summer": "if(profile.calendar.summerWeekendPressure>0)",
        "sports": "if(profile.calendar.sportsEventPressure>0)",
        "holiday priority": "if(profile.isHolidayDate||profile.daysUntilHoliday===1)",
        "risk bias": 'if(calibration.fullRisk!=="low"||learnedBias>=1.05)',
        "peak": "if(calibration.shouldUsePeakCapacity)",
    }
    # source drift stops the actual-function oracle before compilation
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"historical factor TypeScript drifted: {label}")


def actual_oracle_source() -> str:
    """Return inert AST extraction of exact TypeScript summary and factor functions."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

// parse the pinned forecast source without application imports
const path = "server/lib/forecast.ts";
const sourceFile = ts.createSourceFile(
  path, fs.readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
// extract one unambiguous top-level variable declaration
const declarationSource = (name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  if (matches.length !== 1) throw new Error(`historical factor declaration drifted: ${name}`);
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const extracted = [
  declarationSource("HISTORY_YEAR_SECONDS"),
  declarationSource("FORECAST_COUNT_FORMATTER"),
  "const isEmpty = (input) => input.length === 0;",
  declarationSource("formatForecastCount"),
  declarationSource("getForecastPlural"),
  declarationSource("getHistoricalRecordSummary"),
  declarationSource("getHistoricalRecordSummaryFromRange"),
  declarationSource("getHistoricalPatternDetail"),
  declarationSource("getHistoricalForecastFactors"),
  "module.exports = { getHistoricalRecordSummary, getHistoricalRecordSummaryFromRange, getHistoricalPatternDetail, getHistoricalForecastFactors };",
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
vm.runInNewContext(transpiled.outputText, { Intl, module: moduleRecord, exports: moduleRecord.exports });
const helpers = moduleRecord.exports;

// encode factor fields in exact source result order
const factorToken = (factors) => factors.map(
  (factor) => `${factor.label}|${factor.impact}|${factor.detail}`
).join(";;");
const summaryToken = (summary) => `years=${summary.historyYears};total=${summary.totalSailings}`;
const neutralProfile = () => ({
  calendar: { schoolBreakPressure: 0, sportsEventPressure: 0, summerWeekendPressure: 0 },
  daysUntilHoliday: null,
  holidayName: null,
  isHolidayDate: false,
  isHolidayWindow: false,
  schoolBreakName: null,
  sportsTeamName: null,
});
const raw = helpers.getHistoricalRecordSummary([
  { departureTime: 31557601 }, { departureTime: 100 }, { departureTime: 0 },
]);
const missing = helpers.getHistoricalRecordSummaryFromRange({
  earliestDeparture: null, latestDeparture: 10, totalSailings: 7,
});
const groupedSummary = { historyYears: 2, totalSailings: Number.MAX_SAFE_INTEGER };
const grouped = helpers.getHistoricalPatternDetail({ recordSummary: groupedSummary, sampleSize: 1234 });
const completeProfile = {
  calendar: { schoolBreakPressure: 0.1, sportsEventPressure: 0.2, summerWeekendPressure: 0.3 },
  daysUntilHoliday: 1,
  holidayName: "",
  isHolidayDate: true,
  isHolidayWindow: true,
  schoolBreakName: "",
  sportsTeamName: null,
};
const complete = helpers.getHistoricalForecastFactors({
  calibration: { fullRisk: "high", routeClass: "reservation", shouldUsePeakCapacity: true },
  persistedCalibration: undefined,
  profile: completeProfile,
  recordSummary: { historyYears: 1, totalSailings: 1 },
  sampleSize: 1,
});
const bias = helpers.getHistoricalForecastFactors({
  calibration: { fullRisk: "low", routeClass: "standard", shouldUsePeakCapacity: false },
  persistedCalibration: { fullBias: 1.05 },
  profile: neutralProfile(),
  recordSummary: { historyYears: 1, totalSailings: 2 },
  sampleSize: 2,
});
const lines = [
  `summary/raw=${summaryToken(raw)}`,
  `summary/missing=${summaryToken(missing)}`,
  `pattern/grouped=${grouped}`,
  `factors/complete=${factorToken(complete)}`,
  `factors/bias=${factorToken(bias)}`,
];
// a fixed protocol count prevents silent loss of a semantic branch
if (lines.length !== 5) throw new Error("historical factor oracle count drifted");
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
    source = jobs / "forecast_historical_factors.rs"
    tests = jobs / "forecast_historical_factors_tests.rs"
    statistics = jobs / "forecast_historical_capacity_statistics.rs"
    peak = jobs / "forecast_peak_calibration.rs"
    numeric = jobs / "forecast_historical_numeric_pipeline.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)
    verify_typescript_shape()

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-factors-"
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
            f'    #[path = r"{statistics}"] pub mod forecast_historical_capacity_statistics;\n'
            f'    #[path = r"{peak}"] pub mod forecast_peak_calibration;\n'
            f'    #[path = r"{numeric}"] pub mod forecast_historical_numeric_pipeline;\n'
            f'    #[path = r"{source}"] pub mod forecast_historical_factors;\n'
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
        test_filter = "jobs::forecast_historical_factors::tests::"
        debug_output = run(
            debug_binary, test_filter, environment_values=sandbox_environment
        )
        optimized_output = run(
            optimized_binary, test_filter, environment_values=sandbox_environment
        )
        oracle_environment = sandbox_environment | {
            "FORECAST_HISTORICAL_FACTORS_EMIT_ORACLE": "1"
        }
        oracle_test = "jobs::forecast_historical_factors::tests::closed_oracle_vectors"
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
    rust_count = passed_tests(debug_output, "historical factors")
    optimized_count = passed_tests(optimized_output, "optimized historical factors")
    # the exact focused count prevents an empty or broadened filter
    if rust_count != 7:
        raise RuntimeError(f"historical factor test count changed: {rust_count}")
    # compiler modes must execute the same complete focused suite
    if optimized_count != rust_count:
        raise RuntimeError("optimized historical factor count differs from debug")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both compiler modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "historical factor oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        f"historical factors: {rust_count} Rust tests passed in debug and opt-level=3; "
        "5 actual TypeScript summary/factor vectors matched "
        "(no database, provider, worker, credential or network)"
    )


if __name__ == "__main__":
    main()
