"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const OBSERVED_MILLIS = 1775000000000;
const CASES = [
  "terminal-value",
  "mate-absent",
  "mate-warming-bulletins",
  "freshness-outer-edge",
];

// format compiler diagnostics without importing either application
function diagnostics(filename, values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// collect every nested AST node satisfying one closed predicate
function collect(root, predicate) {
  const matches = [];
  // inspect loader-local declarations and branch statements
  function visit(node) {
    // retain only nodes accepted by the caller's predicate
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// locate one exact variable initializer by name and shape
function initializer(parsed, name, predicate = () => true) {
  const matches = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === name &&
      node.initializer &&
      predicate(node.initializer)
  );
  assert.equal(matches.length, 1, `${name} boundary drifted`);
  return matches[0].initializer.getText(parsed);
}

// locate one exact function declaration by name
function functionDeclaration(parsed, name) {
  const matches = collect(
    parsed,
    (node) => ts.isFunctionDeclaration(node) && node.name?.text === name
  );
  assert.equal(matches.length, 1, `${name} function drifted`);
  return matches[0].getText(parsed);
}

// locate one exact source failure class by name
function classDeclaration(parsed, name) {
  const matches = collect(
    parsed,
    (node) => ts.isClassDeclaration(node) && node.name?.text === name
  );
  assert.equal(matches.length, 1, `${name} class drifted`);
  return matches[0].getText(parsed);
}

// extract route, effective ad and only the schedule-view branch statements
function directionalStatements(parsed) {
  const scheduleBranches = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText(parsed) === 'match.route.view === "schedule"'
  );
  assert.equal(scheduleBranches.length, 1, "schedule view branch drifted");
  const scheduleBranch = scheduleBranches[0];
  assert.ok(ts.isBlock(scheduleBranch.thenStatement));
  const parent = scheduleBranch.parent;
  assert.ok(ts.isBlock(parent), "schedule branch parent drifted");
  const index = parent.statements.indexOf(scheduleBranch);
  assert.ok(index >= 3, "route/ad statements disappeared");
  const prefix = parent.statements.slice(index - 3, index);
  assert.ok(
    prefix[0].getText(parsed).startsWith("sources.route = source"),
    "route source statement drifted"
  );
  assert.ok(
    prefix[1].getText(parsed).startsWith("const adPlacementBinding"),
    "ad binding statement drifted"
  );
  assert.ok(ts.isIfStatement(prefix[2]), "ad source branch drifted");
  return [...prefix, ...scheduleBranch.thenStatement.statements]
    .map((statement) => statement.getText(parsed))
    .join("\n");
}

// compile only reviewed TypeScript fragments in a sterile VM function
function compileProjection() {
  const publicFile = "/fixture/publicSnapshot.ts";
  const publicText = fs.readFileSync(publicFile, "utf8");
  const publicAst = ts.createSourceFile(
    publicFile,
    publicText,
    ts.ScriptTarget.ES2022,
    true
  );
  const contractFile = "/fixture/ssr.ts";
  const contractText = fs.readFileSync(contractFile, "utf8");
  const contractAst = ts.createSourceFile(
    contractFile,
    contractText,
    ts.ScriptTarget.ES2022,
    true
  );
  const adFile = "/fixture/ssrAdPlacement.ts";
  const adText = fs.readFileSync(adFile, "utf8");
  const adAst = ts.createSourceFile(
    adFile,
    adText,
    ts.ScriptTarget.ES2022,
    true
  );
  const adsFile = "/fixture/ads.ts";
  const adsText = fs.readFileSync(adsFile, "utf8");
  const adsAst = ts.createSourceFile(
    adsFile,
    adsText,
    ts.ScriptTarget.ES2022,
    true
  );
  const source = `
${classDeclaration(publicAst, "PublicSsrTransientFailure")}
${classDeclaration(publicAst, "PublicSsrIntegrityFailure")}
const PUBLIC_SSR_EMPTY_DATA = ${initializer(contractAst, "PUBLIC_SSR_EMPTY_DATA")};
const safeTerminalIdPattern = ${initializer(adsAst, "safeTerminalIdPattern")};
const getAdPlacementKey = ${initializer(adsAst, "getAdPlacementKey", ts.isArrowFunction)};
const AD_SLOT_FOR_VIEW = ${initializer(adAst, "AD_SLOT_FOR_VIEW")};
const getPublicSsrAdPlacementBinding = ${initializer(adAst, "getPublicSsrAdPlacementBinding", ts.isArrowFunction)};
const samePublicSsrAdPlacementBinding = ${initializer(adAst, "samePublicSsrAdPlacementBinding", ts.isArrowFunction)};
const convert = (value) => value;
const toTerminal = ${initializer(publicAst, "toTerminal", ts.isArrowFunction)};
const toPublicSsrEstimate = ${initializer(publicAst, "toPublicSsrEstimate", ts.isArrowFunction)};
const toPublicSsrTide = ${initializer(publicAst, "toPublicSsrTide", ts.isArrowFunction)};
const toPublicSsrWeather = ${initializer(publicAst, "toPublicSsrWeather", ts.isArrowFunction)};
const toPublicSsrScheduleSlot = ${initializer(publicAst, "toPublicSsrScheduleSlot", ts.isArrowFunction)};
const toPublicSsrSchedule = ${initializer(publicAst, "toPublicSsrSchedule", ts.isArrowFunction)};
const iso = ${initializer(publicAst, "iso", ts.isArrowFunction)};
const required = ${initializer(publicAst, "required", ts.isArrowFunction)};
${functionDeclaration(publicAst, "dateFor")}
async function project(scenario) {
  const match = scenario.match;
  const services = scenario.services;
  const observedAt = new Date(OBSERVED_MILLIS).toISOString();
  const sourceDurationsMs = {};
  const monotonicClock = () => 0;
  const input = {
    adServingBinding: {
      ...getPublicSsrAdPlacementBinding(match, {
        arrivalTerminalId: scenario.mate.id,
        departureTerminalId: scenario.terminal.id,
      }),
      creative: scenario.creative,
      fingerprint: "fixture",
    },
    fixedClock: new Date(OBSERVED_MILLIS),
  };
  const selected = {
    mate: scenario.mate,
    payload: {
      mate: toTerminal(scenario.mate, "2026-04-01"),
      terminal: toTerminal(scenario.terminal, "2026-04-01"),
    },
    terminal: scenario.terminal,
  };
  const from = ${initializer(publicAst, "from", ts.isArrowFunction)};
  const content = ${initializer(publicAst, "content", ts.isArrowFunction)};
  const source = ${initializer(publicAst, "source", ts.isArrowFunction)};
  const empty = ${initializer(publicAst, "empty", ts.isArrowFunction)};
  const unavailable = ${initializer(publicAst, "unavailable", ts.isArrowFunction)};
  const transientlyUnavailable = ${initializer(publicAst, "transientlyUnavailable", ts.isArrowFunction)};
  const scheduleSource = ${initializer(publicAst, "scheduleSource", ts.isArrowFunction)};
  const notices = ${initializer(publicAst, "notices", ts.isArrowFunction)};
  const noticeSource = ${initializer(publicAst, "noticeSource", ts.isArrowFunction)};
  const adSource = ${initializer(publicAst, "adSource", ts.isArrowFunction)};
  const sources = {};
  ${directionalStatements(publicAst)}
  return sources;
}
module.exports = { project };
`;
  const result = ts.transpileModule(source, {
    fileName: "/fixture/extracted.ts",
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  // syntax or unsupported source drift must fail the checker
  if (result.diagnostics?.length) {
    throw new Error(diagnostics("/fixture/extracted.ts", result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "DateTime", "OBSERVED_MILLIS"], {
    filename: "/fixture/extracted.js",
  })(moduleRecord, moduleRecord.exports, DateTime, OBSERVED_MILLIS);
  return moduleRecord.exports.project;
}

// construct one raw terminal accepted by the actual terminal projector
function terminal(identity, mates, bulletins = []) {
  return {
    abbreviation: identity.abbreviation,
    id: identity.id,
    name: identity.name,
    bulletins,
    cameras: [],
    hasElevator: true,
    hasFood: false,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: true,
    info: {},
    location: {
      address: null,
      latitude: 47.6,
      link: null,
      longitude: -122.3,
    },
    mates,
    popularity: 1,
    routes: {},
    terminalUrl: null,
    vesselWatchUrl: null,
    waitTimes: [],
  };
}

// construct one exact available source result for an issued request
function available(request, sourceUpdatedAt) {
  return {
    schedule: {
      date: request.date,
      key: "fixture-key",
      mateId: request.arrivingId,
      slots: [],
      sourceUpdatedAt,
      terminalId: request.departingId,
      validRange: null,
    },
    status: "available",
    timestamp: 1775000000.25,
  };
}

// build one closed route, status and public held-data case
function scenario(name) {
  const clinton = { abbreviation: "CLI", id: "5", name: "Clinton" };
  const mukilteo = { abbreviation: "MUK", id: "14", name: "Mukilteo" };
  const seattle = { abbreviation: "SEA", id: "7", name: "Seattle" };
  const bainbridge = { abbreviation: "BBG", id: "3", name: "Bainbridge" };
  const bremerton = { abbreviation: "BMT", id: "4", name: "Bremerton" };
  const bulletins = [
    {
      bodyHTML: "<p>First</p>",
      bodyText: "First",
      date: 1774000000.5,
      level: "info",
      routePrefix: "Sea/Bi",
      terminalId: "7",
      title: "First bulletin",
    },
    {
      bodyHTML: "<p>Second</p>",
      bodyText: "Second",
      date: 1774000100.25,
      level: "high",
      routePrefix: "Sea/Bi",
      terminalId: "7",
      title: "Second bulletin",
      url: "https://ferry.fyi/alerts/second",
    },
  ];
  const mateRoute = name.startsWith("mate-");
  const terminalIdentity = mateRoute ? seattle : clinton;
  const mateIdentity = mateRoute ? bainbridge : mukilteo;
  const terminalMates = mateRoute ? [bainbridge, bremerton] : [mukilteo];
  const mateMates = mateRoute ? [seattle] : [clinton];
  const terminalBulletins = name === "mate-warming-bulletins" ? bulletins : [];
  const terminalValue = terminal(terminalIdentity, terminalMates, terminalBulletins);
  const mateValue = terminal(mateIdentity, mateMates);
  const routeId = mateRoute ? "mate-schedule" : "terminal-schedule";
  const canonicalPath = mateRoute ? "/seattle/bainbridge" : "/clinton";
  const match = {
    canonicalPath,
    params: mateRoute
      ? { terminalSlug: "seattle", mateSlug: "bainbridge" }
      : { terminalSlug: "clinton" },
    query: { values: { date: "2026-04-01" } },
    route: { id: routeId, view: "schedule" },
  };
  const creative =
    name === "terminal-value" || name === "mate-warming-bulletins"
      ? {
          advertiserName: "Ferry FYI",
          body: "Plan your crossing",
          campaignId: "schedule-fixture",
          headline: "Sail today",
          placementKey: `schedule--${terminalValue.id}--${mateValue.id}`,
          targetUrl: "https://ferry.fyi/about",
        }
      : null;
  const notices =
    name === "terminal-value"
      ? {
          announcements: [
            {
              body: "Schedule notice",
              id: "schedule-notice",
              title: "Sailings",
            },
          ],
          maintenance: { enabled: true, message: "Planned" },
        }
      : {
          announcements: [],
          maintenance: { enabled: false, message: "" },
        };
  const statuses =
    name === "mate-absent"
      ? ["not-found", "refreshing"]
      : name === "mate-warming-bulletins"
        ? ["warming", "not-found"]
        : ["available", "available"];
  const freshness =
    name === "freshness-outer-edge"
      ? [-8640000000000, 8640000000000]
      : [1774999999.123, 1775086399.123];
  const wsf =
    name === "terminal-value"
      ? { coreReady: true, offline: false, warming: false }
      : name === "mate-absent"
        ? { offline: true }
        : name === "mate-warming-bulletins"
          ? { coreReady: false, offline: false, warming: true }
          : { offline: false };
  let scheduleIndex = 0;
  return {
    creative,
    match,
    mate: mateValue,
    terminal: terminalValue,
    services: {
      getAdCreative: async () => {
        throw new Error("injected ad must not be reread");
      },
      getContent: async () => ({
        announcements: notices.announcements,
        maintenance: notices.maintenance,
      }),
      getSchedule: async (request) => {
        const index = scheduleIndex++;
        const status = statuses[index];
        return status === "available"
          ? available(request, freshness[index])
          : { status };
      },
      getWsfStatus: async () => wsf,
    },
  };
}

// execute only the two closed checker modes
async function main() {
  // inputs mode gives the Rust oracle the identical case order
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const project = compileProjection();
  // observe sequentially so the line order remains deterministic
  for (const name of CASES) {
    process.stdout.write(`${JSON.stringify(await project(scenario(name)))}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
