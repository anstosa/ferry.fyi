"use strict";

const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const adapterPath = "server/lib/wsf/fares.ts";
const validationPath = "shared/lib/fares.ts";
const policyPath = "shared/lib/fareCollectionPolicy.ts";

// parse one actual TypeScript behavior owner
const parse = (path) =>
  ts.createSourceFile(
    path,
    fs.readFileSync(path, "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );

const validation = parse(validationPath);
const policy = parse(policyPath);
const adapter = parse(adapterPath);

// retain executable declarations while removing only module wiring
const executableStatements = (sourceFile, excludedVariables = new Set()) =>
  sourceFile.statements
    .filter((statement) => {
      // imports are supplied from the other actual owners in this closed module
      if (ts.isImportDeclaration(statement)) {
        return false;
      }
      // exclude only the eager default adapter that would select live dependencies
      if (ts.isVariableStatement(statement)) {
        return !statement.declarationList.declarations.some(
          (declaration) =>
            ts.isIdentifier(declaration.name) &&
            excludedVariables.has(declaration.name.text)
        );
      }
      return true;
    })
    .map((statement) =>
      statement.getText(sourceFile).replace(/^export\s+/, "")
    );

const excludedAdapterVariables = new Set([
  "defaultFareAdapter",
  "getFareCatalog",
  "getFareQuote",
]);
const extracted = [
  ...executableStatements(validation),
  ...executableStatements(policy),
  ...executableStatements(adapter, excludedAdapterVariables),
  "module.exports = { createFareAdapter, FARE_COLLECTION_POLICY };",
].join("\n");

// reject source extraction drift before executing the adapter
for (const required of [
  "const validateWsdotFareLineItems",
  "const validateWsdotFareTotals",
  "const validateFareCollectionPolicy",
  "const FARE_COLLECTION_POLICY",
  "const createFareAdapter",
]) {
  if (!extracted.includes(required)) {
    throw new Error(`fare adapter source drifted: ${required}`);
  }
}

const transpiled = ts.transpileModule(extracted, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics before source execution
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const moduleRecord = { exports: {} };
vm.runInNewContext(
  transpiled.outputText,
  { exports: moduleRecord.exports, module: moduleRecord },
  { filename: `${adapterPath}+${validationPath}+${policyPath}` }
);
const source = moduleRecord.exports;

const tripDate = "2026-11-24";
const collectedInput = {
  arrivingTerminalId: "21",
  departingTerminalId: "16",
  roundTrip: false,
  tripDate,
};
const quoteInput = {
  ...collectedInput,
  lineItems: [
    { fareLineItemId: 5, quantity: 1 },
    { fareLineItemId: 2, quantity: 2 },
    { fareLineItemId: 2, quantity: 1 },
    { fareLineItemId: 9, quantity: 0 },
  ],
};
const noFareInput = {
  arrivingTerminalId: "16",
  departingTerminalId: "21",
  lineItems: [
    { fareLineItemId: 5, quantity: -1 },
    { fareLineItemId: 2, quantity: 0.5 },
  ],
  roundTrip: false,
  tripDate,
};
const freshPolicies = Array.from(source.FARE_COLLECTION_POLICY, (entry) => ({
  ...entry,
  reviewedAt: "2026-11-24T00:00:00.000Z",
}));
const defaultResponses = {
  farelineitems: [
    {
      Amount: 7.5,
      Category: "Passenger",
      DirectionIndependent: true,
      FareLineItem: "Youth",
      FareLineItemID: 2,
    },
    {
      Amount: 12.5,
      Category: "Passenger",
      DirectionIndependent: false,
      FareLineItem: "Adult",
      FareLineItemID: 5,
    },
  ],
  faretotals: [
    {
      Amount: 12.5,
      BriefDescription: "Depart",
      Description: "Departure total",
      TotalType: 1,
    },
    {
      Amount: 25,
      BriefDescription: "Total",
      Description: "Quote total",
      TotalType: "Total",
    },
  ],
  terminalcomboverbose: [
    { ArrivingTerminalID: 21, DepartingTerminalID: 16 },
    { ArrivingTerminalID: 16, DepartingTerminalID: 21 },
  ],
  terminalmates: [{ TerminalID: 16 }, { TerminalID: 21 }],
  terminals: [{ TerminalID: 16 }, { TerminalID: 21 }],
  validdaterange: { EndDate: "2026-12-31", StartDate: "2026-11-01" },
};

// identify one source endpoint from its exact absolute request path
const endpointName = (url) => {
  const tail = new URL(url).pathname.split("/fares/rest/")[1];
  return tail.split("/", 1)[0];
};

// execute one adapter method with inert request and frozen clock dependencies
const runCase = async ({
  clocks = [],
  generations = ["g1", "g1"],
  input = collectedInput,
  method = "catalog",
  overrides = {},
  policyEntries = freshPolicies,
}) => {
  const paths = [];
  const clockReads = [];
  let generationIndex = 0;
  let clockIndex = 0;
  const request = async (url) => {
    const pathname = new URL(url).pathname;
    paths.push(pathname);
    const endpoint = endpointName(url);
    // cache generations retain explicit undefined and null fixtures
    if (endpoint === "cacheflushdate") {
      const value = generations[generationIndex];
      generationIndex += 1;
      return value;
    }
    // own override presence distinguishes undefined from no override
    if (Object.hasOwn(overrides, endpoint)) {
      return overrides[endpoint];
    }
    return defaultResponses[endpoint];
  };
  const now = () => {
    const value = clocks[clockIndex];
    // an unexpected clock read makes ordering drift explicit
    if (value === undefined) {
      throw new Error(`unexpected clock read ${clockIndex}`);
    }
    clockIndex += 1;
    clockReads.push(value);
    return new Date(value);
  };
  const dependencies = { now, policyEntries, request };
  const adapterInstance = source.createFareAdapter(dependencies);
  const result =
    method === "quote"
      ? await adapterInstance.getQuote(input)
      : await adapterInstance.getCatalog(input);
  return { clocks: clockReads, paths, result };
};

// abbreviate only the fixed origin while retaining each exact request path
const paths = (observation) => observation.paths.join(">");

// retain frozen clock call order as source ISO instants
const clocks = (observation) => observation.clocks.join(">");

// render one adapter outcome without reinterpreting its reason
const resultKind = (result) =>
  result.kind === "unavailable" ? `unavailable:${result.reason}` : result.kind;

// run every actual adapter branch in deterministic order
const main = async () => {
  const output = [];
  const successClocks = [
    "2026-11-24T12:00:00.900Z",
    "2026-11-24T12:00:01.999Z",
  ];
  const catalog = await runCase({
    clocks: successClocks,
    generations: ["catalog-g", "catalog-g"],
  });
  output.push(
    `catalog-success\tkind=${catalog.result.kind}\tfares=${catalog.result.fares
      .map(
        (fare) =>
          `${fare.id}:${fare.amount}:${fare.category}:${fare.label}:${fare.directionIndependent}`
      )
      .join(
        ","
      )}\tfresh=${catalog.result.freshness.sourceCacheFlushDate}:${catalog.result.freshness.validFrom}:${catalog.result.freshness.validThrough}:${catalog.result.freshness.fetchedAt}:${catalog.result.freshness.policyVersion}\troundTrip=${catalog.result.request.roundTrip}\tpaths=${paths(catalog)}\tclocks=${clocks(catalog)}`
  );

  const quote = await runCase({
    clocks: successClocks,
    generations: ["quote-g", "quote-g"],
    input: quoteInput,
    method: "quote",
  });
  output.push(
    `quote-success\tkind=${quote.result.kind}\tnormalized=${quote.result.request.lineItems
      .map((item) => `${item.fareLineItemId}:${item.quantity}`)
      .join(",")}\ttotals=${quote.result.totals
      .map((total) => `${total.type}:${total.amount}`)
      .join(
        ","
      )}\tfresh=${quote.result.freshness.sourceCacheFlushDate}:${quote.result.freshness.fetchedAt}:${quote.result.freshness.policyVersion}\troundTrip=${quote.result.request.roundTrip}\tpaths=${paths(quote)}\tclocks=${clocks(quote)}`
  );

  const noFare = await runCase({
    clocks: successClocks,
    generations: ["no-fare-g", "no-fare-g"],
    input: noFareInput,
    method: "quote",
  });
  output.push(
    `no-fare\tkind=${noFare.result.kind}\toriginal=${noFare.result.request.lineItems
      .map((item) => `${item.fareLineItemId}:${item.quantity}`)
      .join(
        ","
      )}\tmessage=${noFare.result.message}\tsource=${noFare.result.sourceUrl}\troundTrip=${noFare.result.request.roundTrip}\tpaths=${paths(noFare)}\tclocks=${clocks(noFare)}`
  );

  const retry = await runCase({
    clocks: [
      "2026-11-24T12:00:00.100Z",
      "2026-11-24T12:00:01.100Z",
      "2026-11-24T12:00:02.100Z",
      "2026-11-24T12:00:03.100Z",
    ],
    generations: ["retry-a", "retry-b", "retry-c", "retry-c"],
  });
  output.push(
    `retry-success\tkind=${retry.result.kind}\tgeneration=${retry.result.freshness.sourceCacheFlushDate}\tfetchedAt=${retry.result.freshness.fetchedAt}\tpaths=${paths(retry)}\tclocks=${clocks(retry)}`
  );

  const race = await runCase({
    clocks: [
      "2026-11-24T12:00:00.100Z",
      "2026-11-24T12:00:01.100Z",
      "2026-11-24T12:00:02.100Z",
      "2026-11-24T12:00:03.100Z",
    ],
    generations: ["race-a", "race-b", "race-c", "race-d"],
  });
  output.push(
    `generation-race\tkind=${resultKind(race.result)}\tpaths=${paths(race)}\tclocks=${clocks(race)}`
  );

  const boundaryCases = [];
  // compare falsy context and null/undefined body distinctions from actual source
  for (const [label, method, override] of [
    ["context-null", "catalog", { validdaterange: null }],
    ["line-undefined", "catalog", { farelineitems: undefined }],
    ["line-null", "catalog", { farelineitems: null }],
    ["totals-undefined", "quote", { faretotals: undefined }],
    ["totals-null", "quote", { faretotals: null }],
  ]) {
    const observation = await runCase({
      clocks: successClocks,
      generations: ["boundary-g", "boundary-g"],
      input: method === "quote" ? quoteInput : collectedInput,
      method,
      overrides: override,
    });
    boundaryCases.push(
      `${label}=${resultKind(observation.result)}@${paths(observation)}`
    );
  }
  output.push(`source-boundaries\t${boundaryCases.join("\t")}`);

  // exercise the maintained policy against a wall clock ten years after review
  const permanent = await runCase({
    clocks: ["2036-11-24T12:00:00.000Z", "2036-11-24T12:00:01.000Z"],
    generations: ["permanent-g", "permanent-g"],
    policyEntries: source.FARE_COLLECTION_POLICY,
  });
  output.push(
    `permanent-default\tkind=${resultKind(permanent.result)}\tpaths=${paths(permanent)}\tclocks=${clocks(permanent)}`
  );

  const invalidCatalog = await runCase({
    input: { ...collectedInput, tripDate: "2026-13-01" },
  });
  const invalidQuote = await runCase({
    input: { ...quoteInput, departingTerminalId: "" },
    method: "quote",
  });
  output.push(
    `invalid-request\tcatalog=${resultKind(invalidCatalog.result)}\tquote=${resultKind(invalidQuote.result)}\tpaths=${invalidCatalog.paths.length + invalidQuote.paths.length}\tclocks=${invalidCatalog.clocks.length + invalidQuote.clocks.length}`
  );
  process.stdout.write(`${output.join("\n")}\n`);
};

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
