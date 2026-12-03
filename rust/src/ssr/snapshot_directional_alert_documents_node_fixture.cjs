"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const OBSERVED_AT = "2026-03-31T23:33:20.000Z";
const CASES = [
  "terminal-alerts-value",
  "mate-alerts-empty",
  "terminal-subscribe",
  "mate-subscribe",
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

// extract the complete snapshot object, exact guidance, and both source branches
function actualBoundaries() {
  const filename = process.env.PUBLIC_SNAPSHOT_FILE ?? "/fixture/publicSnapshot.ts";
  const sourceText = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    sourceText,
    ts.ScriptTarget.ES2022,
    true
  );
  const snapshots = collect(
    parsed,
    (node) =>
      ts.isCallExpression(node) &&
      node.expression.getText(parsed) === "assertPublicSsrSnapshot" &&
      node.arguments.length >= 1 &&
      ts.isObjectLiteralExpression(node.arguments[0]) &&
      node.arguments[0].getText(parsed).includes("routeId: match.route.id") &&
      node.arguments[0].getText(parsed).includes("sources,")
  );
  assert.equal(snapshots.length, 1, "complete snapshot expression drifted");
  const guidance = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === "DEFAULT_ALERT_GUIDANCE" &&
      node.initializer &&
      ts.isObjectLiteralExpression(node.initializer)
  );
  assert.equal(guidance.length, 1, "default alert guidance drifted");
  const branches = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      [
        'match.route.view === "alerts"',
        'match.route.view === "subscribe"',
      ].includes(node.expression.getText(parsed))
  );
  assert.equal(branches.length, 2, "directional alert branches drifted");
  const expression = snapshots[0].arguments[0].getText(parsed);
  const guidanceExpression = guidance[0].initializer.getText(parsed);
  const alertsBlock = branches
    .find((branch) => branch.expression.getText(parsed).includes('"alerts"'))
    .thenStatement.getText(parsed);
  const subscribeBlock = branches
    .find((branch) => branch.expression.getText(parsed).includes('"subscribe"'))
    .thenStatement.getText(parsed);
  const source = `
    const PUBLIC_SSR_SNAPSHOT_VERSION = 6;
    const DEFAULT_ALERT_GUIDANCE = ${guidanceExpression};
    const buildSnapshot = ({ canonicalHost, indexability, match, metadata, observedAt, sources }) => (${expression});
    const runAlerts = async ({ empty, noticeSource, notices, selected, source, sources }) => ${alertsBlock};
    const runSubscribe = async ({ noticeSource, notices, source, sources }) => ${subscribeBlock};
  `;
  const result = ts.transpileModule(
    `${source}\nmodule.exports = { buildSnapshot, DEFAULT_ALERT_GUIDANCE, runAlerts, runSubscribe };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // refuse syntax drift in every extracted production expression
  if (result.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(result.diagnostics, "/fixture", "\n"));
  }
  const record = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
  return record.exports;
}

const seo = inert(process.env.SEO_FILE ?? "/fixture/seo.ts");
const routes = inert(process.env.ROUTES_FILE ?? "/fixture/ssrRoutes.ts");
const actual = actualBoundaries();

const identities = {
  clinton: { abbreviation: "CLI", id: "5", name: 'Clinton é "α"' },
  mukilteo: { abbreviation: "MUK", id: "14", name: "Mukilteo / 東京" },
  seattle: { abbreviation: "SEA", id: "7", name: "Seattle «雪»" },
  bainbridge: { abbreviation: "BBG", id: "3", name: "Bainbridge &  " },
  bremerton: { abbreviation: "BMT", id: "4", name: "Bremerton" },
};
const bulletin = {
  bodyHTML: "<p>Service 雪</p>",
  bodyText: "Service 雪",
  date: 1775000001,
  level: "info",
  routePrefix: "CLI-MUK",
  terminalId: "5",
  title: 'Sailing "notice"',
  url: "https://ferry.fyi/clinton/alerts",
};
const announcement = {
  body: "Alert notice 雪",
  id: "alert-notice",
  title: "Service",
};

// construct the exact minimal terminal projection key order
function terminal(identity, mates, bulletins) {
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

// construct the exact live source helper envelope
function source(_key, value) {
  return {
    outcome: "value",
    observedAt: OBSERVED_AT,
    sourceUpdatedAt: null,
    value,
  };
}

// construct the exact canonical empty helper envelope
function empty(key) {
  assert.ok(key === "bulletins" || key === "notices");
  return {
    outcome: "empty",
    observedAt: OBSERVED_AT,
    sourceUpdatedAt: null,
    value: key === "bulletins" ? [] : emptyNotices,
  };
}

const emptyNotices = {
  announcements: [],
  maintenance: { enabled: false, message: "" },
};

// apply the exact notice source policy from the production loader
function noticeSource(value) {
  const isEmpty =
    value.announcements.length === 0 &&
    !value.maintenance.enabled &&
    value.maintenance.message === "";
  return isEmpty ? empty("notices") : source("notices", value);
}

// produce one exact actual metadata, manifest, branch, and snapshot object
async function snapshot(name) {
  const alerts = name.includes("alerts");
  const mateRoute = name.startsWith("mate-");
  const view = alerts ? "alerts" : "subscribe";
  const departureIdentity = mateRoute ? identities.seattle : identities.clinton;
  const arrivalIdentity = mateRoute ? identities.bainbridge : identities.mukilteo;
  const departureSlug = mateRoute ? "seattle" : "clinton";
  const arrivalSlug = mateRoute ? "bainbridge" : "mukilteo";
  const routeId = `${mateRoute ? "mate" : "terminal"}-${view}`;
  const path = mateRoute
    ? `/${departureSlug}/${arrivalSlug}/${view}`
    : `/${departureSlug}/${view}`;
  const departureMates = mateRoute
    ? [identities.bremerton, identities.bainbridge]
    : [identities.mukilteo];
  const arrivalMates = mateRoute ? [identities.seattle] : [identities.clinton];
  const bulletins = name === "terminal-alerts-value" ? [bulletin] : [];
  const terminalValue = terminal(departureIdentity, departureMates, bulletins);
  const mateValue = terminal(arrivalIdentity, arrivalMates, []);
  const metadata = seo.getRouteSeoMetadata(
    {
      mates: departureMates,
      name: departureIdentity.name,
      slug: departureSlug,
    },
    { name: arrivalIdentity.name, slug: arrivalSlug },
    view,
    false
  );
  const manifest = routes.getPublicSsrRouteDefinition(routeId);
  assert.deepEqual(manifest.allowedQuery, []);
  assert.deepEqual(
    manifest.requiredSources,
    alerts
      ? ["route", "bulletins", "notices"]
      : ["route", "alertGuidance", "notices"]
  );
  const publicNotices =
    name === "terminal-alerts-value"
      ? {
          announcements: [announcement],
          maintenance: { enabled: true, message: "Planned" },
        }
      : name === "mate-subscribe"
        ? {
            announcements: [announcement],
            maintenance: { enabled: false, message: "" },
          }
        : emptyNotices;
  const sources = {
    route: source("route", { mate: mateValue, terminal: terminalValue }),
  };
  const branchInput = {
    empty,
    noticeSource,
    notices: async () => publicNotices,
    selected: { terminal: terminalValue },
    source,
    sources,
  };
  // execute the exact extracted branch rather than a maintained source model
  if (alerts) {
    await actual.runAlerts(branchInput);
  } else {
    await actual.runSubscribe(branchInput);
  }
  assert.deepEqual(Object.keys(sources), manifest.requiredSources);
  assert.equal(Object.hasOwn(sources, "ad"), false);
  const indexability = routes.resolvePublicSsrIndexability(
    manifest,
    metadata,
    false
  );
  assert.equal(indexability, "indexable");
  return actual.buildSnapshot({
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
async function main() {
  const mode = process.argv[2];
  // inputs mode supplies the Rust oracle's case order
  if (mode === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(mode, "--observe");
  // observe all four generated directional route families
  for (const name of CASES) {
    process.stdout.write(`${name}\t${JSON.stringify(await snapshot(name))}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
