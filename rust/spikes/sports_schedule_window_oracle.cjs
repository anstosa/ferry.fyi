"use strict";

/* global URLSearchParams, __filename, process */

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const ts = require("typescript");
const { DateTime, FixedOffsetZone, Settings } = require("luxon");

const NODE = "/witness/node";
const SOURCE = path.resolve("server/lib/demandEvents/updateMajorSportsEvents.ts");
const SOURCE_HASH = "c1c6b6f303ae730ca10fe6287a0943e1ba6ff900d6e0d171538798dbc6dc14c7";
const WINDOW_SOURCE_HASH = "50c4ffce87358efee005600180d936596a120c75fc8408580f4775cd8cf04edb";
const TRANSPILED_HASH = "e26a8ed3be78027b968e32596562536ea9c0252661c4be792f69eab3f9d8f2da";
const GRAPH_COUNT = 3;
const GRAPH_HASH = "1c471a7bd40e155d782b9ae497406933a4cc68002ce1358accb03d2152175c8f";
const SEATTLE = "America/Los_Angeles";
const REFERENCE_NOW = 1_781_550_000_000;
const PINS = new Map([
  [path.resolve("node_modules/typescript/package.json"), "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9"],
  [path.resolve("node_modules/typescript/lib/typescript.js"), "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39"],
  [path.resolve("node_modules/luxon/package.json"), "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f"],
  [path.resolve("node_modules/luxon/build/node/luxon.js"), "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca"]
]);

// build one known default result without learning it from the candidate
function defaultCase(name, now, fromMs, fromYear, fromDate, toMs, toYear, toDate) {
  return Object.freeze({
    expected: Object.freeze({ fromDate, fromMs, fromYear, toDate, toMs, toYear }),
    from: null,
    name,
    now,
    to: null
  });
}

// build one known explicit endpoint pair
function explicitCase(name, from, to, expected) {
  return Object.freeze({
    expected: Object.freeze(expected),
    from: from === null ? null : Object.freeze(from),
    name,
    now: REFERENCE_NOW,
    to: to === null ? null : Object.freeze(to)
  });
}

