"use strict";

/* global Buffer, process */

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const { createRequire } = require("node:module");
const vm = require("node:vm");

const NODE = "/witness/node";
const ORACLE = "/fixture/oracle.cjs";
const MODULES = "/fixture/node_modules";
const TIDE_SOURCE = "/fixture/server/lib/wsf/tidalCancellations.ts";
const SCHEDULE_SOURCE = "/fixture/server/lib/wsf/updateSchedules.ts";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const TIDE_SOURCE_HASH = "f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112";
const SCHEDULE_SOURCE_HASH = "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2";
const MAX_TRANSCRIPT_BYTES = 1024 * 1024;
const FIXED_NOW_MS = Date.UTC(2030, 0, 1);
const NAME = /^[a-z][a-z0-9_]*$/;
const HEX = /^(?:[0-9a-f]{2})*$/;
const BINARY64 = /^[0-9a-f]{16}$/;
const requireFromFixture = createRequire(ORACLE);
const numberBuffer = new ArrayBuffer(8);
const numberView = new DataView(numberBuffer);

const packagePins = Object.freeze([
  Object.freeze({
    entry: `${MODULES}/typescript/lib/typescript.js`,
    entryHash: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    name: "typescript",
    packageFile: `${MODULES}/typescript/package.json`,
    packageHash: "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    version: "6.0.3"
  }),
  Object.freeze({
    entry: `${MODULES}/luxon/build/node/luxon.js`,
    entryHash: "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    name: "luxon",
    packageFile: `${MODULES}/luxon/package.json`,
    packageHash: "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    version: "3.7.2"
  })
]);

// hash one exact fixture before it can affect the witness
function pinnedFile(filename, expected) {
  const bytes = fs.readFileSync(filename);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, filename);
  return bytes;
}

// load one exact installed package after its version and entry bytes are pinned
function pinnedPackage(pin) {
  const packageBytes = pinnedFile(pin.packageFile, pin.packageHash);
  assert.equal(JSON.parse(packageBytes.toString("utf8")).version, pin.version, pin.name);
  pinnedFile(pin.entry, pin.entryHash);
  assert.equal(requireFromFixture.resolve(pin.name), pin.entry, pin.name);
  return requireFromFixture(pin.name);
}

const ts = pinnedPackage(packagePins[0]);
const { DateTime } = pinnedPackage(packagePins[1]);

// parse one pinned typescript file without evaluating its imports
function sourceFile(filename, expected) {
  const source = pinnedFile(filename, expected).toString("utf8");
  return ts.createSourceFile(filename, source, ts.ScriptTarget.Latest, true);
}

// select unique exact top-level declarations in reviewed dependency order
function declarationSlice(document, names) {
  const wanted = new Set(names);
  const blocks = new Map();
  // inspect every top-level statement once
  for (const statement of document.statements) {
    const declarations = ts.isVariableStatement(statement)
      ? statement.declarationList.declarations
      : [];
    const identifier = declarations.length === 1 ? declarations[0].name : statement.name;
    // retain only one exact requested identifier
    if (identifier && ts.isIdentifier(identifier) && wanted.has(identifier.text)) {
      assert.equal(blocks.has(identifier.text), false, identifier.text);
      blocks.set(identifier.text, statement.getText(document));
    }
  }
  // preserve the explicit dependency order
  return names.map((name) => {
    assert.equal(blocks.has(name), true, name);
    return blocks.get(name);
  }).join("\n");
}

// transpile one exact declaration closure and reject syntax diagnostics
function transpile(document, names, exportNames, filename) {
  const bindings = exportNames.join(", ");
  const code = `${declarationSlice(document, names)}\n` +
    `globalThis.__oracle_exports__ = { ${bindings} };\n`;
  const result = ts.transpileModule(code, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022
    },
    fileName: filename,
    reportDiagnostics: true
  });
  assert.deepEqual(result.diagnostics, []);
  return result.outputText;
}

// encode arbitrary contract strings without delimiter ambiguity
function utf8Hex(input) {
  return Buffer.from(input, "utf8").toString("hex");
}

// encode one finite ecmascript number as big-endian binary64
function binary64(value) {
  assert.equal(Number.isFinite(value), true);
  numberView.setFloat64(0, value, false);
  return numberView.getBigUint64(0, false).toString(16).padStart(16, "0");
}

// convert one reviewed utc instant into exact epoch seconds
function epoch(iso) {
  const milliseconds = Date.parse(iso);
  assert.equal(Number.isSafeInteger(milliseconds), true, iso);
  assert.equal(milliseconds % 1000, 0, iso);
  return milliseconds / 1000;
}

