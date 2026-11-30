"use strict";

/* global Buffer, Response, process */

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
const NODE_HASH =
  "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const TIDE_SOURCE_HASH =
  "f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112";
const SCHEDULE_SOURCE_HASH =
  "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2";
const URL =
  "https://wsdot.com/ferries/schedule/AddCancelBySimpleRoute.aspx?routeid=8";
const INITIAL_NOW_MS = Date.parse("2025-01-15T20:00:00.000Z");
const MAX_TRANSCRIPT_BYTES = 4096;
const requireFromFixture = createRequire(ORACLE);
const openedWindows = [];

const packagePins = Object.freeze([
  Object.freeze({
    entry: `${MODULES}/typescript/lib/typescript.js`,
    entryHash:
      "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    name: "typescript",
    packageFile: `${MODULES}/typescript/package.json`,
    packageHash:
      "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    version: "6.0.3"
  }),
  Object.freeze({
    entry: `${MODULES}/jsdom/lib/api.js`,
    entryHash:
      "bcf577e0fe48db5b9b6a917228f8be8e62d83696b87eb6711d705d28772adba7",
    name: "jsdom",
    packageFile: `${MODULES}/jsdom/package.json`,
    packageHash:
      "d05b7f08c60feb43d726447adf6f8eaec18913a8f0fe8cbd7e3af06f7c8510ba",
    version: "30.1.3"
  }),
  Object.freeze({
    entry: `${MODULES}/luxon/build/node/luxon.js`,
    entryHash:
      "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    name: "luxon",
    packageFile: `${MODULES}/luxon/package.json`,
    packageHash:
      "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    version: "3.7.2"
  })
]);

// hash one exact fixture before it can affect the witness
function pinnedFile(filename, expected) {
  const bytes = fs.readFileSync(filename);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected);
  return bytes;
}

// load one exact installed package after pinning its version and entry bytes
function pinnedPackage(pin) {
  const packageBytes = pinnedFile(pin.packageFile, pin.packageHash);
  assert.equal(JSON.parse(packageBytes.toString("utf8")).version, pin.version);
  pinnedFile(pin.entry, pin.entryHash);
  assert.equal(requireFromFixture.resolve(pin.name), pin.entry);
  return requireFromFixture(pin.name);
}

const ts = pinnedPackage(packagePins[0]);
const { JSDOM } = pinnedPackage(packagePins[1]);
const { DateTime, Settings } = pinnedPackage(packagePins[2]);

// retain every application-created fixture window for deterministic cleanup
class ObservedJSDOM extends JSDOM {
  // parse through the pinned implementation and retain the created window
  constructor(html) {
    super(html);
    openedWindows.push(this.window);
  }
}

// parse one pinned typescript file without evaluating its imports
function sourceFile(filename, expected) {
  const source = pinnedFile(filename, expected).toString("utf8");
  return ts.createSourceFile(filename, source, ts.ScriptTarget.Latest, true);
}

// select unique top-level declarations in reviewed dependency order
function declarationSlice(document, names) {
  const wanted = new Set(names);
  const blocks = new Map();
  // inspect every top-level statement once
  for (const statement of document.statements) {
    const declarations = ts.isVariableStatement(statement)
      ? statement.declarationList.declarations
      : [];
    const identifier = declarations.length === 1
      ? declarations[0].name
      : statement.name;
    // retain only one exact requested identifier
    if (identifier && ts.isIdentifier(identifier) && wanted.has(identifier.text)) {
      assert.equal(blocks.has(identifier.text), false, identifier.text);
      blocks.set(identifier.text, statement.getText(document));
    }
  }
  // preserve the explicit reviewed dependency order
  return names
    .map(
      // recover each declaration only after proving its presence
      (name) => {
        assert.equal(blocks.has(name), true, name);
        return blocks.get(name);
      }
    )
    .join("\n");
}

