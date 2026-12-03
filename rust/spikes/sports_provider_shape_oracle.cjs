"use strict";

/* global Buffer, URLSearchParams, __filename, process */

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
const NOW_MS = 1_800_000_000_000;
const ACCEPT = "application/json";
const PINS = new Map([
  [path.resolve("node_modules/luxon/package.json"), "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f"],
  [path.resolve("node_modules/luxon/build/node/luxon.js"), "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca"],
  [path.resolve("node_modules/esbuild/package.json"), "9d0bc453f4e791553c4cc2298ba023b409241fd9801e494741666eb0f6051490"],
  [path.resolve("node_modules/@esbuild/linux-x64/bin/esbuild"), "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100"]
]);

// create an exact endpoint with a retained fixed offset
function endpoint(iso) {
  const value = DateTime.fromISO(iso, { setZone: true });
  assert.equal(value.isValid, true);
  return value;
}

const FROM = endpoint("2026-06-01T00:00:00-07:00");
const TO = endpoint("2026-06-30T23:59:59-07:00");
const VALID_DATE = "2026-06-15T12:00:00Z";

// turn one javascript value into exact json response bytes
function json(value) {
  const encoded = JSON.stringify(value);
  assert.equal(typeof encoded, "string");
  return encoded;
}

// declare one provider-shape observation
function shape(name, provider, body, outcome, rows) {
  JSON.parse(body);
  return Object.freeze({ body, name, outcome, provider, rows });
}

const MLB_GAME = Object.freeze({
  gameDate: VALID_DATE,
  gamePk: 101,
  teams: Object.freeze({
    away: Object.freeze({ team: Object.freeze({ name: "Oakland Athletics" }) }),
    home: Object.freeze({ team: Object.freeze({ id: 136, name: "Seattle Mariners" }) })
  })
});
const ESPN_EVENT = Object.freeze({
  competitions: Object.freeze([
    Object.freeze({ competitors: Object.freeze([Object.freeze({ homeAway: "home" })]) })
  ]),
  date: VALID_DATE,
  id: "sea-home",
  name: "Seattle home game"
});

