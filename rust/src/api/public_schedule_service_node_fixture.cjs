// compare detached service decisions with the actual TypeScript declarations
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(root, "server/services/public/schedules.ts");
const source = ts.createSourceFile(
  sourcePath,
  fs.readFileSync(sourcePath, "utf8"),
  ts.ScriptTarget.ES2022,
  true
);

// hold exact exported variable initializers without importing server dependencies
function declaration(name) {
  const matches = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(matches.length, 1, name);
  return `const ${matches[0].getText(source)};`;
}

const compiled = ts.transpileModule(
  [
    declaration("getCachedPublicSchedule"),
    declaration("getPublicSsrSchedule"),
    declaration("waitForScheduleRefresh"),
    declaration("getPublicSchedule"),
    "return { getCachedPublicSchedule, getPublicSsrSchedule, getPublicSchedule };",
  ].join("\n"),
  {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);

let cache = new Map();
let historical = null;
let historicalDate = false;
let coreReady = true;
let refreshFinished = true;
let refreshScheduleWrites = false;
const active = new Set();
const Schedule = {
  generateKey: (departingId, arrivingId, date) =>
    `${departingId}-${arrivingId}-${date}`,
  getByIndex: (key) => cache.get(key),
};
const timestamp = () => 1795521600;
const toPublicSchedule = (schedule) => ({ key: schedule.key });
const isHistoricalDate = () => historicalDate;
const getHistoricalSchedule = async () => historical;
const getWsfStatus = () => ({ coreReady });
const backgroundScheduleRefreshes = { has: (key) => active.has(key) };
const refreshScheduleInBackground = ({ arrivingId, date, departingId }) => {
  // model the source refresh making a late cache write
  if (refreshScheduleWrites) {
    const key = Schedule.generateKey(departingId, arrivingId, date);
    cache.set(key, { key });
  }
  return { arrivingId, date, departingId };
};
const waitForRefresh = async () => refreshFinished;
const getForecastReadySchedule = async (schedule) => ({
  schedule: toPublicSchedule(schedule),
  status: "available",
  timestamp: timestamp(),
});
const { getCachedPublicSchedule, getPublicSsrSchedule, getPublicSchedule } =
  compileFunction(compiled.outputText, [
    "Schedule",
    "timestamp",
    "toPublicSchedule",
    "isHistoricalDate",
    "getHistoricalSchedule",
    "getWsfStatus",
    "backgroundScheduleRefreshes",
    "refreshScheduleInBackground",
    "waitForRefresh",
    "getForecastReadySchedule",
  ])(
    Schedule,
    timestamp,
    toPublicSchedule,
    isHistoricalDate,
    getHistoricalSchedule,
    getWsfStatus,
    backgroundScheduleRefreshes,
    refreshScheduleInBackground,
    waitForRefresh,
    getForecastReadySchedule
  );

const input = { arrivingId: "14", date: "2026-11-24", departingId: "5" };
const key = "5-14-2026-11-24";
function line(name, value) {
  // render source success fields separately from availability-only statuses
  if (value.status === "available") {
    return `case;${name};available;${value.schedule.key};${value.timestamp}`;
  }
  return `case;${name};${value.status}`;
}

(async () => {
  console.log("public schedule service oracle begin");
  cache.set(key, { key });
  console.log(line("cached", getCachedPublicSchedule(input)));
  console.log(line("ssr-cache", await getPublicSsrSchedule(input)));

  cache.clear();
  historicalDate = false;
  active.clear();
  console.log(line("ssr-current-miss", await getPublicSsrSchedule(input)));

  historicalDate = true;
  historical = null;
  coreReady = true;
  console.log(
    line("ssr-historical-empty-ready", await getPublicSsrSchedule(input))
  );

  historicalDate = false;
  cache.clear();
  refreshScheduleWrites = true;
  refreshFinished = true;
  console.log(line("live-refresh-success", await getPublicSchedule(input)));

  cache.clear();
  refreshFinished = false;
  console.log(line("live-timeout", await getPublicSchedule(input)));

  cache.clear();
  active.add("2026-11-24:5:14");
  console.log(
    line("ssr-active-after-timeout", await getPublicSsrSchedule(input))
  );
  console.log("public schedule service oracle end");
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
