"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const OBSERVED_MILLIS = 1775000000000;
const CASES = [
  "clinton-empty-anonymous",
  "clinton-value-creative",
  "seattle-first-empty",
  "seattle-first-value-creative",
  "store-new-first-empty-anonymous",
  "self-first-empty-anonymous",
  "unicode-empty",
  "unicode-value-creative",
];

// format compiler diagnostics without importing the application
function diagnostics(values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// collect every nested AST node satisfying one closed predicate
function collect(root, predicate) {
  const matches = [];
  // inspect only declarations and statements selected by the caller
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

// extract route, selected ad, and the terminal view's final notice statement
function terminalStatements(parsed) {
  const scheduleBranches = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText(parsed) === 'match.route.view === "schedule"'
  );
  assert.equal(scheduleBranches.length, 1, "schedule branch drifted");
  const schedule = scheduleBranches[0];
  const parent = schedule.parent;
  assert.ok(ts.isBlock(parent), "directional branch parent drifted");
  const index = parent.statements.indexOf(schedule);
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
  let tail = schedule.elseStatement;
  // walk the exact view chain to its terminal-details fallback
  while (tail && ts.isIfStatement(tail)) {
    tail = tail.elseStatement;
  }
  assert.ok(tail && ts.isBlock(tail), "terminal fallback disappeared");
  assert.equal(tail.statements.length, 1, "terminal fallback shape drifted");
  assert.equal(
    tail.statements[0].getText(parsed),
    "sources.notices = noticeSource(await notices());",
    "terminal notice statement drifted"
  );
  return [...prefix, tail.statements[0]]
    .map((statement) => statement.getText(parsed))
    .join("\n");
}

// compile only actual TypeScript projection fragments in a sterile function
function compileProjection() {
  const parse = (path) =>
    ts.createSourceFile(
      path,
      fs.readFileSync(path, "utf8"),
      ts.ScriptTarget.ES2022,
      true
    );
  const publicAst = parse("/fixture/publicSnapshot.ts");
  const contractAst = parse("/fixture/ssr.ts");
  const adsAst = parse("/fixture/ads.ts");
  const adAst = parse("/fixture/ssrAdPlacement.ts");
  const seoAst = parse("/fixture/seo.ts");
  const routesAst = parse("/fixture/ssrRoutes.ts");
  const source = `
const PUBLIC_SSR_EMPTY_DATA = ${initializer(contractAst, "PUBLIC_SSR_EMPTY_DATA")};
const PUBLIC_SSR_SNAPSHOT_VERSION = ${initializer(contractAst, "PUBLIC_SSR_SNAPSHOT_VERSION")};
const safeTerminalIdPattern = ${initializer(adsAst, "safeTerminalIdPattern")};
const getAdPlacementKey = ${initializer(adsAst, "getAdPlacementKey", ts.isArrowFunction)};
const AD_SLOT_FOR_VIEW = ${initializer(adAst, "AD_SLOT_FOR_VIEW")};
const getPublicSsrAdPlacementBinding = ${initializer(adAst, "getPublicSsrAdPlacementBinding", ts.isArrowFunction)};
const samePublicSsrAdPlacementBinding = ${initializer(adAst, "samePublicSsrAdPlacementBinding", ts.isArrowFunction)};
const SEO_APP_NAME = ${initializer(seoAst, "SEO_APP_NAME")};
const getWebPageSchema = () => ({});
const getTerminalSeoMetadata = ${initializer(seoAst, "getTerminalSeoMetadata", ts.isArrowFunction)};
const resolvePublicSsrIndexability = ${initializer(routesAst, "resolvePublicSsrIndexability", ts.isArrowFunction)};
const assertPublicSsrSnapshot = (value) => value;
const convert = (value) => value;
const toTerminal = ${initializer(publicAst, "toTerminal", ts.isArrowFunction)};
const iso = ${initializer(publicAst, "iso", ts.isArrowFunction)};
const required = ${initializer(publicAst, "required", ts.isArrowFunction)};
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
      mate: toTerminal(scenario.mate, "2026-03-31"),
      terminal: toTerminal(scenario.terminal, "2026-03-31"),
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
  ${terminalStatements(publicAst)}
  const metadata = getTerminalSeoMetadata({
    name: selected.terminal.name,
    slug: match.params.terminalSlug,
  });
  const canonicalHost = "ferry.fyi";
  const leaderboardIndexingEnabled = false;
  const indexability = resolvePublicSsrIndexability(
    match.route,
    metadata,
    leaderboardIndexingEnabled
  );
  const resolver = {};
  return assertPublicSsrSnapshot(
    ${snapshotObject(publicAst)},
    resolver
  );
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
  // unsupported syntax drift must fail instead of using a local substitute
  if (result.diagnostics?.length) {
    throw new Error(diagnostics(result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "OBSERVED_MILLIS"], {
    filename: "/fixture/extracted.js",
  })(moduleRecord, moduleRecord.exports, OBSERVED_MILLIS);
  return moduleRecord.exports.project;
}

// construct one raw terminal accepted by the actual terminal projector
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
    slug: identity.slug,
    terminalUrl: null,
    vesselWatchUrl: null,
    waitTimes: [],
  };
}

// build one exact canonical terminal-only branch case
function scenario(name) {
  const clinton = { abbreviation: "CLI", id: "5", name: "Clinton", slug: "clinton" };
  const mukilteo = { abbreviation: "MUK", id: "14", name: "Mukilteo", slug: "mukilteo" };
  const seattle = { abbreviation: "SEA", id: "7", name: "Seattle", slug: "seattle" };
  const bainbridge = { abbreviation: "BBG", id: "3", name: "Bainbridge", slug: "bainbridge" };
  const bremerton = { abbreviation: "BMT", id: "4", name: "Bremerton", slug: "bremerton" };
  const storeNewMate = {
    abbreviation: "UNK",
    id: "store_new_mate",
    name: "Store New Mate",
    slug: "store-new-mate",
  };
  const unicode = { ...clinton, name: 'Clinton “雪” & \u2028 \\ "dock"' };
  const isSeattle = name.startsWith("seattle-");
  const isStoreNew = name.startsWith("store-new-");
  const isSelf = name.startsWith("self-");
  const isUnicode = name.startsWith("unicode-");
  const terminalIdentity = isSeattle ? seattle : isUnicode ? unicode : clinton;
  const mateIdentity = isSeattle
    ? bainbridge
    : isStoreNew
      ? storeNewMate
      : isSelf
        ? clinton
        : mukilteo;
  const terminalMates = isSeattle
    ? [bainbridge, bremerton]
    : isStoreNew
      ? [storeNewMate, mukilteo]
      : isSelf
        ? [clinton]
        : [mukilteo];
  const mateMates = isSeattle ? [seattle] : [clinton];
  const terminalValue = terminal(terminalIdentity, terminalMates);
  const mateValue = terminal(mateIdentity, mateMates);
  const slug = terminalIdentity.slug;
  const placementKey = `terminal--${terminalValue.id}--${mateValue.id}`;
  const hasCreative = name.endsWith("-creative");
  const hasNotice = name.includes("value");
  return {
    creative: hasCreative
      ? {
          advertiserName: "Ferry FYI 雪",
          body: "Terminal planning",
          campaignId: "terminal-document",
          headline: "Plan the dock",
          placementKey,
          targetUrl: "https://ferry.fyi/about",
        }
      : null,
    match: {
      canonicalPath: `/${slug}/terminal`,
      params: { terminalSlug: slug },
      query: { values: {} },
      route: {
        id: "terminal-details",
        indexabilityPolicy: "seo",
        view: "terminal",
      },
    },
    mate: mateValue,
    services: {
      getAdCreative: async () => {
        throw new Error("injected ad must not be reread");
      },
      getContent: async () => ({
        announcements: hasNotice
          ? [{ body: "Terminal notice 雪", id: "terminal-notice", title: "Dock" }]
          : [],
        maintenance: {
          enabled: hasNotice,
          message: hasNotice ? "Planned" : "",
        },
      }),
    },
    terminal: terminalValue,
  };
}

// execute only the two deterministic checker modes
async function main() {
  // inputs mode gives Rust the same closed case order
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const project = compileProjection();
  // preserve case order across asynchronous source fragments
  for (const name of CASES) {
    process.stdout.write(`${JSON.stringify(await project(scenario(name)))}\n`);
  }
}

// surface fixture drift as a failed checker command
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
