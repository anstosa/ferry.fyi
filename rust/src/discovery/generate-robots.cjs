"use strict";

const assert = require("node:assert/strict");
const { readFileSync, writeFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const ts = require("typescript");

const here = path.dirname(require.resolve("./generate-robots.cjs"));
const root = path.resolve(here, "../../..");
const content = "server/services/public/content.ts";
const cache = "server/lib/httpCachePolicy.ts";
const output = path.join(here, "robots_contract.rs");
const cacheOutput = path.join(here, "cache_contract.rs");

// locate exactly one current top-level initializer through the ts parser
function initializer(file, name) {
  const source = ts.createSourceFile(
    file,
    readFileSync(path.join(root, file), "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
  assert.equal(source.parseDiagnostics.length, 0);
  const bindings = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((node) => [...node.declarationList.declarations])
    .filter((node) => ts.isIdentifier(node.name) && node.name.text === name);
  assert.equal(bindings.length, 1);
  assert.ok(bindings[0].initializer);
  return bindings[0].initializer;
}

// render only plain ascii values that need no rust-specific escaping
function quoted(value) {
  assert.match(value, /^[\x20-\x7e\n]+$/);
  return JSON.stringify(value);
}

// read string arrays declared as const, rejecting calls and ambiguous entries
function array(name) {
  const expr = initializer(content, name);
  assert.ok(ts.isAsExpression(expr) && expr.type.getText() === "const");
  assert.ok(ts.isArrayLiteralExpression(expr.expression));
  return expr.expression.elements.map((node) => {
    assert.ok(ts.isStringLiteral(node));
    return node.text;
  });
}

// extract the general groups and fixed lines from the actual renderer array
function document() {
  const expr = initializer(content, "getRobotsTxt");
  assert.ok(ts.isArrowFunction(expr) && ts.isBlock(expr.body));
  const returns = expr.body.statements.filter(ts.isReturnStatement);
  assert.equal(returns.length, 1);
  const call = returns[0].expression;
  assert.ok(
    ts.isCallExpression(call) && ts.isPropertyAccessExpression(call.expression)
  );
  assert.equal(call.expression.name.text, "join");
  assert.equal(call.arguments.length, 1);
  assert.ok(ts.isStringLiteral(call.arguments[0]));
  assert.equal(call.arguments[0].text, "\n");
  assert.ok(ts.isArrayLiteralExpression(call.expression.expression));
  const lines = call.expression.expression.elements;
  const first = lines[0];
  const last = lines.at(-2);
  assert.ok(ts.isStringLiteral(first) && first.text.startsWith("# "));
  assert.ok(
    ts.isStringLiteral(last) && last.text.startsWith("Sitemap: https://")
  );
  const trailing = lines.at(-1);
  assert.ok(ts.isStringLiteral(trailing) && trailing.text === "");
  const spread = lines.at(-3);
  assert.ok(
    ts.isSpreadElement(spread) && ts.isCallExpression(spread.expression)
  );
  const spreadFunction = spread.expression.expression;
  assert.ok(ts.isPropertyAccessExpression(spreadFunction));
  assert.equal(spreadFunction.expression.getText(), "aiCrawlerAgents");
  assert.equal(spreadFunction.name.text, "flatMap");
  const groups = [];
  const general = lines.slice(1, -3);
  assert.ok(general.length > 0 && general.length % 3 === 0);
  // reject new top-level directives that are not bound to the rust renderer
  for (let index = 0; index < general.length; index += 3) {
    const [agent, rules, blank] = general.slice(index, index + 3);
    assert.ok(
      ts.isStringLiteral(agent) && agent.text.startsWith("User-agent: ")
    );
    assert.ok(ts.isIdentifier(rules) && rules.text === "generalRules");
    assert.ok(ts.isStringLiteral(blank) && blank.text === "");
    groups.push(agent.text.slice("User-agent: ".length));
  }
  return { first: `${first.text}\n`, groups, last: `${last.text}\n` };
}

// emit sorted finite path data and the original group ordering
function generate() {
  const paths = array("allowedCrawlerPaths").sort();
  const ai = array("aiCrawlerAgents");
  const { first, groups, last } = document();
  const control = initializer(cache, "DISCOVERY_CACHE_CONTROL");
  assert.ok(ts.isStringLiteral(control));
  const noStore = initializer(cache, "NO_STORE_CACHE_CONTROL");
  assert.ok(ts.isStringLiteral(noStore));
  const cachePaths = initializer(cache, "DISCOVERY_PATHS");
  assert.ok(
    ts.isNewExpression(cachePaths) && cachePaths.expression.getText() === "Set"
  );
  assert.ok(
    cachePaths.arguments?.length === 1 &&
      ts.isArrayLiteralExpression(cachePaths.arguments[0])
  );
  const discoveryPaths = cachePaths.arguments[0].elements.map((element) => {
    assert.ok(ts.isStringLiteral(element));
    return element.text;
  });
  assert.equal(new Set(discoveryPaths).size, discoveryPaths.length);
  assert.ok(paths.length > 0 && paths.length <= 64);
  assert.equal(new Set(paths).size, paths.length);
  assert.equal(new Set([...groups, ...ai]).size, groups.length + ai.length);
  // keep declarations rustfmt friendly and free of runtime metadata
  function list(name, values) {
    const head = `pub const ${name}: &[&str] = &[`;
    const single = `${head}${values.map(quoted).join(", ")}];\n`;
    return single.length <= 85
      ? single
      : `${head}\n${values.map((value) => `    ${quoted(value)},\n`).join("")}];\n`;
  }
  const robots = [
    "// @generated by generate-robots.cjs from current TypeScript policy.\n",
    `pub const INTRODUCTION: &str = ${quoted(first)};\n`,
    `pub const SITEMAP: &str = ${quoted(last)};\n`,
    list("PATHS", paths),
    list("GENERAL_AGENTS", groups),
    list("AI_AGENTS", ai),
  ].join("");
  const cacheControl = `// @generated from the current TypeScript cache policy.\npub const DISCOVERY_CACHE_CONTROL: &str =\n    ${quoted(control.text)};\npub const NO_STORE_CACHE_CONTROL: &str = ${quoted(noStore.text)};\n${list("DISCOVERY_PATHS", discoveryPaths)}`;
  return [
    [output, robots],
    [cacheOutput, cacheControl],
  ];
}

const mode = process.argv[2];
assert.equal(process.argv.length, 3);
// check every generated input without rewriting stale data on the check path
for (const [file, proposed] of generate()) {
  // never silently rewrite stale committed or staged artifacts on check
  if (mode === "--check") {
    assert.equal(readFileSync(file, "utf8"), proposed);
  } else {
    assert.equal(mode, "--write");
    writeFileSync(file, proposed);
  }
}
