"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const OBSERVED_MILLIS = 1775000000000;
const CASES = [
  "terminal-dated-catalog",
  "terminal-undated-catalog-selectors",
  "terminal-dated-no-fare",
  "terminal-undated-policy",
  "mate-dated-catalog",
  "mate-undated-catalog-selectors",
  "mate-dated-no-fare",
  "mate-undated-policy",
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

// locate the sole actual complete snapshot object passed to its validator
function snapshotObject(parsed) {
  const matches = collect(
    parsed,
    (node) =>
      ts.isCallExpression(node) &&
      node.expression.getText(parsed) === "assertPublicSsrSnapshot" &&
      node.arguments.length === 2 &&
      ts.isObjectLiteralExpression(node.arguments[0]) &&
      node.arguments[0].getText(parsed).includes("routeId: match.route.id")
  );
  assert.equal(matches.length, 1, "complete snapshot object drifted");
  return matches[0].arguments[0].getText(parsed);
}

// extract route, effective ad and only the fare-view branch statements
function directionalStatements(parsed) {
  const fareBranches = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText(parsed) === 'match.route.view === "fare"'
  );
  assert.equal(fareBranches.length, 1, "fare view branch drifted");
  const fareBranch = fareBranches[0];
  assert.ok(ts.isBlock(fareBranch.thenStatement));
  const scheduleBranches = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText(parsed) === 'match.route.view === "schedule"'
  );
  assert.equal(scheduleBranches.length, 1, "schedule view branch drifted");
  const scheduleBranch = scheduleBranches[0];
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
  return [...prefix, ...fareBranch.thenStatement.statements]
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
  const seoFile = "/fixture/seo.ts";
  const seoText = fs.readFileSync(seoFile, "utf8");
  const seoAst = ts.createSourceFile(
    seoFile,
    seoText,
    ts.ScriptTarget.ES2022,
    true
  );
  const routesFile = "/fixture/ssrRoutes.ts";
  const routesText = fs.readFileSync(routesFile, "utf8");
  const routesAst = ts.createSourceFile(
    routesFile,
    routesText,
    ts.ScriptTarget.ES2022,
    true
  );
  const sailingDayFile = "/fixture/ssrSailingDay.ts";
  const sailingDayText = fs.readFileSync(sailingDayFile, "utf8");
  const sailingDayAst = ts.createSourceFile(
    sailingDayFile,
    sailingDayText,
    ts.ScriptTarget.ES2022,
    true
  );
  const cachePolicyFile = "/fixture/ssrCachePolicy.ts";
  const cachePolicyText = fs.readFileSync(cachePolicyFile, "utf8");
  const cachePolicyAst = ts.createSourceFile(
    cachePolicyFile,
    cachePolicyText,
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
const SEO_APP_NAME = ${initializer(seoAst, "SEO_APP_NAME")};
const getWebPageSchema = () => ({});
const getRoutePageCopy = ${initializer(seoAst, "getRoutePageCopy", ts.isArrowFunction)};
const getRouteSeoMetadata = ${initializer(seoAst, "getRouteSeoMetadata", ts.isArrowFunction)};
const resolvePublicSsrIndexability = ${initializer(routesAst, "resolvePublicSsrIndexability", ts.isArrowFunction)};
const PUBLIC_SSR_SNAPSHOT_VERSION = ${initializer(contractAst, "PUBLIC_SSR_SNAPSHOT_VERSION")};
const SAILING_DAY_ZONE = ${initializer(cachePolicyAst, "SAILING_DAY_ZONE")};
const SAILING_DAY_BOUNDARY_HOUR = ${initializer(cachePolicyAst, "SAILING_DAY_BOUNDARY_HOUR")};
const getSailingDayId = ${initializer(cachePolicyAst, "getSailingDayId", ts.isArrowFunction)};
const asPacific = ${initializer(sailingDayAst, "asPacific", ts.isArrowFunction)};
const getSsrSailingDayId = ${initializer(sailingDayAst, "getSsrSailingDayId", ts.isArrowFunction)};
const assertPublicSsrSnapshot = (value) => value;
const convert = (value) => value;
const toTerminal = ${initializer(publicAst, "toTerminal", ts.isArrowFunction)};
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
  const notices = ${initializer(publicAst, "notices", ts.isArrowFunction)};
  const noticeSource = ${initializer(publicAst, "noticeSource", ts.isArrowFunction)};
  const adSource = ${initializer(publicAst, "adSource", ts.isArrowFunction)};
  const sources = {};
  ${directionalStatements(publicAst)}
  const dynamicSeo = getRouteSeoMetadata(
    {
      mates: selected.terminal.mates ?? [],
      name: selected.terminal.name,
      slug: match.params.terminalSlug,
    },
    { name: selected.mate.name, slug: selected.mate.slug },
    match.route.view,
    Boolean(match.query.values.date)
  );
  const metadata = dynamicSeo;
  const canonicalHost = "ferry.fyi";
  const leaderboardIndexingEnabled = false;
  const indexability = resolvePublicSsrIndexability(
    match.route,
    metadata,
    leaderboardIndexingEnabled
  );
  const resolver = {};
  const snapshot = assertPublicSsrSnapshot(
    ${snapshotObject(publicAst)},
    resolver
  );
  return snapshot;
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
    slug: identity.slug,
    terminalUrl: null,
    vesselWatchUrl: null,
    waitTimes: [],
  };
}