const CASES = Object.freeze([
  shape("mlb_typical_game", "mlb", json({ dates: [{ games: [MLB_GAME] }] }), "ok", 1),
  shape("mlb_missing_dates", "mlb", "{}", "ok", 0),
  shape("mlb_null_root", "mlb", "null", "failed", 0),
  shape("mlb_boolean_root", "mlb", "true", "ok", 0),
  shape("mlb_null_dates", "mlb", json({ dates: null }), "ok", 0),
  shape("mlb_nonarray_dates", "mlb", json({ dates: {} }), "failed", 0),
  shape("mlb_missing_games", "mlb", json({ dates: [{}] }), "failed", 0),
  shape("mlb_null_games", "mlb", json({ dates: [{ games: null }] }), "failed", 0),
  shape("mlb_nonarray_games", "mlb", json({ dates: [{ games: {} }] }), "failed", 0),
  shape("mlb_missing_teams", "mlb", json({ dates: [{ games: [{}] }] }), "failed", 0),
  shape(
    "mlb_away_game_skips_missing_away",
    "mlb",
    json({ dates: [{ games: [{ teams: { home: { team: { id: 999 } } } }] }] }),
    "ok",
    0
  ),
  shape(
    "mlb_home_game_missing_away",
    "mlb",
    json({
      dates: [{ games: [{ gameDate: VALID_DATE, gamePk: 102, teams: { home: { team: { id: 136 } } } }] }]
    }),
    "failed",
    0
  ),
  shape(
    "mlb_filter_pass_precedes_map",
    "mlb",
    json({
      dates: [{
        games: [
          { gameDate: VALID_DATE, gamePk: 103, teams: { home: { team: { id: 136 } } } },
          {}
        ]
      }]
    }),
    "failed",
    0
  ),
  shape(
    "mlb_first_date_map_precedes_next_date_filter",
    "mlb",
    json({
      dates: [
        { games: [{ gameDate: VALID_DATE, gamePk: 104, teams: { home: { team: { id: 136 } } } }] },
        { games: [{}] }
      ]
    }),
    "failed",
    0
  ),
  shape(
    "mlb_template_coerces_array_id_and_null_name",
    "mlb",
    json({
      dates: [{
        games: [{
          gameDate: VALID_DATE,
          gamePk: ["sea", null, 7],
          teams: { away: { team: { name: null } }, home: { team: { id: 136 } } }
        }]
      }]
    }),
    "ok",
    1
  ),
  shape(
    "mlb_uncoercible_game_id",
    "mlb",
    json({
      dates: [{
        games: [{
          gameDate: VALID_DATE,
          gamePk: { toString: null },
          teams: { away: { team: { name: "Away" } }, home: { team: { id: 136 } } }
        }]
      }]
    }),
    "failed",
    0
  ),
  shape(
    "mlb_uncoercible_away_name",
    "mlb",
    json({
      dates: [{
        games: [{
          gameDate: VALID_DATE,
          gamePk: 105,
          teams: { away: { team: { name: { toString: null } } }, home: { team: { id: 136 } } }
        }]
      }]
    }),
    "failed",
    0
  ),
  shape(
    "mlb_missing_game_date",
    "mlb",
    json({
      dates: [{
        games: [{
          gamePk: 106,
          teams: { away: { team: { name: "Away" } }, home: { team: { id: 136 } } }
        }]
      }]
    }),
    "ok",
    1
  ),
  shape("espn_null_root", "espn", "null", "warn", 0),
  shape("espn_missing_events", "espn", "{}", "ok", 0),
  shape("espn_null_events", "espn", json({ events: null }), "ok", 0),
  shape("espn_nonarray_events", "espn", json({ events: {} }), "warn", 0),
  shape("espn_null_event", "espn", json({ events: [null] }), "warn", 0),
  shape(
    "espn_falsy_id_short_circuits_home_scan",
    "espn",
    json({ events: [{ competitions: {}, date: VALID_DATE, id: "" }] }),
    "ok",
    0
  ),
  shape(
    "espn_falsy_date_short_circuits_home_scan",
    "espn",
    json({ events: [{ competitions: {}, date: "", id: "present" }] }),
    "ok",
    0
  ),
  shape(
    "espn_nonarray_competitions",
    "espn",
    json({ events: [{ competitions: {}, date: VALID_DATE, id: "present" }] }),
    "warn",
    0
  ),
  shape(
    "espn_first_home_short_circuits_both_some_calls",
    "espn",
    json({
      events: [{
        competitions: [{ competitors: [{ homeAway: "home" }, null] }, null],
        date: VALID_DATE,
        id: "first-home",
        name: ESPN_EVENT.name
      }]
    }),
    "ok",
    1
  ),
  shape(
    "espn_away_then_null_competitor_warns",
    "espn",
    json({
      events: [{
        competitions: [{ competitors: [{ homeAway: "away" }, null] }],
        date: VALID_DATE,
        id: "partial-some"
      }]
    }),
    "warn",
    0
  ),
  shape(
    "espn_prefix_row_survives_later_error",
    "espn",
    json({
      events: [ESPN_EVENT, { competitions: {}, date: VALID_DATE, id: "malformed" }]
    }),
    "warn",
    1
  ),
  shape(
    "espn_template_coercion_and_nullish_title",
    "espn",
    json({
      events: [
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: ["sea", null, 7],
          name: null
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: 7,
          name: ""
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: []
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: ""
        }
      ]
    }),
    "ok",
    3
  ),
  shape(
    "espn_uncoercible_event_id_warns",
    "espn",
    json({
      events: [{
        competitions: [{ competitors: [{ homeAway: "home" }] }],
        date: VALID_DATE,
        id: { toString: null },
        name: "Unreachable"
      }]
    }),
    "warn",
    0
  ),
  shape(
    "espn_numeric_and_boolean_titles_are_retained",
    "espn",
    json({
      events: [
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "numeric-title",
          name: 7.25
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "true-title",
          name: true
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "false-title",
          name: false
        }
      ]
    }),
    "ok",
    3
  ),
  shape(
    "espn_array_and_object_titles_keep_their_kind",
    "espn",
    json({
      events: [
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "array-title",
          name: ["Seattle", 7, false]
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "object-title",
          name: { label: "Seattle", nested: { retained: true } }
        }
      ]
    }),
    "ok",
    2
  ),
  shape(
    "espn_mixed_title_kinds_keep_order",
    "espn",
    json({
      events: [
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "text-title",
          name: "Seattle text title"
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "number-title",
          name: -0.125
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "bool-title",
          name: true
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "array-title",
          name: []
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: VALID_DATE,
          id: "object-title",
          name: {}
        }
      ]
    }),
    "ok",
    5
  ),
  shape(
    "espn_out_of_range_nontext_titles_are_not_read",
    "espn",
    json({
      events: [
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: "2026-05-31T23:59:59Z",
          id: "early-object-title",
          name: { toString: null }
        },
        {
          competitions: [{ competitors: [{ homeAway: "home" }] }],
          date: "2026-07-01T23:59:59Z",
          id: "late-array-title",
          name: ["unread"]
        }
      ]
    }),
    "ok",
    0
  ),
  shape(
    "mlb_nested_arrays_preserve_commas_numbers_and_unicode",
    "mlb",
    `{
      "dates": [{
        "games": [{
          "gameDate": "2026-06-15T12:00:00Z",
          "gamePk": [null, [], [null, "雪🌊", -0, 0.000001, 1e-7, 100000000000000000000, 1e21], null],
          "teams": {
            "away": { "team": { "name": ["Å", null, ["東", ""], []] } },
            "home": { "team": { "id": 136 } }
          }
        }]
      }]
    }`,
    "ok",
    1
  ),
  shape(
    "mlb_inert_object_method_names_do_not_change_coercion",
    "mlb",
    `{
      "dates": [{
        "games": [{
          "gameDate": "2026-06-15T12:00:00Z",
          "gamePk": {
            "valueOf": null,
            "__proto__": { "polluted": true },
            "@@toStringTag": "pretend",
            "Symbol.toStringTag": "also-pretend"
          },
          "teams": {
            "away": { "team": { "name": "Море" } },
            "home": { "team": { "id": 136 } }
          }
        }]
      }]
    }`,
    "ok",
    1
  ),
  shape(
    "mlb_nested_noncallable_to_string_is_terminal_after_prefix",
    "mlb",
    `{
      "dates": [{
        "games": [
          {
            "gameDate": "2026-06-15T12:00:00Z",
            "gamePk": "prefix",
            "teams": {
              "away": { "team": { "name": "First" } },
              "home": { "team": { "id": 136 } }
            }
          },
          {
            "gameDate": "2026-06-15T12:00:00Z",
            "gamePk": ["outer", [{ "toString": null }], "tail"],
            "teams": {
              "away": { "team": { "name": "Second" } },
              "home": { "team": { "id": 136 } }
            }
          }
        ]
      }]
    }`,
    "failed",
    0
  ),
  shape(
    "espn_negative_zero_id_short_circuits_nested_fault",
    "espn",
    `{
      "events": [{
        "competitions": { "not": "an array" },
        "date": "2026-06-15T12:00:00Z",
        "id": -0,
        "name": "unread"
      }]
    }`,
    "ok",
    0
  ),
  shape(
    "espn_nested_arrays_preserve_commas_numbers_and_unicode",
    "espn",
    `{
      "events": [{
        "competitions": [{ "competitors": [{ "homeAway": "home" }] }],
        "date": "2026-06-15T12:00:00Z",
        "id": [null, [], [null, "球🌊", -0, 0.000001, 1e-7, 100000000000000000000, 1e21], null],
        "name": ["西雅圖", null, ["home", ""], []]
      }]
    }`,
    "ok",
    1
  ),
  shape(
    "espn_inert_object_method_names_do_not_change_coercion",
    "espn",
    `{
      "events": [{
        "competitions": [{ "competitors": [{ "homeAway": "home" }] }],
        "date": "2026-06-15T12:00:00Z",
        "id": {
          "valueOf": false,
          "__proto__": { "polluted": true },
          "@@toStringTag": "pretend",
          "Symbol.toStringTag": "also-pretend"
        },
        "name": {
          "valueOf": 1e21,
          "__proto__": "data",
          "@@toStringTag": "title-data"
        }
      }]
    }`,
    "ok",
    1
  ),
  shape(
    "espn_noncallable_to_string_shape_warns",
    "espn",
    `{
      "events": [{
        "competitions": [{ "competitors": [{ "homeAway": "home" }] }],
        "date": "2026-06-15T12:00:00Z",
        "id": { "toString": false, "valueOf": 1e-7 },
        "name": "unreachable"
      }]
    }`,
    "warn",
    0
  ),
  shape(
    "espn_prefix_survives_later_nested_coercion_error",
    "espn",
    `{
      "events": [
        {
          "competitions": [{ "competitors": [{ "homeAway": "home" }] }],
          "date": "2026-06-15T12:00:00Z",
          "id": "prefix",
          "name": "First"
        },
        {
          "competitions": [{ "competitors": [{ "homeAway": "home" }] }],
          "date": "2026-06-15T12:00:00Z",
          "id": ["outer", [{ "toString": 0 }], "tail"],
          "name": "unreachable"
        },
        {
          "competitions": [{ "competitors": [{ "homeAway": "home" }] }],
          "date": "2026-06-15T12:00:00Z",
          "id": "after-fault",
          "name": "also unreachable"
        }
      ]
    }`,
    "warn",
    1
  ),
  shape(
    "espn_nested_title_noncallable_to_string_is_retained",
    "espn",
    `{
      "events": [{
        "competitions": [{ "competitors": [{ "homeAway": "home" }] }],
        "date": "2026-06-15T12:00:00Z",
        "id": "nested-title",
        "name": [
          { "toString": "not callable" },
          [{ "toString": {}, "valueOf": null }],
          null,
          []
        ]
      }]
    }`,
    "ok",
    1
  )
]);

