"use strict";

/* global Buffer, URLSearchParams, __filename, process, setImmediate */

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const esbuild = require("esbuild");
const { DateTime } = require("luxon");

const NODE = "/witness/node";
const SOURCE = path.resolve("server/lib/demandEvents/updateMajorSportsEvents.ts");
const SOURCE_HASH = "c1c6b6f303ae730ca10fe6287a0943e1ba6ff900d6e0d171538798dbc6dc14c7";
const GRAPH_COUNT = 3;
const GRAPH_HASH = "55951b2839df0f5519f5fdf28c74cb181b55350847bfcf4b5ba41dc4a161c7ed";
const BASE_MS = 1_800_000_000_000;
const ACCEPT = "application/json";
const TEAMS = Object.freeze([
  Object.freeze({ code: "nfl", name: "Seattle Seahawks", slug: "football/nfl", team: "sea" }),
  Object.freeze({ code: "nhl", name: "Seattle Kraken", slug: "hockey/nhl", team: "sea" }),
  Object.freeze({ code: "mls", name: "Seattle Sounders", slug: "soccer/usa.1", team: "9726" }),
  Object.freeze({ code: "wnba", name: "Seattle Storm", slug: "basketball/wnba", team: "sea" })
]);
const PINS = new Map([
  [path.resolve("node_modules/luxon/package.json"), "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f"],
  [path.resolve("node_modules/luxon/build/node/luxon.js"), "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca"],
  [path.resolve("node_modules/esbuild/package.json"), "9d0bc453f4e791553c4cc2298ba023b409241fd9801e494741666eb0f6051490"],
  [path.resolve("node_modules/@esbuild/linux-x64/bin/esbuild"), "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100"]
]);

// encode arbitrary fixture text without a delimiter ambiguity
function hex(value) {
  return Buffer.from(value, "utf8").toString("hex");
}

// retain javascript numeric edge spellings
function number(value) {
  // distinguish nan from every ordinary number
  if (Number.isNaN(value)) {
    return "nan";
  }
  // distinguish positive infinity
  if (value === Number.POSITIVE_INFINITY) {
    return "inf";
  }
  // distinguish negative infinity
  if (value === Number.NEGATIVE_INFINITY) {
    return "-inf";
  }
  // preserve negative zero
  if (Object.is(value, -0)) {
    return "-0";
  }
  return String(value);
}

// emit one bounded tab-separated witness record
function emit(...fields) {
  process.stdout.write(fields.join("\t") + "\n");
}

// hash one dependency before it can affect the witness
function pinned(file, expected) {
  const bytes = fs.readFileSync(file);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, file);
  return bytes;
}

// create a declared MLB adapter record
function mlb(homeId, gamePk, start, away) {
  return Object.freeze({ away, gamePk, homeId, start, type: "mlb" });
}

// create a declared ESPN adapter record
function espn(id, start, home, name) {
  return Object.freeze({ home, id, name, start, type: "espn" });
}

// create an ESPN traversal failure after the declared prefix
function partial(cause) {
  return Object.freeze({ cause, type: "partial" });
}

// create one successful synthetic response
function response(records = [], status = 200) {
  return Object.freeze({ records: Object.freeze(records), status, type: "response" });
}

// create a settlement that rejects before a response
function rejected(cause) {
  return Object.freeze({ cause, type: "rejected" });
}

// create an exact endpoint with a retained fixed offset
function endpoint(iso) {
  const value = DateTime.fromISO(iso, { setZone: true });
  assert.equal(value.isValid, true);
  return value;
}

const COMPLEX_FROM = endpoint("2025-12-31T20:00:00-08:00");
const COMPLEX_TO = endpoint("2026-01-02T20:00:00-08:00");
const SAME_FROM = endpoint("2026-06-01T00:00:00-07:00");
const SAME_TO = endpoint("2026-06-30T23:59:59-07:00");

