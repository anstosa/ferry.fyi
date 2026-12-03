"use strict";

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime, Settings } = require("luxon");

const ROOT = path.resolve(__dirname, "../../..");
const FORECAST_SOURCE = path.join(ROOT, "server/lib/forecast.ts");
const TRANSITION_SOURCE = path.join(
  ROOT,
  "rust/src/ssr/refresh_window_transitions.rs"
);

// parse the authoritative forecast source with the installed compiler
const parseSource = () => {
  const text = fs.readFileSync(FORECAST_SOURCE, "utf8");
  return {
    file: ts.createSourceFile(
      FORECAST_SOURCE,
      text,
      ts.ScriptTarget.Latest,
      true
    ),
    text,
  };
};

// collect exact variable initializers by declaration name
const variableInitializers = (parsed, name) => {
  const matches = [];
  // inspect every syntax node without loading unrelated server dependencies
  const visit = (node) => {
    // retain only exact identifier declarations with initializers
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

// require one exact held declaration instead of accepting source drift
const uniqueInitializer = (parsed, name, predicate = () => true) => {
  const matches = variableInitializers(parsed, name).filter(predicate);
  // duplicated or missing declarations invalidate the reviewed fragment
  if (matches.length !== 1) {
    throw new Error(
      `expected one ${name} initializer, found ${matches.length}`
    );
  }
  return matches[0];
};

// collect exact call expressions matching one structural predicate
const callExpressions = (parsed, predicate) => {
  const matches = [];
  // walk the source AST without evaluating imports or module initialization
  const visit = (node) => {
    // retain only call expressions selected by the caller
    if (ts.isCallExpression(node) && predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  return matches;
};

// require the actual demand-event upper-bound argument
const demandEndExpression = (parsed) => {
  const matches = callExpressions(
    parsed,
    (node) =>
      ts.isIdentifier(node.expression) &&
      node.expression.text === "findDemandEvents" &&
      node.arguments.length === 2
  );
  // only the update path may define the reviewed two-argument call
  if (matches.length !== 1) {
    throw new Error(
      `expected one findDemandEvents call, found ${matches.length}`
    );
  }
  return matches[0].arguments[1].getText(parsed.file);
};

// require the actual cancellation-label formatter argument
const cancelledLabelExpression = (parsed) => {
  const matches = callExpressions(parsed, (node) => {
    const expression = node.expression;
    // select only the cancellation-label array push
    return (
      ts.isPropertyAccessExpression(expression) &&
      expression.name.text === "push" &&
      expression.expression.getText(parsed.file) === "cancelledRunLabels" &&
      node.arguments.length === 1
    );
  });
  // source drift must not silently select another display formatter
  if (matches.length !== 1) {
    throw new Error(
      `expected one cancellation label push, found ${matches.length}`
    );
  }
  return matches[0].arguments[0].getText(parsed.file);
};

// require the actual raw week difference nested inside the recency clamp
const recencyWeeksExpression = (parsed) => {
  const matches = [];
  // inspect declarations without depending on formatting
  const visit = (node) => {
    // select only the source weeksAgo initializer
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === "weeksAgo" &&
      node.initializer
    ) {
      matches.push(node.initializer);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  // source drift cannot silently substitute a different recency operation
  if (matches.length !== 1) {
    throw new Error(
      `expected one weeksAgo initializer, found ${matches.length}`
    );
  }
  const clamp = matches[0];
  // the second Math.max argument is the exact DateTime week difference
  if (
    !ts.isCallExpression(clamp) ||
    clamp.expression.getText(parsed.file) !== "Math.max" ||
    clamp.arguments.length !== 2 ||
    clamp.arguments[0].getText(parsed.file) !== "1"
  ) {
    throw new Error("forecast recency clamp drifted");
  }
  return clamp.arguments[1].getText(parsed.file);
};

// verify the exact DateTime fields consumed by historical weighting
const verifyWeightFields = (parsed) => {
  const required = new Set(["hour", "minute", "month", "offset", "ordinal"]);
  // inspect all property reads in the authoritative source
  const visit = (node) => {
    // remove each DateTime field once the source proves it is consumed
    if (ts.isPropertyAccessExpression(node) && required.has(node.name.text)) {
      required.delete(node.name.text);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  // a missing field would make the Rust observation contract speculative
  if (required.size !== 0) {
    throw new Error(
      `missing forecast DateTime fields: ${[...required].join(",")}`
    );
  }
};

// compile only actual forecast calendar expressions into a closed observer
const loadHeldCalendar = () => {
  const parsed = parseSource();
  verifyWeightFields(parsed);
  const compositeYears = uniqueInitializer(parsed, "ESTIMATE_COMPOSITE_YEARS");
  const startTime = uniqueInitializer(parsed, "startTime");
  const slotTimes = uniqueInitializer(parsed, "slotTimes");
  const tideHour = uniqueInitializer(parsed, "tideHour");
  const windowTime = uniqueInitializer(
    parsed,
    "windowTime",
    (initializer) => initializer === "time.plus({ days: offset })"
  );
  const demandEnd = demandEndExpression(parsed);
  const cancelledLabel = cancelledLabelExpression(parsed);
  const recencyWeeks = recencyWeeksExpression(parsed);
  const heldSource = `
const ESTIMATE_COMPOSITE_YEARS = ${compositeYears};
const observeRoute = (firstTime, lastTime) => {
  const startTime = ${startTime};
  return { startTime, demandEnd: ${demandEnd} };
};
const makeSlotTime = (seconds) => {
  const schedule = { slots: [{ time: seconds }] };
  const slotTimes = ${slotTimes};
  return slotTimes[0];
};
const shiftWindow = (time, offset) => {
  const windowTime = ${windowTime};
  return windowTime;
};
const observeSlot = (seconds) => {
  const slotTime = makeSlotTime(seconds);
  const tideHour = ${tideHour};
  return {
    valid: slotTime.isValid,
    year: slotTime.year,
    month: slotTime.month,
    day: slotTime.day,
    hour: slotTime.hour,
    minute: slotTime.minute,
    ordinal: slotTime.ordinal,
    offset: slotTime.offset,
    weekday: slotTime.weekday,
    timeMilliseconds: slotTime.toMillis(),
    hourSeconds: tideHour,
    label: ${cancelledLabel},
  };
};
const observeWeeks = (targetSeconds, crossingSeconds) => {
  const target = makeSlotTime(targetSeconds);
  const crossing = { departureTime: crossingSeconds };
  return ${recencyWeeks};
};`;
  const javascript = ts.transpileModule(heldSource, {
    compilerOptions: {
      module: ts.ModuleKind.ES2022,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: "forecast-local-calendar-held.ts",
    reportDiagnostics: true,
  });
  // reject any unexpected syntax or erasure diagnostic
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
    `${javascript.outputText}\nreturn { makeSlotTime, observeRoute, observeSlot, observeWeeks, shiftWindow };`,
    ["DateTime"]
  )(DateTime);
};

// spell one JavaScript number by its exact binary64 payload
const bits = (value) => {
  const buffer = Buffer.allocUnsafe(8);
  buffer.writeDoubleBE(value);
  return buffer.toString("hex");
};

// return fixed leap, DST, millisecond and clipping inputs
const fixedProjectionCases = () => [
  946_684_800, 946_684_800.0009, 1_709_238_896.7891235, 1_772_963_999.9999,
  1_772_964_000, 1_793_521_800, 1_793_525_400, 2_145_916_799.999,
];

// add every reviewed Pacific transition and adjacent integer-millisecond domain
const pacificProjectionCases = () => {
  const cases = fixedProjectionCases();
  const source = fs.readFileSync(TRANSITION_SOURCE, "utf8");
  const transitions = [...source.matchAll(/^\s*\((\d+),\s*-?\d+\),$/gm)];
  // preserve transition-table order and both adjacent offsets
  for (const match of transitions) {
    const transition = Number(match[1]);
    cases.push(transition - 0.001, transition, transition + 0.001);
  }
  return cases;
};

// return exact calendar-shift inputs exercised by both source call sites
const shiftCases = () => [
  [1_709_238_896.7891235, 1],
  [1_709_238_896.7891235, -1],
  [1_772_879_400.1234567, 1],
  [1_793_435_400.9999, 1],
  [1_793_611_800.9999, -1],
];

// return fractions, ordering, DST and reviewed-boundary recency inputs
const weekDifferenceCases = () => {
  const cases = [
    [1_709_238_896.7891235, 1_709_238_896.7891235],
    [1_709_238_896, 1_709_238_896],
    [1_709_282_096.5, 1_709_238_896.25],
    [1_710_534_096.321, 1_709_238_896.7891235],
    [1_709_238_896.125, 1_710_534_096.875],
    [1_773_480_600.987, 1_772_879_400.123],
    [1_794_043_800.987, 1_793_435_400.123],
    [946_771_200.123, 946_684_800.999],
    [2_145_225_600.321, 2_144_620_800.123],
    [1_709_832_400.125, 1_709_238_896.875],
  ];
  const source = fs.readFileSync(TRANSITION_SOURCE, "utf8");
  const transitions = [...source.matchAll(/^\s*\((\d+),\s*-?\d+\),$/gm)];
  // cross every reviewed spring and autumn transition by more than one week
  for (const match of transitions) {
    const transition = Number(match[1]);
    cases.push([transition + 8 * 86_400 + 0.987, transition - 86_400 + 0.123]);
  }
  return cases;
};

// emit one exact slot observation through the held source expressions
const emitProjection = (lines, held, zoneName, seconds) => {
  const observed = held.observeSlot(seconds);
  lines.push(
    [
      "P",
      zoneName,
      bits(seconds),
      Number(observed.valid),
      observed.year,
      observed.month,
      observed.day,
      observed.hour,
      observed.minute,
      observed.ordinal,
      observed.offset,
      observed.weekday,
      bits(observed.timeMilliseconds),
      bits(observed.hourSeconds),
      observed.label,
    ].join("\t")
  );
};

// emit exact route-read and historical-window calendar shifts
const emitShift = (lines, held, zoneName, seconds, days) => {
  const time = held.makeSlotTime(seconds);
  const shifted = held.shiftWindow(time, days);
  const route = held.observeRoute(seconds, seconds);
  lines.push(
    [
      "S",
      zoneName,
      bits(seconds),
      days,
      bits(shifted.toSeconds()),
      shifted.year,
      shifted.month,
      shifted.day,
      shifted.hour,
      bits(route.startTime),
      bits(route.demandEnd),
    ].join("\t")
  );
};

// emit the exact raw recency week difference before Math.max
const emitWeekDifference = (
  lines,
  held,
  zoneName,
  targetSeconds,
  crossingSeconds
) => {
  lines.push(
    [
      "W",
      zoneName,
      bits(targetSeconds),
      bits(crossingSeconds),
      bits(held.observeWeeks(targetSeconds, crossingSeconds)),
    ].join("\t")
  );
};

// run all actual expressions under one caller-explicit default zone
const emitZone = (lines, held, zoneName, projections) => {
  Settings.defaultZone = zoneName;
  // observe every fixed and transition-adjacent source timestamp
  for (const seconds of projections) {
    emitProjection(lines, held, zoneName, seconds);
  }
  // observe leap, gap, overlap and fractional-millisecond shifts
  for (const [seconds, days] of shiftCases()) {
    emitShift(lines, held, zoneName, seconds, days);
  }
  // preserve the source-order raw week-difference corpus
  for (const [target, crossing] of weekDifferenceCases()) {
    emitWeekDifference(lines, held, zoneName, target, crossing);
  }
};

// emit the closed differential protocol without ambient timezone dependence
const emit = () => {
  const held = loadHeldCalendar();
  const lines = [];
  emitZone(lines, held, "UTC", fixedProjectionCases());
  emitZone(lines, held, "America/Los_Angeles", pacificProjectionCases());
  process.stdout.write(`${lines.join("\n")}\n`);
};

// expose only the checker protocol command
if (process.argv.length === 3 && process.argv[2] === "--emit") {
  emit();
} else {
  throw new Error("usage: forecast_local_calendar_node_fixture.cjs --emit");
}