// encode arbitrary fixture text without delimiter ambiguity
function hex(value) {
  return Buffer.from(value, "utf8").toString("hex");
}

// emit one bounded tab-separated witness record
function emit(...fields) {
  process.stdout.write(fields.join("\t") + "\n");
}

// retain javascript's number spelling at the row boundary
function number(value) {
  return String(value);
}

// retain the title's javascript kind and writer-facing primitive payload
function title(value) {
  // arrays keep their persistence class without claiming a text projection
  if (Array.isArray(value)) {
    return ["array", "-"];
  }
  // objects keep their persistence class without claiming serialized content
  if (typeof value === "object" && value !== null) {
    return ["object", "-"];
  }
  // text is encoded while numbers retain exact javascript spelling
  if (typeof value === "string") {
    return ["text", hex(value)];
  }
  if (typeof value === "number") {
    return ["number", String(value)];
  }
  // json booleans use one unambiguous bounded payload
  if (typeof value === "boolean") {
    return ["bool", value ? "1" : "0"];
  }
  throw new TypeError("unsupported persisted title kind");
}

// observe ToString without letting hostile json stop the witness
function coercion(value) {
  try {
    return hex(String(value));
  } catch {
    return "!";
  }
}

// emit one parsed json value in structural preorder
function emitTree(value) {
  // identify json null before the object branch
  if (value === null) {
    emit("null");
    return;
  }
  // retain json arrays and their independent ToString behavior
  if (Array.isArray(value)) {
    emit("arr", value.length, coercion(value));
    // emit children in json array order
    for (const child of value) {
      emitTree(child);
    }
    return;
  }
  // retain json object insertion order and field spelling
  if (typeof value === "object") {
    const keys = Object.keys(value);
    emit("obj", keys.length, coercion(value));
    // emit each field immediately before its child
    for (const key of keys) {
      emit("field", hex(key));
      emitTree(value[key]);
    }
    return;
  }
  // distinguish all json primitive kinds
  if (typeof value === "boolean") {
    emit("bool", value ? 1 : 0);
    return;
  }
  // retain the exact javascript number spelling
  if (typeof value === "number") {
    emit("num", String(value));
    return;
  }
  assert.equal(typeof value, "string");
  emit("str", hex(value));
}

