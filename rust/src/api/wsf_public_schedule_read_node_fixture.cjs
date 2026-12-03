// compare the real source producer and cache reads to the held Rust publication
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// load source text without activating module side effects
function source(relative) {
  return ts.createSourceFile(
    relative,
    fs.readFileSync(path.join(root, relative), "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// preserve exact declaration order selected by the fixture
function declarations(file, names) {
  const tree = source(file);
  const variables = tree.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  return names
    .map((name) => {
      const matches = variables.filter(
        (declaration) => declaration.name.getText(tree) === name
      );
      assert.equal(matches.length, 1, name);
      return `const ${matches[0].getText(tree)};`;
    })
    .join("\n");
}

// compile only actual source declarations and explicit fixture effects
function compile(text, inputs) {
  const output = ts.transpileModule(text, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  });
  assert.deepEqual(output.diagnostics, []);
  return compileFunction(
    output.outputText,
    Object.keys(inputs)
  )(...Object.values(inputs));
}

const cacheFile = "server/models/CacheableModel.ts";
const cacheTree = source(cacheFile);
const cacheClass = cacheTree.statements.filter(
  (statement) =>
    ts.isClassDeclaration(statement) && statement.name.text === "CacheableModel"
);
assert.equal(cacheClass.length, 1);
const CacheableModel = compile(
  declarations(cacheFile, ["cache"]) +
    "\n" +
    cacheClass[0].getText(cacheTree).replace(/^export /, "") +
    "\nreturn CacheableModel;",
  { isNull: (value) => value === null }
);
const scheduleTree = source("server/models/Schedule.ts");
const scheduleClass = scheduleTree.statements.find(ts.isClassDeclaration);
const generateKey = scheduleClass.members.filter(
  (member) =>
    ts.isMethodDeclaration(member) &&
    member.name.getText(scheduleTree) === "generateKey"
);
assert.equal(generateKey.length, 1);
const Schedule = compile(
  `class Schedule extends CacheableModel {
    static cacheKey = "schedules";
    static index = "key";
    ${generateKey[0].getText(scheduleTree)}
  }
  return Schedule;`,
  { CacheableModel }
);

const date = "2026-11-24";
const input = { arrivingId: "14", departingId: "5", date };
const key = Schedule.generateKey(input.departingId, input.arrivingId, date);
const millis = 1795521600000;
let now = millis;
Settings.defaultZone = "America/Los_Angeles";
Settings.defaultLocale = "en-US";
Settings.now = () => now;

const isNull = (value) => value === null;
const values = Object.values;
const wsfDateToTimestamp = compile(
  declarations("server/lib/wsf/date.ts", ["wsfDateToTimestamp"]) +
    "\nreturn wsfDateToTimestamp;",
  { isNull, round: Math.round }
);
const WSF = {
  LoadingRules: { PASSENGER: 1, VEHICLE: 2, BOTH: 3 },
};
const firstTime = 1795525200000;
const secondTime = 1795528800000;
const sailing = (time, vessel, name, position) => ({
  DepartingTime: `/Date(${time}-0800)/`,
  LoadingRule: WSF.LoadingRules.BOTH,
  VesselID: vessel,
  VesselName: name,
  VesselPositionNum: position,
});
let times = [
  sailing(firstTime, 144, undefined, 1.25),
  sailing(secondTime, 148, "W. Café", 2.5),
];
const sourceNames = "server/lib/wsf/updateSchedules.ts";
const updateSchedulePair = compile(
  declarations(sourceNames, [
    "getScheduleVessel",
    "getKnownVesselNames",
    "getCrossingVessel",
    "getEstimatedScheduledArrivalTime",
    "mergeTidalCancellations",
    "getWuid",
    "updateSchedulePair",
  ]) + "\nreturn updateSchedulePair;",
  {
    DateTime,
    Schedule,
    WSF,
    values,
    isNull,
    wsfDateToTimestamp,
    Route: {
      getByTerminalId: () => [{ terminalIds: ["14"], crossingTime: 35 }],
    },
    Vessel: { getByIndex: () => null },
    Crossing: { findOne: async () => null },
    getScheduleApi: (departing, arriving, rawDate) => [
      departing,
      arriving,
      rawDate,
    ],
    wsfRequest: async (route) => {
      assert.deepEqual(route, ["5", "14", date]);
      return { TerminalCombos: [{ Times: times }] };
    },
    getBestEffortTidalCancellations: async () => [],
  }
);
const toPublicSchedule = compile(
  declarations("server/lib/publicScheduleProjection.ts", [
    "hasPublicScheduleSlots",
    "getPublicScheduleInput",
    "toPublicFactor",
    "toPublicCrossing",
    "toPublicEstimate",
    "toPublicGpsDelay",
    "toPublicVessel",
    "toPublicTide",
    "toPublicWeather",
    "toPublicSlot",
    "toPublicSchedule",
  ]) + "\nreturn toPublicSchedule;",
  {}
);
const { getCachedPublicSchedule, getPublicSsrSchedule } = compile(
  declarations("server/services/public/schedules.ts", [
    "timestamp",
    "getCachedPublicSchedule",
    "getPublicSsrSchedule",
  ]) + "\nreturn {getCachedPublicSchedule, getPublicSsrSchedule};",
  { DateTime, Schedule, toPublicSchedule }
);
const status = { coreReady: true, offline: false, warming: false };
const range = { from: 1795478400, to: 1795564800 };

// produce both revisions through the actual source update and owner cache
(async () => {
  assert.equal(await updateSchedulePair("5", "14", date, range), 2);
  const original = Schedule.getByIndex(key);
  assert.equal(original.forecastSourceUpdatedAt, null);
  const initial = JSON.stringify(toPublicSchedule(original));
  now += 1000;
  times = [sailing(firstTime, 149, "Replacement", Number.NaN)];
  assert.equal(await updateSchedulePair("5", "14", date, range), 1);
  assert.equal(original, Schedule.getByIndex(key));
  assert.equal(original.forecastSourceUpdatedAt, null);
  const cached = getCachedPublicSchedule(input);
  assert.equal(cached.status, "available");
  const passive = await getPublicSsrSchedule(input);
  assert.deepEqual(passive, cached);
  const body = { schedule: cached.schedule, timestamp: cached.timestamp };
  console.log("wsf published schedule oracle begin");
  console.log(`case;first;${initial}`);
  console.log(`case;post-cache;${JSON.stringify({ wsfStatus: status, body })}`);
  console.log(`case;ssr-cache;${JSON.stringify(passive.schedule)}`);
  console.log("wsf published schedule oracle end");
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