// freeze one filter input row
function tide(departureId, arrivalId, departureTime) {
  assert.equal(Number.isSafeInteger(departureTime), true);
  return Object.freeze({ arrivalId, departureId, departureTime });
}

// freeze one named filter case
function filterCase(name, date, departureId, arrivalId, tides) {
  assert.match(name, NAME);
  return Object.freeze({
    arrivalId,
    date,
    departureId,
    name,
    tides: Object.freeze(tides)
  });
}

// build route, pacific calendar, malformed key, and stable-order cases
function buildFilterCases() {
  const springStart = epoch("2024-03-10T08:00:00.000Z");
  const springEnd = epoch("2024-03-11T07:00:00.000Z");
  const fallStart = epoch("2024-11-03T07:00:00.000Z");
  const fallEnd = epoch("2024-11-04T08:00:00.000Z");
  return Object.freeze([
    filterCase("unsupported_same_terminal", "2024-03-10", "11", "11", [
      tide("11", "11", springStart)
    ]),
    filterCase("unsupported_leading_zero", "2024-03-10", "011", "17", [
      tide("011", "17", springStart)
    ]),
    filterCase("unsupported_delimiter_key", "2024-03-10", "11:17", "", [
      tide("11:17", "", springStart)
    ]),
    filterCase("spring_forward_boundaries", "2024-03-10", "11", "17", [
      tide("11", "17", springStart - 1),
      tide("11", "17", springStart),
      tide("17", "11", springStart + 3600),
      tide("11", "17", springEnd - 1),
      tide("11", "17", springEnd),
      tide("11", "017", springStart + 7200)
    ]),
    filterCase("fall_back_boundaries", "2024-11-03", "17", "11", [
      tide("17", "11", fallEnd - 1),
      tide("17", "11", fallStart - 1),
      tide("17", "11", fallStart + 5400),
      tide("17", "11", fallStart),
      tide("17", "11", fallStart + 9000),
      tide("17", "11", fallEnd)
    ]),
    filterCase("date_literal_is_exact", "2024-3-10", "11", "17", [
      tide("11", "17", springStart)
    ]),
    filterCase("matching_route_wrong_date", "2025-01-02", "11", "17", [
      tide("11", "17", epoch("2025-01-01T20:00:00.000Z")),
      tide("17", "11", epoch("2025-01-02T20:00:00.000Z"))
    ]),
    filterCase("stable_input_order", "2025-07-04", "11", "17", [
      tide("11", "17", epoch("2025-07-05T05:00:00.000Z")),
      tide("11", "17", epoch("2025-07-04T08:00:00.000Z")),
      tide("11", "17", epoch("2025-07-05T05:00:00.000Z"))
    ]),
    filterCase("supported_zero_rows", "2026-02-01", "17", "11", [])
  ]);
}

// instantiate the exact tidal filter with one inert fetch boundary per case
function compileFilter(document) {
  const names = [
    "COUPEVILLE_TERMINAL_ID",
    "PORT_TOWNSEND_TERMINAL_ID",
    "PACIFIC_ZONE",
    "TIDAL_ROUTE_KEYS",
    "getTidalCancellationsForDate"
  ];
  const output = transpile(document, names, ["getTidalCancellationsForDate"], TIDE_SOURCE);
  let fixture = [];
  let fetchCount = 0;
  // expose exactly one inert application fetch hook
  async function fetchTidalCancellations() {
    fetchCount += 1;
    return fixture;
  }
  const context = vm.createContext({
    DateTime,
    exports: {},
    fetchTidalCancellations,
    module: { exports: {} }
  }, {
    codeGeneration: { strings: false, wasm: false }
  });
  vm.runInContext(output, context, {
    filename: "/pinned/tidal-filter.js",
    timeout: 1000
  });
  const target = context.__oracle_exports__.getTidalCancellationsForDate;
  assert.equal(typeof target, "function");
  return Object.freeze({
    // select one new immutable fetch fixture
    begin(tides) {
      fixture = tides;
      fetchCount = 0;
    },
    // expose the exact observed fetch count
    count() {
      return fetchCount;
    },
    target
  });
}

