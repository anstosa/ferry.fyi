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
const SCHEDULE_SOURCE = "/fixture/server/lib/wsf/updateSchedules.ts";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const SCHEDULE_SOURCE_HASH = "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2";
const MAX_TRANSCRIPT_BYTES = 1024 * 1024;
const NAME = /^[a-z][a-z0-9_]*$/;
const HEX = /^(?:[0-9a-f]{2})*$/;
const BINARY64 = /^[0-9a-f]{16}$/;
const INTEGER = /^(?:0|[1-9][0-9]*)$/;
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
const { DateTime, Settings } = pinnedPackage(packagePins[1]);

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

// change only one selected binding from immutable to trace-wrappable
function mutableBinding(source, original, replacement) {
  assert.equal(source.split(original).length, 2, original);
  return source.replace(original, replacement);
}

// compile the exact helper closure with narrow call-boundary tracing wrappers
function transpile(document) {
  const names = [
    "getEstimatedScheduledArrivalTime",
    "buildCancelledCrossing",
    "getCancelledVesselFallback",
    "getCancellationVessel",
    "mergeTidalCancellations",
    "getWuid"
  ];
  let code = declarationSlice(document, names);
  code = mutableBinding(
    code,
    "const getCancellationVessel =",
    "let getCancellationVessel ="
  );
  code = mutableBinding(code, "export const getWuid =", "let getWuid =");
  code += `
const __exactGetCancellationVessel = getCancellationVessel;
getCancellationVessel = (cancellation) =>
  __traceVessel(cancellation, __exactGetCancellationVessel(cancellation));
const __exactGetWuid = getWuid;
getWuid = (departureTime) =>
  __traceWuid(departureTime, __exactGetWuid(departureTime));
globalThis.__oracle_exports__ = { mergeTidalCancellations };
`;
  const result = ts.transpileModule(code, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022
    },
    fileName: SCHEDULE_SOURCE,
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

// encode one optional finite-or-nan number without losing absence or nan
function optionalNumber(value, present) {
  // project absent or source-propagated undefined to the wire's missing marker
  if (!present || value === undefined) {
    return "-";
  }
  // preserve the only admitted non-finite input
  if (Number.isNaN(value)) {
    return "nan";
  }
  return binary64(value);
}

// encode one optional string while preserving an explicit empty string
function optionalString(value, present) {
  return present ? utf8Hex(value) : "-";
}

// convert one reviewed instant into exact epoch seconds
function epoch(iso) {
  const milliseconds = Date.parse(iso);
  assert.equal(Number.isSafeInteger(milliseconds), true, iso);
  assert.equal(milliseconds % 1000, 0, iso);
  return milliseconds / 1000;
}

// create one registry vessel with observable identity
function vessel(id, name, abbreviation, vehicleCapacity) {
  return Object.freeze({ abbreviation, id, name, vehicleCapacity });
}

// create one ordered route registry row
function route(terminalIds, crossingTime) {
  return Object.freeze({ crossingTime, terminalIds: Object.freeze(terminalIds) });
}

// create one cancellation without normalizing optional contract fields
function cancellation(departureTime, departureId, arrivalId, optional = {}) {
  return Object.freeze({ arrivalId, departureId, departureTime, ...optional });
}

// create one existing slot with references and values that expose accidental mutation
function existing(time, label, optional = {}) {
  return {
    allowsPassengers: label.length % 2 === 0,
    allowsVehicles: label.length % 2 !== 0,
    arrivalTime: time + 901.25,
    cancellationReason: `before-${label}`,
    crossing: Object.freeze({ before: `crossing-${label}` }),
    hasPassed: label.length % 3 === 0,
    mateId: `before-mate-${label}`,
    sentinel: Object.freeze({ label }),
    time,
    vessel: Object.freeze({ id: `before-vessel-${label}` }),
    vesselPosition: optional.nanPosition ? Number.NaN : label.length + 0.5,
    wuid: `before-wuid-${label}`
  };
}

// freeze one named execution case
function scenario(name, zone, nowMs, terminalId, mateId, vessels, routes, slots, cancellations) {
  assert.match(name, NAME);
  assert.equal(Number.isSafeInteger(nowMs), true);
  return Object.freeze({
    cancellations: Object.freeze(cancellations),
    mateId,
    name,
    nowMs,
    routes: Object.freeze(routes),
    slots: Object.freeze(slots),
    terminalId,
    vessels: Object.freeze(vessels),
    zone
  });
}

// cover vessel selection, route ordering, wall-clock edges, duplicate maps, and fallbacks
function buildScenarios() {
  const utcMidnight = epoch("2024-01-01T00:00:00.000Z");
  const foldEarly = epoch("2024-11-03T08:30:00.000Z");
  const foldLate = epoch("2024-11-03T09:30:00.000Z");
  const exactNow = epoch("2025-06-01T12:00:00.000Z");
  return Object.freeze([
    scenario(
      "empty_preserves_original",
      "UTC",
      Date.parse("2030-01-01T00:00:00.000Z"),
      "11",
      "17",
      [vessel("a", "Alpha", "A", 10)],
      [],
      [existing(30, "untouched", { nanPosition: true })],
      []
    ),
    scenario(
      "id_name_and_existing_duplicates",
      "UTC",
      Date.parse("2025-01-01T00:00:00.000Z"),
      "11",
      "17",
      [
        vessel("first", "Duplicate", "D1", 101),
        vessel("second", "Duplicate", "D2", 202),
        vessel("third", "Other", "O", 303)
      ],
      [route(["11", "17"], 30)],
      [
        existing(100, "old-first"),
        existing(100, "old-last"),
        existing(250, "untouched-second")
      ],
      [
        cancellation(100, "11", "17", {
          vesselId: "second",
          vesselName: "Duplicate",
          vesselPosition: 1
        }),
        cancellation(200, "11", "17", {
          vesselName: "Duplicate",
          vesselPosition: 2
        }),
        cancellation(300, "11", "17", {
          vesselId: "missing-id",
          vesselName: "Duplicate",
          vesselPosition: 3
        })
      ]
    ),
    scenario(
      "fallback_nullish_and_zero_route",
      "UTC",
      utcMidnight * 1000,
      "term",
      "mate",
      [vessel("known", "Known", "K", 404)],
      [
        route(["elsewhere", "mate"], 8),
        route(["term", "mate"], 0),
        route(["term", "mate"], 45)
      ],
      [],
      [
        cancellation(utcMidnight, "term", "mate", { vesselPosition: Number.NaN }),
        cancellation(utcMidnight + 60, "term", "mate", {
          vesselId: "",
          vesselName: "",
          vesselPosition: -0
        }),
        cancellation(utcMidnight + 120, "term", "mate", {
          vesselId: "absent",
          vesselPosition: 9.25
        })
      ]
    ),
    scenario(
      "negative_fraction_and_strict_now",
      "UTC",
      exactNow * 1000,
      "11",
      "17",
      [vessel("v", "Vessel", "V", 505)],
      [
        route(["11", "other"], 99),
        route(["11", "17"], -2.5),
        route(["11", "17"], 12.25)
      ],
      [],
      [
        cancellation(exactNow - 1, "11", "17", { vesselId: "v", vesselPosition: -1.5 }),
        cancellation(exactNow, "11", "17", { vesselId: "v" }),
        cancellation(exactNow + 1, "11", "17", { vesselId: "v", vesselPosition: 0 }),
        cancellation(-0.0005, "11", "17", {
          vesselId: "v",
          vesselPosition: -0.0005
        }),
        cancellation(-0.0015, "11", "17", {
          vesselId: "v",
          vesselPosition: -0.0015
        }),
        cancellation(exactNow + 59.9995, "11", "17", {
          vesselId: "v",
          vesselPosition: 59.9995
        }),
        cancellation(exactNow + 60.0005, "11", "17", {
          vesselId: "v",
          vesselPosition: 60.0005
        })
      ]
    ),
    scenario(
      "pacific_fold_duplicate_insert",
      "America/Los_Angeles",
      foldLate * 1000,
      "11",
      "17",
      [
        vessel("early", "Early", "E", 606),
        vessel("late", "Late", "L", 707)
      ],
      [route(["11", "17"], 12.5)],
      [],
      [
        cancellation(foldEarly, "11", "17", {
          vesselId: "early",
          vesselPosition: 4.5
        }),
        cancellation(foldEarly, "11", "17", {
          vesselId: "late",
          vesselPosition: 8.5
        }),
        cancellation(foldLate, "11", "17", {
          vesselId: "late",
          vesselPosition: Number.NaN
        })
      ]
    )
  ]);
}

// retain every field and reference of one existing slot before the merge
function snapshotExisting(slot) {
  return Object.freeze(Object.fromEntries(
    Reflect.ownKeys(slot).map((key) => [key, slot[key]])
  ));
}

// prove that merge changed none of the existing slot fields outside its contract
function assertExistingPreserved(slot, snapshot, label) {
  assert.deepEqual(
    Reflect.ownKeys(slot)
      .filter((key) => !["cancellationReason", "crossing", "vessel"].includes(key)),
    Reflect.ownKeys(snapshot)
      .filter((key) => !["cancellationReason", "crossing", "vessel"].includes(key)),
    label
  );
  // compare every preserved value with object identity and signed-zero fidelity
  for (const key of Reflect.ownKeys(snapshot)
    .filter((candidate) => !["cancellationReason", "crossing", "vessel"].includes(candidate))) {
    assert.equal(Object.is(slot[key], snapshot[key]), true, `${label}:${String(key)}`);
  }
}

// instantiate the exact merge closure with inert registries and observable model boundaries
function compileMerge(document) {
  const output = transpile(document);
  let active = null;
  let crossingIndex = null;
  let actions = [];
  let selections = [];
  let wuidCalls = [];
  const Crossing = Object.freeze({
    // validate every exact build argument and retain cancellation identity
    build(attributes) {
      assert.notEqual(active, null);
      assert.notEqual(crossingIndex, null);
      assert.deepEqual(Object.keys(attributes).sort(), [
        "arrivalId",
        "departureDelta",
        "departureId",
        "departureTime",
        "driveUpCapacity",
        "hasDriveUp",
        "hasReservations",
        "isCancelled",
        "reservableCapacity",
        "totalCapacity"
      ]);
      assert.equal(attributes.departureDelta, 0);
      assert.equal(attributes.driveUpCapacity, 0);
      assert.equal(attributes.hasDriveUp, false);
      assert.equal(attributes.hasReservations, false);
      assert.equal(attributes.isCancelled, true);
      assert.equal(attributes.reservableCapacity, 0);
      const record = Object.freeze({ ...attributes, index: crossingIndex });
      actions.push(record);
      return Object.freeze({ ...attributes, __cancellationIndex: crossingIndex });
    }
  });
  const Vessel = Object.freeze({
    // perform exact id lookup without coercing blank or missing identifiers
    getByIndex(id) {
      assert.notEqual(active, null);
      return active.vessels.find((candidate) => candidate.id === id);
    },
    // expose ordered non-index keys so Object.values order is explicit
    getAll() {
      assert.notEqual(active, null);
      return Object.fromEntries(active.vessels.map((candidate, index) => [`v_${index}`, candidate]));
    }
  });
  const Route = Object.freeze({
    // mirror the registry boundary by returning only routes containing this terminal
    getByTerminalId(terminalId) {
      assert.notEqual(active, null);
      const matches = active.routes.filter((candidate) => candidate.terminalIds.includes(terminalId));
      return Object.fromEntries(matches.map((candidate, index) => [`r_${index}`, candidate]));
    }
  });
  // trace the selected vessel without changing the exact selection function body
  function traceVessel(cancellationInput, selected) {
    assert.notEqual(active, null);
    const index = active.cancellationIdentity.get(cancellationInput);
    assert.notEqual(index, undefined);
    const registryIndex = active.vesselIdentity.get(selected);
    // validate every synthetic fallback constant and exact own-key shape
    if (registryIndex === undefined) {
      assert.deepEqual(Object.keys(selected).sort(), [
        "abbreviation",
        "id",
        "name",
        "speed",
        "tallVehicleCapacity",
        "vehicleCapacity",
        "vesselWatchUrl"
      ]);
      assert.equal(selected.speed, 0);
      assert.equal(selected.tallVehicleCapacity, 0);
      assert.equal(selected.vehicleCapacity, 0);
      assert.equal(selected.vesselWatchUrl, "");
    }
    crossingIndex = index;
    selections.push(Object.freeze({ index, registryIndex, selected }));
    return selected;
  }
  // trace insertion-only wuid evaluation while returning the exact luxon result
  function traceWuid(departureTime, result) {
    assert.notEqual(crossingIndex, null);
    wuidCalls.push(Object.freeze({ departureTime, index: crossingIndex, result }));
    return result;
  }
  const context = vm.createContext({
    Crossing,
    DateTime,
    Route,
    Vessel,
    __traceVessel: traceVessel,
    __traceWuid: traceWuid,
    exports: {},
    module: { exports: {} },
    values: Object.values
  }, {
    codeGeneration: { strings: false, wasm: false }
  });
  vm.runInContext(output, context, {
    filename: "/pinned/wsf-tide-slot.js",
    timeout: 1000
  });
  const target = context.__oracle_exports__.mergeTidalCancellations;
  assert.equal(typeof target, "function");
  return Object.freeze({
    // select one immutable scenario and reset only fixture-owned observations
    begin(testCase) {
      active = {
        ...testCase,
        cancellationIdentity: new Map(testCase.cancellations.map((item, index) => [item, index])),
        vesselIdentity: new Map(testCase.vessels.map((item, index) => [item, index]))
      };
      crossingIndex = null;
      actions = [];
      selections = [];
      wuidCalls = [];
    },
    // expose immutable copies of all exact helper boundary observations
    effects() {
      return Object.freeze({
        actions: Object.freeze([...actions]),
        selections: Object.freeze([...selections]),
        wuidCalls: Object.freeze([...wuidCalls])
      });
    },
    target
  });
}

// emit one scenario through exact source helpers and prove mutation boundaries
function executeScenario(runtime, testCase) {
  const snapshots = new Map(testCase.slots.map((slot) => [slot, snapshotExisting(slot)]));
  const existingIdentity = new Map(testCase.slots.map((slot, index) => [slot, index]));
  Settings.defaultZone = testCase.zone;
  Settings.now = () => testCase.nowMs;
  Settings.resetCaches();
  runtime.begin(testCase);
  const result = runtime.target(
    [...testCase.slots],
    [...testCase.cancellations],
    testCase.terminalId,
    testCase.mateId
  );
  const effects = runtime.effects();
  assert.equal(Array.isArray(result), true, testCase.name);
  assert.equal(effects.actions.length, testCase.cancellations.length, testCase.name);
  assert.equal(effects.selections.length, testCase.cancellations.length, testCase.name);
  // preserve every non-owned field on every original object, including omitted duplicates
  for (const slot of testCase.slots) {
    assertExistingPreserved(slot, snapshots.get(slot), testCase.name);
  }
  // prove exact sorted order and retained identity after map replacement
  for (let index = 1; index < result.length; index += 1) {
    assert.equal(result[index - 1].time <= result[index].time, true, testCase.name);
  }
  const resultIdentity = new Set(result);
  // prove only retained existing slots receiving cancellations changed owned fields
  for (const slot of testCase.slots) {
    const last = slot.crossing?.__cancellationIndex;
    // validate the three intentional mutations on a retained existing slot
    if (resultIdentity.has(slot) && last !== undefined) {
      assert.equal(slot.cancellationReason, "tidal", testCase.name);
      assert.equal(slot.vessel, effects.selections[last].selected, testCase.name);
      continue;
    }
    const snapshot = snapshots.get(slot);
    assert.equal(slot.cancellationReason, snapshot.cancellationReason, testCase.name);
    assert.equal(slot.crossing, snapshot.crossing, testCase.name);
    assert.equal(slot.vessel, snapshot.vessel, testCase.name);
  }
  const rows = [[
    "D",
    testCase.name,
    testCase.zone,
    String(testCase.nowMs),
    utf8Hex(testCase.terminalId),
    utf8Hex(testCase.mateId)
  ].join("\t")];
  // emit the effective Object.values registry order
  for (const registryVessel of testCase.vessels) {
    rows.push([
      "V",
      utf8Hex(registryVessel.id),
      utf8Hex(registryVessel.name),
      binary64(registryVessel.vehicleCapacity)
    ].join("\t"));
  }
  // emit every ordered route row before getByTerminalId filtering
  for (const registryRoute of testCase.routes) {
    rows.push([
      "G",
      registryRoute.terminalIds.length === 0
        ? "-"
        : registryRoute.terminalIds.map(utf8Hex).join(","),
      registryRoute.crossingTime === undefined ? "-" : binary64(registryRoute.crossingTime)
    ].join("\t"));
  }
  // emit each original input time in source order
  for (const slot of testCase.slots) {
    rows.push(["S", binary64(slot.time)].join("\t"));
  }
  // emit every cancellation contract input without normalizing optional fields
  for (const item of testCase.cancellations) {
    rows.push([
      "C",
      binary64(item.departureTime),
      utf8Hex(item.departureId),
      utf8Hex(item.arrivalId),
      optionalString(item.vesselId, Object.hasOwn(item, "vesselId")),
      optionalString(item.vesselName, Object.hasOwn(item, "vesselName")),
      optionalNumber(item.vesselPosition, Object.hasOwn(item, "vesselPosition"))
    ].join("\t"));
  }
  // pair actual selection and Crossing.build observations by source iteration
  for (let index = 0; index < effects.actions.length; index += 1) {
    const action = effects.actions[index];
    const selection = effects.selections[index];
    assert.equal(action.index, index, testCase.name);
    assert.equal(selection.index, index, testCase.name);
    assert.equal(action.totalCapacity, selection.selected.vehicleCapacity, testCase.name);
    const isRegistry = selection.registryIndex !== undefined;
    rows.push([
      "A",
      String(index),
      isRegistry ? "registry" : "synthetic",
      isRegistry ? String(selection.registryIndex) : utf8Hex(selection.selected.id),
      isRegistry ? "-" : utf8Hex(selection.selected.name),
      isRegistry ? "-" : utf8Hex(selection.selected.abbreviation),
      binary64(selection.selected.vehicleCapacity),
      utf8Hex(action.departureId),
      utf8Hex(action.arrivalId),
      binary64(action.departureTime)
    ].join("\t"));
  }
  const insertByTime = new Map();
  // use only insertion-time getWuid traces to establish initial synthetic identity
  for (const call of effects.wuidCalls) {
    assert.equal(insertByTime.has(call.departureTime), false, testCase.name);
    insertByTime.set(call.departureTime, call);
  }
  // project final retained identity, last update, and all synthetic metadata
  for (const slot of result) {
    const last = slot.crossing?.__cancellationIndex;
    // retain original identity and keep synthetic-only metadata off the wire
    if (existingIdentity.has(slot)) {
      rows.push([
        "R",
        "existing",
        String(existingIdentity.get(slot)),
        last === undefined ? "-" : String(last),
        "-",
        "-",
        "-",
        "-",
        "-"
      ].join("\t"));
      continue;
    }
    const insertion = insertByTime.get(slot.time);
    assert.notEqual(insertion, undefined, testCase.name);
    assert.equal(slot.wuid, insertion.result, testCase.name);
    assert.notEqual(last, undefined, testCase.name);
    assert.equal(slot.allowsPassengers, true, testCase.name);
    assert.equal(slot.allowsVehicles, true, testCase.name);
    assert.equal(slot.cancellationReason, "tidal", testCase.name);
    assert.equal(slot.vessel, effects.selections[last].selected, testCase.name);
    rows.push([
      "R",
      "synthetic",
      String(insertion.index),
      String(last),
      slot.arrivalTime === undefined ? "-" : binary64(slot.arrivalTime),
      slot.hasPassed ? "1" : "0",
      utf8Hex(slot.mateId),
      optionalNumber(slot.vesselPosition, Object.hasOwn(slot, "vesselPosition")),
      utf8Hex(slot.wuid)
    ].join("\t"));
  }
  rows.push("Z");
  return rows;
}

// reject malformed or ambiguous transcript fields before publication
function validateTranscript(transcript, scenarios) {
  const lines = transcript.trimEnd().split("\n");
  let active = false;
  const counts = {
    actions: 0,
    cancellations: 0,
    results: 0,
    routes: 0,
    scenarios: 0,
    slots: 0,
    vessels: 0
  };
  // validate every emitted row and case boundary
  for (const line of lines) {
    const fields = line.split("\t");
    // validate one scenario header
    if (fields[0] === "D") {
      assert.equal(active, false);
      assert.equal(fields.length, 6);
      assert.match(fields[1], NAME);
      assert.match(fields[2], /^(?:UTC|America\/Los_Angeles)$/);
      assert.match(fields[3], INTEGER);
      assert.match(fields[4], HEX);
      assert.match(fields[5], HEX);
      active = true;
      counts.scenarios += 1;
      continue;
    }
    // validate one registry vessel row
    if (fields[0] === "V") {
      assert.equal(active, true);
      assert.equal(fields.length, 4);
      assert.match(fields[1], HEX);
      assert.match(fields[2], HEX);
      assert.match(fields[3], BINARY64);
      counts.vessels += 1;
      continue;
    }
    // validate one ordered route row
    if (fields[0] === "G") {
      assert.equal(active, true);
      assert.equal(fields.length, 3);
      assert.match(fields[1], /^(?:-|(?:[0-9a-f]{2})*(?:,(?:[0-9a-f]{2})*)*)$/);
      assert.match(fields[2], /^(?:-|[0-9a-f]{16})$/);
      counts.routes += 1;
      continue;
    }
    // validate one existing slot input
    if (fields[0] === "S") {
      assert.equal(active, true);
      assert.equal(fields.length, 2);
      assert.match(fields[1], BINARY64);
      counts.slots += 1;
      continue;
    }
    // validate one cancellation input
    if (fields[0] === "C") {
      assert.equal(active, true);
      assert.equal(fields.length, 7);
      assert.match(fields[1], BINARY64);
      assert.match(fields[2], HEX);
      assert.match(fields[3], HEX);
      assert.match(fields[4], /^(?:-|(?:[0-9a-f]{2})*)$/);
      assert.match(fields[5], /^(?:-|(?:[0-9a-f]{2})*)$/);
      assert.match(fields[6], /^(?:-|nan|[0-9a-f]{16})$/);
      counts.cancellations += 1;
      continue;
    }
    // validate one actual helper action
    if (fields[0] === "A") {
      assert.equal(active, true);
      assert.equal(fields.length, 10);
      assert.match(fields[1], INTEGER);
      assert.match(fields[2], /^(?:registry|synthetic)$/);
      assert.match(fields[3], /^(?:[0-9]+|(?:[0-9a-f]{2})*)$/);
      assert.match(fields[4], /^(?:-|(?:[0-9a-f]{2})*)$/);
      assert.match(fields[5], /^(?:-|(?:[0-9a-f]{2})*)$/);
      assert.match(fields[6], BINARY64);
      assert.match(fields[7], HEX);
      assert.match(fields[8], HEX);
      assert.match(fields[9], BINARY64);
      counts.actions += 1;
      continue;
    }
    // validate one retained output slot
    if (fields[0] === "R") {
      assert.equal(active, true);
      assert.equal(fields.length, 9);
      assert.match(fields[1], /^(?:existing|synthetic)$/);
      assert.match(fields[2], INTEGER);
      assert.match(fields[3], /^(?:-|0|[1-9][0-9]*)$/);
      assert.match(fields[4], /^(?:-|[0-9a-f]{16})$/);
      assert.match(fields[5], /^(?:-|0|1)$/);
      assert.match(fields[6], /^(?:-|(?:[0-9a-f]{2})*)$/);
      assert.match(fields[7], /^(?:-|nan|[0-9a-f]{16})$/);
      assert.match(fields[8], /^(?:-|(?:[0-9a-f]{2})*)$/);
      counts.results += 1;
      continue;
    }
    assert.equal(line, "Z");
    assert.equal(active, true);
    active = false;
  }
  assert.equal(active, false);
  assert.equal(counts.scenarios, scenarios.length);
  assert.equal(Buffer.byteLength(transcript) <= MAX_TRANSCRIPT_BYTES, true);
  return Object.freeze({ ...counts, rows: lines.length });
}

// execute every scenario through one freshly compiled exact source runtime
function executeAll(document, scenarios) {
  const runtime = compileMerge(document);
  return scenarios.flatMap((testCase) => executeScenario(runtime, testCase));
}

// publish one deterministic source-pinned node transcript
function main() {
  assert.equal(process.execPath, NODE);
  assert.deepEqual(process.argv, [NODE, ORACLE]);
  assert.equal(process.version, NODE_VERSION);
  assert.equal(process.env.TZ, "UTC");
  pinnedFile(NODE, NODE_HASH);
  const document = sourceFile(SCHEDULE_SOURCE, SCHEDULE_SOURCE_HASH);
  const scenarios = buildScenarios();
  const transcript = `${executeAll(document, scenarios).join("\n")}\n`;
  const repeated = `${executeAll(document, buildScenarios()).join("\n")}\n`;
  assert.equal(repeated, transcript);
  const counts = validateTranscript(transcript, scenarios);
  assert.deepEqual(counts, {
    actions: 16,
    cancellations: 16,
    results: 17,
    routes: 8,
    rows: 79,
    scenarios: 5,
    slots: 4,
    vessels: 8
  });
  process.stdout.write(transcript);
}

main();
