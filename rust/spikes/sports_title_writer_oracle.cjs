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
  Sequelize,
  ValidationError
} = require("sequelize");
const { prepareValue } = require("pg/lib/utils");

const NODE = "/witness/node";
const MODEL = path.resolve("server/models/DemandEvent.ts");
const PERSIST = path.resolve("server/lib/demandEvents/persistDemandEvents.ts");
const BASE_MS = 1_700_000_000_000;
const DEPENDENCY_GRAPH_COUNT = 344;
const DEPENDENCY_GRAPH_HASH = "81c2d08b98efa8dde2114f1b680863d84a0ce1bd968cf4200c4ede8c3e1ab76f";
const SOURCE_HASHES = new Map([
  [NODE, "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd"],
  [MODEL, "c1a54a7df616adaa9229264d722eea7969bddd1baf14428c474955c0f77ba798"],
  [PERSIST, "d62169a112f59f3ce70eda3b09c25f1c0c9bbe71d7433c50294b25c696e610ff"],
  [path.resolve("node_modules/sequelize/package.json"), "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf"],
  [path.resolve("node_modules/sequelize/lib/model.js"), "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a"],
  [path.resolve("node_modules/sequelize/lib/dialects/abstract/query-interface.js"), "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c"],
  [path.resolve("node_modules/sequelize/lib/dialects/postgres/query-generator.js"), "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58"],
  [path.resolve("node_modules/sequelize/lib/data-types.js"), "1ecf104bcffc4e9b4e8579f885c5144e3191505fec88010aad6d00b1d18bcc6e"],
  [path.resolve("node_modules/sequelize/lib/utils.js"), "0079dfc96818efa18ac346b7909b65f41a8f17bd259a558f78acf389ae8ec4ab"],
  [path.resolve("node_modules/sequelize/lib/instance-validator.js"), "af26a8d03bfbc9daa2b65628efeff4cc617c546e12531c2522981951845c291c"],
  [path.resolve("node_modules/pg/package.json"), "b1e53333a3d0c2c47c49a5cb919d221135dc03145df740925b899bc2baacc435"],
  [path.resolve("node_modules/pg/lib/utils.js"), "0348fa1818f4490823187cafc3d31738de7fe3bd30dd0cd12711c272367b2d80"],
  [path.resolve("node_modules/esbuild/package.json"), "9d0bc453f4e791553c4cc2298ba023b409241fd9801e494741666eb0f6051490"],
  [path.resolve("node_modules/@esbuild/linux-x64/bin/esbuild"), "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100"]
]);

class SyntheticDatabaseError extends Error {
  // retain the injected read sqlstate
  constructor(sqlState) {
    super(`synthetic select failure: ${sqlState}`);
    this.name = "SyntheticDatabaseError";
    this.stage = "select";
    this.sqlState = sqlState;
    this.original = { code: sqlState };
  }
}

class ArrayTitleFixture extends Array {
  // construct a raw array rather than serialized text
  constructor() {
    super("stadium", "doubleheader");
  }
}

class ObjectTitleFixture {
  // construct a raw object rather than serialized text
  constructor() {
    this.kind = "stadium";
    this.round = 2;
  }
}

// build one complete sports event with fixed non-title fields
function event(sourceId, title) {
  return {
    endsAt: 1_700_010_800,
    eventType: "sports",
    location: "seattle-stadium",
    pressure: 0.1,
    source: "fixture-source",
    sourceId,
    startsAt: 1_699_996_400,
    title
  };
}