// execute filter cases and retain result object identity as input ordinals
async function executeFilters(runtime, cases) {
  const rows = [];
  // run every case sequentially through one source runtime
  for (const testCase of cases) {
    const identity = new Map(testCase.tides.map((item, index) => [item, index]));
    runtime.begin(testCase.tides);
    const result = await runtime.target(
      testCase.date,
      testCase.departureId,
      testCase.arrivalId
    );
    assert.equal(Array.isArray(result), true, testCase.name);
    rows.push([
      "F",
      testCase.name,
      utf8Hex(testCase.date),
      utf8Hex(testCase.departureId),
      utf8Hex(testCase.arrivalId)
    ].join("\t"));
    // emit the exact fetched inputs in ordinal order
    for (const item of testCase.tides) {
      rows.push([
        "T",
        utf8Hex(item.departureId),
        utf8Hex(item.arrivalId),
        String(item.departureTime)
      ].join("\t"));
    }
    const kept = result.map((item) => {
      assert.equal(identity.has(item), true, testCase.name);
      return identity.get(item);
    });
    rows.push(["Q", runtime.count(), kept.length === 0 ? "-" : kept.join(",")].join("\t"));
    rows.push("Z");
  }
  return rows;
}

// freeze one merge case without normalizing floating-point inputs
function mergeCase(name, slots, cancellations) {
  assert.match(name, NAME);
  // reject only values outside the requested finite numeric surface
  for (const value of [...slots, ...cancellations]) {
    assert.equal(Number.isFinite(value), true, name);
  }
  return Object.freeze({
    cancellations: Object.freeze(cancellations),
    name,
    slots: Object.freeze(slots)
  });
}

// build empty, duplicate, signed-zero, and finite fractional merge cases
function buildMergeCases() {
  return Object.freeze([
    mergeCase("empty", [], []),
    mergeCase("existing_duplicates_last_wins", [10, 20, 10], [10]),
    mergeCase("duplicate_new_retains_first_metadata", [], [20, 20, 20]),
    mergeCase("positive_existing_matches_negative_zero", [0], [-0]),
    mergeCase("negative_existing_matches_positive_zero", [-0], [0]),
    mergeCase("unsorted_fractional_finite", [2.5, -1, 3.75], [1.25, -2.5, 2.5]),
    mergeCase("mixed_updates_and_duplicate_insert", [9.5, -4], [7.25, 9.5, 7.25, -4])
  ]);
}

// supply the minimum deterministic datetime behavior used by this merge closure
function mergeDateTime() {
  return Object.freeze({
    // retain the source epoch for comparisons and wuid formatting
    fromSeconds(value) {
      return Object.freeze({
        // provide the source comparison primitive
        valueOf() {
          return value * 1000;
        },
        // make getWuid inert while preserving its call boundary
        toFormat(format) {
          assert.equal(format, "CCC-HH-mm");
          return `fixture-${binary64(value)}`;
        }
      });
    },
    // freeze the only wall-clock read
    local() {
      return Object.freeze({
        // provide the comparison primitive
        valueOf() {
          return FIXED_NOW_MS;
        }
      });
    }
  });
}

// instantiate the exact merge closure with inert model and route effects
function compileMerge(document) {
  const names = [
    "getEstimatedScheduledArrivalTime",
    "buildCancelledCrossing",
    "getCancelledVesselFallback",
    "getCancellationVessel",
    "mergeTidalCancellations",
    "getWuid"
  ];
  const output = transpile(document, names, ["mergeTidalCancellations"], SCHEDULE_SOURCE);
  let currentIndex = null;
  let crossingEffects = [];
  let insertEffects = [];
  const knownVessels = new Map();
  const Crossing = Object.freeze({
    // retain exact cancellation identity at the crossing build boundary
    build(attributes) {
      const match = /^departure:([0-9]+)$/.exec(attributes.departureId);
      assert.notEqual(match, null);
      currentIndex = Number(match[1]);
      crossingEffects.push(currentIndex);
      return Object.freeze({ ...attributes, __cancellationIndex: currentIndex });
    }
  });
  const Vessel = Object.freeze({
    // make every generated cancellation resolve by exact vessel id
    getByIndex(id) {
      const match = /^vessel:([0-9]+)$/.exec(String(id));
      assert.notEqual(match, null);
      return knownVessels.get(Number(match[1]));
    },
    // retain an inert unused name fallback collection
    getAll() {
      return Object.freeze({});
    }
  });
  const Route = Object.freeze({
    // observe the arrival-time helper that only inserts execute
    getByTerminalId(terminalId) {
      assert.equal(terminalId, "11");
      assert.notEqual(currentIndex, null);
      insertEffects.push(currentIndex);
      return Object.freeze({
        route: Object.freeze({ crossingTime: 30, terminalIds: Object.freeze(["11", "17"]) })
      });
    }
  });
  const context = vm.createContext({
    Crossing,
    DateTime: mergeDateTime(),
    Route,
    Vessel,
    exports: {},
    module: { exports: {} },
    values: Object.values
  }, {
    codeGeneration: { strings: false, wasm: false }
  });
  vm.runInContext(output, context, {
    filename: "/pinned/tidal-merge.js",
    timeout: 1000
  });
  const target = context.__oracle_exports__.mergeTidalCancellations;
  assert.equal(typeof target, "function");
  return Object.freeze({
    // reset only fixture-owned observations and vessels
    begin(count) {
      currentIndex = null;
      crossingEffects = [];
      insertEffects = [];
      knownVessels.clear();
      // create one known inert vessel per cancellation
      for (let index = 0; index < count; index += 1) {
        knownVessels.set(index, Object.freeze({
          id: `vessel:${index}`,
          name: `Vessel ${index}`,
          vehicleCapacity: 1000 + index
        }));
      }
    },
    // expose immutable copies of actual effect observations
    effects() {
      return Object.freeze({
        crossings: Object.freeze([...crossingEffects]),
        inserts: Object.freeze([...insertEffects])
      });
    },
    target
  });
}

