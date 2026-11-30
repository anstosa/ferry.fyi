#!/usr/bin/env python3
"""Verify raw historical estimator prelude custody against actual TypeScript."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "forecast historical raw estimator input oracle begin"
ORACLE_END = "forecast historical raw estimator input oracle end"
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
    / "rust/src/jobs/forecast_historical_factors.rs": "423f0ed289b1dea4ab78164ae981343bd1ed4a06d7a35e59987c8f33907b7b5e",
    ROOT
    / "rust/src/jobs/forecast_historical_candidates.rs": "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    ROOT
    / "rust/src/jobs/forecast_historical_direct_selection.rs": "c5b4d628f953990aae2f58629d2ff1a3146148db92cf9404d9266f00973b6cf5",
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
    # empty or missing filters provide no completion evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{suite} summary missing or empty:\n{output}")
    return int(match.group(1))


def extract_rust_protocol(output: str) -> str:
    """Extract the marker-delimited Rust raw-prelude protocol."""
    # missing markers indicate harness drift rather than semantic mismatch
    if ORACLE_BEGIN not in output or ORACLE_END not in output:
        raise RuntimeError(
            f"Rust raw estimator input oracle markers missing:\n{output}"
        )
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def verify_source_shape(source: Path) -> None:
    """Pin source ordering, paired raw custody and deferred summary evaluation."""
    text = source.read_text(encoding="utf-8")
    compact = "".join(text.split())
    # only the two route Cow fields may detach before raw occurrence custody moves
    clone_sites = [line.strip() for line in text.splitlines() if ".clone()" in line]
    if clone_sites != [
        "arrival_text: crossing.arrival_id.clone(),",
        "departure_text: crossing.departure_id.clone(),",
    ]:
        raise RuntimeError(f"raw estimator input clone custody changed: {clone_sites}")
    # this prelude must compose accepted boundaries without a second data model
    for forbidden in (
        ".to_owned()",
        "America/Los_Angeles",
        "chrono",
        "time::",
        "unreachable!",
        "selected_positions=selection.into_iter().map(|selected|selected.position()).collect",
    ):
        # reject the first clone, timezone or fabricated invariant path
        if forbidden in compact:
            raise RuntimeError(f"raw estimator input widened custody: {forbidden}")
    obligations = {
        "paired integer time": "structForecastHistoricalRawOccurrence<'a>{comparable:ForecastHistoricalComparableOccurrence<'a>,departure_time:ForecastHistoricalDepartureTime,}",
        "explicit context": "structForecastHistoricalExplicitRawContext<'a>{pubrecord_summary:Option<ForecastHistoricalRecordSummary>,pubroute:ForecastHistoricalExplicitRawRoute<'a>,}",
        "first raw route": "letroute=effective_route(explicit_context.map(|context|context.route),occurrences.first(),);",
        "profile before selector": "letprepared_profile=target_profile.prepare_target_profile(",
        "raw selector": "letselection=select_comparable_historical_crossings(",
        "empty before summary": "ifselection.is_empty(){returnOk(None);}",
        "bounded position custody": "selection.into_iter().map(|selected|selected.position()).collect::<Vec<_>>()",
        "one positions iterator": "letselected_count=selected_positions.len();letmutselected_positions=selected_positions.into_iter().peekable();",
        "one summary enum": "letmutrecord_summary=explicit_context.and_then(|context|context.record_summary).map_or_else(",
        "all raw fallback": "ForecastHistoricalDeferredRecordSummarySource::Raw(departure_times)=&mutrecord_summary.source",
        "selected only": "ifselected_positions.next_if_eq(&position).is_some(){selected.push(comparable);}",
        "clock custody": "now_epoch_seconds,record_summary,route,selected,target_departure_time,target_profile:prepared_profile,",
    }
    # every anchor protects one source-visible phase or custody property
    for label, obligation in obligations.items():
        # reject the first missing invariant
        if obligation not in compact:
            raise RuntimeError(f"raw historical estimator input drifted: {label}")
    profile = compact.index("letprepared_profile=target_profile.prepare_target_profile")
    selector = compact.index("letselection=select_comparable_historical_crossings")
    empty = compact.index("ifselection.is_empty()")
    summary = compact.index("letmutrecord_summary=explicit_context")
    # target profile, selection, empty stop and summary custody are strictly ordered
    if [profile, selector, empty, summary] != sorted(
        [profile, selector, empty, summary]
    ):
        raise RuntimeError("raw historical estimator input phase order changed")
    resolve_start = text.index("pub fn resolve(")
    resolve_end = text.index("/// Hold every retained prelude", resolve_start)
    # accepted summary arithmetic remains confined to the explicit lazy resolver
    if (
        "get_historical_record_summary(departure_times)"
        not in text[resolve_start:resolve_end]
    ):
        raise RuntimeError("raw summary evaluation escaped its lazy resolver")
    model = (ROOT / "server/models/Crossing.ts").read_text(encoding="utf-8")
    # production raw departure time is an integer model field
    if "departureTime: DataTypes.INTEGER" not in model:
        raise RuntimeError("Crossing departureTime raw integer contract changed")


def actual_oracle_source() -> str:
    """Return an inert execution of the actual historical-estimate prelude."""
    return r""""use strict";
