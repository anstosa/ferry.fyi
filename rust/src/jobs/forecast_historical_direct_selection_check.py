#!/usr/bin/env python3
"""Verify the raw historical selector against the actual TypeScript helpers."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical direct selection oracle begin"
ORACLE_END = "forecast historical direct selection oracle end"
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
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/jobs/forecast_historical_candidates.rs": "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    ROOT
    / "rust/src/jobs/forecast_historical_capacity_statistics.rs": "e9196b0adb480c2d10b42b41958a2684d78ab5258603b02815b7cdb339f1d0cc",
    ROOT
    / "rust/src/jobs/forecast_historical_sample_preparation.rs": "5cc7f298ea86819dd4a559281fdeab552542c69e179f0c529cfc93833678ebc9",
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
        "TZ": "America/Los_Angeles",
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
    # retain complete diagnostics for the first failed command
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
    # missing or empty filters provide no completion evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} summary missing or empty:\n{output}")
    return int(match.group(1))


def extract_rust_protocol(output: str) -> str:
    """Extract the marker-delimited Rust selector protocol."""
    # missing markers indicate harness drift instead of semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(f"Rust direct-selector oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Pin stable occurrence custody and exact source predicate ordering."""
    text = source.read_text(encoding="utf-8")
    # the selector must consume the accepted calendar boundary without replacing it
    for forbidden in (
        "America/Los_Angeles",
        "Pacific/",
        "chrono",
        "time::",
        "HashMap",
        ".sort",
        "arrival_id ==",
        "departure_id ==",
    ):
        # reject the first timezone, reordering or route-prefilter leak
        if forbidden in text:
            raise RuntimeError(f"direct historical selector widened scope: {forbidden}")
    compact = "".join(text.split())
    obligations = {
        "borrowed generic occurrences": "C:IntoIterator<Item=&'aT>",
        "reduced row owner": "implForecastHistoricalSelectionCrossingforForecastHistoricalCrossing<'_>",
        "empty before calendar": "ifcrossings.peek().is_none(){returnOk(Vec::new());}",
        "original position": "for(position,crossing)incrossings{",
        "future first": "ifcrossing_time.epoch_millis>=now.epoch_millis{continue;}",
        "cancellation second": "ifcrossing.is_cancelled(){continue;}",
        "nonwrapping hour": "crossing.hour().abs_diff(target.hour())",
        "date flags": "lettarget_is_holiday=is_holiday_date(target,holidays);letcrossing_is_holiday=is_holiday_date(crossing_time,holidays);",
        "date early return": "iftarget_is_holiday&&crossing_is_holiday{selected.push(",
        "invalid window stop": "ifinstant.local.is_none(){returnOk(false);}",
        "inclusive window": "foroffsetin-HOLIDAY_WINDOW_DAYS..=HOLIDAY_WINDOW_DAYS{",
        "weekday last": "crossing.weekday()==target.weekday()",
        "final identity": "ensure_projection_identity(&projection_identity,projection)?;Ok(selected)",
    }
    # every anchor preserves one observable source or custody invariant
    for label, obligation in obligations.items():
        # stop on the first missing invariant
        if obligation not in compact:
            raise RuntimeError(f"direct historical selector drifted: {label}")
    ordered = [
        compact.index("ifcrossing_time.epoch_millis>=now.epoch_millis"),
        compact.index("ifcrossing.is_cancelled"),
        compact.index("ifhour_distance.is_some_and"),
        compact.index("lettarget_is_holiday=is_holiday_date"),
        compact.index("lettarget_is_holiday_window=is_holiday_window_date"),
        compact.index("crossing.weekday()==target.weekday()"),
    ]
    # exact guard ordering is part of false-path behavior
    if ordered != sorted(ordered):
        raise RuntimeError("direct historical selector guard order changed")


