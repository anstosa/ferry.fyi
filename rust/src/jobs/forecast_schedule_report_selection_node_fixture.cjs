// execute the actual scheduled report-selection statements without loading models
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const filename = path.join(root, "server/lib/forecast.ts");
const parsed = ts.createSourceFile(
  filename,
  fs.readFileSync(filename, "utf8"),
  ts.ScriptTarget.ES2022,
  true
);

// find one uniquely named variable anywhere in the actual source tree
function variable(name) {
  const matches = [];
  // visit nested schedule-loop declarations as well as top-level helpers
  function visit(node) {
    if (ts.isVariableDeclaration(node) && node.name.getText(parsed) === name) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(parsed);
  assert.equal(matches.length, 1, name);
  return matches[0];
}

// strip only export syntax while retaining the exact initializer and type
function declaration(name) {
  return `const ${variable(name).getText(parsed)};`;
}

// return the complete containing statement for a nested variable
function statement(name) {
  let node = variable(name);
  // walk to the exact variable statement selected by its unique declaration
  while (node && !ts.isVariableStatement(node)) {
    node = node.parent;
  }
  assert.ok(node, name);
  return node.getText(parsed);
}

// find the single actual all-open telemetry branch by its condition
function telemetryStatement() {
  const matches = [];
  // inspect nested statements without importing the update job
  function visit(node) {
    if (
      ts.isIfStatement(node) &&
      node.expression.getText(parsed) === "isClassifiableAllOpen"
    ) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(parsed);
  assert.equal(matches.length, 1);
  return matches[0].getText(parsed);
}

const program = [
  ...[
    "CAPACITY_REPORT_STALE_SECONDS",
    "LEGACY_EARLY_PLACEHOLDER_CAPACITY_HOURS",
    "getAvailableCapacity",
    "hasStaleCapacityReport",
    "shouldClassifyFullLiveCapacity",
    "isUninformativeFullLiveCapacityLegacy",
    "isUninformativeFullLiveCapacityStateful",
    "selectUninformativeFullLiveCapacityClassifier",
  ].map(declaration),
  `const evaluate = ({ capacityGate, crossing, history, nowSeconds, slotSeconds, started, totalCapacity }) => {
    if (crossing) {
      crossing.capacityReportingStartedAt = started;
    }
    const slot = { crossing };
    const slotTime = DateTime.fromSeconds(slotSeconds);
    const now = DateTime.fromSeconds(nowSeconds);
    const baselineHistorical = history ? {} : null;
    const telemetry = { acceptedAllOpenRows: 0, staleAllOpenRows: 0, suppressedAllOpenRows: 0 };
    const capacityClassifier = selectUninformativeFullLiveCapacityClassifier(capacityGate);
    ${statement("liveIsUninformative")}
    ${statement("isClassifiableAllOpen")}
    ${statement("shouldSuppressLiveCrossing")}
    ${telemetryStatement()}
    ${statement("forecastCrossing")}
    return {
      accepted: telemetry.acceptedAllOpenRows,
      liveIsUninformative,
      selection: crossing === undefined ? "absent" : forecastCrossing === undefined ? "suppressed" : "reported",
      stale: telemetry.staleAllOpenRows,
      suppressed: telemetry.suppressedAllOpenRows,
    };
  };`,
  "return evaluate;",
].join("\n");
const compiled = ts.transpileModule(program, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const evaluate = compileFunction(compiled.outputText, ["DateTime"])(DateTime);

const NOW = 1_750_000_000;

// create one fresh full report in the canonical shared shape
function crossing(fields = {}) {
  return {
    capacityReportUpdatedAt: NOW - 60,
    driveUpCapacity: 120,
    isCancelled: false,
    reservableCapacity: 0,
    ...fields,
  };
}

const cases = [
  ["absent-on", undefined, "on", NOW + 900, 120, NOW - 7200, false],
  ["on-fresh-established", crossing(), "on", NOW + 900, 120, NOW - 7200, false],
  [
    "on-stale-established",
    crossing({ capacityReportUpdatedAt: NOW - 1801 }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    false,
  ],
  ["on-never-started", crossing(), "on", NOW + 900, 120, undefined, false],
  ["on-nan-start", crossing(), "on", NOW + 900, 120, Number.NaN, false],
  [
    "on-infinite-start",
    crossing(),
    "on",
    NOW + 900,
    120,
    Number.POSITIVE_INFINITY,
    false,
  ],
  [
    "off-early-no-history",
    crossing(),
    "off",
    NOW + 5 * 3600,
    120,
    NOW - 7200,
    false,
  ],
  [
    "off-early-history",
    crossing(),
    "off",
    NOW + 5 * 3600,
    120,
    NOW - 7200,
    true,
  ],
  [
    "off-stale-no-history",
    crossing({ capacityReportUpdatedAt: NOW - 1801 }),
    "off",
    NOW + 900,
    120,
    NOW - 7200,
    false,
  ],
  [
    "off-stale-history",
    crossing({ capacityReportUpdatedAt: NOW - 1801 }),
    "off",
    NOW + 900,
    120,
    NOW - 7200,
    true,
  ],
  ["off-four-hours", crossing(), "off", NOW + 4 * 3600, 120, NOW - 7200, true],
  [
    "on-partial-stale",
    crossing({ driveUpCapacity: 119, capacityReportUpdatedAt: NOW - 1801 }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    true,
  ],
  [
    "on-cancelled-stale",
    crossing({ isCancelled: true, capacityReportUpdatedAt: NOW - 1801 }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    true,
  ],
  [
    "on-passed",
    crossing({ capacityReportUpdatedAt: NOW - 1801 }),
    "on",
    NOW - 1,
    120,
    NOW - 7200,
    true,
  ],
  [
    "on-exact-now",
    crossing({ capacityReportUpdatedAt: NOW - 1801 }),
    "on",
    NOW,
    120,
    NOW - 7200,
    true,
  ],
  [
    "on-nan-slot-time",
    crossing({ capacityReportUpdatedAt: NOW - 1801 }),
    "on",
    Number.NaN,
    120,
    NOW - 7200,
    true,
  ],
  [
    "on-nan-capacity",
    crossing({
      driveUpCapacity: Number.NaN,
      capacityReportUpdatedAt: NOW - 1801,
    }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    true,
  ],
  [
    "on-nan-reserve",
    crossing({
      reservableCapacity: Number.NaN,
      capacityReportUpdatedAt: NOW - 1801,
    }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    true,
  ],
  [
    "on-nan-total",
    crossing({ capacityReportUpdatedAt: NOW - 1801 }),
    "on",
    NOW + 900,
    Number.NaN,
    NOW - 7200,
    true,
  ],
  [
    "on-zero-update",
    crossing({ capacityReportUpdatedAt: 0 }),
    "on",
    NOW + 900,
    120,
    -0,
    false,
  ],
  [
    "on-null-update",
    crossing({ capacityReportUpdatedAt: null }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    false,
  ],
  [
    "on-missing-update",
    crossing({ capacityReportUpdatedAt: undefined }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    false,
  ],
  [
    "on-infinite-update",
    crossing({ capacityReportUpdatedAt: Number.POSITIVE_INFINITY }),
    "on",
    NOW + 900,
    120,
    NOW - 7200,
    false,
  ],
];

// emit the exact source result in the same stable field order as Rust
for (const [
  name,
  original,
  capacityGate,
  slotSeconds,
  totalCapacity,
  started,
  history,
] of cases) {
  const result = evaluate({
    capacityGate,
    crossing: original,
    history,
    nowSeconds: NOW,
    slotSeconds,
    started,
    totalCapacity,
  });
  console.log(
    [
      name,
      result.liveIsUninformative,
      result.selection,
      result.accepted,
      result.suppressed,
      result.stale,
    ].join(";")
  );
}
assert.equal(cases.length, 23);