// construct one observable existing slot while retaining object identity
function existingSlot(time, index) {
  return {
    allowsPassengers: index % 2 === 0,
    allowsVehicles: index % 2 !== 0,
    mateId: "17",
    time,
    vesselPosition: 1000 + index,
    wuid: `existing-${index}`
  };
}

// construct one cancellation with identity available at exact effect hooks
function cancellation(time, index) {
  return Object.freeze({
    arrivalId: `arrival:${index}`,
    departureId: `departure:${index}`,
    departureTime: time,
    vesselId: `vessel:${index}`,
    vesselName: `Vessel ${index}`,
    vesselPosition: 100 + index
  });
}

// execute merge cases and project actual object identity and effect order
function executeMerges(runtime, cases) {
  const rows = [];
  // run every case sequentially through one source runtime
  for (const testCase of cases) {
    const slots = testCase.slots.map(existingSlot);
    const existingIdentity = new Map(slots.map((slot, index) => [slot, index]));
    const cancellations = testCase.cancellations.map(cancellation);
    runtime.begin(cancellations.length);
    const result = runtime.target(slots, cancellations, "11", "17");
    assert.equal(Array.isArray(result), true, testCase.name);
    const effects = runtime.effects();
    assert.deepEqual(effects.crossings, cancellations.map((unused, index) => index));
    const inserted = new Set(effects.inserts);
    assert.equal(inserted.size, effects.inserts.length, testCase.name);
    // require every insert-only effect to belong to one observed iteration
    for (const index of effects.inserts) {
      assert.equal(effects.crossings.includes(index), true, testCase.name);
    }
    rows.push(["M", testCase.name].join("\t"));
    // emit all existing slot times in original input order
    for (const time of testCase.slots) {
      rows.push(["S", binary64(time)].join("\t"));
    }
    // emit all cancellation times in original input order
    for (const time of testCase.cancellations) {
      rows.push(["C", binary64(time)].join("\t"));
    }
    // classify every source iteration from its observed insert-only effect
    for (const index of effects.crossings) {
      rows.push(["O", index, inserted.has(index) ? "insert" : "update"].join("\t"));
    }
    // retain final ordering, origin identity, and last applied crossing identity
    for (const slot of result) {
      const last = slot.crossing?.__cancellationIndex;
      // require every applied crossing to retain the same last cancellation vessel
      if (last !== undefined) {
        assert.equal(slot.vessel.id, `vessel:${last}`, testCase.name);
      }
      // preserve original object identity when the map retained an existing slot
      if (existingIdentity.has(slot)) {
        rows.push([
          "R",
          "existing",
          existingIdentity.get(slot),
          last === undefined ? "-" : last
        ].join("\t"));
        continue;
      }
      const first = slot.vesselPosition - 100;
      assert.equal(Number.isInteger(first) && first >= 0, true, testCase.name);
      assert.notEqual(last, undefined, testCase.name);
      rows.push(["R", "synthetic", first, last].join("\t"));
    }
    rows.push("Z");
  }
  return rows;
}

