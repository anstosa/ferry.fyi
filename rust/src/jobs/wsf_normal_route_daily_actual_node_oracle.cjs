"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(
  root,
  "server/lib/wsf/updateNormalRouteVessels.ts"
);
const sourceText = fs.readFileSync(sourcePath, "utf8");
const source = ts.createSourceFile(
  sourcePath,
  sourceText,
  ts.ScriptTarget.ES2022,
  true,
  ts.ScriptKind.TS
);

// select one exact current source declaration
const declaration = (name) => {
  const selected = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(selected.length, 1, name);
  return `const ${selected[0].getText(source)};`;
};

// compile only actual source helpers against an inert provider fixture
const compile = (names, returned, bindings) => {
  const compiled = ts.transpileModule(
    [...names.map(declaration), `return ${returned};`].join("\n"),
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(
    compiled.outputText,
    Object.keys(bindings)
  )(...Object.values(bindings));
};

// yield one event-loop turn so surviving async workers can claim replacements
const turn = () => new Promise((resolve) => setImmediate(resolve));

// observe bounded representative discovery through the current private helper
async function observeDiscovery() {
  let active = 0;
  let maximum = 0;
  const routes = new Map([
    ["1/2", 9],
    ["3/4", null],
    ["5/6", 6],
    ["7/8", 6],
    ["9/10", 3],
    ["11/12", 12],
    ["13/14", 10],
  ]);
  const mates = [...routes.keys()].map((pair) => {
    const [DepartingTerminalID, ArrivingTerminalID] = pair
      .split("/")
      .map(Number);
    return { DepartingTerminalID, ArrivingTerminalID };
  });
  // expose exact mates once and retain bounded route request accounting
  const wsfRequest = async (url) => {
    // mates precede every directed route request
    if (url.includes("/terminalsandmates/")) return mates;
    active += 1;
    maximum = Math.max(maximum, active);
    await turn();
    active -= 1;
    const pair = url.split("/").slice(-2).join("/");
    const route = routes.get(pair);
    // missing first route data matches the source's null representative
    if (route === null) return [];
    // discovery ignores every full-route field after the first RouteID
    return route === 9
      ? [{ RouteID: route }]
      : [
          {
            RouteID: route,
            RouteAbbrev: {},
            Description: [],
            CrossingTime: "malformed-unused",
          },
        ];
  };
  const getRoutePairs = compile(
    [
      "API_SCHEDULE",
      "WSF_REQUEST_CONCURRENCY",
      "mapWithConcurrency",
      "getMatesApi",
      "getRouteApi",
      "getRoutePairs",
    ],
    "getRoutePairs",
    { wsfRequest }
  );
  const result = await getRoutePairs("2026-12-01");
  assert.equal(maximum, 5);
  assert.deepEqual(
    result.map(({ routeId, departingId, arrivingId }) => [
      routeId,
      departingId,
      arrivingId,
    ]),
    [
      ["3", "9", "10"],
      ["6", "5", "6"],
      ["9", "1", "2"],
      ["10", "13", "14"],
      ["12", "11", "12"],
    ]
  );
  return [maximum, result.map(({ routeId }) => routeId)];
}

// observe first-combo, Routes, vessel truthiness, position and result-index semantics
async function observeSchedules() {
  let active = 0;
  let maximum = 0;
  // return one inert schedule while retaining physical concurrency evidence
  const wsfRequest = async (url) => {
    active += 1;
    maximum = Math.max(maximum, active);
    const date = url.split("/").at(-3);
    await turn();
    active -= 1;
    // provider absence becomes an empty observation day
    if (date === "d2") return null;
    return {
      TerminalCombos: [
        {
          Times: [
            {
              Routes: [6.5],
              VesselID: {},
              VesselName: {},
              VesselPositionNum: {},
            },
            {
              Routes: [6],
              VesselID: 25.5,
              VesselName: `v-${date}`,
              VesselPositionNum: date === "d1" ? 0.5 : undefined,
            },
            { Routes: [6], VesselID: 0, VesselName: "placeholder" },
            { Routes: [6], VesselID: 27, VesselName: "" },
          ],
        },
        {
          Times: [{ Routes: [6], VesselID: 28, VesselName: "ignored-combo" }],
        },
      ],
    };
  };
  const getRouteObservations = compile(
    [
      "API_SCHEDULE",
      "WSF_REQUEST_CONCURRENCY",
      "mapWithConcurrency",
      "getScheduleApi",
      "getRouteObservations",
    ],
    "getRouteObservations",
    { wsfRequest }
  );
  const dates = ["d1", "d2", "d3", "d4", "d5", "d6", "d7"];
  const result = await getRouteObservations(
    { routeId: "6", departingId: "3", arrivingId: "4" },
    dates
  );
  assert.equal(maximum, 5);
  assert.deepEqual(
    result.map(({ date, position, vesselId, vesselName }) => [
      date,
      position,
      vesselId,
      vesselName,
    ]),
    [
      ["d1", 0.5, "25.5", "v-d1"],
      ["d3", null, "25.5", "v-d3"],
      ["d4", null, "25.5", "v-d4"],
      ["d5", null, "25.5", "v-d5"],
      ["d6", null, "25.5", "v-d6"],
      ["d7", null, "25.5", "v-d7"],
    ]
  );
  return [maximum, result.map(({ date, position }) => [date, position])];
}

// observe Promise-all rejection without cancelling or stealing surviving workers
async function observeSurvivors() {
  const mapWithConcurrency = compile(
    ["mapWithConcurrency"],
    "mapWithConcurrency",
    {}
  );
  const releases = [];
  const started = [];
  const settled = [];
  // reject one worker while every sibling remains independently releasable
  const worker = async (item) => {
    started.push(item);
    // the first claimed source item rejects the outer Promise-all barrier
    if (item === 0) throw new Error("first rejection");
    await new Promise((resolve) => releases.push(resolve));
    settled.push(item);
    return item;
  };
  const outer = mapWithConcurrency([0, 1, 2, 3, 4, 5, 6], 5, worker);
  await assert.rejects(outer, /first rejection/);
  assert.deepEqual(started, [0, 1, 2, 3, 4]);
  // release each survivor and replacement claim until the shared queue is exhausted
  while (settled.length < 6) {
    const release = releases.shift();
    assert.ok(release, "surviving worker release");
    release();
    await turn();
  }
  assert.deepEqual(started, [0, 1, 2, 3, 4, 5, 6]);
  assert.deepEqual(
    [...settled].sort((left, right) => left - right),
    [1, 2, 3, 4, 5, 6]
  );
  return [started, settled];
}

Promise.all([observeDiscovery(), observeSchedules(), observeSurvivors()])
  .then((observed) => {
    process.stdout.write(
      JSON.stringify(["normal-route-daily-actual", observed]) + "\n"
    );
  })
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