// hash one dependency before it can affect the witness
function pinned(file, expected) {
  const bytes = fs.readFileSync(file);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, file);
  return bytes;
}

// compile the exact updater without loading its application imports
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

let active = null;

// construct the exact same-year endpoint set
function endpointUrls() {
  const params = new URLSearchParams({
    endDate: TO.toISODate() ?? "",
    sportId: "1",
    startDate: FROM.toISODate() ?? "",
    teamId: "136"
  });
  return new Map([
    ["https://statsapi.mlb.com/api/v1/schedule?" + params.toString(), "mlb"],
    ["https://site.api.espn.com/apis/site/v2/sports/football/nfl/teams/sea/schedule?dates=2026", "espn"],
    ["https://site.api.espn.com/apis/site/v2/sports/hockey/nhl/teams/sea/schedule?dates=2026", "nhl"],
    ["https://site.api.espn.com/apis/site/v2/sports/soccer/usa.1/teams/9726/schedule?dates=2026", "mls"],
    ["https://site.api.espn.com/apis/site/v2/sports/basketball/wnba/teams/sea/schedule?dates=2026", "wnba"]
  ]);
}

const URLS = endpointUrls();

// expose a response whose body is decoded only by the updater
function fakeResponse(body) {
  return Object.freeze({
    ok: true,
    status: 200,
    // mimic Response.json with fresh parsed provider data
    async json() {
      return JSON.parse(body);
    }
  });
}

// intercept provider reads without opening a socket
function fetchBoundary(url, options) {
  assert.notEqual(active, null);
  assert.equal(typeof url, "string");
  assert.deepEqual(options, { headers: { Accept: ACCEPT } });
  const key = URLS.get(url);
  assert.notEqual(key, undefined, "unexpected sports URL: " + url);
  assert.equal(active.requested.has(key), false, "duplicate sports URL: " + url);
  active.requested.add(key);
  const body = key === active.fixture.provider ? active.fixture.body : "{}";
  return Promise.resolve(fakeResponse(body));
}