const COMPLEX = Object.freeze({
  from: COMPLEX_FROM,
  name: "complex_two_year_concurrency",
  persist: Object.freeze({ type: "ok" }),
  replies: Object.freeze({
    mlb: response([
      mlb(136, 1001, "2026-01-01T12:00:00.125Z", "Portland Pickles"),
      mlb(999, 1002, "2026-01-01T13:00:00Z", "Away-only Club"),
      mlb(136, 1003, "2030-03-04T05:06:07Z", "Outside Range"),
      mlb(136, 1004, "not-iso", "Invalid Date Club")
    ]),
    "nfl:2025": response([
      espn("nfl-from", "2026-01-01T04:00:00Z", true, undefined),
      espn("nfl-away", "2026-01-01T05:00:00Z", false, "Away"),
      espn(undefined, "2026-01-01T06:00:00Z", true, "Missing id"),
      espn("missing-date", undefined, true, "Missing date")
    ]),
    "nfl:2026": response([
      espn("nfl-to", "2026-01-03T04:00:00Z", true, "Inclusive end"),
      espn("nfl-after", "2026-01-03T04:00:00.001Z", true, "After end"),
      espn("nfl-invalid", "not-iso", true, "Invalid instant")
    ]),
    "nhl:2025": response([], 503),
    "nhl:2026": response([espn("nhl-home", "2026-01-02T03:00:00Z", true, null)]),
    "mls:2025": response([
      espn("mls-prefix", "2026-01-01T08:00:00Z", true, "Prefix survives"),
      partial("TypeError: event.competitions?.some is not a function")
    ]),
    "mls:2026": response([espn("mls-home", "2026-01-02T08:00:00Z", true, "Sounders home")]),
    "wnba:2025": response([]),
    "wnba:2026": response([
      espn("wnba-empty", "2026-01-02T10:00:00Z", true, ""),
      espn("wnba-fallback", "2026-01-02T11:00:00Z", true, null),
      espn("wnba-no-home", "2026-01-02T12:00:00Z", null, "No competition")
    ])
  }),
  settlements: Object.freeze([
    "mlb",
    "nhl:2025",
    "wnba:2025",
    "mls:2025",
    "nfl:2025",
    "nhl:2026",
    "wnba:2026",
    "nfl:2026",
    "mls:2026"
  ]),
  to: COMPLEX_TO
});

const SAME_YEAR = Object.freeze({
  from: SAME_FROM,
  name: "same_year_deduplicates_requests",
  persist: Object.freeze({ type: "ok" }),
  replies: Object.freeze({
    mlb: response([]),
    "nfl:2026": response([]),
    "nhl:2026": response([]),
    "mls:2026": response([]),
    "wnba:2026": response([])
  }),
  settlements: Object.freeze(["mlb", "mls:2026", "nfl:2026", "wnba:2026", "nhl:2026"]),
  to: SAME_TO
});

const MLB_FAIL = Object.freeze({
  from: SAME_FROM,
  name: "mlb_failure_is_terminal",
  persist: Object.freeze({ type: "ok" }),
  replies: Object.freeze({ mlb: response([], 429) }),
  settlements: Object.freeze(["mlb"]),
  to: SAME_TO
});

const PERSIST_FAIL = Object.freeze({
  from: SAME_FROM,
  name: "persistence_failure_is_terminal",
  persist: Object.freeze({ cause: "synthetic persistence failure", type: "fail" }),
  replies: SAME_YEAR.replies,
  settlements: SAME_YEAR.settlements,
  to: SAME_TO
});

const TRANSPORT_FAIL = Object.freeze({
  from: SAME_FROM,
  name: "espn_transport_failure_warns_and_continues",
  persist: Object.freeze({ type: "ok" }),
  replies: Object.freeze({
    mlb: response([]),
    "nfl:2026": rejected("synthetic transport reset"),
    "nhl:2026": response([]),
    "mls:2026": response([]),
    "wnba:2026": response([])
  }),
  settlements: Object.freeze(["mlb", "nfl:2026", "nhl:2026", "mls:2026", "wnba:2026"]),
  to: SAME_TO
});

const CASES = Object.freeze([COMPLEX, SAME_YEAR, MLB_FAIL, PERSIST_FAIL, TRANSPORT_FAIL]);

// compile the actual source with the development transform settings
function compileSource() {
  const bytes = pinned(SOURCE, SOURCE_HASH);
  const output = esbuild.transformSync(bytes, {
    format: "cjs",
    loader: "ts",
    sourcemap: false,
    sourcefile: SOURCE,
    target: "es2020",
    tsconfigRaw: { compilerOptions: { useDefineForClassFields: false } }
  });
  return output.code;
}

