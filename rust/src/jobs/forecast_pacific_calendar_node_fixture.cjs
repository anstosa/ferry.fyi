"use strict";

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime } = require("luxon");

const ROOT = path.resolve(__dirname, "../../..");
const DEMAND_SHOCK_SOURCE = path.join(ROOT, "server/lib/forecastDemandShock.ts");
const DAYPART_SOURCE = path.join(ROOT, "server/lib/forecastDaypart.ts");
const TRANSITION_SOURCE = path.join(
  ROOT,
  "rust/src/ssr/refresh_window_transitions.rs"
);

// parse one held TypeScript source with its current compiler
const parseSource = (filename) => {
  const text = fs.readFileSync(filename, "utf8");
  return {
    file: ts.createSourceFile(filename, text, ts.ScriptTarget.Latest, true),
    text,
  };
};

// collect every variable initializer with the requested exact name
const variableInitializers = (parsed, name) => {
  const matches = [];
  // inspect each syntax node without evaluating unrelated server code
  const visit = (node) => {
    // retain only exact identifier declarations
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === name &&
      node.initializer
    ) {
      matches.push(node.initializer.getText(parsed.file));
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  return matches;
};

// require one exact declaration instead of tolerating source drift
const uniqueInitializer = (parsed, name, predicate = () => true) => {
  const matches = variableInitializers(parsed, name).filter(predicate);
  // fail closed when the reviewed AST boundary moved or duplicated
  if (matches.length !== 1) {
    throw new Error(`expected one ${name} initializer, found ${matches.length}`);
  }
  return matches[0];
};

// compile only the actual calendar declarations and cohort expressions
const loadHeldCalendar = () => {
  const demand = parseSource(DEMAND_SHOCK_SOURCE);
  const daypart = parseSource(DAYPART_SOURCE);
  const declarations = [
    ["FORECAST_TIME_ZONE", uniqueInitializer(demand, "FORECAST_TIME_ZONE")],
    ["RECENT_WINDOW_DAYS", uniqueInitializer(demand, "RECENT_WINDOW_DAYS")],
    ["HISTORY_WINDOW_YEARS", uniqueInitializer(demand, "HISTORY_WINDOW_YEARS")],
    ["getForecastDaypart", uniqueInitializer(daypart, "getForecastDaypart")],
    ["toPacificTime", uniqueInitializer(demand, "toPacificTime")],
    ["getServiceDate", uniqueInitializer(demand, "getServiceDate")],
    ["getDemandBucket", uniqueInitializer(demand, "getDemandBucket")],
  ];
  const referenceStart = uniqueInitializer(demand, "referenceStart");
  const recentStart = uniqueInitializer(
    demand,
    "recentStart",
    // select the reference-cohort expression rather than the same-day window
    (initializer) => initializer.includes("asOfTime.minus")
  );
  const heldSource = `${declarations
    .map(([name, initializer]) => `const ${name} = ${initializer};`)
    .join("\n")}
const observeCohortCalendar = (asOf) => {
  const asOfTime = toPacificTime(asOf);
  return {
    referenceStart: ${referenceStart},
    recentStart: ${recentStart},
  };
};`;
  const javascript = ts.transpileModule(heldSource, {
    compilerOptions: {
      module: ts.ModuleKind.ES2022,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: "forecast-pacific-calendar-held.ts",
    reportDiagnostics: true,
  });
  // reject syntax or type-erasure diagnostics from the held fragment
  if (javascript.diagnostics && javascript.diagnostics.length !== 0) {
    throw new Error(
      ts.formatDiagnosticsWithColorAndContext(javascript.diagnostics, {
        getCanonicalFileName: (filename) => filename,
        getCurrentDirectory: () => ROOT,
        getNewLine: () => "\n",
      })
    );
  }
  return vm.compileFunction(
    `${javascript.outputText}\nreturn { getDemandBucket, observeCohortCalendar, toPacificTime };`,
    ["DateTime"]
  )(DateTime);
};

// return the exact fixed source inputs shared with the Rust oracle
const sourceProjectionCases = () => [
  946_684_800,
  946_684_800.0009,
  1_704_103_200,
  1_705_316_399.999,
  1_705_316_400,
  1_709_238_896.789,
  1_721_037_599.999,
  1_721_037_600,
  1_774_776_600.1234567,
  2_145_916_799.9999998,
];

// add every pinned transition and its adjacent offset domains
const projectionCases = () => {
  const cases = sourceProjectionCases();
  const transitionSource = fs.readFileSync(TRANSITION_SOURCE, "utf8");
  const transitions = [
    ...transitionSource.matchAll(/^\s*\((\d+),\s*-?\d+\),$/gm),
  ];
  // retain table order exactly
  for (const match of transitions) {
    const transition = Number(match[1]);
    cases.push(
      transition - 1.001,
      transition - 0.001,
      transition,
      transition + 0.001,
      transition + 1.001
    );
  }
  return cases;
};

// return leap, gap, overlap and submillisecond cohort inputs
const cohortCases = () => [
  1_709_238_896.789,
  1_774_776_600.123,
  1_795_339_800.123,
  1_793_521_800.123,
  1_793_525_400.123,
  1_774_776_600.1234567,
  2_120_119_200.9999,
];

// spell one JavaScript number by its exact binary64 payload
const bits = (value) => {
  const buffer = Buffer.allocUnsafe(8);
  buffer.writeDoubleBE(value);
  return buffer.toString("hex");
};

// emit the closed differential protocol with no ambient timezone dependency
const emit = () => {
  const held = loadHeldCalendar();
  const lines = [];
  // observe all reviewed transition cases through the actual bucket function
  for (const seconds of projectionCases()) {
    const bucket = held.getDemandBucket(seconds);
    const month = held.toPacificTime(seconds).month;
    lines.push(
      [
        "P",
        bits(seconds),
        bucket.daypart,
        bucket.hour,
        bucket.serviceDate,
        bucket.weekday,
        month,
      ].join("\t")
    );
  }
  // observe exact calendar subtraction outputs including binary64 rounding
  for (const asOf of cohortCases()) {
    const observed = held.observeCohortCalendar(asOf);
    lines.push(
      [
        "C",
        bits(asOf),
        bits(observed.referenceStart),
        bits(observed.recentStart),
      ].join("\t")
    );
  }
  process.stdout.write(`${lines.join("\n")}\n`);
};

// expose only the one checker protocol command
if (process.argv.length === 3 && process.argv[2] === "--emit") {
  emit();
} else {
  throw new Error("usage: forecast_pacific_calendar_node_fixture.cjs --emit");
}