// reject malformed or ambiguous transcript fields before publication
function validateTranscript(transcript, filterCases, mergeCases) {
  const lines = transcript.trimEnd().split("\n");
  let mode = null;
  let filters = 0;
  let merges = 0;
  let inputTides = 0;
  let slots = 0;
  let cancellations = 0;
  let operations = 0;
  let results = 0;
  // validate every emitted row and case boundary
  for (const line of lines) {
    const fields = line.split("\t");
    // validate one filter header
    if (fields[0] === "F") {
      assert.equal(mode, null);
      assert.equal(fields.length, 5);
      assert.match(fields[1], NAME);
      // validate every encoded string field
      for (const value of fields.slice(2)) {
        assert.match(value, HEX);
      }
      mode = "filter";
      filters += 1;
      continue;
    }
    // validate one filter input
    if (fields[0] === "T") {
      assert.equal(mode, "filter");
      assert.equal(fields.length, 4);
      assert.match(fields[1], HEX);
      assert.match(fields[2], HEX);
      assert.match(fields[3], /^-?(?:0|[1-9][0-9]*)$/);
      inputTides += 1;
      continue;
    }
    // validate one filter result
    if (fields[0] === "Q") {
      assert.equal(mode, "filter");
      assert.equal(fields.length, 3);
      assert.match(fields[1], /^(?:0|[1-9][0-9]*)$/);
      assert.match(fields[2], /^(?:-|(?:0|[1-9][0-9]*)(?:,(?:0|[1-9][0-9]*))*)$/);
      continue;
    }
    // validate one merge header
    if (fields[0] === "M") {
      assert.equal(mode, null);
      assert.equal(fields.length, 2);
      assert.match(fields[1], NAME);
      mode = "merge";
      merges += 1;
      continue;
    }
    // validate one merge slot input
    if (fields[0] === "S") {
      assert.equal(mode, "merge");
      assert.equal(fields.length, 2);
      assert.match(fields[1], BINARY64);
      slots += 1;
      continue;
    }
    // validate one merge cancellation input
    if (fields[0] === "C") {
      assert.equal(mode, "merge");
      assert.equal(fields.length, 2);
      assert.match(fields[1], BINARY64);
      cancellations += 1;
      continue;
    }
    // validate one merge operation observation
    if (fields[0] === "O") {
      assert.equal(mode, "merge");
      assert.equal(fields.length, 3);
      assert.match(fields[1], /^(?:0|[1-9][0-9]*)$/);
      assert.match(fields[2], /^(?:insert|update)$/);
      operations += 1;
      continue;
    }
    // validate one merge result identity
    if (fields[0] === "R") {
      assert.equal(mode, "merge");
      assert.equal(fields.length, 4);
      assert.match(fields[1], /^(?:existing|synthetic)$/);
      assert.match(fields[2], /^(?:0|[1-9][0-9]*)$/);
      assert.match(fields[3], /^(?:-|0|[1-9][0-9]*)$/);
      results += 1;
      continue;
    }
    assert.equal(line, "Z");
    assert.notEqual(mode, null);
    mode = null;
  }
  assert.equal(mode, null);
  assert.equal(filters, filterCases.length);
  assert.equal(merges, mergeCases.length);
  assert.equal(Buffer.byteLength(transcript) <= MAX_TRANSCRIPT_BYTES, true);
  return Object.freeze({
    cancellations,
    filters,
    inputTides,
    merges,
    operations,
    results,
    rows: lines.length,
    slots
  });
}

// publish one deterministic source-pinned node transcript
async function main() {
  assert.equal(process.execPath, NODE);
  assert.deepEqual(process.argv, [NODE, ORACLE]);
  assert.equal(process.version, NODE_VERSION);
  assert.equal(process.env.TZ, "UTC");
  pinnedFile(NODE, NODE_HASH);
  const tideDocument = sourceFile(TIDE_SOURCE, TIDE_SOURCE_HASH);
  const scheduleDocument = sourceFile(SCHEDULE_SOURCE, SCHEDULE_SOURCE_HASH);
  const filterCases = buildFilterCases();
  const mergeCases = buildMergeCases();
  const filterRuntime = compileFilter(tideDocument);
  const mergeRuntime = compileMerge(scheduleDocument);
  const firstRows = [
    ...await executeFilters(filterRuntime, filterCases),
    ...executeMerges(mergeRuntime, mergeCases)
  ];
  const transcript = `${firstRows.join("\n")}\n`;
  const repeatedRows = [
    ...await executeFilters(filterRuntime, filterCases),
    ...executeMerges(mergeRuntime, mergeCases)
  ];
  assert.equal(`${repeatedRows.join("\n")}\n`, transcript);
  const counts = validateTranscript(transcript, filterCases, mergeCases);
  assert.deepEqual(counts, {
    cancellations: 13,
    filters: 9,
    inputTides: 21,
    merges: 7,
    operations: 13,
    results: 13,
    rows: 111,
    slots: 10
  });
  process.stdout.write(transcript);
}

main();
