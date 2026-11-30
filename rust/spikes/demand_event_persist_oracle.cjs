"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const vm = require("node:vm");

const esbuild = require("esbuild");
const {
  DataTypes,
  Model,
  QueryTypes,
  Sequelize
} = require("sequelize");

const NODE = "/witness/node";
const MODEL = path.resolve("server/models/DemandEvent.ts");
const PERSIST = path.resolve("server/lib/demandEvents/persistDemandEvents.ts");
const BASE_MS = 1_700_000_000_000;
const EVENT_FIELDS = [
  "endsAt",
  "eventType",
  "location",
  "pressure",
  "source",
  "sourceId",
  "startsAt",
  "title"
];
const TEXT_FIELDS = new Set(["location", "source", "sourceId", "title"]);
const DEPENDENCY_GRAPH_COUNT = 343;
const DEPENDENCY_GRAPH_HASH = "e8bf886b7efbb502f46c9e2c8363293e76424c20cd9ec56da8f8107dae7ba1d8";
const SOURCE_HASHES = new Map([
  [MODEL, "c1a54a7df616adaa9229264d722eea7969bddd1baf14428c474955c0f77ba798"],
  [PERSIST, "d62169a112f59f3ce70eda3b09c25f1c0c9bbe71d7433c50294b25c696e610ff"],
  [path.resolve("node_modules/sequelize/package.json"), "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf"],
  [path.resolve("node_modules/sequelize/lib/model.js"), "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a"],
  [path.resolve("node_modules/sequelize/lib/dialects/abstract/query-interface.js"), "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c"],
  [path.resolve("node_modules/sequelize/lib/dialects/postgres/query-generator.js"), "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58"],
  [path.resolve("node_modules/sequelize/lib/data-types.js"), "1ecf104bcffc4e9b4e8579f885c5144e3191505fec88010aad6d00b1d18bcc6e"],
  [path.resolve("node_modules/sequelize/lib/utils.js"), "0079dfc96818efa18ac346b7909b65f41a8f17bd259a558f78acf389ae8ec4ab"],
  [path.resolve("node_modules/esbuild/package.json"), "9d0bc453f4e791553c4cc2298ba023b409241fd9801e494741666eb0f6051490"],
  [path.resolve("node_modules/@esbuild/linux-x64/bin/esbuild"), "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100"]
]);

class SyntheticDatabaseError extends Error {
  // retain the synthetic database failure stage and sqlstate
  constructor(stage, sqlState) {
    super(`synthetic ${stage} failure: ${sqlState}`);
    this.name = "SyntheticDatabaseError";
    this.stage = stage;
    this.sqlState = sqlState;
    this.original = { code: sqlState };
  }
}

// build one complete event without hiding omitted fields
function event(overrides = {}) {
  return {
    endsAt: 1_700_010_800,
    eventType: "sports",
    location: "seattle-stadium",
    pressure: 0.1,
    source: "fixture-source",
    sourceId: "fixture-1",
    startsAt: 1_699_996_400,
    title: "Fixture event",
    ...overrides
  };
}

