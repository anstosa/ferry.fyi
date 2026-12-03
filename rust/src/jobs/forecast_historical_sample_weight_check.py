#!/usr/bin/env python3
"""Compile and compare historical sample weighting against actual TypeScript."""

from __future__ import annotations

import hashlib
import json
import re
import struct
import subprocess
import tempfile
from pathlib import Path

from admitted_demand_event_refresh_check import (
    ISOLATION,
    ROOT,
    RUST,
    TOOL_HASHES,
    passed_tests,
    run,
)

FORECAST_SOURCE_SHA256 = (
    "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77"
)
NODE = Path("/home/ubuntu/n/bin/node")
VITEST = ROOT / "node_modules/vitest/vitest.mjs"


def verify_forecast_source() -> None:
    """Pin the exact private TypeScript chain used by the extracted oracle."""
    path = ROOT / "server/lib/forecast.ts"
    with path.open("rb") as source:
        actual = hashlib.file_digest(source, "sha256").hexdigest()
    if actual != FORECAST_SOURCE_SHA256:
        raise RuntimeError("forecast sample weighting source changed")
    source = "".join(path.read_text(encoding="utf-8").split())
    obligations = {
        "raw departure cache": "constcacheKey=crossing.departureTime;constcachedWeight=route.sampleWeightCache?.get(cacheKey)",
        "cache hit": "if(cachedWeight!==undefined){returncachedWeight;}",
        "multiply order": "letweight=getRecencyWeight(target,crossing);weight*=getHolidayWeight(target,crossingTime,holidays);constcrossingProfile=getCachedDemandProfile(crossingTime,holidays,route);weight*=getDemandCalendarWeight(targetProfile,crossingProfile)",
        "hour": "if(crossingTime.hour===target.hour){weight*=1.5;}",
        "season": "if(getMonthDistance(target,crossingTime)<=1){weight*=1.25;}",
        "daylight": "if(isDaylight(target,terminal)===isDaylight(crossingTime,terminal)){weight*=1.2;}",
        "minimum": "constboundedWeight=Math.max(weight,MIN_WEIGHT)",
        "pressure thresholds": "target.calendar.totalPressure>0&&pressureDifference<=0.05",
        "pressure penalty": "if(pressureDifference>0.12){weight*=0.75;}",
    }
    # every source anchor fails closed before compiling the local port
    for label, obligation in obligations.items():
        if obligation not in source:
            raise RuntimeError(f"forecast sample weighting drifted: {label}")


def repository_cache_state() -> dict[str, tuple[int, int, int, str] | None]:
    """Fingerprint existing Vitest cache paths without changing their contents."""
    state: dict[str, tuple[int, int, int, str] | None] = {}
    # both historical cache roots remain immutable during the actual-source run
    for root in (ROOT / "node_modules/.vite", ROOT / ".vitest"):
        relative_root = str(root.relative_to(ROOT))
        # absence is part of the protected state
        if not root.exists():
            state[relative_root] = None
            continue
        paths = [root, *sorted(root.rglob("*"))]
        # file hashes and metadata detect both rewrites and new entries
        for path in paths:
            stat = path.lstat()
            digest = ""
            # regular cache files receive a content fingerprint
            if path.is_file():
                with path.open("rb") as source:
                    digest = hashlib.file_digest(source, "sha256").hexdigest()
            state[str(path.relative_to(ROOT))] = (
                stat.st_mode,
                stat.st_size,
                stat.st_mtime_ns,
                digest,
            )
    return state