// construct the real raw MLB body from declared adapter records
function mlbBody(records) {
  const games = records.map((record) => {
    return {
      gameDate: record.start,
      gamePk: record.gamePk,
      teams: {
        away: { team: { name: record.away } },
        home: { team: { id: record.homeId, name: "Seattle Mariners" } }
      }
    };
  });
  return { dates: [{ games }] };
}

// construct the real raw ESPN body, including one malformed record
function espnBody(records) {
  return {
    events: records.map((record) => {
      // make one malformed competition container throw after prior records
      if (record.type === "partial") {
        return { competitions: {}, date: "2026-01-01T09:00:00Z", id: "malformed" };
      }
      const event = {};
      // preserve missing rather than null for optional identity fields
      if (record.id !== undefined) {
        event.id = record.id;
      }
      if (record.start !== undefined) {
        event.date = record.start;
      }
      if (record.name !== undefined) {
        event.name = record.name;
      }
      // omit competitions for the declared no-home sentinel
      if (record.home !== null) {
        event.competitions = [{
          competitors: [{
            homeAway: record.home ? "home" : "away",
            team: { displayName: "Fixture" }
          }]
        }];
      }
      return event;
    })
  };
}

// expose one response with decoding deferred until requested
function fakeResponse(key, reply) {
  return {
    ok: reply.status >= 200 && reply.status < 300,
    status: reply.status,
    // decode one provider shape at the response boundary
    async json() {
      return key === "mlb" ? mlbBody(reply.records) : espnBody(reply.records);
    }
  };
}

// construct the exact request URL for one fixture key
function urlFor(key, fixture) {
  if (key === "mlb") {
    const params = new URLSearchParams({
      endDate: fixture.to.toISODate() ?? "",
      sportId: "1",
      startDate: fixture.from.toISODate() ?? "",
      teamId: "136"
    });
    return "https://statsapi.mlb.com/api/v1/schedule?" + params.toString();
  }
  const [code, year] = key.split(":");
  const team = TEAMS.find((candidate) => candidate.code === code);
  assert.notEqual(team, undefined);
  return "https://site.api.espn.com/apis/site/v2/sports/" + team.slug +
    "/teams/" + team.team + "/schedule?dates=" + year;
}

let active = null;

// encode one declared adapter response before resolution
function emitReply(key, reply) {
  // rejected requests carry only their cause
  if (reply.type === "rejected") {
    emit("settle", key, "failed");
    emit("cause", hex("Error: " + reply.cause));
    emit("end-reply");
    return;
  }
  const kind = reply.status >= 200 && reply.status < 300
    ? key === "mlb" ? "mlb" : "espn"
    : "failed";
  emit("settle", key, kind);
  // emit decoded records independently of expected candidate rows
  for (const record of reply.records) {
    // retain a deliberate traversal failure after the prefix
    if (record.type === "partial") {
      emit("partial-failure", hex(record.cause));
      continue;
    }
    if (record.type === "mlb") {
      const starts = record.start === "not-iso"
        ? "invalid"
        : String(DateTime.fromISO(record.start, { zone: "America/Los_Angeles" }).toMillis());
      emit("mlbgame", record.homeId, record.gamePk, starts, hex(record.away));
      continue;
    }
    const starts = record.start === undefined
      ? "-"
      : record.start === "not-iso"
        ? "invalid"
        : String(DateTime.fromISO(record.start, { zone: "America/Los_Angeles" }).toMillis());
    emit(
      "espngame",
      record.id === undefined ? "-" : hex(record.id),
      starts,
      record.home ? 1 : 0,
      record.name === undefined || record.name === null ? "-" : hex(record.name)
    );
  }
  // non-ok responses expose the exact fetchJson error
  if (!(reply.status >= 200 && reply.status < 300)) {
    const cause = "Error: Sports schedule request failed " + reply.status + ": " +
      urlFor(key, active.fixture);
    emit("cause", hex(cause));
  }
  emit("end-reply");
}

// identify one request from the exact URL
function requestKey(url, fixture) {
  if (url === urlFor("mlb", fixture)) {
    return "mlb";
  }
  // admit only endpoint years and configured teams
  for (const team of TEAMS) {
    for (const year of new Set([fixture.from.year, fixture.to.year])) {
      const key = team.code + ":" + year;
      if (url === urlFor(key, fixture)) {
        return key;
      }
    }
  }
  assert.fail("unexpected request URL: " + url);
}

