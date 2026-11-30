"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const ts = require("typescript");

const SOURCE_PATH = process.env.PUBLIC_SNAPSHOT_FILE ?? "server/ssr/publicSnapshot.ts";
const sourceText = fs.readFileSync(SOURCE_PATH, "utf8");
const sourceFile = ts.createSourceFile(
  SOURCE_PATH,
  sourceText,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);

// locate the exact production map branch rather than maintaining a copied model
let mapBlock;
const visit = (node) => {
  // match only the exact production view discriminator
  if (
    ts.isIfStatement(node) &&
    node.expression.getText(sourceFile) === 'match.route.view === "map"'
  ) {
    mapBlock = node.thenStatement;
  }
  ts.forEachChild(node, visit);
};
visit(sourceFile);
// fail closed instead of falling back to a maintained copy
if (!mapBlock || !ts.isBlock(mapBlock)) {
  throw new Error("production map branch not found");
}

// preserve route projection before either late cardinality redirect
const routeSeeds = [];
const redirectConditions = [];
const collectRouteBoundaries = (node) => {
  // retain the single route seed body
  if (
    ts.isVariableDeclaration(node) &&
    node.name.getText(sourceFile) === "routeSeed" &&
    node.initializer &&
    ts.isArrowFunction(node.initializer)
  ) {
    routeSeeds.push(node.initializer.body.getText(sourceFile));
  }
  // retain only the two late directional redirect guards
  if (
    ts.isIfStatement(node) &&
    node.expression.getText(sourceFile).includes("selected.terminal.mates") &&
    node.thenStatement.getText(sourceFile).includes('classification: "redirect"')
  ) {
    redirectConditions.push(node);
  }
  ts.forEachChild(node, collectRouteBoundaries);
};
collectRouteBoundaries(sourceFile);
assert.equal(routeSeeds.length, 1, "route seed drifted");
assert.ok(
  routeSeeds[0].indexOf("mate: toTerminal(mate, routeDate)") <
    routeSeeds[0].indexOf("terminal: toTerminal(terminal, routeDate)"),
  "terminal projection order drifted"
);
assert.equal(redirectConditions.length, 2, "late cardinality redirects drifted");

const blockText = sourceText.slice(mapBlock.getStart(sourceFile) + 1, mapBlock.end - 1);
const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const executeMapBlock = new AsyncFunction(
  "match",
  "input",
  "selected",
  "services",
  "from",
  "source",
  "empty",
  "unavailable",
  "transientlyUnavailable",
  "noticeSource",
  "notices",
  "toPublicSsrVessel",
  "dateFor",
  "sources",
  blockText
);

const cases = [
  "value",
  "empty",
  "not-found",
  "refreshing",
  "warming",
  "schedule-failure",
  "directory-failure",
  "notices-failure",
];

// execute one case through the extracted production statements with inert ports
async function runCase(name) {
  const trace = [];
  const status =
    name === "not-found" || name === "refreshing" || name === "warming"
      ? name
      : "available";
  const slots = name === "empty" ? [{ vessel: { id: "" } }] : [{ vessel: { id: "v1" } }];
  const services = {
    async getSchedule(request) {
      trace.push("schedule");
      // simulate the exact failing cache effect
      if (name === "schedule-failure") {
        throw new Error("schedule unavailable");
      }
      // verify the extracted branch passes its selected pair and fixed default date
      if (
        request.departingId !== "5" ||
        request.arrivingId !== "14" ||
        request.date !== "2026-03-31"
      ) {
        throw new Error("detached schedule request");
      }
      return status === "available" ? { status, schedule: { slots } } : { status };
    },
    async getVessels() {
      trace.push("directory");
      // simulate a failing conditional directory effect
      if (name === "directory-failure") {
        throw new Error("directory unavailable");
      }
      return { private: { id: "v1" } };
    },
  };
  const sources = {};
  const from = async (_key, read) => read();
  const notices = async () => {
    trace.push("notices");
    // simulate the final sequential source effect rejecting
    if (name === "notices-failure") {
      throw new Error("notices unavailable");
    }
    return {};
  };
  let outcome = "ok";
  try {
    await executeMapBlock(
      { query: { values: {} }, route: { view: "map" } },
      { fixedClock: new Date("2026-03-31T23:33:20.000Z") },
      { mate: { id: "14" }, terminal: { id: "5" } },
      services,
      from,
      (key, value) => ({ key, value }),
      (key) => ({ key, outcome: "empty" }),
      () => ({ outcome: "authoritatively-unavailable" }),
      (reason) => ({ outcome: "transiently-unavailable", reason }),
      (value) => value,
      notices,
      (value) => value,
      () => "2026-03-31",
      sources
    );
  } catch (_error) {
    outcome = "error";
  }
  return `${name}\t${outcome}\t${trace.join(",")}`;
}

// publish a deterministic protocol consumed by the no-network checker
(async () => {
  for (const name of cases) {
    process.stdout.write(`${await runCase(name)}\n`);
  }
})().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