const CASES = Object.freeze([
  defaultCase(
    "default_before_pacific_new_year",
    1_798_790_399_999,
    1_796_025_600_000,
    2026,
    "2026-11-30",
    1_830_240_000_000,
    2027,
    "2027-12-31"
  ),
  defaultCase(
    "default_at_pacific_new_year",
    1_798_790_400_000,
    1_796_112_000_000,
    2026,
    "2026-12-01",
    1_830_326_400_000,
    2028,
    "2028-01-01"
  ),
  defaultCase(
    "default_march_31_nonleap_clamp",
    1_743_447_600_000,
    1_740_729_600_000,
    2025,
    "2025-02-28",
    1_774_940_400_000,
    2026,
    "2026-03-31"
  ),
  defaultCase(
    "default_march_31_leap_clamp",
    1_711_911_600_000,
    1_709_193_600_000,
    2024,
    "2024-02-29",
    1_743_404_400_000,
    2025,
    "2025-03-31"
  ),
  defaultCase(
    "default_leap_day_year_clamp",
    1_709_236_800_000,
    1_706_515_200_000,
    2024,
    "2024-01-29",
    1_740_729_600_000,
    2025,
    "2025-02-28"
  ),
  defaultCase(
    "default_across_pacific_dst",
    1_773_082_800_000,
    1_770_624_000_000,
    2026,
    "2026-02-09",
    1_804_579_200_000,
    2027,
    "2027-03-09"
  ),
  defaultCase(
    "default_uses_pacific_previous_utc_day",
    1_780_297_199_999,
    1_777_532_400_000,
    2026,
    "2026-04-30",
    1_811_746_800_000,
    2027,
    "2027-05-31"
  ),
  explicitCase(
    "explicit_from_named_kiritimati",
    { ms: 1_767_173_400_000, zone: "Pacific/Kiritimati" },
    null,
    {
      fromDate: "2025-12-31",
      fromMs: 1_767_173_400_000,
      fromYear: 2025,
      toDate: "2027-06-15",
      toMs: 1_813_042_800_000,
      toYear: 2027
    }
  ),
  explicitCase(
    "explicit_to_named_new_york",
    null,
    { ms: 1_769_965_200_000, zone: "America/New_York" },
    {
      fromDate: "2026-05-15",
      fromMs: 1_778_828_400_000,
      fromYear: 2026,
      toDate: "2026-02-01",
      toMs: 1_769_965_200_000,
      toYear: 2026
    }
  ),
  explicitCase(
    "explicit_mixed_local_years",
    { ms: 1_767_177_000_000, zone: "Pacific/Kiritimati" },
    { ms: 1_767_241_800_000, zone: "America/New_York" },
    {
      fromDate: "2026-01-01",
      fromMs: 1_767_177_000_000,
      fromYear: 2026,
      toDate: "2025-12-31",
      toMs: 1_767_241_800_000,
      toYear: 2025
    }
  ),
  explicitCase(
    "explicit_reversed_window",
    { ms: 1_798_704_000_000, zone: SEATTLE },
    { ms: 1_767_254_400_000, zone: SEATTLE },
    {
      fromDate: "2026-12-31",
      fromMs: 1_798_704_000_000,
      fromYear: 2026,
      toDate: "2026-01-01",
      toMs: 1_767_254_400_000,
      toYear: 2026
    }
  ),
  explicitCase(
    "explicit_same_instant_opposite_zones",
    { ms: 1_767_261_600_000, zone: "Pacific/Kiritimati" },
    { ms: 1_767_261_600_000, zone: "America/New_York" },
    {
      fromDate: "2026-01-02",
      fromMs: 1_767_261_600_000,
      fromYear: 2026,
      toDate: "2026-01-01",
      toMs: 1_767_261_600_000,
      toYear: 2026
    }
  ),
  explicitCase(
    "explicit_fixed_offset_from_only",
    { ms: 1_748_716_200_000, zone: "#19800" },
    null,
    {
      fromDate: "2025-06-01",
      fromMs: 1_748_716_200_000,
      fromYear: 2025,
      toDate: "2027-06-15",
      toMs: 1_813_042_800_000,
      toYear: 2027
    }
  ),
  explicitCase(
    "explicit_extended_positive_year",
    { ms: 253_410_060_723_004, zone: "#19800" },
    { ms: 253_410_247_800_000, zone: "#19800" },
    {
      fromDate: "+010000-03-31",
      fromMs: 253_410_060_723_004,
      fromYear: 10000,
      toDate: "+010000-04-02",
      toMs: 253_410_247_800_000,
      toYear: 10000
    }
  ),
  explicitCase(
    "explicit_negative_year",
    { ms: -62_191_081_676_996, zone: "#19800" },
    { ms: -62_190_894_600_000, zone: "#19800" },
    {
      fromDate: "-000001-03-31",
      fromMs: -62_191_081_676_996,
      fromYear: -1,
      toDate: "-000001-04-02",
      toMs: -62_190_894_600_000,
      toYear: -1
    }
  )
]);

// hash a source before it can influence the reference
function pinned(file, expected) {
  const bytes = fs.readFileSync(file);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, file);
  return bytes;
}

const sourceBytes = pinned(SOURCE, SOURCE_HASH);
const sourceText = sourceBytes.toString("utf8");
const sourceFile = ts.createSourceFile(SOURCE, sourceText, ts.ScriptTarget.Latest, true);

