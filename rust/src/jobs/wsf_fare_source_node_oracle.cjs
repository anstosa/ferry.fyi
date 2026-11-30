"use strict";

const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const adapterPath = "server/lib/wsf/fares.ts";
const validationPath = "shared/lib/fares.ts";

// parse one actual TypeScript behavior owner without importing the application
const parse = (path) =>
  ts.createSourceFile(
    path,
    fs.readFileSync(path, "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );

const adapter = parse(adapterPath);
const validation = parse(validationPath);

// locate one named variable declaration at any source nesting depth
const variableStatement = (sourceFile, name) => {
  const matches = [];

  // inspect every declaration while retaining its complete statement
  const visit = (node) => {
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === name
    ) {
      matches.push(node.parent.parent);
    }
    ts.forEachChild(node, visit);
  };

  visit(sourceFile);
  // extraction ambiguity is behavior-owner drift, not an oracle fallback
  if (matches.length !== 1 || !ts.isVariableStatement(matches[0])) {
    throw new Error(`fare source declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile);
};

const validationNames = [
  "hasString",
  "hasNonNegativeNumber",
  "hasPositiveInteger",
  "hasWsdotFareTotalType",
  "hasWsdotFareLineItemShape",
  "hasWsdotFareTotalShape",
  "validateWsdotFareLineItems",
  "validateWsdotFareTotals",
];
const adapterNames = [
  "FARES_API",
  "isDate",
  "toIsoDate",
  "isExactTerminalId",
  "findDateRange",
  "dateIsInRange",
  "normalizeSelections",
  "mapLineItems",
  "mapTotals",
  "readGeneration",
];

const extracted = [
  ...validationNames.map((name) => variableStatement(validation, name)),
  ...adapterNames.map((name) => variableStatement(adapter, name)),
  `module.exports = { ${adapterNames.join(", ")} };`,
].join("\n");
const transpiled = ts.transpileModule(extracted, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject extracted syntax or type-erasure drift before executing observations
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

let generationValue;
const moduleRecord = { exports: {} };
const context = {
  exports: moduleRecord.exports,
  module: moduleRecord,
  request: async () => generationValue,
};
vm.runInNewContext(transpiled.outputText, context, {
  filename: `${adapterPath}+${validationPath}`,
});
const source = moduleRecord.exports;

// render missing source values with the same stable protocol token as Rust
const visible = (value) => (value === undefined ? "undefined" : String(value));

// execute source-owned vectors in deterministic order
const main = async () => {
  const output = [];
  const generations = [];

  // retain each cache-generation guard result from the extracted async helper
  for (const value of ["gen", "  ", "", null, 1]) {
    generationValue = value;
    generations.push(visible(await source.readGeneration()));
  }
  output.push(
    `generation\ttext=${generations[0]}\tspace=${generations[1]}\tempty=${generations[2]}\tnull=${generations[3]}\tnumber=${generations[4]}`
  );

  output.push(
    [
      "date",
      `iso=${visible(source.toIsoDate("2024-02-31"))}`,
      `epoch=${visible(source.toIsoDate("/Date(0)/"))}`,
      `offset=${visible(source.toIsoDate("/Date(-86400000-0800)/"))}`,
      `max=${visible(source.toIsoDate("/Date(8640000000000000)/"))}`,
      `min=${visible(source.toIsoDate("/Date(-8640000000000000)/"))}`,
      `over=${visible(source.toIsoDate("/Date(8640000000000001)/"))}`,
    ].join("\t")
  );

  const range = source.findDateRange({
    EndDate: "/Date(1798675200000)/",
    StartDate: "2026-01-01",
  });
  const wrongRange = source.findDateRange({
    DateFrom: "2026-01-01",
    EndDate: "/Date(1798675200000)/",
    StartDate: false,
  });
  output.push(
    `range\tstart=${range.start}\tend=${range.end}\tinside=${source.dateIsInRange("2026-02-31", range)}\toutside=${source.dateIsInRange("2027-01-01", range)}\twrong=${visible(wrongRange)}`
  );
  output.push(
    `ids\tnumber=${source.isExactTerminalId(7, "7")}\tstring=${source.isExactTerminalId("07", "07")}\tleading=${source.isExactTerminalId(7, "07")}`
  );

  const normalized = source.normalizeSelections([
    { fareLineItemId: 9, quantity: 1 },
    { fareLineItemId: 1, quantity: 2 },
    { fareLineItemId: 9, quantity: 3 },
  ]);
  const invalidSelection = source.normalizeSelections([
    { fareLineItemId: 1.5, quantity: 1 },
  ]);
  output.push(
    `normalize\tvalid=${normalized.value.map((item) => `${item.fareLineItemId}:${item.quantity}`).join(",")}\tinvalid=${invalidSelection.errors.join("|")}`
  );

  const validItem = {
    Amount: 12.5,
    Category: " Adult ",
    DirectionIndependent: true,
    FareLineItem: " Passenger ",
    FareLineItemID: 101,
  };
  const blankItem = {
    ...validItem,
    FareLineItem: "\uFEFF",
    FareLineItemID: 102,
  };
  const item = source.mapLineItems([validItem]).value[0];
  const invalidItems = source.mapLineItems([validItem, blankItem]);
  output.push(
    `lineitems\tvalid=${item.id}:${item.amount}:${item.category}:${item.directionIndependent}:${item.label}\tinvalid=${invalidItems.errors.join("|")}`
  );

  const totalRows = [
    [1, 10],
    ["Either", 15],
    [2, 5],
    ["Total", 30],
  ].map(([TotalType, Amount]) => ({
    Amount,
    BriefDescription: " Brief ",
    Description: "Description",
    TotalType,
  }));
  const totals = source.mapTotals(totalRows);
  const invalidTotals = source.mapTotals([
    { ...totalRows[0], TotalType: "total" },
  ]);
  const duplicateTotals = source.mapTotals([totalRows[3], totalRows[3]]);
  output.push(
    `totals\tvalid=${totals.value.map((total) => `${total.type}:${total.amount}`).join(",")}\tinvalid=${invalidTotals.errors.join("|")}\tduplicate=${duplicateTotals.errors.join("|")}`
  );

  process.stdout.write(`${output.join("\n")}\n`);
};

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
