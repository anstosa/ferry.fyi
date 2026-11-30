"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const CASES = [
  ["spring-before", 1772963999999, undefined],
  ["spring-after", 1772964000000, undefined],
  ["fall-before", 1793523599999, undefined],
  ["fall-after", 1793523600000, undefined],
  ["year-zero", 1780315200000, "0000-02-29"],
  ["year-max", 1780315200000, "9999-12-31"],
];

// format compiler diagnostics without importing either application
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
  // inspect only the reviewed calendar declarations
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

// compile only the actual Pacific service-day and next-day fragments
function compileCalendar() {
  const publicFile = "/fixture/publicSnapshot.ts";
  const publicAst = ts.createSourceFile(
    publicFile,
    fs.readFileSync(publicFile, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const sailingFile = "/fixture/ssrSailingDay.ts";
  const sailingAst = ts.createSourceFile(
    sailingFile,
    fs.readFileSync(sailingFile, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const cacheFile = "/fixture/ssrCachePolicy.ts";
  const cacheAst = ts.createSourceFile(
    cacheFile,
    fs.readFileSync(cacheFile, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const source = `
const SAILING_DAY_ZONE = ${initializer(cacheAst, "SAILING_DAY_ZONE")};
const SAILING_DAY_BOUNDARY_HOUR = ${initializer(cacheAst, "SAILING_DAY_BOUNDARY_HOUR")};
const getSailingDayId = ${initializer(cacheAst, "getSailingDayId", ts.isArrowFunction)};
const asPacific = ${initializer(sailingAst, "asPacific", ts.isArrowFunction)};
const getSsrSailingDayId = ${initializer(sailingAst, "getSsrSailingDayId", ts.isArrowFunction)};
${functionDeclaration(publicAst, "dateFor")}
function project(clock, explicitDate) {
  const route = dateFor(new Date(clock));
  const current = explicitDate ?? route;
  const next = DateTime.fromISO(current).plus({ days: 1 }).toFormat("yyyy-MM-dd");
  return [route, current, next].join("|");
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
  // unsupported syntax drift must fail rather than substitute a local calendar
  if (result.diagnostics?.length) {
    throw new Error(diagnostics(result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "DateTime"], {
    filename: "/fixture/extracted.js",
  })(moduleRecord, moduleRecord.exports, DateTime);
  return moduleRecord.exports.project;
}

// execute only the two deterministic checker modes
function main() {
  // inputs mode gives Rust the same case order
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.map(([name]) => name).join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const project = compileCalendar();
  // preserve case order for exact line comparison
  for (const [, clock, explicit] of CASES) {
    process.stdout.write(`${project(clock, explicit)}\n`);
  }
}

main();
