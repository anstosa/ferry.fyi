"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const sourceFile = path.resolve(__dirname, "../../../server/lib/holidays.ts");

// extract the actual exported request-cache function without loading provider effects
function loadGetWashingtonHolidayDates() {
  const source = fs.readFileSync(sourceFile, "utf8");
  const tree = ts.createSourceFile(
    sourceFile,
    source,
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  const matches = tree.statements
    .filter(ts.isVariableStatement)
    .filter((statement) =>
      statement.declarationList.declarations.some(
        (declaration) =>
          ts.isIdentifier(declaration.name) &&
          declaration.name.text === "getWashingtonHolidayDates"
      )
    );
  assert.equal(matches.length, 1);
  const declaration = matches[0].getText(tree).replace(/^export\s+/, "");
  const compiled = ts.transpileModule(
    `${declaration}\nreturn getWashingtonHolidayDates;`,
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      fileName: sourceFile,
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(compiled.outputText, [
    "holidayCache",
    "holidayRequests",
    "fetchWashingtonHolidayDates",
  ]);
}

// expose a caller-controlled promise without contacting the live provider
function deferred() {
  let settle;
  // retain the resolver until the fixture deliberately settles this request
  const promise = new Promise((resolve) => {
    settle = resolve;
  });
  return { promise, settle };
}

// run one isolated copy of the actual cache and pending-request state
function cacheFixture() {
  const holidayCache = new Map();
  const holidayRequests = new Map();
  const pending = new Map();
  const starts = new Map();
  // emulate only the actual fetch layer's cache success and empty failure results
  const fetchWashingtonHolidayDates = async (year) => {
    starts.set(year, (starts.get(year) ?? 0) + 1);
    const request = deferred();
    pending.set(year, request);
    const dates = await request.promise;
    // successful fetch normalization writes the source cache before returning
    if (dates !== null) {
      holidayCache.set(year, dates);
      return dates;
    }
    // ordinary provider failure is caught by the source fetch layer as empty
    return new Set();
  };
  const get = loadGetWashingtonHolidayDates()(
    holidayCache,
    holidayRequests,
    fetchWashingtonHolidayDates
  );
  return { get, pending, starts };
}

// emit lifecycle facts shared with the Rust custody state machine
async function main() {
  console.log("forecast holiday request cache oracle begin");
  const success = cacheFixture();
  const first = success.get(2026);
  const joined = success.get(2026);
  console.log(`join;${success.starts.get(2026)};true`);
  success.pending.get(2026).settle(new Set(["2026-07-04"]));
  const [firstDates, joinedDates] = await Promise.all([first, joined]);
  console.log(
    `success;${success.starts.get(2026)};${firstDates.size};${joinedDates.size}`
  );
  const cachedDates = await success.get(2026);
  console.log(`cache;${success.starts.get(2026)};${cachedDates.size}`);

  const failure = cacheFixture();
  const failed = failure.get(2027);
  const failedJoin = failure.get(2027);
  failure.pending.get(2027).settle(null);
  const [, failedJoinDates] = await Promise.all([failed, failedJoin]);
  const retry = failure.get(2027);
  console.log(
    `failure;${failure.starts.get(2027)};${failedJoinDates.size};${failure.starts.get(
      2027
    )}`
  );
  failure.pending.get(2027).settle(new Set());
  await retry;

  const ordered = cacheFixture();
  const earlier = ordered.get(2028);
  const later = ordered.get(2029);
  ordered.pending.get(2029).settle(new Set(["2029-01-01"]));
  const laterDates = await later;
  console.log(`out-of-order;true;${laterDates.size}`);
  ordered.pending.get(2028).settle(new Set(["2028-01-01"]));
  await earlier;

  const invalid = cacheFixture();
  const invalidFirst = invalid.get(Number.NaN);
  const invalidJoined = invalid.get(Number.NaN);
  console.log(`invalid-join;${invalid.starts.get(Number.NaN)};true`);
  invalid.pending.get(Number.NaN).settle(new Set());
  await Promise.all([invalidFirst, invalidJoined]);
  console.log("forecast holiday request cache oracle end");
}

// make any asynchronous fixture failure visible to the checker process
main().catch((error) => {
  // rethrow outside the promise chain so Node exits unsuccessfully
  process.nextTick(() => {
    throw error;
  });
});