const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const sourceFile = ts.createSourceFile(
  "forecast.ts", fs.readFileSync("server/lib/forecast.ts", "utf8"),
  ts.ScriptTarget.Latest, true, ts.ScriptKind.TS
);
// extract the exact exported historical estimator declaration
const matches = sourceFile.statements.filter(
  (statement) =>
    ts.isVariableStatement(statement) &&
    statement.declarationList.declarations.some(
      (declaration) =>
        ts.isIdentifier(declaration.name) && declaration.name.text === "getHistoricalEstimate"
    )
);
// ambiguity invalidates the actual-source oracle
if (matches.length !== 1) throw new Error("historical estimator declaration drifted");
let events = [];
let selected = [];
let selectorCalls = 0;
const idToken = (value) => `${typeof value === "number" ? "i" : "s"}${value}`;
const routeToken = (route) => `${idToken(route.arrivalId)}>${idToken(route.departureId)}`;
const getCachedDemandProfile = (_slot, _holidays, route) => {
  events.push(`profile:${routeToken(route)}@500`);
  return {};
};
const isComparableCrossing = (_target, crossing) => {
  selectorCalls += 1;
  return !crossing.isCancelled;
};
const getSampleWeight = (_target, crossing) => {
  selected.push(`${crossing.rawPosition}:${crossing.label}`);
  return 1;
};
const isEmpty = (values) => values.length === 0;
const normalizeHistoricalSample = (sample) => sample;
const weightedMean = () => 0;
const round = (value) => value;
const getPeakDemandCapacity = () => ({
  driveUpCapacity: 0,
  reservableCapacity: 0,
  calibration: {
    fullProbability: 0,
    fullRisk: "low",
    routeClass: "standard",
    shouldUsePeakCapacity: false,
  },
});
const getFullRisk = () => "low";
const getHistoricalRecordSummary = (crossings) => {
  events.push(`summary:${crossings.length}`);
  return { historyYears: 7, totalSailings: crossings.length };
};
const getHistoricalForecastFactors = ({ recordSummary }) => {
  events.push(`factors:${recordSummary.historyYears}/${recordSummary.totalSailings}`);
  return [];
};
const declaration = matches[0].getText(sourceFile).replace(/^export\s+/u, "");
const extracted = `${declaration}\nmodule.exports = { getHistoricalEstimate };`;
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
  module: moduleRecord,
  exports: moduleRecord.exports,
  getCachedDemandProfile,
  isComparableCrossing,
  getSampleWeight,
  isEmpty,
  normalizeHistoricalSample,
  weightedMean,
  round,
  getPeakDemandCapacity,
  getFullRisk,
  getHistoricalRecordSummary,
  getHistoricalForecastFactors,
});
const { getHistoricalEstimate } = moduleRecord.exports;
const slot = { toSeconds: () => 500 };
const now = { toSeconds: () => 1000000000 };
const row = (label, rawPosition, departureTime, isCancelled) => ({
  arrivalId: 14,
  departureId: 5,
  departureTime,
  driveUpCapacity: 80,
  id: label,
  isCancelled,
  label,
  rawPosition,
  reservableCapacity: 20,
  totalCapacity: 100,
});
const rows = [
  row("cancelled", 0, 100, true),
  row("selected", 1, 189345701, false),
];
// execute one source case and normalize only externally visible prelude evidence
const execute = (name, crossings, route) => {
  events = [];
  selected = [];
  selectorCalls = 0;
  const effective = route ?? {
    arrivalId: crossings[0]?.arrivalId ?? "",
    departureId: crossings[0]?.departureId ?? "",
  };
  const estimate = getHistoricalEstimate(slot, crossings, null, now, {}, 100, route, false);
  const suffix = name === "empty" ? `;calendar=${selectorCalls}` : "";
  return `${name}=route=${routeToken(effective)};selected=${selected.join(",")};result=${Boolean(estimate)};events=${events.join(",")}${suffix}`;
};
const implicit = execute("implicit", rows, undefined);
const explicitRoute = {
  arrivalId: "explicit-a",
  departureId: "explicit-d",
  onInputAudit: () => events.push("audit"),
  recordSummary: { historyYears: 3, totalSailings: 99 },
};
const explicit = execute("explicit", rows, explicitRoute);
const explicitFallback = execute("explicit-fallback", rows, {
  arrivalId: "explicit-a",
  departureId: "explicit-d",
  onInputAudit: () => events.push("audit"),
});
const empty = execute("empty", [], undefined);
const rejected = execute("rejected", [row("cancelled", 0, 100, true)], undefined);
const normalize = (line) => line
  .replace(";result=true", "")
  .replace("empty=route=s>s;selected=;result=false", "empty=result=false")
  .replace("rejected=route=i14>i5;selected=;result=false", "rejected=result=false");