def actual_fixture_source(oracle_path: Path) -> str:
    """Build one inert Vitest fixture around the extracted private source function."""
    return f"""
import {{ expect, test, vi }} from "vitest";
import {{ DateTime }} from "luxon";

vi.mock("~/lib/logger", () => ({{
  default: {{ error() {{}}, info() {{}}, warn() {{}} }},
}}));
vi.mock("~/lib/forecastDemandShock", () => ({{
  alignDemandShockPointEstimate() {{}},
  createDemandShockHistoryIndex() {{}},
  getDemandShockAdjustment() {{}},
  regularizeDemandShockProbability() {{}},
  shiftCapacitySamplesForDemand() {{}},
}}));
vi.mock("~/lib/holidays", () => ({{ getWashingtonHolidayDates() {{}} }}));
vi.mock("~/lib/tides/context", () => ({{ createTideForecastContext() {{}} }}));
vi.mock("~/lib/weather/capacityAdjustment", () => ({{
  createWeatherAdjustmentContext() {{}},
  getWeatherAdjustedCapacity() {{}},
}}));
vi.mock("~/models/Crossing", () => ({{ default: class Crossing {{}} }}));
vi.mock("~/models/DemandEvent", () => ({{ DemandEvent: class DemandEvent {{}} }}));
vi.mock("~/models/ForecastCalibration", () => ({{
  ForecastCalibration: class ForecastCalibration {{}},
}}));
vi.mock("~/models/Schedule", () => ({{ Schedule: class Schedule {{}} }}));
vi.mock("~/models/Terminal", () => ({{ Terminal: class Terminal {{}} }}));

const {{
  __forecastHolidayDateOracle,
  __forecastHolidayWindowOracle,
  __forecastSampleWeightOracle,
}} = await import({json.dumps(oracle_path.as_uri())});

const profile = (totalPressure, sportsEventPressure) => ({{
  calendar: {{
    schoolBreakPressure: 0,
    sportsEventPressure,
    summerWeekendPressure: 0,
    totalPressure,
  }},
}});

const localFields = (time) => ({{
  hour: time.hour,
  minute: time.minute,
  month: time.month,
  ordinal: time.ordinal,
  utcOffsetMinutes: time.offset,
}});

const holidayMap = (dates) => {{
  const result = {{}};
  // group exact holiday dates by the year lookup used in forecast.ts
  for (const date of dates) {{
    const year = Number(date.slice(0, 4));
    result[year] ??= new Set();
    result[year].add(date);
  }}
  return result;
}};

const specs = [
  {{
    name: "solar_holiday_pressure",
    target: "2026-07-04T08:30:00",
    crossing: "2025-07-04T08:00:00",
    holidays: ["2025-07-04", "2026-07-04"],
    targetTotal: 0.2,
    targetSports: 0.1,
    crossingTotal: 0.18,
    crossingSports: 0.2,
    terminal: {{ latitude: 47.6026, longitude: -122.3393 }},
  }},
  {{
    name: "fallback_pressure_mismatch",
    target: "2026-01-15T18:30:00",
    crossing: "2025-02-15T20:00:00",
    holidays: [],
    targetTotal: 0.2,
    targetSports: 0.1,
    crossingTotal: 0,
    crossingSports: 0,
    terminal: null,
  }},
  {{
    name: "old_sample_floor",
    target: "2026-07-04T08:30:00",
    crossing: "2000-02-15T20:00:00",
    holidays: ["2026-07-04"],
    targetTotal: 0.2,
    targetSports: 0,
    crossingTotal: 0,
    crossingSports: 0,
    terminal: null,
  }},
  {{
    name: "dst_calendar_weeks",
    target: "2026-03-22T12:00:00",
    crossing: "2026-03-01T12:00:00",
    holidays: [],
    targetTotal: 0,
    targetSports: 0,
    crossingTotal: 0,
    crossingSports: 0,
    terminal: null,
  }},
];

test("actual private sample weighting and SameValueZero cache", () => {{
  const zone = "America/Los_Angeles";
  // run every held actual vector through the extracted private function
  const records = specs.map((spec) => {{
    const target = DateTime.fromISO(spec.target, {{ zone }});
    const crossingTime = DateTime.fromISO(spec.crossing, {{ zone }});
    const holidays = holidayMap(spec.holidays);
    const crossingProfile = profile(spec.crossingTotal, spec.crossingSports);
    const targetProfile = profile(spec.targetTotal, spec.targetSports);
    const route = {{
      arrivalId: "14",
      departureId: "5",
      demandProfileCache: new Map([[crossingTime.toSeconds(), crossingProfile]]),
      sampleWeightCache: new Map(),
    }};
    const terminal = spec.terminal ? {{ location: spec.terminal }} : null;
    const crossing = {{ departureTime: crossingTime.toSeconds() }};
    const value = __forecastSampleWeightOracle(
      target,
      crossing,
      terminal,
      holidays,
      targetProfile,
      route
    );
    return {{
      name: spec.name,
      value,
      targetMinusCrossingWeeks: target.diff(crossingTime, "weeks").weeks,
      targetLocal: localFields(target),
      crossingLocal: localFields(crossingTime),
      targetHoliday: {{
        isDate: __forecastHolidayDateOracle(target, holidays),
        isWindow: __forecastHolidayWindowOracle(target, holidays),
      }},
      crossingHoliday: {{
        isDate: __forecastHolidayDateOracle(crossingTime, holidays),
        isWindow: __forecastHolidayWindowOracle(crossingTime, holidays),
      }},
      targetDemand: {{
        totalPressure: spec.targetTotal,
        sportsEventPressure: spec.targetSports,
      }},
      crossingDemand: {{
        totalPressure: spec.crossingTotal,
        sportsEventPressure: spec.crossingSports,
      }},
      terminal: spec.terminal,
    }};
  }});

  const target = DateTime.fromISO("2026-03-22T12:00:00", {{ zone }});
  const baseProfile = profile(0, 0);
  let profileGets = 0;
  const profiles = new Map([[0, baseProfile], [Number.NaN, baseProfile]]);
  const demandProfileCache = {{
    get(key) {{
      profileGets += 1;
      return profiles.get(key);
    }},
    set(key, value) {{
      profiles.set(key, value);
    }},
  }};
  const route = {{
    arrivalId: "14",
    departureId: "5",
    demandProfileCache,
    sampleWeightCache: new Map(),
  }};
  const emptyHolidays = {{}};
  const firstZero = __forecastSampleWeightOracle(
    target, {{ departureTime: 0 }}, null, emptyHolidays, baseProfile, route
  );
  const guardedZero = new Proxy({{ departureTime: -0 }}, {{
    get(object, key) {{
      // a cache hit may read only the raw SameValueZero key
      if (key === "departureTime") return object.departureTime;
      throw new Error("zero cache hit touched crossing");
    }},
  }});
  const secondZero = __forecastSampleWeightOracle(
    target, guardedZero, null, emptyHolidays, baseProfile, route
  );
  const firstNaN = __forecastSampleWeightOracle(
    target, {{ departureTime: Number.NaN }}, null, emptyHolidays, baseProfile, route
  );
  const guardedNaN = new Proxy({{ departureTime: Number.NaN }}, {{
    get(object, key) {{
      // every NaN payload shares the first cached result
      if (key === "departureTime") return object.departureTime;
      throw new Error("NaN cache hit touched crossing");
    }},
  }});
  const secondNaN = __forecastSampleWeightOracle(
    target, guardedNaN, null, emptyHolidays, baseProfile, route
  );
  expect(secondZero).toBe(firstZero);
  expect(Number.isNaN(firstNaN)).toBe(true);
  expect(Number.isNaN(secondNaN)).toBe(true);
  expect(route.sampleWeightCache.size).toBe(2);
  expect(profileGets).toBe(2);
  console.log("FORECAST_WEIGHT_ORACLE=" + JSON.stringify(records));
}});
"""