// transpile an exact declaration closure with real typescript emit semantics
function transpile(document, names, filename, publication) {
  const code = `${declarationSlice(document, names)}\n${publication}\n`;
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

// create one externally controlled promise for the shared-fetch boundary
function deferred() {
  let resolve;
  const promise = new Promise(
    // retain the sole success settlement boundary
    (accept) => {
      resolve = accept;
    }
  );
  return Object.freeze({ promise, resolve });
}

// construct the exact double-bom html response body
function fixtureBytes() {
  const markup = '<div class="leftnavbox"><h4>January 2025</h4><table><tr class="addcancelcontent"><td>01/15</td><td><span><div><div class="am">8:30</div><span>1</span></div></span><span><div><div class="am">9:30</div><span>1</span></div></span><span><div><div class="am">9:30</div><span>2</span></div></span></td><td><span><div><div class="am">10:30</div><span>3</span></div></span></td></tr></table></div>';
  const html = `\ufeff\ufeff<!doctype html><html><body>${markup}</body></html>`;
  const bytes = Buffer.from(html, "utf8");
  assert.equal(bytes.subarray(0, 6).toString("hex"), "efbbbfefbbbf");
  assert.equal(bytes.toString("utf8"), html);
  return bytes;
}

// instantiate the pinned tide closure with controlled time and transport
function tideRuntime(document, effects) {
  const names = [
    "API_TIDAL_CANCELLATIONS",
    "COUPEVILLE_TERMINAL_ID",
    "PORT_TOWNSEND_TERMINAL_ID",
    "PACIFIC_ZONE",
    "CACHE_TTL_MS",
    "TIDAL_ROUTE_KEYS",
    "cachedCancellations",
    "cachedAtMs",
    "inFlightFetch",
    "normalizeText",
    "parseVesselLegend",
    "parseCancellationDate",
    "parseCancellationTime",
    "parseCancellationCell",
    "parseTidalCancellations",
    "fetchTidalCancellations",
    "getTidalCancellationsForDate"
  ];
  const output = transpile(
    document,
    names,
    TIDE_SOURCE,
    "globalThis.__tide__ = { CACHE_TTL_MS, getTidalCancellationsForDate };"
  );
  const context = vm.createContext({
    Date: Object.freeze({
      // expose the mutable fixture clock through the source's exact boundary
      now: () => effects.nowMs
    }),
    DateTime,
    JSDOM: ObservedJSDOM,
    exports: {},
    fetch: effects.fetch,
    module: { exports: {} }
  }, {
    codeGeneration: { strings: false, wasm: false }
  });
  vm.runInContext(output, context, {
    filename: "/pinned/wsf-tide-flow.tide.js",
    timeout: 1000
  });
  assert.equal(typeof context.__tide__.getTidalCancellationsForDate, "function");
  assert.equal(context.__tide__.CACHE_TTL_MS, 3_600_000);
  return context.__tide__;
}

// instantiate the pinned schedule closure against inert model boundaries
function scheduleRuntime(document, tideLookup, fixture) {
  const names = [
    "getEstimatedScheduledArrivalTime",
    "buildCancelledCrossing",
    "getCancelledVesselFallback",
    "getCancellationVessel",
    "mergeTidalCancellations",
    "getBestEffortTidalCancellations",
    "refreshCachedTidalCancellations",
    "getWuid"
  ];
  const output = transpile(
    document,
    names,
    SCHEDULE_SOURCE,
    "globalThis.__schedule__ = { refreshCachedTidalCancellations };"
  );
  const context = vm.createContext({
    Crossing: fixture.Crossing,
    DateTime,
    Route: fixture.Route,
    Schedule: fixture.Schedule,
    Vessel: fixture.Vessel,
    exports: {},
    getTidalCancellationsForDate: tideLookup,
    logger: fixture.logger,
    module: { exports: {} },
    values: Object.values
  }, {
    codeGeneration: { strings: false, wasm: false }
  });
  vm.runInContext(output, context, {
    filename: "/pinned/wsf-tide-flow.schedule.js",
    timeout: 1000
  });
  assert.equal(
    typeof context.__schedule__.refreshCachedTidalCancellations,
    "function"
  );
  return context.__schedule__;
}

// expose only the model behavior needed by the composed refresh path
function modelFixture() {
  const initialTime = Date.parse("2025-01-15T16:30:00.000Z") / 1000;
  const state = { errors: [], saves: 0, updates: 0 };
  const slot = {
    allowsPassengers: false,
    allowsVehicles: false,
    arrivalTime: 1,
    crossing: Object.freeze({ sentinel: "before" }),
    hasPassed: false,
    mateId: "11",
    sentinel: "untouched",
    time: initialTime,
    vessel: Object.freeze({ id: "before" }),
    vesselPosition: 77,
    wuid: "original"
  };
  const schedule = {
    mateId: "11",
    slots: [slot],
    terminalId: "17",
    // count one source-requested persistence action
    save() {
      state.saves += 1;
    },
    // retain one source-requested slot replacement
    update(changes) {
      assert.deepEqual(Object.keys(changes), ["slots"]);
      state.updates += 1;
      this.slots = changes.slots;
    }
  };
  const key = "17:11:2025-01-15";
  const fixture = {
    Crossing: Object.freeze({
      // project the inert crossing model's input fields
      build(input) {
        return { ...input };
      }
    }),
    Route: Object.freeze({
      // return the only ordered route row
      getByTerminalId(terminalId) {
        assert.equal(terminalId, "17");
        return {
          first: Object.freeze({
            crossingTime: 30,
            terminalIds: Object.freeze(["17", "11"])
          })
        };
      }
    }),
    Schedule: Object.freeze({
      // spell the canonical fixture key fields
      generateKey(terminalId, mateId, date) {
        return `${terminalId}:${mateId}:${date}`;
      },
      // reject an accidental broad registry scan
      getByDate() {
        assert.fail("targeted refresh must not scan the schedule registry");
      },
      // resolve only the requested targeted schedule
      getByIndex(candidate) {
        assert.equal(candidate, key);
        return schedule;
      }
    }),
    Vessel: Object.freeze({
      // expose the intentionally empty vessel registry
      getAll() {
        return {};
      },
      // prove no cached vessel can satisfy a cancellation
      getByIndex() {
        return null;
      }
    }),
    logger: Object.freeze({
      // validate and retain the sole best-effort failure
      error(message, error) {
        assert.equal(
          message,
          "Tidal cancellation update failed: Tidal cancellation request failed: 503"
        );
        assert.equal(error.message, "Tidal cancellation request failed: 503");
        state.errors.push(message);
      }
    }),
    schedule,
    state
  };
  return fixture;
}

// spell one merged slot without projecting unrelated model details
function slotLine(slot) {
  const arrival = slot.arrivalTime === undefined ? "-" : slot.arrivalTime;
  const position = slot.vesselPosition === undefined ? "-" : slot.vesselPosition;
  return [
    "slot",
    slot.time,
    arrival,
    position,
    slot.wuid,
    slot.crossing.totalCapacity,
    slot.cancellationReason
  ].join("\t");
}

// validate the exact bounded ascii trace before publication
function validateTranscript(transcript) {
  assert.equal(Buffer.byteLength(transcript) <= MAX_TRANSCRIPT_BYTES, true);
  const bytes = Buffer.from(transcript, "ascii");
  // admit only tab, line-feed, and printable ascii bytes
  for (const byte of bytes) {
    assert.equal(byte === 9 || byte === 10 || (byte >= 32 && byte <= 126), true);
  }
  const expected = [
    "unsupported\t0\t0",
    "shared\t3\t1\t1",
    "applied\t1\t1\t1",
    "slot\t1736958600\t1\t77\toriginal\t0\ttidal",
    "slot\t1736962200\t1736964000\t1\tCCC-17-30\t0\ttidal",
    "wrong_date\t0\t1",
    "failed\t1\t1\t2\t1",
    ""
  ].join("\n");
  assert.equal(transcript, expected);
}

// execute the one composed cache-filter-refresh flow
async function execute() {
  const bytes = fixtureBytes();
  const gate = deferred();
  const effects = {
    fetches: 0,
    mode: "success",
    nowMs: INITIAL_NOW_MS,
    // provide the only synthetic transport boundary
    fetch(url, options) {
      assert.equal(url, URL);
      assert.deepEqual(Object.keys(options), ["headers"]);
      assert.deepEqual(Object.keys(options.headers), ["Accept"]);
      assert.equal(options.headers.Accept, "text/html");
      effects.fetches += 1;
      // delay the first response so both callers must share one in-flight fetch
      if (effects.mode === "success") {
        effects.mode = "cached";
        return gate.promise;
      }
      assert.equal(effects.mode, "failure");
      return Promise.resolve(new Response(null, { status: 503 }));
    }
  };
  // keep luxon's clock on the same fixture timeline as date.now
  Settings.now = () => effects.nowMs;
  const tideDocument = sourceFile(TIDE_SOURCE, TIDE_SOURCE_HASH);
  const scheduleDocument = sourceFile(SCHEDULE_SOURCE, SCHEDULE_SOURCE_HASH);
  const tide = tideRuntime(tideDocument, effects);
  const models = modelFixture();
  const schedule = scheduleRuntime(
    scheduleDocument,
    tide.getTidalCancellationsForDate,
    models
  );
  const rows = [];
  const unsupported = await tide.getTidalCancellationsForDate(
    "2025-01-15",
    "1",
    "2"
  );
  rows.push(`unsupported\t${unsupported.length}\t${effects.fetches}`);
  const leftPromise = tide.getTidalCancellationsForDate(
    "2025-01-15",
    "17",
    "11"
  );
  const rightPromise = tide.getTidalCancellationsForDate(
    "2025-01-15",
    "11",
    "17"
  );
  assert.equal(effects.fetches, 1);
  const response = new Response(bytes, {
    headers: { "Content-Type": "text/html; charset=utf-8" },
    status: 200
  });
  assert.equal(response instanceof Response, true);
  gate.resolve(response);
  const [left, right] = await Promise.all([leftPromise, rightPromise]);
  rows.push(`shared\t${left.length}\t${right.length}\t${effects.fetches}`);
  await schedule.refreshCachedTidalCancellations("2025-01-15", "17", "11");
  rows.push(
    `applied\t${models.state.updates}\t${models.state.saves}\t${effects.fetches}`
  );
  // emit the two merged slots after the targeted cached refresh
  for (const slot of models.schedule.slots) {
    rows.push(slotLine(slot));
  }
  const wrongDate = await tide.getTidalCancellationsForDate(
    "2025-01-16",
    "17",
    "11"
  );
  rows.push(`wrong_date\t${wrongDate.length}\t${effects.fetches}`);
  effects.nowMs += tide.CACHE_TTL_MS;
  effects.mode = "failure";
  await schedule.refreshCachedTidalCancellations("2025-01-15", "17", "11");
  rows.push(
    `failed\t${models.state.updates}\t${models.state.saves}\t${effects.fetches}\t${models.state.errors.length}`
  );
  assert.equal(models.schedule.slots[0].sentinel, "untouched");
  return `${rows.join("\n")}\n`;
}

// publish one deterministic trace from the pinned node process
async function main() {
  assert.equal(process.execPath, NODE);
  assert.deepEqual(process.argv, [NODE, ORACLE]);
  assert.equal(process.version, NODE_VERSION);
  assert.equal(process.env.TZ, "UTC");
  pinnedFile(NODE, NODE_HASH);
  const originalNow = Settings.now;
  const originalZone = Settings.defaultZone;
  let transcript;
  try {
    Settings.defaultZone = "utc";
    // freeze initialization before the composed fixture takes clock ownership
    Settings.now = () => INITIAL_NOW_MS;
    Settings.resetCaches();
    transcript = await execute();
  } finally {
    Settings.now = originalNow;
    Settings.defaultZone = originalZone;
    Settings.resetCaches();
    // close every application-created dom window
    for (const window of openedWindows) {
      window.close();
    }
  }
  assert.equal(openedWindows.length, 1);
  validateTranscript(transcript);
  process.stdout.write(transcript);
}

main().catch(
  // publish one ordinary process failure without altering stdout
  (error) => {
    process.stderr.write(`${error.stack ?? error}\n`);
    process.exitCode = 1;
  }
);