// retain the exact warning emitted by the actual updater
function warnBoundary(message) {
  assert.notEqual(active, null);
  assert.equal(typeof message, "string");
  active.warnings.push(message);
}

// retain the actual persistence batch without importing its owner
async function persistBoundary(events) {
  assert.notEqual(active, null);
  assert.equal(active.events, null);
  assert.equal(Array.isArray(events), true);
  active.events = events;
}

// evaluate only the updater and its three declared imports
function loadUpdater() {
  const moduleRecord = { exports: {} };
  const compiled = compileSource();
  // provide only controlled boundaries for declared application imports
  function controlledRequire(identifier) {
    // admit only the dependencies visible in the pinned source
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

// start one update with a fixed wall clock
function startUpdate(update) {
  const RealDate = global.Date;
  class FixedDate extends RealDate {
    // fix only no-argument construction
    constructor(...args) {
      super(...(args.length === 0 ? [NOW_MS] : args));
    }

    // expose the fixed instant to Luxon
    static now() {
      return NOW_MS;
    }
  }
  global.Date = FixedDate;
  try {
    return update({ from: FROM, to: TO });
  } finally {
    global.Date = RealDate;
  }
}

// validate and emit one normal persisted row
function emitRow(event) {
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
  assert.equal(typeof event.source, "string");
  assert.equal(typeof event.sourceId, "string");
  assert.equal(typeof event.eventType, "string");
  assert.equal(typeof event.location, "string");
  assert.equal(typeof event.startsAt, "number");
  assert.equal(typeof event.endsAt, "number");
  assert.equal(typeof event.pressure, "number");
  const [titleKind, titlePayload] = title(event.title);
  emit(
    "row",
    hex(event.source),
    hex(event.sourceId),
    number(event.startsAt),
    number(event.endsAt),
    titleKind,
    titlePayload,
    event.eventType,
    hex(event.location),
    number(event.pressure)
  );
}

// execute one raw provider body through the actual updater
async function runCase(update, fixture) {
  emit("case", fixture.name, fixture.provider, NOW_MS, FROM.toMillis(), TO.toMillis());
  emitTree(JSON.parse(fixture.body));
  active = {
    events: null,
    fixture,
    requested: new Set(),
    warnings: []
  };
  let result;
  let failure = null;
  try {
    result = await startUpdate(update);
  } catch (error) {
    failure = error;
  }
  const observation = active;
  active = null;
  // expose terminal MLB traversal failures verbatim
  if (failure !== null) {
    assert.equal(fixture.outcome, "failed", fixture.name);
    assert.equal(observation.events, null);
    assert.equal(observation.warnings.length, 0);
    assert.deepEqual([...observation.requested], ["mlb"]);
    emit("expect", "failed", hex(String(failure)));
    emit("rows", 0);
    emit("end");
    return;
  }
  assert.notEqual(observation.events, null);
  assert.deepEqual(result, { eventsWritten: observation.events.length });
  assert.deepEqual([...observation.requested], ["mlb", "espn", "nhl", "mls", "wnba"]);
  // expose one caught ESPN traversal warning verbatim
  if (observation.warnings.length !== 0) {
    assert.equal(fixture.outcome, "warn", fixture.name);
    assert.equal(observation.warnings.length, 1, fixture.name);
    emit("expect", "warn", hex(observation.warnings[0]));
  } else {
    assert.equal(fixture.outcome, "ok", fixture.name);
    emit("expect", "ok", "-");
  }
  assert.equal(observation.events.length, fixture.rows, fixture.name);
  emit("rows", observation.events.length);
  // preserve actual persistence order
  for (const event of observation.events) {
    emitRow(event);
  }
  emit("end");
}

// hash every loaded javascript dependency
function dependencyGraph() {
  const root = path.resolve("node_modules") + path.sep;
  const oracle = path.resolve(__filename);
  const rows = [];
  // reject source modules outside installed dependencies
  for (const file of Object.keys(require.cache)) {
    const absolute = path.resolve(file);
    // exclude the executing oracle itself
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

// verify source identities and run the bounded shape matrix
async function main() {
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(esbuild.version, "0.28.2");
  assert.equal(require("luxon/package.json").version, "3.7.2");
  // pin every installed file admitted by the witness
  for (const [file, hash] of PINS) {
    pinned(file, hash);
  }
  assert.equal(CASES.length, 44);
  const update = loadUpdater();
  const realFetch = global.fetch;
  global.fetch = fetchBoundary;
  try {
    // run cases sequentially for deterministic output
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