const insertSports = event({
  location: "T-Mobile Park",
  source: "mlb's api",
  sourceId: "mlb-101",
  title: "Portland Pickles at Seattle Mariners — opening night"
});
const noOp = event({
  endsAt: 1_704_010_800,
  eventType: "school-break",
  location: "statewide",
  pressure: 0.08,
  source: "ospi-school-breaks",
  sourceId: "ospi-2024-winter",
  startsAt: 1_703_405_600,
  title: "Winter break"
});
const updateBefore = event({
  endsAt: 1_710_000_000,
  eventType: "school-break",
  location: "statewide-old",
  pressure: 0.05,
  source: "calendar",
  sourceId: "mutable-1",
  startsAt: 1_709_000_000,
  title: "Old title"
});
const updateAfter = event({
  endsAt: 1_710_086_400,
  eventType: "summer-weekend",
  location: "statewide-new",
  pressure: 0.2,
  source: "calendar",
  sourceId: "mutable-1",
  startsAt: 1_709_086_400,
  title: "New title"
});
const duplicateFirst = event({
  source: "espn-site-api",
  sourceId: "nfl-22",
  title: "First published title"
});
const duplicateSecond = event({
  source: "espn-site-api",
  sourceId: "nfl-22",
  title: "Corrected published title"
});
const nonFinite = event({
  endsAt: Number.POSITIVE_INFINITY,
  eventType: "summer-weekend",
  pressure: Number.NaN,
  source: "numeric-fixture",
  sourceId: "nonfinite",
  startsAt: Number.NEGATIVE_INFINITY,
  title: "Nonfinite values reach the adapter"
});
const fractional = event({
  endsAt: 1_700_010_800.75,
  pressure: 0.125,
  source: "numeric-fixture",
  sourceId: "fractional",
  startsAt: 1_699_996_400.25,
  title: "Fractional integer columns"
});
const specialNoOp = event({
  endsAt: 1_700_010_800,
  pressure: Number.NaN,
  source: "numeric-fixture",
  sourceId: "special-noop",
  startsAt: -0,
  title: "NaN and negative zero remain unchanged"
});
const specialNoOpStored = { ...specialNoOp, startsAt: 0 };
const stopSecond = event({ source: "never", sourceId: "reached" });

const CASES = [
  {
    events: [],
    name: "empty",
    replies: []
  },
  {
    events: [insertSports],
    name: "insert_all_fields",
    replies: [
      { kind: "select", row: null },
      { affected: 1, id: 101, kind: "insert" }
    ]
  },
  {
    events: [noOp],
    name: "existing_noop",
    replies: [{ id: 201, kind: "select", row: noOp }]
  },
  {
    events: [updateAfter],
    name: "update_all_mutable_fields",
    replies: [
      { id: 301, kind: "select", row: updateBefore },
      { affected: 1, kind: "update" }
    ]
  },
  {
    events: [duplicateFirst, duplicateSecond],
    name: "duplicate_is_sequential",
    replies: [
      { kind: "select", row: null },
      { affected: 1, id: 401, kind: "insert" },
      { id: 401, kind: "select", row: duplicateFirst },
      { affected: 1, kind: "update" }
    ]
  },
  {
    error: { sqlState: "22P02", stage: "insert" },
    events: [fractional],
    name: "fractional_integer_insert_failure",
    replies: [
      { kind: "select", row: null },
      { kind: "insert", sqlState: "22P02" }
    ]
  },
  {
    events: [specialNoOp],
    name: "nan_and_negative_zero_existing_noop",
    replies: [{ id: 502, kind: "select", row: specialNoOpStored }]
  },
  {
    error: { sqlState: "22P02", stage: "insert" },
    events: [nonFinite, stopSecond],
    name: "nonfinite_insert_failure_stops",
    replies: [
      { kind: "select", row: null },
      { kind: "insert", sqlState: "22P02" }
    ]
  },
  {
    error: { sqlState: "08006", stage: "select" },
    events: [event({ source: "broken-read", sourceId: "1" }), stopSecond],
    name: "select_failure_stops",
    replies: [{ kind: "select", sqlState: "08006" }]
  },
  {
    error: { sqlState: "40001", stage: "update" },
    events: [duplicateSecond, stopSecond],
    name: "update_failure_stops",
    replies: [
      { id: 601, kind: "select", row: duplicateFirst },
      { kind: "update", sqlState: "40001" }
    ]
  },
  {
    events: [updateAfter],
    name: "zero_row_update_is_not_an_optimistic_lock_error",
    replies: [
      { id: 701, kind: "select", row: updateBefore },
      { affected: 0, kind: "update" }
    ]
  }
];

// encode one fixture string without delimiter ambiguity
function hex(value) {
  assert.equal(typeof value, "string");
  return Buffer.from(value, "utf8").toString("hex");
}