def actual_oracle_source() -> str:
    """Return an inert extraction of the actual TypeScript selector helpers."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime: LuxonDateTime, Settings } = require("luxon");

Settings.defaultZone = "America/Los_Angeles";
const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const sourceFile = ts.createSourceFile(
  "forecast.ts", forecastSource, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
// extract one exact unambiguous top-level declaration
const declarationSource = (name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  // ambiguous or missing source helpers invalidate the oracle
  if (matches.length !== 1) throw new Error(`selector declaration drifted: ${name}`);
  return matches[0].getText(sourceFile);
};

let shiftOffsets = [];
let activeLabel = "unlabeled";
// proxy only records real Luxon plus calls while delegating every value operation
const wrap = (value, label) => new Proxy(value, {
  get(target, property) {
    // record only actual holiday-window local-day shifts
    if (property === "plus") {
      return ({ days }) => {
        shiftOffsets.push(days);
        return wrap(target.plus({ days }), label);
      };
    }
    const result = Reflect.get(target, property, target);
    return typeof result === "function" ? result.bind(target) : result;
  },
});
const DateTime = {
  fromSeconds(seconds) {
    return wrap(LuxonDateTime.fromSeconds(seconds), activeLabel);
  },
};
const names = [
  "HOLIDAY_WINDOW_DAYS", "isHolidayDate", "isHolidayWindowDate", "isComparableCrossing",
];
const extracted = `${names.map(declarationSource).join("\n")}
module.exports = { isComparableCrossing };`;
const transpiled = ts.transpileModule(extracted, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
// syntax diagnostics reject an incomplete source extraction
if (transpiled.diagnostics?.length) {
  throw new Error(ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
    getCanonicalFileName: (fileName) => fileName,
    getCurrentDirectory: () => process.cwd(),
    getNewLine: () => "\n",
  }));
}
const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  DateTime, module: moduleRecord, exports: moduleRecord.exports,
});
const { isComparableCrossing } = moduleRecord.exports;
const dt = (seconds, label) => wrap(LuxonDateTime.fromSeconds(seconds), label);
const row = (occurrence, departureTime, isCancelled = false) => ({
  occurrence, departureTime, isCancelled,
});
const holidays = {
  2025: new Set(["2025-01-01", "2025-12-25"]),
  2026: new Set(["2026-01-01", "2026-12-25"]),
  2027: new Set(["2027-01-01"]),
};
const NOW = 1767643200;
const rows = [
  row("dup-a", 1736186400), row("dup-b", 1736186400),
  row("noon", 1736193600), row("plus-two", 1736200800),
  row("plus-three", 1736204400), row("tuesday", 1736280000),
  row("christmas", 1766689200), row("new-year", 1735758000),
  row("christmas-window", 1766516400), row("new-year-window", 1767121200),
  row("future", 1767729600), row("equal-now", NOW),
  row("cancelled", 1736193600, true), row("nan", Number.NaN),
  row("fold-a", 1762072200), row("fold-b", 1762075800),
  row("late", 1736233200), row("early", 1736157600),
];
const targets = [
  ["normal-noon", NOW], ["normal-ten", 1767636000],
  ["late-no-wrap", 1767682800], ["early-no-wrap", 1767600000],
  ["holiday-cross-name", 1798225200], ["window-cross-name", 1798138800],
  ["ordinary-tuesday", 1767729600], ["dst-fold", 1793525400],
  ["invalid", Number.NaN], ["ordinary-thursday-one", 1767862800],
  ["normal-fourteen", 1767650400],
];
// filter exactly like the false getHistoricalEstimate path while retaining positions
const select = (targetSeconds, input, nowSeconds, dates) => {
  const target = dt(targetSeconds, "target");
  const now = dt(nowSeconds, "now");
  const selected = [];
  // retain original raw occurrence positions through the actual predicate
  input.forEach((crossing, position) => {
    activeLabel = crossing.occurrence;
    // append only exact actual selector matches
    if (isComparableCrossing(target, crossing, now, dates)) {
      selected.push(`${position}:${crossing.occurrence}`);
    }
  });
  return selected.join(",");
};
const lines = [];
// preserve the declared target order in the comparison protocol
for (const [name, target] of targets) {
  shiftOffsets = [];
  lines.push(`target/${name}=${select(target, rows, NOW, holidays)}`);
}
const guardRows = [
  row("future", 1767729600), row("equal", NOW),
  row("cancelled", 1766689200, true), row("hour-out", 1736204400),
  row("exact", 1766689200),
];
shiftOffsets = [];
const guard = select(1798225200, guardRows, NOW, holidays);
lines.push(`guard=${guard};shifts=${shiftOffsets.join(",")}`);
shiftOffsets = [];
const yearEnd = select(1798743600, [row("window", 1767121200)], NOW, holidays);
lines.push(`year-end=${yearEnd};shifts=${shiftOffsets.join(",")}`);
shiftOffsets = [];
const fractional = select(50, [
  row("past", 100.0003), row("equal", 100.0004),
  row("future", 100.0005), row("invalid", Number.NaN),
], 100.0004, {});
lines.push(`fractional=${fractional}`);
// a fixed count prevents silent loss of a directed source vector
if (lines.length !== 14) throw new Error(`selector protocol count drifted: ${lines.length}`);
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run actual-source, Clippy, debug and optimized selector checks."""
    # replaced tools or accepted authorities invalidate all local evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop on the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_direct_selection.rs"
    tests = jobs / "forecast_historical_direct_selection_tests.rs"
    candidates = jobs / "forecast_historical_candidates.rs"
    statistics = jobs / "forecast_historical_capacity_statistics.rs"
    generated = ROOT / "rust/src/contract/generated_schedule.rs"
    verify_source_shape(source)

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-direct-"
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
        # the actual matrix has eleven targets and three directed trace vectors
        if len(typescript_protocol.splitlines()) != 14:
            raise RuntimeError("actual TypeScript selector protocol count changed")
        harness = scratch / "harness.rs"
        debug_binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            "pub mod contract {\n"
            f'    #[path = r"{generated}"] pub mod generated_schedule;\n'
            "    pub use generated_schedule::*;\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{candidates}"] pub mod forecast_historical_candidates;\n'
            f'    #[path = r"{statistics}"] pub mod forecast_historical_capacity_statistics;\n'
            # expose the actual preparation owner's public row re-export without loading unrelated tests
            "    pub mod forecast_historical_sample_preparation {\n"
            "        pub use super::forecast_historical_capacity_statistics::ForecastHistoricalCrossing;\n"
            "    }\n"
            f'    #[path = r"{source}"] pub mod forecast_historical_direct_selection;\n'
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
        debug_output = run(debug_binary, environment_values=sandbox_environment)
        optimized_output = run(optimized_binary, environment_values=sandbox_environment)
        oracle_environment = sandbox_environment | {
            "FORECAST_HISTORICAL_DIRECT_SELECTION_EMIT_ORACLE": "1"
        }
        oracle_test = (
            "jobs::forecast_historical_direct_selection::tests::closed_oracle_vectors"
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
    counts = (
        passed_tests(debug_output, "debug direct selector"),
        passed_tests(optimized_output, "optimized direct selector"),
    )
    # the exact count covers differential, ordering, identity and invalid boundaries
    if counts != (8, 8):
        raise RuntimeError(f"direct historical selector test counts changed: {counts}")
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both Rust modes must agree byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "direct historical selector oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        "forecast historical direct selection: 14 exact actual TypeScript vectors and "
        "8 debug + 8 optimized Rust tests passed (stable raw occurrences; no database, "
        "provider, worker, credential, network or runtime I/O)"
    )


# execute only through the explicit isolated checker
if __name__ == "__main__":
    main()