const lines = [implicit, explicit, explicitFallback, empty, rejected].map(normalize);
// a fixed count prevents silent loss of a source ordering case
if (lines.length !== 5) throw new Error("raw estimator prelude protocol count drifted");
process.stdout.write(`${lines.join("\n")}\n`);
"""


def main() -> None:
    """Run actual-source, Clippy, focused debug and optimized checks."""
    # replaced tools or frozen authorities invalidate all evidence
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # stop on the first replaced input
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    jobs = ROOT / "rust/src/jobs"
    source = jobs / "forecast_historical_raw_estimator_input.rs"
    tests = jobs / "forecast_historical_raw_estimator_input_tests.rs"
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
        "forecast_historical_factors": jobs / "forecast_historical_factors.rs",
        "forecast_historical_candidates": jobs / "forecast_historical_candidates.rs",
        "forecast_historical_direct_selection": jobs
        / "forecast_historical_direct_selection.rs",
        "forecast_historical_raw_estimator_input": source,
    }
    verify_source_shape(source)

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-raw-input-"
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
        # exact source coverage includes implicit, two explicit, empty and rejected cases
        if len(typescript_protocol.splitlines()) != 5:
            raise RuntimeError("actual raw estimator prelude protocol count changed")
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
            "raw input": "jobs::forecast_historical_raw_estimator_input::tests::",
            "direct selector": "jobs::forecast_historical_direct_selection::tests::",
            "sample preparation": "jobs::forecast_historical_sample_preparation::tests::",
            "historical factors": "jobs::forecast_historical_factors::tests::",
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
            "FORECAST_HISTORICAL_RAW_INPUT_EMIT_ORACLE": "1"
        }
        oracle_test = "jobs::forecast_historical_raw_estimator_input::tests::closed_oracle_vectors"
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
    expected_counts = {
        "raw input": 8,
        "direct selector": 8,
        "sample preparation": 9,
        "historical factors": 7,
    }
    # exact focused counts prevent empty or broadened filters
    for name, expected in expected_counts.items():
        debug_count = passed_tests(debug_outputs[name], name)
        optimized_count = passed_tests(optimized_outputs[name], f"optimized {name}")
        # both compiler modes must retain the exact accepted test surface
        if debug_count != expected or optimized_count != debug_count:
            raise RuntimeError(
                f"raw estimator input test count changed: {name}={debug_count}/{optimized_count}"
            )
    debug_protocol = extract_rust_protocol(debug_oracle)
    optimized_protocol = extract_rust_protocol(optimized_oracle)
    # actual TypeScript and both Rust modes must match byte for byte
    if (
        debug_protocol != typescript_protocol
        or optimized_protocol != typescript_protocol
    ):
        raise RuntimeError(
            "raw historical estimator input oracle mismatch\n"
            f"--- typescript ---\n{typescript_protocol}\n"
            f"--- rust debug ---\n{debug_protocol}\n"
            f"--- rust optimized ---\n{optimized_protocol}"
        )
    print(
        "forecast historical raw estimator input: 5 actual TypeScript prelude/order "
        "vectors and 31 focused Rust tests passed in debug and opt-level=3 "
        "(no database, provider, worker, credential, network or runtime I/O)"
    )


# execute only through the explicit isolated checker
if __name__ == "__main__":
    main()
