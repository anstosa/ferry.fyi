"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const OBSERVED_MILLIS = 1_775_000_000_000;
const CASES = [
  "terminal-empty",
  "terminal-value",
  "terminal-empty-finite",
  "mate-empty",
];

// format compiler diagnostics without importing the application
function diagnostics(filename, values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// compile reviewed source text without executing its application module
function compileSource(filename, source, exports, parameters = {}) {
  const result = ts.transpileModule(
    `${source}\nmodule.exports = { ${exports.join(", ")} };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // reject syntax drift rather than widening the oracle
  if (result.diagnostics?.length) {
    throw new Error(diagnostics(filename, result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  const parameterNames = Object.keys(parameters);
  compileFunction(
    result.outputText,
    ["module", "exports", "require", ...parameterNames],
    { filename }
  )(
    moduleRecord,
    moduleRecord.exports,
    (name) => assert.fail(`closed source imported dependency: ${name}`),
    ...Object.values(parameters)
  );
  return moduleRecord.exports;
}

// collect every AST node satisfying one reviewed predicate
function collect(root, predicate) {
  const matches = [];
  // inspect nested loader-local declarations and assignments
  function visit(node) {
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// locate one exact variable initializer by name and structure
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

// locate one exact source assignment's right-hand expression
function assignment(parsed, property, predicate = () => true) {
  const matches = collect(
    parsed,
    (node) =>
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
      node.left.getText(parsed) === `sources.${property}` &&
      predicate(node.right)
  );
  assert.equal(matches.length, 1, `${property} assignment drifted`);
  return matches[0].right.getText(parsed);
}

// compile the canonical ad placement and equality helpers
function adHelpers() {
  const adsFile = "/fixture/ads.ts";
  const adsText = fs.readFileSync(adsFile, "utf8");
  const ads = ts.createSourceFile(
    adsFile,
    adsText,
    ts.ScriptTarget.ES2022,
    true
  );
  const safePattern = initializer(ads, "safeTerminalIdPattern");
  const getAdPlacementKey = initializer(
    ads,
    "getAdPlacementKey",
    ts.isArrowFunction
  );
  const placementFile = "/fixture/ssrAdPlacement.ts";
  const placementText = fs.readFileSync(placementFile, "utf8");
  const placement = ts.createSourceFile(
    placementFile,
    placementText,
    ts.ScriptTarget.ES2022,
    true
  );
  const slots = initializer(placement, "AD_SLOT_FOR_VIEW");
  const getBinding = initializer(
    placement,
    "getPublicSsrAdPlacementBinding",
    ts.isArrowFunction
  );
  const sameBinding = initializer(
    placement,
    "samePublicSsrAdPlacementBinding",
    ts.isArrowFunction
  );
  return compileSource(
    placementFile,
    `
      const safeTerminalIdPattern = ${safePattern};
      const getAdPlacementKey = ${getAdPlacementKey};
      const AD_SLOT_FOR_VIEW = ${slots};
      const getPublicSsrAdPlacementBinding = ${getBinding};
      const samePublicSsrAdPlacementBinding = ${sameBinding};
    `,
    ["getPublicSsrAdPlacementBinding", "samePublicSsrAdPlacementBinding"]
  );
}

class PublicSsrIntegrityFailure extends Error {}

// compile the exact camera route's source builders and assignments
function routeAssembler() {
  const filename = "/fixture/publicSnapshot.ts";
  const text = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    text,
    ts.ScriptTarget.ES2022,
    true
  );
  const iso = initializer(parsed, "iso", ts.isArrowFunction);
  const cameraFrames = initializer(parsed, "cameraFrames", ts.isArrowFunction);
  const source = initializer(
    parsed,
    "source",
    (node) => ts.isArrowFunction(node) && node.parameters.length === 3
  );
  const empty = initializer(
    parsed,
    "empty",
    (node) => ts.isArrowFunction(node) && node.parameters.length === 1
  );
  const noticeSource = initializer(parsed, "noticeSource", ts.isArrowFunction);
  const adSource = initializer(parsed, "adSource", ts.isArrowFunction);
  const routeSelection = assignment(parsed, "route", (node) =>
    node.getText(parsed).includes("selected.payload")
  );
  const cameraSelection = assignment(parsed, "cameraFrames");
  const compiled = `
    const iso = ${iso};
    const cameraFrames = ${cameraFrames};
    const assembleCameraRouteSources = async (fixture) => {
      const observedAt = new Date(fixture.observedAtMillis).toISOString();
      const source = ${source};
      const empty = ${empty};
      const noticeSource = ${noticeSource};
      const input = {
        adServingBinding: fixture.injectedBinding,
        fixedClock: new Date(fixture.observedAtMillis),
      };
      const services = {
        getAdCreative: async () => fixture.serviceCreative,
      };
      const from = async (_key, operation) => operation();
      const adSource = ${adSource};
      const sources = {};
      const selected = { payload: fixture.routePayload };
      sources.route = ${routeSelection};
      const adPlacementBinding = fixture.expectedBinding;
      if (adPlacementBinding) {
        sources.ad = await adSource(adPlacementBinding);
      }
      const frames = fixture.frames;
      const publicNotices = fixture.notices;
      const framePayload = cameraFrames(frames);
      sources.cameraFrames = ${cameraSelection};
      sources.notices = noticeSource(publicNotices);
      return sources;
    };
  `;
  return compileSource(filename, compiled, ["assembleCameraRouteSources"], {
    DateTime,
    PUBLIC_SSR_EMPTY_DATA: {
      cameraFrames: { frames: {}, sourceUpdatedAt: null },
      notices: {
        announcements: [],
        maintenance: { enabled: false, message: "" },
      },
    },
    PublicSsrIntegrityFailure,
    samePublicSsrAdPlacementBinding:
      adHelpers().samePublicSsrAdPlacementBinding,
  }).assembleCameraRouteSources;
}

const { getPublicSsrAdPlacementBinding } = adHelpers();
const assembleSources = routeAssembler();

// compile the exact route SEO projection and current indexability decision
function seoHelpers() {
  const seoFile = "/fixture/seo.ts";
  const seoText = fs.readFileSync(seoFile, "utf8");
  const seo = ts.createSourceFile(
    seoFile,
    seoText,
    ts.ScriptTarget.ES2022,
    true
  );
  const appName = initializer(seo, "SEO_APP_NAME");
  const webPage = initializer(seo, "getWebPageSchema", ts.isArrowFunction);
  const routeCopy = initializer(seo, "getRoutePageCopy", ts.isArrowFunction);
  const routeMetadata = initializer(
    seo,
    "getRouteSeoMetadata",
    ts.isArrowFunction
  );
  const routesFile = "/fixture/ssrRoutes.ts";
  const routesText = fs.readFileSync(routesFile, "utf8");
  const routes = ts.createSourceFile(
    routesFile,
    routesText,
    ts.ScriptTarget.ES2022,
    true
  );
  const indexability = initializer(
    routes,
    "resolvePublicSsrIndexability",
    ts.isArrowFunction
  );
  return compileSource(
    seoFile,
    `
      const SEO_APP_NAME = ${appName};
      const getWebPageSchema = ${webPage};
      const getRoutePageCopy = ${routeCopy};
      const getRouteSeoMetadata = ${routeMetadata};
      const resolvePublicSsrIndexability = ${indexability};
    `,
    ["getRouteSeoMetadata", "resolvePublicSsrIndexability"]
  );
}

// compile the exact final snapshot object construction
function snapshotAssembler() {
  const filename = "/fixture/publicSnapshot.ts";
  const text = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    text,
    ts.ScriptTarget.ES2022,
    true
  );
  const snapshot = initializer(
    parsed,
    "snapshot",
    (node) =>
      ts.isCallExpression(node) &&
      node.getText(parsed).includes("routeId: match.route.id") &&
      node.getText(parsed).includes("sources,")
  );
  const helpers = seoHelpers();
  const compiled = `
    const assembleCameraSnapshot = (fixture, sources) => {
      const canonicalHost = fixture.canonicalHost;
      const match = fixture.match;
      const observedAt = new Date(fixture.observedAtMillis).toISOString();
      const selectedSeed = fixture.selectedSeed;
      const mateSlug = fixture.mateSlug;
      const dynamicSeo = getRouteSeoMetadata(
        {
          mates: selectedSeed.terminal.mates ?? [],
          name: selectedSeed.terminal.name,
          slug: match.params.terminalSlug,
        },
        { name: selectedSeed.mate.name, slug: mateSlug },
        match.route.view,
        Boolean(match.query.values.date)
      );
      const metadata = dynamicSeo;
      const publicLeaderboards = undefined;
      const indexability = resolvePublicSsrIndexability(
        match.route,
        metadata,
        publicLeaderboards
      );
      const resolver = undefined;
      const snapshot = ${snapshot};
      return snapshot;
    };
  `;
  return compileSource(filename, compiled, ["assembleCameraSnapshot"], {
    assertPublicSsrSnapshot: (value) => value,
    getRouteSeoMetadata: helpers.getRouteSeoMetadata,
    PUBLIC_SSR_SNAPSHOT_VERSION: 6,
    resolvePublicSsrIndexability: helpers.resolvePublicSsrIndexability,
  }).assembleCameraSnapshot;
}

const assembleSnapshot = snapshotAssembler();

// construct one public terminal in the exact toTerminal insertion order
function terminal(abbreviation, id, name, mates) {
  return {
    abbreviation,
    id,
    name,
    bulletins: [],
    cameras: [],
    hasElevator: true,
    hasFood: false,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: true,
    info: {},
    location: {
      address: null,
      latitude: 47.9,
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

// construct one public camera frame input row
function frame(id) {
  return {
    cameraId: id,
    checkedAt: 1_775_000_000,
    error: null,
    frameToken: "public-token",
    frameUpdatedAt: 1_774_999_999,
    imageUrl: `https://ferry.fyi/${id}.jpg`,
    isStale: false,
  };
}

// construct one anonymous public creative
function creative(placementKey) {
  return {
    advertiserName: "Ferry FYI",
    body: "Plan a trip",
    campaignId: "fixture",
    headline: "Sail today",
    placementKey,
    targetUrl: "https://ferry.fyi/about",
  };
}

// construct one exact canonical route and directional binding
function routeBinding(routeId, canonicalPath, departureId, arrivalId) {
  const match = {
    canonicalPath,
    route: { id: routeId, view: "cameras" },
  };
  return getPublicSsrAdPlacementBinding(match, {
    arrivalTerminalId: arrivalId,
    departureTerminalId: departureId,
  });
}

// construct one closed settled-input camera source case
function fixture(name) {
  const mateRoute = name === "mate-empty";
  const departure = mateRoute
    ? { abbreviation: "ANA", id: "1", name: "Anacortes" }
    : { abbreviation: "CLI", id: "5", name: "Clinton" };
  const arrival = mateRoute
    ? { abbreviation: "LPZ", id: "13", name: "Lopez Island" }
    : { abbreviation: "MUK", id: "14", name: "Mukilteo" };
  const routeId = mateRoute ? "mate-cameras" : "terminal-cameras";
  const canonicalPath = mateRoute
    ? "/anacortes/lopez/cameras"
    : "/clinton/cameras";
  const expectedBinding = routeBinding(
    routeId,
    canonicalPath,
    departure.id,
    arrival.id
  );
  const publicCreative =
    name === "terminal-value" ? creative(expectedBinding.placementKey) : null;
  const frames =
    name === "terminal-value"
      ? {
          frames: { "camera-雪": frame("camera-雪") },
          sourceUpdatedAt: 1_774_999_999,
        }
      : {
          frames: {},
          sourceUpdatedAt: name === "terminal-empty-finite" ? 1.2345 : null,
        };
  const notices =
    name === "terminal-value"
      ? {
          announcements: [
            { body: "Service update", id: "notice-雪", title: "Cameras" },
          ],
          maintenance: { enabled: true, message: "Expected maintenance" },
        }
      : { announcements: [], maintenance: { enabled: false, message: "" } };
  const injectedBinding = {
    ...expectedBinding,
    creative: publicCreative,
    fingerprint: "fixture",
  };
  const departureIdentity = {
    abbreviation: departure.abbreviation,
    id: departure.id,
    name: departure.name,
  };
  const arrivalIdentity = {
    abbreviation: arrival.abbreviation,
    id: arrival.id,
    name: arrival.name,
  };
  const otherMate = {
    abbreviation: "FRS",
    id: "10",
    name: "Friday Harbor",
  };
  const terminalMates = mateRoute
    ? [arrivalIdentity, otherMate]
    : [arrivalIdentity];
  const routePayload = {
    mate: terminal(arrival.abbreviation, arrival.id, arrival.name, [
      departureIdentity,
    ]),
    terminal: terminal(
      departure.abbreviation,
      departure.id,
      departure.name,
      terminalMates
    ),
  };
  return {
    canonicalHost: "ferry.fyi",
    expectedBinding,
    frames,
    injectedBinding,
    match: {
      canonicalPath,
      params: {
        terminalSlug: mateRoute ? "anacortes" : "clinton",
        ...(mateRoute ? { mateSlug: "lopez" } : {}),
      },
      query: { values: {} },
      route: {
        id: routeId,
        indexabilityPolicy: "seo",
        view: "cameras",
      },
    },
    mateSlug: mateRoute ? "lopez" : "mukilteo",
    notices,
    observedAtMillis: OBSERVED_MILLIS,
    routePayload,
    selectedSeed: {
      mate: routePayload.mate,
      terminal: routePayload.terminal,
    },
    serviceCreative: publicCreative,
  };
}

// observe one exact whole camera snapshot
async function observe(name) {
  const value = fixture(name);
  const sources = await assembleSources(value);
  const snapshot = assembleSnapshot(value, sources);
  return `${name}\t${Buffer.from(JSON.stringify(snapshot), "utf8").toString("hex")}`;
}

// emit either the closed input list or exact observations
async function main() {
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const observations = [];
  // await each case in deterministic input order
  for (const name of CASES) {
    observations.push(await observe(name));
  }
  process.stdout.write(`${observations.join("\n")}\n`);
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