// intercept each provider request without a network boundary
function fetchBoundary(url, options) {
  assert.notEqual(active, null);
  assert.equal(typeof url, "string");
  assert.deepEqual(options, { headers: { Accept: ACCEPT } });
  const key = requestKey(url, active.fixture);
  assert.equal(active.pending.has(key), false, active.fixture.name + ": duplicate " + key);
  assert.equal(active.requested.has(key), false, active.fixture.name + ": repeated " + key);
  active.requested.add(key);
  emit("request", key, url, ACCEPT);
  let resolve;
  let reject;
  // expose only fixture-controlled settlement
  const promise = new Promise((accept, decline) => {
    resolve = accept;
    reject = decline;
  });
  active.pending.set(key, { reject, resolve });
  return promise;
}

// capture warning order and exact team labels
function warnBoundary(message) {
  assert.notEqual(active, null);
  assert.equal(typeof message, "string");
  const match = /^Skipped (Seattle Seahawks|Seattle Kraken|Seattle Sounders|Seattle Storm) schedule: /.exec(message);
  assert.notEqual(match, null, message);
  const team = TEAMS.find((candidate) => candidate.name === match[1]);
  assert.notEqual(team, undefined);
  emit("warn", team.code, hex(message));
}

// emit one actual persistence row
function emitEvent(event) {
  assert.deepEqual(Object.keys(event).sort(), [
    "endsAt",
    "eventType",
    "location",
    "pressure",
    "source",
    "sourceId",
    "startsAt",
    "title"
  ].sort());
  emit(
    "row",
    hex(event.source),
    hex(event.sourceId),
    number(event.startsAt),
    number(event.endsAt),
    hex(event.title),
    event.eventType,
    hex(event.location),
    number(event.pressure)
  );
}

// capture the final persistence batch and inject its result
async function persistBoundary(events) {
  assert.notEqual(active, null);
  assert.equal(active.persisted, false);
  active.persisted = true;
  emit("persist", events.length);
  // preserve the actual Promise.all aggregation order
  for (const event of events) {
    emitEvent(event);
  }
  const result = active.fixture.persist;
  // expose a terminal persistence failure
  if (result.type === "fail") {
    emit("persist-fail", hex("Error: " + result.cause));
    throw new Error(result.cause);
  }
  assert.equal(result.type, "ok");
  emit("persist-ok");
}

// evaluate only the updater and its declared imports
function loadUpdater() {
  const moduleRecord = { exports: {} };
  const compiled = compileSource();
  // expose only the three declared imports
  function controlledRequire(identifier) {
    switch (identifier) {
      case "luxon":
        return { DateTime };
      case "~/lib/demandEvents/persistDemandEvents":
        return { persistDemandEvents: persistBoundary };
      case "~/lib/logger":
        return { info() {}, warn: warnBoundary };
      default:
        throw new Error("unexpected sports import: " + identifier);
    }
  }
  const code = "(function (exports, require, module) {\n" + compiled + "\n})";
  const wrapper = vm.runInThisContext(code, {
    filename: SOURCE + ".compiled.cjs",
    timeout: 1_000
  });
  wrapper(moduleRecord.exports, controlledRequire, moduleRecord);
  assert.deepEqual(Object.keys(moduleRecord.exports), ["updateMajorSportsEvents"]);
  return moduleRecord.exports.updateMajorSportsEvents;
}

// allow promise reactions to launch the next request
function flush() {
  return new Promise((resolve) => setImmediate(resolve));
}

// settle one observed request with its declared reply
async function settle(key) {
  const deferred = active.pending.get(key);
  assert.notEqual(deferred, undefined, active.fixture.name + ": early settlement " + key);
  active.pending.delete(key);
  const reply = active.fixture.replies[key];
  assert.notEqual(reply, undefined, active.fixture.name + ": missing reply " + key);
  emitReply(key, reply);
  // reject transport failures before response decoding
  if (reply.type === "rejected") {
    deferred.reject(new Error(reply.cause));
  } else {
    deferred.resolve(fakeResponse(key, reply));
  }
  await flush();
}

// freeze DateTime.local while keeping explicit endpoints
function frozenDate(run) {
  const RealDate = global.Date;
  class FixedDate extends RealDate {
    // keep parsing but fix no-argument construction
    constructor(...args) {
      super(...(args.length === 0 ? [BASE_MS] : args));
    }

    // expose the same fixed wall clock to Luxon
    static now() {
      return BASE_MS;
    }
  }
  global.Date = FixedDate;
  try {
    return run();
  } finally {
    global.Date = RealDate;
  }
}

