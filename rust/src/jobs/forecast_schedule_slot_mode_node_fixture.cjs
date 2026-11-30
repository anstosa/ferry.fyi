// verify actual scheduled forecast rollover and demand-mode ordering
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const file = path.resolve(__dirname, "../../../server/lib/forecast.ts");
const tree = ts.createSourceFile(
  file,
  fs.readFileSync(file, "utf8"),
  ts.ScriptTarget.ES2022,
  true
);

// extract the original mode function and ordered slot statements
function extract() {
  const modes = tree.statements
    .filter(ts.isVariableStatement)
    // inspect actual top-level definitions only
    .flatMap((statement) => [...statement.declarationList.declarations])
    // resolve the published selector by exact spelling
    .filter(
      (declaration) => declaration.name.getText(tree) === "runDemandShockMode"
    );
  assert.equal(modes.length, 1);
  const slices = [];
  // locate one complete post-preparation slot block
  function visit(block) {
    // only a statement block owns the original loop sequence
    if (ts.isBlock(block)) {
      const start = block.statements.findIndex(
        // begin at the immutable prior cancellation view
        (statement) =>
          statement.getText(tree) ===
          "const activeCancelledRunLabels = [...cancelledRunLabels];"
      );
      const end = block.statements.findIndex(
        // end at the selected estimate publication
        (statement) =>
          statement.getText(tree) ===
          "slot.estimate = modeResult.selected.estimate;"
      );
      // reject an incomplete block rather than infer the ordering
      if (start >= 0 || end >= 0) {
        assert.ok(start >= 0 && end > start);
        slices.push(
          block.statements
            .slice(start, end + 1)
            // keep the original statements
            .map((statement) => statement.getText(tree))
            .join("\n")
        );
      }
    }
    ts.forEachChild(block, visit);
  }
  visit(tree);
  assert.equal(slices.length, 1);
  return [`const ${modes[0].getText(tree)};`, slices[0]];
}

const [modeSource, slotSource] = extract();
const source = `
${modeSource}
return async (demandShockMode, slots) => {
  const events = [];
  let baselineRolloverDemand = 10;
  let candidateRolloverDemand = 100;
  const cancelledRunLabels = [];
  // hold the authoritative now value
  const now = { toSeconds() { return 123.25; } };
  const schedule = { terminalId: "5" };
  const holidays = {};
  const terminal = {};
  const comparableCrossings = [{}];
  const routeContext = { departureId: "5", arrivalId: "14" };
  const capacityGate = "on";
  const liveIsUninformative = false;
  const weatherAdjustmentContext = {};
  const telemetry = {};
  const demandShockHistory = [{}];
  const totalCapacity = 100;
  let error;
  try {
    // execute the original sequence once per held slot
    for (const slot of slots) {
      // preserve the presentation format request
      const slotTime = { toFormat(pattern) { assert.equal(pattern, "h:mm a"); return slot.label; } };
      const baselineHistorical = slot.id === "next" ? null : { fullProbability: 0.25 };
      const shouldSuppressLiveCrossing = slot.suppress === true;
      const forecastCrossing = shouldSuppressLiveCrossing ? undefined : slot.crossing;
      const disrupted = slot.crossing.isCancelled;
      // observe one held slot build and its carried values
      const buildSlotForecast = async (input) => {
        events.push([input.reconcile ? "candidate" : "baseline", slot.id, input.rolloverDemand,
          [...input.cancelledRunLabels], input.forecastCrossing?.id ?? null]);
        // propagate an actual rejected candidate promise
        if (input.reconcile && slot.candidate === "fail") throw new Error("candidate fixture failure");
        // preserve the source distinction between missing baseline and missing candidate
        if (input.reconcile ? slot.candidate === "empty" : slot.baseline === "empty") return null;
        return {
          estimate: (input.reconcile ? "candidate" : "baseline") + ":" + slot.id,
          nextRolloverDemand: input.rolloverDemand + (input.reconcile ? 10 : 1),
        };
      };
      // observe candidate history only if the source asks
      const getHistoricalEstimate = (...args) => {
        assert.equal(args[2], terminal);
        assert.equal(args[3], now);
        assert.equal(args[6].demandShock.history, demandShockHistory);
        assert.equal(args[7], true);
        events.push(["history", slot.id, args[6].demandShock.asOf, args[6].demandShock.baselineFullProbability]);
        return { fullProbability: 0.5 };
      };
      // record telemetry for a successfully constructed candidate
      const recordCandidateTelemetry = (sink, historical, candidate, capacity) => {
        assert.equal(sink, telemetry);
        assert.equal(historical.fullProbability, 0.5);
        assert.equal(capacity, totalCapacity);
        events.push(["telemetry", slot.id, candidate.estimate]);
      };
      ${slotSource}
    }
  } catch (failure) {
    error = failure.message;
  }
  return {
    events, baselineRolloverDemand, candidateRolloverDemand, cancelledRunLabels,
    // report published state including untouched inputs
    estimates: slots.map(slot => slot.estimate), error
  };
};
`;
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);
const run = compileFunction(compiled.outputText, ["assert"], {
  filename: file,
})(assert);

// construct one held slot with initial publication markers
function slot(id, options = {}) {
  return {
    id,
    label: `cancel:${id}`,
    crossing: { id, isCancelled: options.cancel === true },
    estimate: `initial:${id}`,
    ...options,
  };
}

// verify all three controls and failed candidate boundaries
async function main() {
  // each mode sees the same independent carry seeds
  for (const mode of ["off", "shadow", "on"]) {
    const state = await run(mode, [
      slot("skip", { baseline: "empty", cancel: true }),
      slot("first", { cancel: true, suppress: true }),
      slot("next"),
    ]);
    const expected = [
      ["baseline", "skip", 10, [], "skip"],
      ["baseline", "first", 10, [], null],
      ["baseline", "next", 11, ["cancel:first"], "next"],
    ];
    const enabled = mode !== "off";
    // the next slot only observes a settled candidate carry
    if (enabled) {
      expected.splice(
        2,
        0,
        ["history", "first", 123.25, 0.25],
        ["candidate", "first", 100, [], null],
        ["telemetry", "first", "candidate:first"]
      );
      expected.push(
        ["history", "next", 123.25, 0],
        ["candidate", "next", 110, ["cancel:first"], "next"],
        ["telemetry", "next", "candidate:next"]
      );
    }
    const published = mode === "on" ? "candidate" : "baseline";
    assert.deepEqual(state, {
      events: expected,
      baselineRolloverDemand: 12,
      candidateRolloverDemand: enabled ? 120 : 100,
      cancelledRunLabels: ["cancel:first"],
      estimates: ["initial:skip", `${published}:first`, `${published}:next`],
      error: undefined,
    });
  }
  // candidate failure leaves only the baseline carry advancement
  for (const [candidate, error] of [
    [
      "empty",
      "Forecast candidate invariant failed after baseline construction",
    ],
    ["fail", "candidate fixture failure"],
  ]) {
    const state = await run("shadow", [
      slot("first", { candidate, cancel: true }),
      slot("unreached"),
    ]);
    assert.deepEqual(state, {
      events: [
        ["baseline", "first", 10, [], "first"],
        ["history", "first", 123.25, 0.25],
        ["candidate", "first", 100, [], "first"],
      ],
      baselineRolloverDemand: 11,
      candidateRolloverDemand: 100,
      cancelledRunLabels: [],
      estimates: ["initial:first", "initial:unreached"],
      error,
    });
  }
  console.log("actual scheduled forecast slot mode: 5 cases passed");
}

// surface a failed fixture as nonzero
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
