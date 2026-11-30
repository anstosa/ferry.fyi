"use strict";

const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./sailing_recommendation_identity_node_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");

// Transpile one exact source module with an explicit dependency graph.
function loadTypeScript(relativePath, dependencies, suffix = "") {
  const filename = path.join(ROOT, relativePath);
  const source = `${readFileSync(filename, "utf8")}\n${suffix}`;
  const result = ts.transpileModule(source, {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // Reject compiler diagnostics from the exact instrumented source.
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
  // Admit only reviewed dependencies.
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

const revision = loadTypeScript("shared/lib/sailingRecommendationRevision.ts", {
  "shared/contracts/schedules": {},
  luxon: require("luxon"),
});
const response = loadTypeScript("shared/lib/sailingRecommendationResponse.ts", {
  "shared/contracts/sailingRecommendations": {},
});
const service = loadTypeScript(
  "server/services/public/sailingRecommendations.ts",
  {
    "../../lib/fillTiming": {},
    "../../lib/googleRoutes": {},
    "../../lib/logger": { default: { info() {}, warn() {} } },
    "../../lib/sailingChance": { createTravelUncertainty() {} },
    "../../lib/sailingRecommendations": {
      buildRecommendationBands() {},
      buildSailingAssessments() {},
    },
    "../../lib/terminalLocations": { terminalLocationService: {} },
    "shared/contracts/addressSuggestions": {},
    "shared/contracts/sailingRecommendations": {},
    "shared/contracts/schedules": {},
    "shared/data/boardingRules": {},
    "shared/lib/sailingRecommendationResponse": response,
    "shared/lib/sailingRecommendationRevision": revision,
  },
  "export const __oracleToLegacyResponse = toLegacyResponse;"
);

const capacity = {
  anchorAgeSeconds: 5,
  anchorAt: 100,
  confidence: "low",
  fillAt: null,
  fillRange: null,
  modelVersion: "fill-linear-v1",
  observedSpacesAtAnchor: 20,
  predictedSpacesAtArrival: 10,
  priorKind: "zero-prior",
  projection: {
    rate: { maximum: 3, minimum: 1, mostLikely: 2 },
    totalSpaces: 100,
  },
  state: "available",
};
const recommended = {
  sailingId: "synthetic",
  capacity,
  meetsOperatorAdvice: true,
  operatorAdviceSeconds: 1200,
  operatorCutoffSeconds: 180,
  projectedDepartureAt: 2000,
  scheduledDepartureAt: 1900,
  timingAssessment: "normal",
  vesselName: "Synthetic",
};
const outcome = {
  result: "recommended",
  sailing: recommended,
  skipped: [],
};
const chance = {
  basis: "timing-and-capacity",
  capacityProbability: 0.75,
  depletionRateRange: { maximum: 3, minimum: 1, mostLikely: 2 },
  forecastFullProbability: 0.25,
  modelVersion: "joint-triangular-v1",
  probabilities: [0.75],
  timingProbabilities: [1],
};

// Construct one complete response containing every v2-only nested extension.
function v2Response() {
  return {
    arrivalAt: 1000,
    attribution: "Google Maps",
    bufferOutcomeBands: [
      { maximumBufferMinutes: 60, minimumBufferMinutes: 0, outcome },
    ],
    capacityWatermark: 50,
    durationSeconds: 100,
    mode: "drive",
    outcome,
    partialMatch: false,
    recommendationAsOf: 900,
    revision: "revision",
    routeRequestedAt: 900,
    source: "google-routes",
    sailingAssessments: [
      {
        ...recommended,
        sailingId: "synthetic",
        eligibilityReason: null,
        chance,
        spacesAtArrivalRange: { maximum: 20, minimum: 10 },
      },
    ],
    staticDurationSeconds: 90,
    trafficAware: true,
    trafficDelaySeconds: 10,
    trafficLevel: "light",
    travelUncertainty: {
      earliestArrivalAt: 950,
      latestArrivalAt: 1050,
      modelVersion: "triangular-travel-v1",
      widthSeconds: 50,
    },
    validUntil: 1020,
    warnings: [],
  };
}

const schedule = {
  date: "2026-01-01",
  key: '14-5-"quoted"',
  mateId: "5",
  terminalId: "14",
  validRange: null,
  slots: [
    {
      allowsPassengers: true,
      allowsVehicles: false,
      arrivalTime: 2100,
      cancellationReason: "tidal",
      crossing: {
        capacityReportUpdatedAt: 50,
        departureDelta: -0,
        driveUpCapacity: 12,
        isCancelled: true,
        reservableCapacity: null,
        totalCapacity: 100,
      },
      estimate: {
        driveUpCapacity: 8,
        fullProbability: 0.25,
        reservableCapacity: null,
      },
      hasPassed: false,
      mateId: "5",
      time: 2000,
      vessel: {
        id: "vessel-1",
        name: 'Vessel "One"',
        tallVehicleCapacity: 10,
        vehicleCapacity: 100,
      },
      wuid: "wuid-1",
    },
    {
      allowsPassengers: true,
      allowsVehicles: true,
      hasPassed: false,
      mateId: "5",
      time: Number.NaN,
      vessel: {
        id: "fallback",
        name: "Fallback",
        tallVehicleCapacity: 0,
        vehicleCapacity: 80,
      },
      wuid: "wuid-2",
    },
  ],
};

const unavailable = ["schedule-unavailable", "provider-timeout"].map(
  (reason) => {
    const value = response.unavailableRecommendation("drive", reason, 123.5);
    return [
      reason,
      value.outcome.result,
      Object.hasOwn(value, "sailingAssessments"),
      Object.hasOwn(value, "staticDurationSeconds"),
      Object.hasOwn(value, "trafficDelaySeconds"),
      Object.hasOwn(value, "trafficLevel"),
      Object.hasOwn(value, "travelUncertainty"),
      value.sailingAssessments.length,
      value.validUntil,
    ].join(",");
  }
);
const legacy = service.__oracleToLegacyResponse(v2Response());

process.stdout.write(
  [
    `legacy_revision\t${revision.getLegacySailingRecommendationRevision(schedule)}`,
    `current_revision\t${revision.getSailingRecommendationRevision(schedule)}`,
    `watermark\t${revision.getCapacityWatermark(schedule)}`,
    `service_date_before\t${revision.getRecommendationServiceDate(1772963999)}`,
    `service_date_at\t${revision.getRecommendationServiceDate(1772964000)}`,
    `unavailable\t${unavailable.join("|")}`,
    `legacy\t${[
      Object.hasOwn(legacy.outcome.sailing.capacity, "projection"),
      Object.hasOwn(
        legacy.bufferOutcomeBands[0].outcome.sailing.capacity,
        "projection"
      ),
      Object.hasOwn(legacy.sailingAssessments[0].capacity, "projection"),
      Object.hasOwn(
        legacy.sailingAssessments[0].chance,
        "forecastFullProbability"
      ),
      legacy.sailingAssessments[0].chance.capacityProbability,
    ].join(",")}`,
    "",
  ].join("\n")
);