def run_actual_typescript_fixture() -> list[dict[str, object]]:
    """Execute extracted actual TypeScript and return its held comparison records."""
    before = repository_cache_state()
    source = (ROOT / "server/lib/forecast.ts").read_text(encoding="utf-8")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-weight-typescript-"
    ) as directory:
        scratch = Path(directory)
        # every mutable Node and Vitest location stays on this bounded tmpfs
        locations = {
            name: scratch / name
            for name in (
                "attachments",
                "env",
                "fs-cache",
                "home",
                "tmp",
                "vite-cache",
                "xdg-cache",
            )
        }
        # child processes receive only precreated bounded destinations
        for location in locations.values():
            location.mkdir()
        oracle = scratch / "forecast-oracle.ts"
        oracle.write_text(
            source
            + "\nexport {\n"
            + "  getSampleWeight as __forecastSampleWeightOracle,\n"
            + "  isHolidayDate as __forecastHolidayDateOracle,\n"
            + "  isHolidayWindowDate as __forecastHolidayWindowOracle,\n"
            + "};\n",
            encoding="utf-8",
        )
        fixture = scratch / "forecast-weight-oracle.test.ts"
        fixture.write_text(actual_fixture_source(oracle), encoding="utf-8")
        config = scratch / "vitest.config.mjs"
        config.write_text(
            "export default {\n"
            f"  root: {json.dumps(str(ROOT))},\n"
            f"  cacheDir: {json.dumps(str(locations['vite-cache']))},\n"
            f"  envDir: {json.dumps(str(locations['env']))},\n"
            "  resolve: { alias: [\n"
            f"    {{ find: '~', replacement: {json.dumps(str(ROOT / 'server'))} }},\n"
            f"    {{ find: 'shared', replacement: {json.dumps(str(ROOT / 'shared'))} }},\n"
            "  ] },\n"
            "  test: {\n"
            "    environment: 'node',\n"
            f"    include: [{json.dumps(str(fixture))}],\n"
            "    cache: false,\n"
            "    fsModuleCache: false,\n"
            "  },\n"
            "};\n",
            encoding="utf-8",
        )
        environment = {
            "CI": "1",
            "FORCE_COLOR": "0",
            "HOME": str(locations["home"]),
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "NODE_ENV": "test",
            "NO_COLOR": "1",
            "PATH": f"{NODE.parent}:/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TMPDIR": str(locations["tmp"]),
            "XDG_CACHE_HOME": str(locations["xdg-cache"]),
        }
        completed = subprocess.run(
            [
                *ISOLATION,
                NODE,
                VITEST,
                "run",
                fixture,
                "--root",
                ROOT,
                "--config",
                config,
                "--configLoader",
                "runner",
                "--no-cache",
                "--no-fsModuleCache",
                "--fsModuleCachePath",
                locations["fs-cache"],
                "--attachmentsDir",
                locations["attachments"],
            ],
            check=False,
            cwd=scratch,
            env=environment,
            capture_output=True,
            text=True,
        )
    after = repository_cache_state()
    # actual-source evidence is invalid if any repository cache changed
    if after != before:
        raise RuntimeError("actual forecast weight fixture changed a repository cache")
    # complete diagnostics identify source-loading or assertion failures
    if completed.returncode != 0:
        raise RuntimeError(
            "actual forecast weight fixture failed\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    output = re.sub(r"\x1b\[[0-9;]*m", "", completed.stdout + completed.stderr)
    match = re.search(r"FORECAST_WEIGHT_ORACLE=(\[[^\n]+\])", output)
    # a passing test without its exact comparison payload is not oracle evidence
    if match is None or "Tests  1 passed" not in output:
        raise RuntimeError(f"actual forecast weight oracle payload missing:\n{output}")
    return json.loads(match.group(1))


def rust_float(value: float) -> str:
    """Render one exact finite JSON number as a Rust f64 bit pattern."""
    bits = int.from_bytes(struct.pack(">d", value), "big")
    return f"f64::from_bits(0x{bits:016x})"


def rust_local(record: dict[str, object]) -> str:
    """Render one held local-time object for the Rust comparator."""
    return (
        "ForecastWeightLocalTime { "
        f"hour: {rust_float(float(record['hour']))}, "
        f"minute: {rust_float(float(record['minute']))}, "
        f"month: {rust_float(float(record['month']))}, "
        f"ordinal: {rust_float(float(record['ordinal']))}, "
        f"utc_offset_minutes: {rust_float(float(record['utcOffsetMinutes']))} "
        "}"
    )


def rust_holiday(record: dict[str, object]) -> str:
    """Render exact held holiday flags for the Rust comparator."""
    return (
        "ForecastWeightHolidayFlags { "
        f"is_date: {str(record['isDate']).lower()}, "
        f"is_window: {str(record['isWindow']).lower()} "
        "}"
    )


def rust_demand(record: dict[str, object]) -> str:
    """Render exact held demand pressures for the Rust comparator."""
    return (
        "ForecastWeightDemandProfile { "
        f"sports_event_pressure: {rust_float(float(record['sportsEventPressure']))}, "
        f"total_pressure: {rust_float(float(record['totalPressure']))} "
        "}"
    )


def run_rust_oracle(
    records: list[dict[str, object]],
    product: Path,
    scratch: Path,
) -> dict[str, float]:
    """Compile held actual inputs into the Rust port and return computed values."""
    cases: list[str] = []
    # each generated case is sourced solely from the actual Luxon fixture payload
    for record in records:
        terminal = record["terminal"]
        if terminal is None:
            rust_terminal = "None"
        else:
            rust_terminal = (
                "Some(ForecastWeightTerminalLocation { "
                f"latitude: {rust_float(float(terminal['latitude']))}, "
                f"longitude: {rust_float(float(terminal['longitude']))} "
                "})"
            )
        cases.append(
            "("
            + json.dumps(str(record["name"]))
            + ", ForecastHistoricalSampleWeightInput { crossing: "
            + "ForecastHistoricalSampleWeightCrossing { "
            + f"demand: {rust_demand(record['crossingDemand'])}, "
            + f"holiday: {rust_holiday(record['crossingHoliday'])}, "
            + f"local: {rust_local(record['crossingLocal'])}, "
            + "target_minus_crossing_weeks: "
            + rust_float(float(record["targetMinusCrossingWeeks"]))
            + " }, target: ForecastHistoricalSampleWeightTarget { "
            + f"demand: {rust_demand(record['targetDemand'])}, "
            + f"holiday: {rust_holiday(record['targetHoliday'])}, "
            + f"local: {rust_local(record['targetLocal'])}, "
            + f"terminal: {rust_terminal} }} }})"
        )
    harness = scratch / "oracle.rs"
    binary = scratch / "oracle"
    harness.write_text(
        f'#[path = r"{product}"] mod weight;\n'
        "use weight::*;\n"
        "fn main() {\n"
        "  let cases = [\n    " + ",\n    ".join(cases) + "\n  ];\n"
        "  for (name, input) in cases {\n"
        "    let value = calculate_forecast_historical_sample_weight(&input);\n"
        '    println!("{name}\\t{:016x}", value.to_bits());\n'
        "  }\n"
        "}\n",
        encoding="utf-8",
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "-D",
        "warnings",
        "-A",
        "dead-code",
        harness,
        "-o",
        binary,
    )
    output = run(binary)
    values: dict[str, float] = {}
    # every oracle line carries one exact binary64 result
    for line in output.splitlines():
        name, bits = line.split("\t", 1)
        values[name] = struct.unpack(">d", int(bits, 16).to_bytes(8, "big"))[0]
    return values


def compare_oracles(
    records: list[dict[str, object]], rust_values: dict[str, float]
) -> None:
    """Require exact final binary64 parity for every actual-source vector."""
    # each record compares the same actual Luxon-derived held input
    for record in records:
        name = str(record["name"])
        actual = float(record["value"])
        rust = rust_values[name]
        # trig affects only a boolean daylight class, so final weights remain exact
        if struct.pack(">d", actual) != struct.pack(">d", rust):
            raise RuntimeError(
                f"forecast weight exact mismatch for {name}: {actual} vs {rust}"
            )


def main() -> None:
    """Format, lint, compile and compare exact historical sample weights."""
    # replaced compiler tools invalidate all local evidence
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop at the first unrecognized compiler tool
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")
    verify_forecast_source()
    jobs = ROOT / "rust/src/jobs"
    product = jobs / "forecast_historical_sample_weight.rs"
    tests = jobs / "forecast_historical_sample_weight_tests.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", product, tests)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-historical-weight-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        binary = scratch / "tests"
        optimized_binary = scratch / "tests-opt"
        harness.write_text(
            f'#[path = r"{product}"] mod forecast_historical_sample_weight;\n',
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
        run(RUST / "rustc", *flags, "-o", binary)
        run(
            RUST / "rustc",
            *flags,
            "-C",
            "opt-level=3",
            "-o",
            optimized_binary,
        )
        debug_output = run(binary, "forecast_historical_sample_weight::tests::")
        optimized_output = run(
            optimized_binary, "forecast_historical_sample_weight::tests::"
        )
        records = run_actual_typescript_fixture()
        rust_values = run_rust_oracle(records, product, scratch)
    rust_count = passed_tests(debug_output, "forecast historical sample weight")
    optimized_count = passed_tests(
        optimized_output, "optimized forecast historical sample weight"
    )
    if rust_count != 7:
        raise RuntimeError(f"forecast sample weight test count changed: {rust_count}")
    if optimized_count != rust_count:
        raise RuntimeError("optimized forecast sample weight count differs from debug")
    compare_oracles(records, rust_values)
    print(
        f"forecast historical sample weight: {rust_count} Rust tests passed in debug "
        f"and opt-level=3; {len(records)} actual TypeScript/Luxon vectors matched "
        "(no database, provider, worker, timer, credential or network)"
    )


if __name__ == "__main__":
    main()