// find one variable declaration in an exact statement list
function variableStatement(statements, name) {
  const matches = statements.filter((statement) =>
    ts.isVariableStatement(statement) &&
    statement.declarationList.declarations.some(
      (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
    )
  );
  assert.equal(matches.length, 1, `expected one declaration for ${name}`);
  assert.equal(
    matches[0].declarationList.flags & ts.NodeFlags.Const,
    ts.NodeFlags.Const,
    `${name} must remain const`
  );
  return matches[0];
}

// locate the exported updater's lexical body
function updaterBody() {
  const statement = variableStatement(sourceFile.statements, "updateMajorSportsEvents");
  const declaration = statement.declarationList.declarations.find(
    (candidate) => ts.isIdentifier(candidate.name) && candidate.name.text === "updateMajorSportsEvents"
  );
  assert(ts.isArrowFunction(declaration.initializer));
  assert(ts.isBlock(declaration.initializer.body));
  return declaration.initializer.body.statements;
}

// extract only the constants and declarations which define the window
function windowSource() {
  const body = updaterBody();
  const statements = [
    variableStatement(sourceFile.statements, "DEFAULT_YEARS_AHEAD"),
    variableStatement(sourceFile.statements, "SEATTLE_ZONE"),
    variableStatement(body, "now"),
    variableStatement(body, "startDate"),
    variableStatement(body, "endDate")
  ];
  const slices = statements.map((statement) => sourceText.slice(statement.pos, statement.end).trim());
  const extracted = slices.join("\n");
  assert.equal(createHash("sha256").update(extracted).digest("hex"), WINDOW_SOURCE_HASH);
  return extracted;
}

// evaluate the exact declarations against real Luxon and explicit inputs
function projectWindow(extracted, from, to) {
  const context = vm.createContext({ DateTime, input: { from, to }, module: { exports: null } });
  const code = `const { from, to } = input;\n${extracted}\nmodule.exports = { now, startDate, endDate };`;
  vm.runInContext(code, context, {
    filename: "/pinned/sports-window.js",
    timeout: 1_000
  });
  return context.module.exports;
}

// compile the full updater so its first real request proves the query contract
function loadUpdater() {
  const transpiled = ts.transpileModule(sourceText, {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2020,
      useDefineForClassFields: false
    },
    fileName: SOURCE,
    reportDiagnostics: true
  });
  assert.deepEqual(transpiled.diagnostics, []);
  assert.equal(
    createHash("sha256").update(transpiled.outputText).digest("hex"),
    TRANSPILED_HASH
  );
  const moduleRecord = { exports: {} };
  // expose only the imports declared by the updater
  function controlledRequire(identifier) {
    switch (identifier) {
      case "luxon":
        return { DateTime };
      case "~/lib/demandEvents/persistDemandEvents":
        return {
          persistDemandEvents() {
            throw new Error("persistence outside window fixture scope");
          }
        };
      case "~/lib/logger":
        return {
          info() {
            throw new Error("success log outside window fixture scope");
          },
          warn() {
            throw new Error("warning outside window fixture scope");
          }
        };
      default:
        throw new Error(`unexpected sports require: ${identifier}`);
    }
  }
  const wrapper = vm.runInThisContext(
    `(function (exports, require, module) {\n${transpiled.outputText}\n})`,
    { filename: `${SOURCE}.compiled.cjs`, timeout: 1_000 }
  );
  wrapper(moduleRecord.exports, controlledRequire, moduleRecord);
  assert.deepEqual(Object.keys(moduleRecord.exports), ["updateMajorSportsEvents"]);
  return moduleRecord.exports.updateMajorSportsEvents;
}

// construct an explicit DateTime without depending on the process timezone
function endpoint(specification) {
  if (specification === null) {
    return undefined;
  }
  const zone = specification.zone.startsWith("#")
    ? FixedOffsetZone.instance(Number(specification.zone.slice(1)) / 60)
    : specification.zone;
  const value = DateTime.fromMillis(specification.ms, { zone });
  assert.equal(value.isValid, true, specification.zone);
  assert.equal(value.toMillis(), specification.ms);
  return value;
}