// normalize every javascript number used by the transcript
function numberText(value) {
  assert.equal(typeof value, "number");
  // retain nan distinctly
  if (Number.isNaN(value)) {
    return "nan";
  }
  // retain both infinities distinctly
  if (value === Number.POSITIVE_INFINITY) {
    return "inf";
  }
  // retain negative infinity distinctly
  if (value === Number.NEGATIVE_INFINITY) {
    return "-inf";
  }
  // retain negative zero distinctly
  if (Object.is(value, -0)) {
    return "-0";
  }
  return String(value);
}

// normalize a dialect-bound numeric value back to its javascript meaning
function boundNumber(value) {
  // accept unchanged numeric binds
  if (typeof value === "number") {
    return value;
  }
  assert.equal(typeof value, "string");
  // decode postgres float spellings
  switch (value) {
    case "NaN":
      return Number.NaN;
    case "Infinity":
      return Number.POSITIVE_INFINITY;
    case "-Infinity":
      return Number.NEGATIVE_INFINITY;
    default:
      return Number(value);
  }
}

// decode the exact timestamp spelling emitted to the postgres adapter
function dateBindMs(value) {
  assert.equal(typeof value, "string");
  assert.match(value, /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}\.\d{3} \+00:00$/);
  const parsed = Date.parse(value);
  assert.equal(Number.isSafeInteger(parsed), true);
  return parsed;
}

// compare numeric values including nan and signed zero
function assertSameNumber(actual, expected) {
  assert.equal(numberText(actual), numberText(expected));
}

// encode all eight event fields in canonical model order
function eventFields(value, changed = null) {
  return EVENT_FIELDS.map((field) => {
    // hide fields absent from an update statement
    if (changed !== null && !changed.has(field)) {
      return "_";
    }
    // encode unambiguous utf8 text
    if (TEXT_FIELDS.has(field)) {
      return hex(value[field]);
    }
    // leave the closed event union human-readable
    if (field === "eventType") {
      return value[field];
    }
    return numberText(value[field]);
  });
}

// emit one strict tab-separated protocol record
function emit(...fields) {
  process.stdout.write(`${fields.join("\t")}\n`);
}

// assert one pinned source file before it can affect the witness
function pinnedBytes(file) {
  const bytes = fs.readFileSync(file);
  assert.equal(
    createHash("sha256").update(bytes).digest("hex"),
    SOURCE_HASHES.get(file),
    file
  );
  return bytes;
}

// compile one actual typescript module with the development server settings
function compileTypeScript(file) {
  const output = esbuild.transformSync(pinnedBytes(file), {
    format: "cjs",
    loader: "ts",
    sourcemap: false,
    sourcefile: file,
    target: "es2020",
    tsconfigRaw: {
      compilerOptions: { useDefineForClassFields: false }
    }
  });
  return output.code;
}

// evaluate one compiled module with only its declared imports
function loadCompiled(file, controlledRequire) {
  const moduleRecord = { exports: {} };
  const wrapper = vm.runInThisContext(
    `(function (exports, require, module) {\n${compileTypeScript(file)}\n})`,
    { filename: `${file}.compiled.cjs`, timeout: 1_000 }
  );
  wrapper(moduleRecord.exports, controlledRequire, moduleRecord);
  return moduleRecord.exports;
}

pinnedBytes(path.resolve("node_modules/esbuild/package.json"));
pinnedBytes(path.resolve("node_modules/@esbuild/linux-x64/bin/esbuild"));

const sequelize = new Sequelize("postgres://unused:unused@127.0.0.1:9/unused", {
  dialect: "postgres",
  logging: false
});

// expose only the two imports used by the model
function requireModel(identifier) {
  // map a model import to the pinned installed dependency
  switch (identifier) {
    case "sequelize":
      return { DataTypes, Model };
    case "~/lib/db":
      return { db: sequelize };
    default:
      throw new Error(`unexpected model import: ${identifier}`);
  }
}

const modelModule = loadCompiled(MODEL, requireModel);
assert.deepEqual(Object.keys(modelModule), ["DemandEvent"]);
const { DemandEvent } = modelModule;

