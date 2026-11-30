"use strict";

const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./sailing_recommendation_compute_node_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");

// Transpile one exact source module with an explicit inert dependency graph.
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // Reject compiler diagnostics from the exact current source.
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const module = { exports: {} };
  // Admit only reviewed inert dependencies.
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed oracle dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const boardingRules = loadTypeScript("shared/data/boardingRules.ts", {
  "shared/contracts/sailingRecommendations": {},
  "shared/data/route-terminal-ids.json": JSON.parse(
    readFileSync(path.join(ROOT, "shared/data/route-terminal-ids.json"), "utf8")
  ),
});

// Construct the exact generated capacity shape used by the selection source.
function capacity(state) {
  return {
    anchorAgeSeconds: null,
    anchorAt: null,
    confidence: "low",
    fillAt: null,
    fillRange: null,
    modelVersion: "fill-linear-v1",
    observedSpacesAtAnchor: null,
    predictedSpacesAtArrival: null,
    priorKind: null,
    state,
  };
}

const recommendation = loadTypeScript("server/lib/sailingRecommendations.ts", {
  "./fillTiming": {
    // Match the separate Rust capacity fixture without replacing production logic.
    getFillTimingRateDistribution() {
      return null;
    },
    // Return a deterministic state for selection-only differential cases.
    predictFillTiming(input) {
      return capacity(
        input.projectedDepartureAt === 2000 ? "unavailable" : "available"
      );
    },
  },
  "./sailingChance": {
    // Assessment probability parity belongs to the separate chance oracle.
    estimateSailingChance() {
      throw new Error("selection oracle must not assess chance");
    },
  },
  "shared/contracts/sailingRecommendations": {},
  "shared/contracts/schedules": {},
  "shared/data/boardingRules": boardingRules,
  "shared/lib/projectedTiming": {
    // Keep the fixture projection equal to the scheduled epoch.
    getProjectedTiming({ slot }) {
      return { departureTime: { toSeconds: () => slot.time } };
    },
    // Preserve the exact public departure predicate for unused optional fields.
    isValidDepartureObservation(departedTime, scheduledTime, observedAt) {
      return (
        typeof departedTime === "number" &&
        Number.isFinite(departedTime) &&
        departedTime > 0 &&
        departedTime >= scheduledTime - 300 &&
        departedTime <= observedAt
      );
    },
  },
});

// Construct one future source slot with only fields consumed by the algorithm.
function slot(time, estimate) {
  return {
    allowsPassengers: true,
    allowsVehicles: true,
    estimate,
    hasPassed: false,
    mateId: "5",
    time,
    vessel: { id: `vessel-${time}`, name: `Vessel ${time}` },
    wuid: `wuid-${time}`,
  };
}

// Construct one frozen domestic schedule case.
function schedule(withForecast) {
  return {
    date: "2026-01-01",
    key: "14-5-2026-01-01",
    mateId: "5",
    slots: [
      slot(
        2000,
        withForecast
          ? {
              driveUpCapacity: 5,
              fullProbability: 0.25,
              reservableCapacity: null,
            }
          : undefined
      ),
      slot(2600, undefined),
    ],
    terminalId: "14",
    validRange: null,
  };
}

// Encode the observable band selection without private implementation values.
function rows(name, mode, withForecast) {
  const bands = recommendation.buildRecommendationBands({
    arrivalAt: 1000,
    asOf: 900,
    includeForecast: true,
    mode,
    observations: [{ departureTime: 2000 }, { departureTime: 2600 }],
    schedule: schedule(withForecast),
  });
  return bands.map((band) => {
    const sailing = band.outcome.sailing;
    const skipped = band.outcome.skipped
      .map((entry) => `${entry.departureAt}:${entry.reason}`)
      .join(",");
    return [
      name,
      band.minimumBufferMinutes,
      band.maximumBufferMinutes,
      band.outcome.result,
      sailing?.sailingId ?? "-",
      sailing?.capacity === null ? "null" : (sailing?.capacity.state ?? "-"),
      skipped || "-",
    ].join("\t");
  });
}

process.stdout.write(
  [
    "case\tminimum\tmaximum\tresult\tsailing_id\tcapacity\tskipped",
    ...rows("drive_no_forecast", "drive", false),
    ...rows("drive_forecast", "drive", true),
    ...rows("walk", "walk", false),
    "",
  ].join("\n")
);