// reproduce the literal query construction only for hardcoded expected dates
function expectedUrl(fromDate, toDate) {
  const params = new URLSearchParams({
    endDate: toDate,
    sportId: "1",
    startDate: fromDate,
    teamId: "136"
  });
  return `https://statsapi.mlb.com/api/v1/schedule?${params.toString()}`;
}

// capture the updater's first request and force it to stop before ESPN or persistence
async function firstRequest(update, from, to) {
  const priorFetch = global.fetch;
  const observed = [];
  global.fetch = async (url, options) => {
    observed.push({ options, url });
    return { ok: false, status: 599 };
  };
  try {
    await assert.rejects(update({ from, to }), /Sports schedule request failed 599:/);
  } finally {
    global.fetch = priorFetch;
  }
  assert.equal(observed.length, 1);
  assert.deepEqual(observed[0].options, { headers: { Accept: "application/json" } });
  assert.equal(typeof observed[0].url, "string");
  return observed[0].url;
}

// emit one strict tab-separated reference record
function emit(...fields) {
  assert.equal(fields.every((field) => !String(field).includes("\t")), true);
  process.stdout.write(`${fields.join("\t")}\n`);
}

// compare and emit one complete default or explicit projection
async function runCase(update, extracted, fixture) {
  const from = endpoint(fixture.from);
  const to = endpoint(fixture.to);
  Settings.now = () => fixture.now;
  const projection = projectWindow(extracted, from, to);
  const actual = {
    fromDate: projection.startDate.toISODate(),
    fromMs: projection.startDate.toMillis(),
    fromYear: projection.startDate.year,
    toDate: projection.endDate.toISODate(),
    toMs: projection.endDate.toMillis(),
    toYear: projection.endDate.year
  };
  assert.deepEqual(actual, fixture.expected, fixture.name);
  const url = await firstRequest(update, from, to);
  const expected = expectedUrl(fixture.expected.fromDate, fixture.expected.toDate);
  assert.equal(url, expected, fixture.name);
  emit(
    "window",
    fixture.name,
    fixture.now,
    fixture.from?.ms ?? "-",
    fixture.from?.zone ?? "-",
    fixture.to?.ms ?? "-",
    fixture.to?.zone ?? "-",
    actual.fromMs,
    actual.fromYear,
    actual.fromDate,
    actual.toMs,
    actual.toYear,
    actual.toDate,
    url
  );
}

// pin the complete loaded javascript dependency set
function dependencyGraph() {
  const nodeModules = `${path.resolve("node_modules")}${path.sep}`;
  const oracle = path.resolve(__filename);
  const rows = [];
  for (const file of Object.keys(require.cache)) {
    const absolute = path.resolve(file);
    if (absolute === oracle) {
      continue;
    }
    assert.equal(absolute.startsWith(nodeModules), true, `unexpected module ${absolute}`);
    const relative = path.relative(nodeModules, absolute).split(path.sep).join("/");
    const hash = createHash("sha256").update(fs.readFileSync(absolute)).digest("hex");
    rows.push(`${relative}\0${hash}\n`);
  }
  rows.sort();
  return {
    count: rows.length,
    hash: createHash("sha256").update(rows.join("")).digest("hex")
  };
}

// verify source identities and the entire fixed case matrix
async function main() {
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(ts.version, "6.0.3");
  assert.equal(require("luxon/package.json").version, "3.7.2");
  for (const [file, hash] of PINS) {
    pinned(file, hash);
  }
  const extracted = windowSource();
  const update = loadUpdater();
  const originalNow = Settings.now;
  try {
    for (const fixture of CASES) {
      await runCase(update, extracted, fixture);
    }
  } finally {
    Settings.now = originalNow;
  }
  const graph = dependencyGraph();
  assert.equal(graph.count, GRAPH_COUNT, JSON.stringify(graph));
  assert.equal(graph.hash, GRAPH_HASH, JSON.stringify(graph));
}

// expose a deterministic fixture failure
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