// expose only the model used by the persistence function
function requirePersist(identifier) {
  assert.equal(identifier, "~/models/DemandEvent");
  return { DemandEvent };
}

const persistModule = loadCompiled(PERSIST, requirePersist);
assert.deepEqual(Object.keys(persistModule), ["persistDemandEvents"]);
const { persistDemandEvents } = persistModule;

let active = null;

// require one matching scripted adapter reply
function nextReply(kind) {
  assert.notEqual(active, null);
  const reply = active.fixture.replies[active.replyIndex];
  assert.notEqual(reply, undefined, `${active.fixture.name}: unexpected ${kind}`);
  assert.equal(reply.kind, kind, `${active.fixture.name}: adapter order`);
  active.replyIndex += 1;
  return reply;
}

// verify and expose one actual generated select boundary
function selectBoundary(sql) {
  const value = active.fixture.events[active.eventIndex];
  assert.notEqual(value, undefined, `${active.fixture.name}: extra select`);
  active.eventIndex += 1;
  assert.equal(typeof sql, "string");
  const where = `WHERE "DemandEvent"."source" = ${sequelize.escape(value.source)} AND "DemandEvent"."sourceId" = ${sequelize.escape(value.sourceId)} LIMIT 1;`;
  assert.equal(sql.endsWith(where), true, sql);
  emit("select", hex(value.source), hex(value.sourceId));
  const reply = nextReply("select");
  // terminate at the scripted read failure
  if (reply.sqlState !== undefined) {
    assert.match(reply.sqlState, /^[0-9A-Z]{5}$/);
    emit("fail", reply.sqlState);
    throw new SyntheticDatabaseError("select", reply.sqlState);
  }
  // expose an independent empty read
  if (reply.row === null) {
    emit("none");
    active.currentEvent = value;
    return null;
  }
  assert.equal(Number.isSafeInteger(reply.id) && reply.id > 0, true);
  assert.deepEqual(Object.keys(reply.row), EVENT_FIELDS);
  emit("found", reply.id, ...eventFields(reply.row));
  active.currentEvent = value;
  return DemandEvent.build(
    {
      id: reply.id,
      ...reply.row,
      createdAt: new active.RealDate(BASE_MS - 10_000),
      updatedAt: new active.RealDate(BASE_MS - 5_000)
    },
    { isNewRecord: false, raw: true }
  );
}

// decode one actual insert bind vector in model field order
function insertBoundary(sql, options) {
  assert.equal(typeof sql, "object");
  const columns = ["id", ...EVENT_FIELDS, "createdAt", "updatedAt"];
  const quoted = columns.map((field) => `"${field}"`).join(",");
  const values = ["DEFAULT", ...Array.from({ length: 10 }, (_, index) => `$${index + 1}`)].join(",");
  assert.equal(
    sql.query,
    `INSERT INTO "DemandEvents" (${quoted}) VALUES (${values}) RETURNING ${quoted};`
  );
  assert.equal(sql.bind.length, 10);
  assert.deepEqual(
    options.fields,
    ["id", ...EVENT_FIELDS, "createdAt", "updatedAt"]
  );
  const bound = {
    endsAt: boundNumber(sql.bind[0]),
    eventType: sql.bind[1],
    location: sql.bind[2],
    pressure: boundNumber(sql.bind[3]),
    source: sql.bind[4],
    sourceId: sql.bind[5],
    startsAt: boundNumber(sql.bind[6]),
    title: sql.bind[7]
  };
  assert.equal(options.instance, active.instance);
  assert.equal(options.instance.dataValues.createdAt.getTime(), active.clockMs);
  assert.equal(options.instance.dataValues.updatedAt.getTime(), active.clockMs);
  assert.equal(dateBindMs(sql.bind[8]), active.clockMs);
  assert.equal(dateBindMs(sql.bind[9]), active.clockMs);
  assert.equal(sql.bind[8], sql.bind[9]);
  assert.deepEqual(EVENT_FIELDS.filter((field) => !TEXT_FIELDS.has(field) && field !== "eventType"), ["endsAt", "pressure", "startsAt"]);
  // compare each actual bound event field to the input
  for (const field of EVENT_FIELDS) {
    // compare numeric semantics including nan
    if (!TEXT_FIELDS.has(field) && field !== "eventType") {
      assertSameNumber(bound[field], active.currentEvent[field]);
    } else {
      assert.equal(bound[field], active.currentEvent[field]);
    }
  }
  emit("insert", active.clockMs, ...eventFields(bound));
  const reply = nextReply("insert");
  active.clockMs += 1_000;
  // terminate at the scripted insert failure
  if (reply.sqlState !== undefined) {
    assert.match(reply.sqlState, /^[0-9A-Z]{5}$/);
    emit("fail", reply.sqlState);
    throw new SyntheticDatabaseError("insert", reply.sqlState);
  }
  assert.equal(Number.isSafeInteger(reply.id) && reply.id > 0, true);
  assert.equal(Number.isSafeInteger(reply.affected) && reply.affected >= 0, true);
  options.instance.setDataValue("id", reply.id);
  emit("ok", reply.affected);
  return [options.instance, reply.affected];
}

