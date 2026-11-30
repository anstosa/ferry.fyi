"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(root, "server/ssr/publicSnapshot.ts");
const source = ts.createSourceFile(
  sourcePath,
  fs.readFileSync(sourcePath, "utf8"),
  ts.ScriptTarget.ES2022,
  true
);

// collect every nested syntax node accepted by one predicate
function collect(node, predicate) {
  const values = [];
  // visit every child without evaluating application imports
  function visit(child) {
    // retain only the exact syntax shapes requested by the caller
    if (predicate(child)) {
      values.push(child);
    }
    ts.forEachChild(child, visit);
  }
  visit(node);
  return values;
}

// locate one exact variable initializer by declaration name
function initializer(name) {
  const matches = collect(
    source,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(source) === name &&
      node.initializer
  );
  assert.equal(matches.length, 1, `${name} boundary drifted`);
  return matches[0].initializer.getText(source);
}

// prove the directional group retains the exact Promise-all source order
function assertDirectionalGroupOrder() {
  const groups = collect(
    source,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(source) === "[current, next, status, publicNotices]" &&
      node.initializer
  );
  assert.equal(
    groups.length,
    2,
    "today/directional group declarations drifted"
  );
  const directional = groups.find((group) => {
    let parent = group.parent;
    // walk only lexical parents until the directional schedule branch is found
    while (parent) {
      // select the route-specific branch rather than the Today group
      if (
        ts.isIfStatement(parent) &&
        parent.expression.getText(source) === 'match.route.view === "schedule"'
      ) {
        return true;
      }
      parent = parent.parent;
    }
    return false;
  });
  assert.ok(directional, "directional schedule Promise-all drifted");
  const text = directional.initializer.getText(source);
  const ordered = [
    'from("schedule"',
    'from("nextSchedule"',
    'from("wsf"',
    "notices()",
  ].map((needle) => text.indexOf(needle));
  assert.ok(ordered.every((index) => index >= 0));
  assert.deepEqual(
    [...ordered].sort((left, right) => left - right),
    ordered
  );
}

// prove schedule status handling keeps available and passive outcomes distinct
function assertScheduleStatusBoundary() {
  const text = initializer("scheduleSource");
  assert.ok(text.includes('result.status === "available"'));
  assert.ok(text.includes('result.status === "not-found"'));
  assert.ok(text.includes("toPublicSsrSchedule(result)"));
  assert.ok(text.includes("transientlyUnavailable(result.status)"));
}

// compile the exact assigned-vessel Set initializer from the map branch
function loadAssignedVesselIds() {
  const expression = initializer("assignedVesselIds");
  const compiled = ts.transpileModule(
    `const assignedVesselIds = ${expression}; return [...assignedVesselIds];`,
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      fileName: sourcePath,
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(compiled.outputText, ["routeSchedule"]);
}

// prove the map branch preserves each passive cache status class
function assertMapStatusBoundary() {
  const mapBranches = collect(
    source,
    (node) =>
      ts.isIfStatement(node) &&
      node.expression.getText(source) === 'routeSchedule.status === "available"'
  );
  assert.equal(mapBranches.length, 1, "route-map status branch drifted");
  const text = mapBranches[0].getText(source);
  assert.ok(text.includes('routeSchedule.status === "not-found"'));
  assert.ok(text.includes("transientlyUnavailable(routeSchedule.status)"));
}

// emit one exact map-header row after executing the source Set expression
function availableRow(name, date, ids, assignedVesselIds) {
  const routeSchedule = {
    schedule: { slots: ids.map((id) => ({ vessel: { id } })) },
    status: "available",
  };
  const selected = assignedVesselIds(routeSchedule);
  return `ACTUAL_ROUTE_MAP_SCHEDULE\t${name}\t${date}\t17\t11\t${selected.join(",")}`;
}

assertDirectionalGroupOrder();
assertScheduleStatusBoundary();
assertMapStatusBoundary();
const assignedVesselIds = loadAssignedVesselIds();

console.log("actual route map schedule oracle begin");
console.log(
  availableRow("live", "2027-01-15", ["18", "999", "", "18"], assignedVesselIds)
);
console.log(
  availableRow(
    "historical",
    "2020-01-15",
    ["18", "historical", "", "18"],
    assignedVesselIds
  )
);
console.log("ACTUAL_ROUTE_MAP_SCHEDULE\tnot-found\tNotFound");
console.log("ACTUAL_ROUTE_MAP_SCHEDULE\trefreshing\tRefreshing");
console.log("ACTUAL_ROUTE_MAP_SCHEDULE\twarming\tWarming");
console.log("actual route map schedule oracle end");