const CASES = [
  {
    events: [event("insert-number", 42)],
    name: "insert_number",
    replies: [{ kind: "none" }],
    selected: 1,
    writes: 1
  },
  {
    events: [event("insert-negative-zero", -0)],
    name: "insert_negative_zero",
    replies: [{ kind: "none" }],
    selected: 1,
    writes: 1
  },
  {
    events: [event("insert-true", true)],
    name: "insert_bool_true",
    replies: [{ kind: "none" }],
    selected: 1,
    writes: 1
  },
  {
    events: [event("insert-false", false)],
    name: "insert_bool_false",
    replies: [{ kind: "none" }],
    selected: 1,
    writes: 1
  },
  {
    events: [event("update-number", 42)],
    name: "update_number_over_matching_text",
    replies: [{ id: 201, kind: "found", storedTitle: "42" }],
    selected: 1,
    writes: 1
  },
  {
    events: [event("update-false", false)],
    name: "update_bool_over_matching_text",
    replies: [{ id: 202, kind: "found", storedTitle: "false" }],
    selected: 1,
    writes: 1
  },
  {
    events: [event("update-exponent", 1e21)],
    name: "update_exponent_over_matching_text",
    replies: [{ id: 203, kind: "found", storedTitle: "1e+21" }],
    selected: 1,
    writes: 1
  },
  {
    events: [event("text-noop", "42")],
    name: "coincident_text_is_noop",
    replies: [{ id: 204, kind: "found", storedTitle: "42" }],
    selected: 1,
    writes: 0
  },
  {
    events: [
      event("repeated", 42),
      event("repeated", "42")
    ],
    name: "repeated_identity_then_coincident_text",
    replies: [
      { kind: "none" },
      { id: 205, kind: "found", storedTitle: "42" }
    ],
    selected: 2,
    writes: 1
  },
  {
    events: [
      event("prior-write", 7),
      event("terminal-array", new ArrayTitleFixture()),
      event("never-read-after-array", "unreachable")
    ],
    invalid: { phase: "insert" },
    name: "prior_write_then_array_invalid_stops",
    replies: [
      { kind: "none" },
      { kind: "none" }
    ],
    selected: 2,
    writes: 1
  },
  {
    events: [
      event("terminal-object", new ObjectTitleFixture()),
      event("never-read-after-object", "unreachable")
    ],
    invalid: { phase: "update" },
    name: "object_update_invalid_stops",
    replies: [{ id: 301, kind: "found", storedTitle: "old title" }],
    selected: 1,
    writes: 0
  },
  {
    error: { sqlState: "08006" },
    events: [
      event("failed-array-lookup", new ArrayTitleFixture()),
      event("never-read-after-failure", "unreachable")
    ],
    name: "lookup_failure_precedes_array_validation",
    replies: [{ kind: "fail", sqlState: "08006" }],
    selected: 1,
    writes: 0
  }
];

// encode one string without delimiter ambiguity
function hex(value) {
  assert.equal(typeof value, "string");
  return Buffer.from(value, "utf8").toString("hex");
}

// classify one raw title value for the transcript
function titleType(value) {
  // distinguish raw arrays from ordinary objects
  if (Array.isArray(value)) {
    return "array";
  }
  // distinguish raw objects from scalar values
  if (value !== null && typeof value === "object") {
    return "object";
  }
  // retain the protocol spelling for strings
  if (typeof value === "string") {
    return "text";
  }
  // retain the protocol spelling for booleans
  if (typeof value === "boolean") {
    return "bool";
  }
  assert.equal(typeof value, "number");
  return "number";
}

// encode one title according to its declared wire kind
function titlePayload(value) {
  const kind = titleType(value);
  // hex-encode only text inputs
  if (kind === "text") {
    return hex(value);
  }
  // represent booleans without relying on english spellings
  if (kind === "bool") {
    return value ? "1" : "0";
  }
  // expose javascript's exact number-to-string result
  if (kind === "number") {
    return String(value);
  }
  return "-";
}