// decode one actual update bind vector and changed-field mask
function updateBoundary(sql, options) {
  assert.equal(typeof sql, "object");
  assert.equal(options.instance, active.instance);
  const changed = new Set(options.fields);
  assert.equal(changed.delete("updatedAt"), true);
  assert.equal(changed.has("createdAt"), false);
  assert.equal(changed.has("source"), false);
  assert.equal(changed.has("sourceId"), false);
  assert.equal(changed.size > 0, true);
  assert.equal(sql.bind.length, changed.size + 2);
  const assignments = options.fields
    .map((field, index) => `"${field}"=$${index + 1}`)
    .join(",");
  assert.equal(
    sql.query,
    `UPDATE "DemandEvents" SET ${assignments} WHERE "id" = $${sql.bind.length}`
  );
  const bound = { ...active.currentEvent };
  // read actual binds in the emitted options field order
  for (const [index, field] of options.fields.entries()) {
    // updated time is verified separately
    if (field === "updatedAt") {
      continue;
    }
    bound[field] = TEXT_FIELDS.has(field) || field === "eventType"
      ? sql.bind[index]
      : boundNumber(sql.bind[index]);
  }
  assert.equal(options.instance.dataValues.updatedAt.getTime(), active.clockMs);
  assert.equal(options.instance.dataValues.createdAt.getTime(), BASE_MS - 10_000);
  const updatedIndex = options.fields.indexOf("updatedAt");
  assert.equal(updatedIndex, options.fields.length - 1);
  assert.equal(dateBindMs(sql.bind[updatedIndex]), active.clockMs);
  let mask = 0;
  // derive the mask only from actual sequelize write fields
  for (const [index, field] of EVENT_FIELDS.entries()) {
    // retain only changed fields
    if (changed.has(field)) {
      mask |= 1 << index;
    }
  }
  assert.equal(sql.bind.at(-1), options.instance.get("id"));
  emit(
    "update",
    options.instance.get("id"),
    active.clockMs,
    mask,
    ...eventFields(bound, changed)
  );
  const reply = nextReply("update");
  active.clockMs += 1_000;
  // terminate at the scripted update failure
  if (reply.sqlState !== undefined) {
    assert.match(reply.sqlState, /^[0-9A-Z]{5}$/);
    emit("fail", reply.sqlState);
    throw new SyntheticDatabaseError("update", reply.sqlState);
  }
  assert.equal(Number.isSafeInteger(reply.affected) && reply.affected >= 0, true);
  emit("ok", reply.affected);
  return [options.instance, reply.affected];
}

