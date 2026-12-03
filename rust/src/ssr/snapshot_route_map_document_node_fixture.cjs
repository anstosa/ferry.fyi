"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const OBSERVED_AT = "2026-03-31T23:33:20.000Z";
const CASES = [
  "terminal-value",
  "terminal-empty",
  "mate-not-found",
  "mate-warming",
];

// collect nested AST nodes satisfying one reviewed predicate
function collect(root, predicate) {
  const matches = [];
  // preserve source traversal order
  function visit(node) {
    // retain only nodes owned by the requested boundary
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// compile one type-only-import module without loading the application
function inert(filename) {
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    fileName: filename,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  // refuse syntax drift before executing reviewed pure helpers
  if (result.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(result.diagnostics, "/fixture", "\n"));
  }
  const record = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
  return record.exports;
}

// compile the exact complete snapshot object expression from the loader
function snapshotBuilder() {
  const filename =
    process.env.PUBLIC_SNAPSHOT_FILE ?? "/fixture/publicSnapshot.ts";
  const parsed = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const candidates = collect(
    parsed,
    (node) =>
      ts.isCallExpression(node) &&
      node.expression.getText(parsed) === "assertPublicSsrSnapshot" &&
      node.arguments.length >= 1 &&
      ts.isObjectLiteralExpression(node.arguments[0]) &&
      node.arguments[0].getText(parsed).includes("routeId: match.route.id") &&
      node.arguments[0].getText(parsed).includes("sources,")
  );
  assert.equal(candidates.length, 1, "complete snapshot expression drifted");
  const expression = candidates[0].arguments[0].getText(parsed);
  const source = `
    const PUBLIC_SSR_SNAPSHOT_VERSION = 6;
    const buildSnapshot = ({ canonicalHost, indexability, match, metadata, observedAt, sources }) => (${expression});
  `;
  const result = ts.transpileModule(
    `${source}\nmodule.exports = { buildSnapshot };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // refuse syntax drift in the extracted complete object
  if (result.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(result.diagnostics, "/fixture", "\n"));
  }
  const record = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
  return record.exports.buildSnapshot;
}

const seo = inert(process.env.SEO_FILE ?? "/fixture/seo.ts");
const routes = inert(process.env.ROUTES_FILE ?? "/fixture/ssrRoutes.ts");
const buildSnapshot = snapshotBuilder();

const identities = {
  clinton: { abbreviation: "CLI", id: "5", name: 'Clinton é "α"' },
  mukilteo: { abbreviation: "MUK", id: "14", name: "Mukilteo / 東京" },
  seattle: { abbreviation: "SEA", id: "7", name: "Seattle «雪»" },
  bainbridge: { abbreviation: "BBG", id: "3", name: "Bainbridge &  " },
  bremerton: { abbreviation: "BMT", id: "4", name: "Bremerton" },
};

// construct the exact minimal terminal projection key order
function terminal(identity, mates) {
  return {
    abbreviation: identity.abbreviation,
    id: identity.id,
    name: identity.name,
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

// construct one exact value or unavailable vessel source
function vessels(status) {
  // a value source retains all present optional live fields
  if (status === "value") {
    return {
      outcome: "value",
      observedAt: OBSERVED_AT,
      sourceUpdatedAt: null,
      value: [
        {
          abbreviation: "TOK",
          id: "v1",
          inMaintenance: false,
          inService: true,
          name: 'M/V "東京"',
          speed: 12.5,
          heading: 0,
          isAtDock: false,
          location: { latitude: 47.602, longitude: -122.338 },
        },
      ],
    };
  }
  // canonical empty includes its exact empty public value
  if (status === "empty") {
    return {
      outcome: "empty",
      observedAt: OBSERVED_AT,
      sourceUpdatedAt: null,
      value: [],
    };
  }
  // not-found is stable source unavailability for the held schedule
  if (status === "not-found") {
    return {
      outcome: "authoritatively-unavailable",
      observedAt: OBSERVED_AT,
      reason: "source-unavailable",
      sourceUpdatedAt: null,
    };
  }
  assert.equal(status, "warming");
  return {
    outcome: "transiently-unavailable",
    observedAt: OBSERVED_AT,
    reason: "warming",
    sourceUpdatedAt: null,
  };
}

// construct empty or value notices through the loader's source shape
function notices(value) {
  const empty =
    value.announcements.length === 0 &&
    !value.maintenance.enabled &&
    value.maintenance.message === "";
  return {
    outcome: empty ? "empty" : "value",
    observedAt: OBSERVED_AT,
    sourceUpdatedAt: null,
    value,
  };
}

// produce one exact actual metadata/manifest snapshot object
function snapshot(name) {
  const mateRoute = name.startsWith("mate-");
  const departureIdentity = mateRoute ? identities.seattle : identities.clinton;
  const arrivalIdentity = mateRoute ? identities.bainbridge : identities.mukilteo;
  const departureSlug = mateRoute ? "seattle" : "clinton";
  const arrivalSlug = mateRoute ? "bainbridge" : "mukilteo";
  const routeId = mateRoute ? "mate-map" : "terminal-map";
  const path = mateRoute ? "/seattle/bainbridge/map" : "/clinton/map";
  const departureMates = mateRoute
    ? [identities.bainbridge, identities.bremerton]
    : [identities.mukilteo];
  const arrivalMates = mateRoute ? [identities.seattle] : [identities.clinton];
  const metadata = seo.getRouteSeoMetadata(
    {
      mates: departureMates,
      name: departureIdentity.name,
      slug: departureSlug,
    },
    { name: arrivalIdentity.name, slug: arrivalSlug },
    "map",
    false
  );
  const manifest = routes.getPublicSsrRouteDefinition(routeId);
  assert.deepEqual(manifest.allowedQuery, []);
  assert.deepEqual(manifest.requiredSources, ["route", "vessels", "notices"]);
  assert.equal(manifest.path, mateRoute ? "/:terminalSlug/:mateSlug/map" : "/:terminalSlug/map");
  const vesselStatus = name.slice(name.indexOf("-") + 1);
  const publicNotices =
    name === "mate-not-found"
      ? {
          announcements: [
            { body: "Map notice 雪", id: "map-notice", title: "Locations" },
          ],
          maintenance: { enabled: true, message: "Planned" },
        }
      : { announcements: [], maintenance: { enabled: false, message: "" } };
  const sources = {
    route: {
      outcome: "value",
      observedAt: OBSERVED_AT,
      sourceUpdatedAt: null,
      value: {
        mate: terminal(arrivalIdentity, arrivalMates),
        terminal: terminal(departureIdentity, departureMates),
      },
    },
    vessels: vessels(vesselStatus),
    notices: notices(publicNotices),
  };
  assert.deepEqual(Object.keys(sources), manifest.requiredSources);
  assert.equal(Object.hasOwn(sources, "ad"), false);
  const indexability = routes.resolvePublicSsrIndexability(
    manifest,
    metadata,
    false
  );
  assert.equal(indexability, "indexable");
  return buildSnapshot({
    canonicalHost: "ferry.fyi",
    indexability,
    match: {
      canonicalPath: path,
      params: {
        terminalSlug: departureSlug,
        ...(mateRoute ? { mateSlug: arrivalSlug } : {}),
      },
      query: { values: {} },
      route: { id: routeId },
    },
    metadata,
    observedAt: OBSERVED_AT,
    sources,
  });
}

// emit deterministic case names or exact complete snapshot bytes
function main() {
  const mode = process.argv[2];
  // inputs mode supplies the Rust oracle's case order
  if (mode === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(mode, "--observe");
  // observe every paired route and source-outcome case
  for (const name of CASES) {
    process.stdout.write(`${name}\t${JSON.stringify(snapshot(name))}\n`);
  }
}

main();