// classify one generated query bind without coercing it
function bindType(value) {
  // use the protocol's text spelling
  if (typeof value === "string") {
    return "text";
  }
  // use the protocol's boolean spelling
  if (typeof value === "boolean") {
    return "bool";
  }
  assert.equal(typeof value, "number");
  return "number";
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

// compile one actual typescript module with the server's settings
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
  // map the dependency import to pinned installed sequelize
  if (identifier === "sequelize") {
    return { DataTypes, Model };
  }
  // map the application import to the disconnected fixture instance
  if (identifier === "~/lib/db") {
    return { db: sequelize };
  }
  throw new Error(`unexpected model import: ${identifier}`);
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

// require one matching scripted select reply
function nextReply() {
  assert.notEqual(active, null);
  const reply = active.fixture.replies[active.replyIndex];
  assert.notEqual(reply, undefined, `${active.fixture.name}: unexpected select`);
  active.replyIndex += 1;
  return reply;
}

// build one stored row with only a varchar title difference
function storedEvent(input, storedTitle) {
  assert.equal(typeof storedTitle, "string");
  return {
    endsAt: input.endsAt,
    eventType: input.eventType,
    location: input.location,
    pressure: input.pressure,
    source: input.source,
    sourceId: input.sourceId,
    startsAt: input.startsAt,
    title: storedTitle
  };
}

// verify and expose one actual generated select boundary
function selectBoundary(sql) {
  const value = active.fixture.events[active.eventIndex];
  assert.notEqual(value, undefined, `${active.fixture.name}: extra select`);
  active.eventIndex += 1;
  assert.equal(typeof sql, "string");
  const where = `WHERE "DemandEvent"."source" = ${sequelize.escape(value.source)} AND "DemandEvent"."sourceId" = ${sequelize.escape(value.sourceId)} LIMIT 1;`;
  assert.equal(sql.endsWith(where), true, sql);
  emit("select", value.sourceId);
  const reply = nextReply();
  // let a lookup failure preempt all model validation
  if (reply.kind === "fail") {
    assert.match(reply.sqlState, /^[0-9A-Z]{5}$/);
    emit("fail", reply.sqlState);
    throw new SyntheticDatabaseError(reply.sqlState);
  }
  active.currentEvent = value;
  // expose an independent empty read
  if (reply.kind === "none") {
    active.expectedWrite = "insert";
    emit("none");
    return null;
  }
  assert.equal(reply.kind, "found");
  assert.equal(Number.isSafeInteger(reply.id) && reply.id > 0, true);
  const row = storedEvent(value, reply.storedTitle);
  active.expectedWrite = "update";
  active.storedTitle = reply.storedTitle;
  emit("found", reply.id, hex(reply.storedTitle));
  return DemandEvent.build(
    {
      id: reply.id,
      ...row,
      createdAt: new active.RealDate(BASE_MS - 10_000),
      updatedAt: new active.RealDate(BASE_MS - 5_000)
    },
    { isNewRecord: false, raw: true }
  );
}

// require one successful scalar write at the pg preparation boundary
function observeWrite(phase, primaryKey, rawTitle) {
  assert.equal(active.expectedWrite, phase);
  assert.equal(bindType(rawTitle), titleType(active.currentEvent.title));
  assert.equal(rawTitle, active.currentEvent.title);
  const preparedTitle = prepareValue(rawTitle);
  assert.equal(typeof preparedTitle, "string");
  // retain signed-zero identity until the driver conversion call
  if (Object.is(active.currentEvent.title, -0)) {
    assert.equal(Object.is(rawTitle, -0), true);
    assert.equal(preparedTitle, "0");
  }
  // emit the actual raw bind kind and driver's exact prepared text
  if (phase === "insert") {
    emit("insert", bindType(rawTitle), hex(preparedTitle));
  } else {
    assert.equal(preparedTitle, active.storedTitle);
    emit("update", primaryKey, bindType(rawTitle), hex(preparedTitle));
  }
  active.writes.push({ phase, preparedTitle, sourceId: active.currentEvent.sourceId });
  active.expectedWrite = null;
  emit("ok");
}

// decode one actual insert bind vector at the title position
function insertBoundary(sql, options) {
  assert.equal(typeof sql, "object");
  const fields = [
    "id",
    "endsAt",
    "eventType",
    "location",
    "pressure",
    "source",
    "sourceId",
    "startsAt",
    "title",
    "createdAt",
    "updatedAt"
  ];
  const quoted = fields.map((field) => `"${field}"`).join(",");
  const values = ["DEFAULT", ...Array.from({ length: 10 }, (_, index) => `$${index + 1}`)].join(",");
  assert.equal(
    sql.query,
    `INSERT INTO "DemandEvents" (${quoted}) VALUES (${values}) RETURNING ${quoted};`
  );
  assert.deepEqual(options.fields, fields);
  assert.equal(sql.bind.length, 10);
  assert.equal(sql.bind[0], active.currentEvent.endsAt);
  assert.equal(sql.bind[1], active.currentEvent.eventType);
  assert.equal(sql.bind[2], active.currentEvent.location);
  assert.equal(sql.bind[3], active.currentEvent.pressure);
  assert.equal(sql.bind[4], active.currentEvent.source);
  assert.equal(sql.bind[5], active.currentEvent.sourceId);
  assert.equal(sql.bind[6], active.currentEvent.startsAt);
  observeWrite("insert", null, sql.bind[7]);
  const id = 1_000 + active.writes.length;
  options.instance.setDataValue("id", id);
  return [options.instance, 1];
}

// decode one actual title-only update bind vector
function updateBoundary(sql, options) {
  assert.equal(typeof sql, "object");
  assert.equal(options.instance.changed("title"), true);
  assert.deepEqual(options.fields, ["title", "updatedAt"]);
  assert.equal(
    sql.query,
    'UPDATE "DemandEvents" SET "title"=$1,"updatedAt"=$2 WHERE "id" = $3'
  );
  assert.equal(sql.bind.length, 3);
  assert.equal(sql.bind[2], options.instance.get("id"));
  observeWrite("update", options.instance.get("id"), sql.bind[0]);
  return [options.instance, 1];
}

// intercept the final orm query boundary without opening a connection
sequelize.query = async function queryBoundary(sql, options) {
  assert.notEqual(active, null);
  assert.equal(options.transaction, undefined);
  // dispatch only reads and the two expected write forms
  switch (options.type) {
    case QueryTypes.SELECT:
      return selectBoundary(sql);
    case QueryTypes.INSERT:
      return insertBoundary(sql, options);
    case QueryTypes.UPDATE:
      return updateBoundary(sql, options);
    default:
      throw new Error(`unexpected query type: ${options.type}`);
  }
};

// install a deterministic wall clock for orm timestamps
function fixedDate(RealDate) {
  return class FixedDate extends RealDate {
    // replace only zero-argument wall-clock reads
    constructor(...args) {
      // preserve explicit timestamps used by stored rows
      if (args.length !== 0) {
        super(...args);
        return;
      }
      assert.notEqual(active, null);
      super(active.clockMs);
    }

    // expose the same clock through date.now
    static now() {
      assert.notEqual(active, null);
      return active.clockMs;
    }
  };
}

// verify the exact sequelize validation failure surface
function assertValidationError(error, phase) {
  assert.equal(error instanceof ValidationError, true, error.stack);
  assert.equal(error.name, "SequelizeValidationError");
  assert.equal(error.message, "string violation: title cannot be an array or an object");
  assert.equal(error.errors.length, 1);
  assert.equal(error.errors[0].path, "title");
  assert.equal(error.errors[0].validatorKey, "not_a_string");
  assert.equal(active.expectedWrite, phase);
}

// execute one fixture through the actual typescript writer
async function runCase(fixture, caseIndex) {
  emit("case", fixture.name);
  // publish every input before any observed orm action
  for (const value of fixture.events) {
    assert.match(value.sourceId, /^[\x21-\x7e]+$/);
    emit("in", value.sourceId, titleType(value.title), titlePayload(value.title));
  }
  const RealDate = global.Date;
  active = {
    clockMs: BASE_MS + caseIndex * 100_000,
    currentEvent: null,
    eventIndex: 0,
    expectedWrite: null,
    fixture,
    RealDate,
    replyIndex: 0,
    storedTitle: null,
    writes: []
  };
  global.Date = fixedDate(RealDate);
  try {
    await persistDemandEvents(fixture.events);
    assert.equal(fixture.error, undefined, `${fixture.name}: missing error`);
    assert.equal(fixture.invalid, undefined, `${fixture.name}: missing validation error`);
    assert.equal(active.eventIndex, fixture.selected);
    assert.equal(active.replyIndex, fixture.replies.length);
    assert.equal(active.writes.length, fixture.writes);
    emit("done");
  } catch (error) {
    // retain invalid input separately from database lookup failure
    if (fixture.invalid !== undefined) {
      assertValidationError(error, fixture.invalid.phase);
      assert.equal(active.eventIndex, fixture.selected);
      assert.equal(active.replyIndex, fixture.replies.length);
      assert.equal(active.writes.length, fixture.writes);
      emit("invalid", fixture.invalid.phase, hex(String(error)));
      return;
    }
    assert.notEqual(fixture.error, undefined, error.stack);
    assert.deepEqual(
      { sqlState: error.sqlState, stage: error.stage },
      { sqlState: fixture.error.sqlState, stage: "select" },
      error.stack
    );
    assert.equal(active.eventIndex, fixture.selected);
    assert.equal(active.replyIndex, fixture.replies.length);
    assert.equal(active.writes.length, fixture.writes);
    emit("error", "select", error.sqlState);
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
  assert.equal(process.cwd(), "/fixture");
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(require("sequelize/package.json").version, "6.37.8");
  assert.equal(require("pg/package.json").version, "8.23.1");
  assert.equal(esbuild.version, "0.28.2");
  assert.equal(fs.statSync(NODE).mode & 0o111, 0o111);
  // pin every exact source that defines observed behavior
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

// surface one deterministic witness failure
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