// intercept the final orm query boundary without opening a database connection
sequelize.query = async function queryBoundary(sql, options) {
  assert.notEqual(active, null);
  assert.equal(options.transaction, undefined);
  // dispatch only the three operations used by the actual function
  switch (options.type) {
    case QueryTypes.SELECT:
      return selectBoundary(sql);
    case QueryTypes.INSERT:
      active.instance = options.instance;
      return insertBoundary(sql, options);
    case QueryTypes.UPDATE:
      active.instance = options.instance;
      return updateBoundary(sql, options);
    default:
      throw new Error(`unexpected query type: ${options.type}`);
  }
};

// install a deterministic wall clock while retaining explicit date construction
function fixedDate(RealDate) {
  return class FixedDate extends RealDate {
    // substitute only zero-argument wall-clock reads
    constructor(...args) {
      // preserve explicit timestamps used for adapter rows
      if (args.length !== 0) {
        super(...args);
        return;
      }
      assert.notEqual(active, null);
      super(active.clockMs);
    }

    // expose the same deterministic wall clock through date.now
    static now() {
      assert.notEqual(active, null);
      return active.clockMs;
    }
  };
}

// execute one case through the actual typescript persistence function
async function runCase(fixture, caseIndex) {
  emit("case", fixture.name);
  // publish all inputs before any expected operation or adapter reply
  for (const value of fixture.events) {
    emit("event", ...eventFields(value));
  }
  const RealDate = global.Date;
  active = {
    clockMs: BASE_MS + caseIndex * 100_000,
    currentEvent: null,
    eventIndex: 0,
    fixture,
    instance: null,
    RealDate,
    replyIndex: 0
  };
  global.Date = fixedDate(RealDate);
  try {
    await persistDemandEvents(fixture.events);
    assert.equal(fixture.error, undefined, `${fixture.name}: missing error`);
    assert.equal(active.eventIndex, fixture.events.length);
    assert.equal(active.replyIndex, fixture.replies.length);
    emit("done");
  } catch (error) {
    assert.deepEqual(
      { sqlState: error.sqlState, stage: error.stage },
      fixture.error,
      error.stack
    );
    assert.equal(active.replyIndex, fixture.replies.length);
    emit("error", error.stage, error.sqlState);
  } finally {
    global.Date = RealDate;
    active = null;
  }
}

// hash the complete installed javascript dependency graph actually loaded
function dependencyGraphPin() {
  const nodeModules = `${path.resolve("node_modules")}${path.sep}`;
  const oracle = path.resolve(require.main.filename);
  const files = [];
  // admit only this oracle and installed dependency modules
  for (const file of Object.keys(require.cache)) {
    const absolute = path.resolve(file);
    // exclude the separately pinned oracle itself
    if (absolute === oracle) {
      continue;
    }
    assert.equal(
      absolute.startsWith(nodeModules),
      true,
      `unexpected loaded module: ${absolute}`
    );
    files.push(absolute);
  }
  files.sort((left, right) => left.localeCompare(right, "en"));
  const rows = files.map((file) => {
    const relative = path.relative(nodeModules, file).split(path.sep).join("/");
    const hash = createHash("sha256").update(fs.readFileSync(file)).digest("hex");
    return `${relative}\0${hash}\n`;
  });
  return {
    count: rows.length,
    hash: createHash("sha256").update(rows.join("")).digest("hex")
  };
}

// prove stable source identity and replay every bounded case
async function main() {
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(require("sequelize/package.json").version, "6.37.8");
  assert.equal(esbuild.version, "0.28.2");
  // pin every installed sequelize source that defines observed behavior
  for (const file of SOURCE_HASHES.keys()) {
    pinnedBytes(file);
  }
  // execute cases in fixed source order
  for (const [caseIndex, fixture] of CASES.entries()) {
    await runCase(fixture, caseIndex);
  }
  const graph = dependencyGraphPin();
  assert.equal(graph.count, DEPENDENCY_GRAPH_COUNT, JSON.stringify(graph));
  assert.equal(graph.hash, DEPENDENCY_GRAPH_HASH, JSON.stringify(graph));
}

// surface a deterministic fixture failure
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