// construct one source-shaped freshness value in producer order
function freshness(fetchedAt) {
  return {
    fetchedAt,
    policyVersion: "policy-☃",
    sourceCacheFlushDate: "flush- -one",
    validFrom: "2026-01-01",
    validThrough: "2026-12-31",
  };
}

// construct optional default enrichment with nullable directional values
function defaultRates() {
  return {
    passenger: {
      oneWay: {
        amount: 9.25,
        freshness: freshness(1775000000.125),
        state: "current",
      },
      roundTrip: null,
    },
    standardVehicle: {
      oneWay: {
        amount: 0,
        freshness: freshness(1775000001),
        state: "no-fare",
      },
      roundTrip: null,
    },
  };
}

// construct one settled public service outcome for the issued fare request
function fareOutcome(name, request) {
  // reviewed policy is the only stable unavailable document source
  if (name.endsWith("-policy")) {
    return { kind: "unavailable", reason: "policy" };
  }
  const heldRequest = { ...request, roundTrip: true };
  // no-fare cases retain nullable public strings and optional default rates
  if (name.endsWith("-no-fare")) {
    const value = {
      kind: "no-fare",
      noFare: {
        freshness: freshness(1775000003),
        kind: "no-fare",
        message: null,
        request: heldRequest,
        sourceUrl: "https://example.test/fare?x=1&y=雪",
      },
    };
    // the terminal case proves the optional property remains source-shaped
    if (name.startsWith("terminal-")) {
      value.defaultRates = defaultRates();
    }
    return value;
  }
  const value = {
    catalog: {
      collectionDescription: 'Adults "all" \\ docks\n雪',
      fares: [
        {
          amount: -12.75,
          category: "walk-on\u0000rider",
          directionIndependent: false,
          id: -0.5,
          label: "Adult 🛳",
        },
      ],
      freshness: freshness(1775000000.125),
      kind: "catalog",
      request: heldRequest,
    },
    kind: "catalog",
  };
  // alternate route families prove both present and absent enrichment
  if (
    name === "terminal-dated-catalog" ||
    name === "mate-undated-catalog-selectors"
  ) {
    value.defaultRates = defaultRates();
  }
  return value;
}

// build one closed route, fare outcome, and public held-data case
function scenario(name) {
  const clinton = {
    abbreviation: "CLI",
    id: "5",
    name: "Clinton “雪”",
    slug: "clinton",
  };
  const mukilteo = {
    abbreviation: "MUK",
    id: "14",
    name: "Mukilteo & 東京",
    slug: "mukilteo",
  };
  const seattle = {
    abbreviation: "SEA",
    id: "7",
    name: "Seattle «雪»",
    slug: "seattle",
  };
  const bainbridge = {
    abbreviation: "BBG",
    id: "3",
    name: "Bainbridge & 東京",
    slug: "bainbridge",
  };
  const bremerton = {
    abbreviation: "BMT",
    id: "4",
    name: "Bremerton",
    slug: "bremerton",
  };
  const mateRoute = name.startsWith("mate-");
  const terminalIdentity = mateRoute ? seattle : clinton;
  const mateIdentity = mateRoute ? bainbridge : mukilteo;
  const terminalMates = mateRoute ? [bainbridge, bremerton] : [mukilteo];
  const mateMates = mateRoute ? [seattle] : [clinton];
  const terminalValue = terminal(terminalIdentity, terminalMates);
  const mateValue = terminal(mateIdentity, mateMates);
  const routeId = mateRoute ? "mate-fares" : "terminal-fares";
  const canonicalPath = mateRoute
    ? "/seattle/bainbridge/fare"
    : "/clinton/fare";
  const match = {
    canonicalPath,
    params: mateRoute
      ? { terminalSlug: "seattle", mateSlug: "bainbridge" }
      : { terminalSlug: "clinton" },
    query: {
      values: name.includes("-dated-") ? { date: "2026-04-01" } : {},
    },
    route: { id: routeId, indexabilityPolicy: "seo", view: "fare" },
  };
  const creative =
    name === "terminal-dated-catalog" || name === "mate-undated-policy"
      ? {
          advertiserName: "Ferry FYI",
          body: "Plan your crossing",
          campaignId: "fare-document",
          headline: "Estimate fares",
          placementKey: `fare--${terminalValue.id}--${mateValue.id}`,
          targetUrl: "https://ferry.fyi/about",
        }
      : null;
  const notices =
    name === "terminal-dated-catalog"
      ? {
          announcements: [
            {
              body: "Fare notice 雪",
              id: "fare-notice",
              title: "Prices",
            },
          ],
          maintenance: { enabled: true, message: "Planned" },
        }
      : name === "mate-undated-catalog-selectors"
        ? {
            announcements: [
              {
                body: "Fare notice 雪",
                id: "fare-notice",
                title: "Prices",
              },
            ],
            maintenance: { enabled: false, message: "" },
          }
      : {
          announcements: [],
          maintenance: { enabled: false, message: "" },
        };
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
      getFareCatalog: async (request) => fareOutcome(name, request),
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
    const snapshot = await project(scenario(name));
    const serialized = JSON.stringify(snapshot);
    assert.deepEqual(JSON.parse(serialized), snapshot, "snapshot JSON is not structural");
    process.stdout.write(`${serialized}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
