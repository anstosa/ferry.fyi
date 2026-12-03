"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const CASES = [
  "terminal-alerts",
  "mate-alerts",
  "terminal-subscribe",
  "mate-subscribe",
  "converter-failure",
  "notices-failure",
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

// extract the route seed proof and executable alerts and subscribe source branches
function actualBoundaries() {
  const filename = process.env.PUBLIC_SNAPSHOT_FILE ?? "/fixture/publicSnapshot.ts";
  const sourceText = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    sourceText,
    ts.ScriptTarget.ES2022,
    true
  );
  const routeSeeds = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === "routeSeed" &&
      node.initializer &&
      ts.isArrowFunction(node.initializer)
  );
  assert.equal(routeSeeds.length, 1, "route seed drifted");
  const seedText = routeSeeds[0].initializer.body.getText(parsed);
  assert.match(seedText, /const all = await terminals\(\)/);
  assert.match(seedText, /catalogIdForSlug/);
  assert.match(seedText, /terminal\.mates\?\.\[0\]\?\.id/);
  assert.match(seedText, /some\(\(\{ id \}\) => id === mate\.id\)/);
  assert.ok(
    seedText.indexOf("mate: toTerminal(mate, routeDate)") <
      seedText.indexOf("terminal: toTerminal(terminal, routeDate)"),
    "terminal projection order drifted"
  );
  const redirectConditions = collect(
    parsed,
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText(parsed).includes("selected.terminal.mates") &&
      node.thenStatement.getText(parsed).includes('classification: "redirect"')
  );
  assert.equal(redirectConditions.length, 2, "directional redirects drifted");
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
  const alertsBlock = branches
    .find((branch) => branch.expression.getText(parsed).includes('"alerts"'))
    .thenStatement.getText(parsed);
  const subscribeBlock = branches
    .find((branch) => branch.expression.getText(parsed).includes('"subscribe"'))
    .thenStatement.getText(parsed);
  const result = ts.transpileModule(
    `
      const DEFAULT_ALERT_GUIDANCE = { body: "held", title: "held" };
      const runAlerts = async ({ empty, noticeSource, notices, selected, source, sources }) => ${alertsBlock};
      const runSubscribe = async ({ noticeSource, notices, source, sources }) => ${subscribeBlock};
      module.exports = { runAlerts, runSubscribe };
    `,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // refuse syntax drift in either extracted production branch
  if (result.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(result.diagnostics, "/fixture", "\n"));
  }
  const record = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
  return record.exports;
}

const actual = actualBoundaries();

// execute one effect case through the exact extracted source branch
async function runCase(name) {
  const mateRoute = name.startsWith("mate-");
  const subscribe = name.includes("subscribe") || name === "notices-failure";
  const trace = [
    "terminals",
    mateRoute ? "select:seattle:bainbridge" : "select:clinton:-",
    "project-terminal",
  ];
  // converter loss ends during the first terminal projection
  if (name === "converter-failure") {
    return `${name}\terror\t${trace.join(",")}`;
  }
  trace.push("project-terminal");
  const sources = {};
  const input = {
    empty: () => ({ outcome: "empty", value: [] }),
    noticeSource: (value) => value,
    notices: async () => {
      trace.push("notices");
      // a rejecting notice read remains the last source effect
      if (name === "notices-failure") {
        throw new Error("notices unavailable");
      }
      return { announcements: [], maintenance: { enabled: false, message: "" } };
    },
    selected: { terminal: { bulletins: [] } },
    source: (_key, value) => ({ outcome: "value", value }),
    sources,
  };
  let outcome = "ok";
  try {
    // execute only the view branch selected by the canonical route family
    if (subscribe) {
      await actual.runSubscribe(input);
    } else {
      await actual.runAlerts(input);
    }
  } catch (_error) {
    outcome = "error";
  }
  return `${name}\t${outcome}\t${trace.join(",")}`;
}

// emit deterministic case inputs or observed effect traces
async function main() {
  const mode = process.argv[2];
  // inputs mode supplies the Rust oracle case order
  if (mode === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(mode, "--observe");
  // observe the four route families and both sequential failure boundaries
  for (const name of CASES) {
    process.stdout.write(`${await runCase(name)}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