// execute one case with its settlement order
async function runCase(update, fixture) {
  emit(
    "case",
    fixture.name,
    fixture.from.toISODate(),
    fixture.to.toISODate(),
    fixture.from.year,
    fixture.to.year,
    fixture.from.toMillis(),
    fixture.to.toMillis()
  );
  active = {
    fixture,
    pending: new Map(),
    persisted: false,
    requested: new Set()
  };
  let completed;
  const operation = frozenDate(() => update({ from: fixture.from, to: fixture.to }));
  operation.then(
    (value) => {
      completed = { type: "ok", value };
    },
    (error) => {
      completed = { error, type: "fail" };
    }
  );
  await flush();
  // apply each independent settlement once
  for (const key of fixture.settlements) {
    await settle(key);
  }
  await flush();
  assert.notEqual(completed, undefined, fixture.name + ": still pending");
  assert.equal(active.pending.size, 0, fixture.name + ": unclosed request");
  assert.deepEqual([...active.requested].sort(), Object.keys(fixture.replies).sort());
  const mlbReply = fixture.replies.mlb;
  const expectsMlbFailure = mlbReply.type === "rejected" ||
    !(mlbReply.status >= 200 && mlbReply.status < 300);
  const expectsPersistFailure = fixture.persist.type === "fail";
  // report the exact terminal boundary
  if (completed.type === "ok") {
    assert.equal(expectsMlbFailure || expectsPersistFailure, false);
    assert.equal(active.persisted, true);
    assert.deepEqual(completed.value, { eventsWritten: completed.value.eventsWritten });
    emit("done", completed.value.eventsWritten);
  } else {
    const cause = String(completed.error);
    const phase = active.persisted ? "persist" : "mlb";
    const expectedPhase = expectsPersistFailure ? "persist" : expectsMlbFailure ? "mlb" : null;
    assert.equal(phase, expectedPhase, cause);
    const expectedCause = phase === "persist"
      ? "Error: " + fixture.persist.cause
      : mlbReply.type === "rejected"
        ? "Error: " + mlbReply.cause
        : "Error: Sports schedule request failed " + mlbReply.status + ": " +
          urlFor("mlb", fixture);
    assert.equal(cause, expectedCause);
    emit("failed", phase, hex(cause));
    // an MLB failure prevents every ESPN request and persistence
    if (phase === "mlb") {
      assert.equal(active.requested.size, 1);
      assert.equal(active.persisted, false);
    }
  }
  active = null;
}

// hash every loaded javascript dependency
function dependencyGraph() {
  const root = path.resolve("node_modules") + path.sep;
  const oracle = path.resolve(__filename);
  const rows = [];
  // reject source modules outside installed dependencies
  for (const file of Object.keys(require.cache)) {
    const absolute = path.resolve(file);
    if (absolute === oracle) {
      continue;
    }
    assert.equal(absolute.startsWith(root), true, "unexpected module: " + absolute);
    const relative = path.relative(root, absolute).split(path.sep).join("/");
    const hash = createHash("sha256").update(fs.readFileSync(absolute)).digest("hex");
    rows.push(relative + "\0" + hash + "\n");
  }
  rows.sort((left, right) => left.localeCompare(right, "en"));
  return {
    count: rows.length,
    hash: createHash("sha256").update(rows.join("")).digest("hex")
  };
}

// verify source identities and run the fixture matrix
async function main() {
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(esbuild.version, "0.28.2");
  assert.equal(require("luxon/package.json").version, "3.7.2");
  for (const [file, hash] of PINS) {
    pinned(file, hash);
  }
  const update = loadUpdater();
  const realFetch = global.fetch;
  global.fetch = fetchBoundary;
  try {
    // run cases sequentially for a deterministic transcript
    for (const fixture of CASES) {
      await runCase(update, fixture);
    }
  } finally {
    global.fetch = realFetch;
  }
  const graph = dependencyGraph();
  assert.equal(graph.count, GRAPH_COUNT, JSON.stringify(graph));
  assert.equal(graph.hash, GRAPH_HASH, JSON.stringify(graph));
}

// surface one deterministic oracle failure
function fail(error) {
  process.stderr.write(error.stack + "\n");
  process.exitCode = 1;
}

main().catch(fail);
