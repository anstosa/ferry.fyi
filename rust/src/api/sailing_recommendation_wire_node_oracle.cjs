"use strict";

const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./sailing_recommendation_wire_node_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const NOW = 1_800_000_000;

// transpile one exact source module with a closed dependency graph
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const source = readFileSync(filename, "utf8");
  const result = ts.transpileModule(source, {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // fail on changed or invalid exact source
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
  // reject every dependency not declared by the fixture
  function load(specifier) {
    // every runtime edge must be reviewed here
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

const identity = loadTypeScript("shared/lib/identity.ts", {});
const math = loadTypeScript("shared/lib/math.ts", {});
const projectedTiming = loadTypeScript("shared/lib/projectedTiming.ts", {
  luxon: require("luxon"),
  "shared/lib/identity": identity,
  "shared/lib/math": math,
});
const boardingRules = loadTypeScript("shared/data/boardingRules.ts", {
  "shared/data/route-terminal-ids.json": require(
    path.join(ROOT, "shared/data/route-terminal-ids.json")
  ),
});
const fillTiming = loadTypeScript("server/lib/fillTiming.ts", {});
const sailingChance = loadTypeScript("server/lib/sailingChance.ts", {});
const sailingRecommendations = loadTypeScript(
  "server/lib/sailingRecommendations.ts",
  {
    "./fillTiming": fillTiming,
    "./sailingChance": sailingChance,
    "shared/data/boardingRules": boardingRules,
    "shared/lib/projectedTiming": projectedTiming,
  }
);
const responseSource = loadTypeScript(
  "shared/lib/sailingRecommendationResponse.ts",
  {}
);
const revision = loadTypeScript("shared/lib/sailingRecommendationRevision.ts", {
  luxon: require("luxon"),
});
const addressSuggestions = loadTypeScript(
  "shared/contracts/addressSuggestions.ts",
  {}
);
const serviceSource = loadTypeScript(
  "server/services/public/sailingRecommendations.ts",
  {
    "../../lib/fillTiming": fillTiming,
    "../../lib/googleRoutes": {},
    "../../lib/logger": { default: { info() {}, warn() {} } },
    "../../lib/sailingChance": sailingChance,
    "../../lib/sailingRecommendations": sailingRecommendations,
    "../../lib/terminalLocations": { terminalLocationService: {} },
    "shared/contracts/addressSuggestions": addressSuggestions,
    "shared/contracts/sailingRecommendations": {},
    "shared/contracts/schedules": {},
    "shared/data/boardingRules": boardingRules,
    "shared/lib/sailingRecommendationResponse": responseSource,
    "shared/lib/sailingRecommendationRevision": revision,
  }
);

// construct one actual service schedule with one live and one forecast sailing
function makeSchedule() {
  return {
    date: revision.getRecommendationServiceDate(NOW),
    key: "14-5-wire",
    mateId: "5",
    terminalId: "14",
    validRange: null,
    slots: [40, 80].map((minutes, index) => ({
      allowsPassengers: true,
      allowsVehicles: true,
      estimate: {
        driveUpCapacity: 10,
        fullProbability: index === 1 ? 0.4 : 0.1,
        reservableCapacity: null,
      },
      hasPassed: false,
      mateId: "5",
      time: NOW + minutes * 60,
      vessel: {
        id: String(index + 1),
        name: index === 0 ? 'Vessel "One"' : "Vessel Two",
        tallVehicleCapacity: 0,
        vehicleCapacity: 100,
      },
      wuid: `wire-${index}`,
    })),
  };
}

// construct one causal live observation for only the first sailing
function makeObservations(schedule) {
  const slot = schedule.slots[0];
  return [
    {
      departureTime: slot.time,
      driveUpDisplayed: true,
      driveUpSpaces: 30,
      isCancelled: false,
      maxSpaceCount: 100,
      receivedAt: NOW,
      reportingStateAtReceipt: "active",
      sourceKind: "wsf-direct",
      usableForFillLabel: true,
      vesselId: slot.vessel.id,
    },
  ];
}

// invoke the exact service with closed local ports and no provider or database I/O
async function runService(version, overrides = {}) {
  const schedule = makeSchedule();
  const service = serviceSource.createSailingRecommendationService({
    admitCall: () => true,
    enabled: () => true,
    getAccessPoint: () => ({ latitude: 47.95, longitude: -122.3 }),
    getObservations: () => Promise.resolve(makeObservations(schedule)),
    getRoute: () =>
      Promise.resolve({
        ok: true,
        value: {
          durationSeconds: 1_200,
          partialMatch: false,
          routeRequestedAt: NOW,
          staticDurationSeconds: 1_000,
          trafficAware: true,
          warnings: ['warning\n"quoted"'],
        },
      }),
    getSchedule: () => schedule,
    now: () => NOW,
    telemetry: () => {},
    ...overrides,
  });
  return service(
    {
      arrivingTerminalId: "5",
      bufferMinutes: 5,
      departingTerminalId: "14",
      mode: "drive",
      origin: { address: "wire fixture", kind: "address" },
    },
    version
  );
}

// spell one rust string without interpreting its contents
function rustString(value) {
  return JSON.stringify(value)
    .replaceAll("\\u2028", "\\u{2028}")
    .replaceAll("\\u2029", "\\u{2029}");
}

// spell one JavaScript number as an f64 expression
function rustNumber(value) {
  // retain scalar edge spellings that JSON itself normalizes
  if (Number.isNaN(value)) {
    return "f64::NAN";
  }
  // retain positive infinity for scalar parity tests
  if (value === Number.POSITIVE_INFINITY) {
    return "f64::INFINITY";
  }
  // retain negative infinity for scalar parity tests
  if (value === Number.NEGATIVE_INFINITY) {
    return "f64::NEG_INFINITY";
  }
  // retain negative zero before integer normalization
  if (Object.is(value, -0)) {
    return "-0.0";
  }
  return Number.isInteger(value) ? `${value}.0` : String(value);
}

// map one exact literal to its generated rust enum
function rustEnum(type, value) {
  const variants = {
    FillTimingCapacityConfidence: { low: "Low", medium: "Medium" },
    FillTimingCapacityModelVersion: { "fill-linear-v1": "FillLinearV1" },
    FillTimingCapacityPriorKind: {
      "departure-point": "DeparturePoint",
      "live-only": "LiveOnly",
      "zero-prior": "ZeroPrior",
    },
    FillTimingCapacityState: {
      "already-full": "AlreadyFull",
      available: "Available",
      "not-expected-before-departure": "NotExpectedBeforeDeparture",
      "predicted-full-by-now": "PredictedFullByNow",
      unavailable: "Unavailable",
    },
    RecommendationFailureReason: {
      "configuration-unavailable": "ConfigurationUnavailable",
      "provider-timeout": "ProviderTimeout",
      "provider-unavailable": "ProviderUnavailable",
      "provider-quota-unavailable": "ProviderQuotaUnavailable",
      "schedule-unavailable": "ScheduleUnavailable",
      "stale-result": "StaleResult",
    },
    RecommendationOutcomeResult: {
      "no-catchable-sailing": "NoCatchableSailing",
      recommended: "Recommended",
      "routing-unavailable": "RoutingUnavailable",
      "schedule-unavailable": "ScheduleUnavailable",
      "timing-only": "TimingOnly",
    },
    RecommendedSailingTimingAssessment: { normal: "Normal", tight: "Tight" },
    SailingAssessmentChanceBasis: {
      "timing-and-capacity": "TimingAndCapacity",
      "timing-only": "TimingOnly",
    },
    SailingAssessmentChanceModelVersion: {
      "joint-triangular-v1": "JointTriangularV1",
    },
    SailingAssessmentEligibilityReason: {
      cancelled: "Cancelled",
      departed: "Departed",
      "mode-ineligible": "ModeIneligible",
    },
    SailingRecommendationResponseAttribution: { "Google Maps": "GoogleMaps" },
    SailingRecommendationResponseSource: { "google-routes": "GoogleRoutes" },
    SailingRecommendationResponseTrafficLevel: {
      heavy: "Heavy",
      light: "Light",
      moderate: "Moderate",
    },
    SailingSkipReason: {
      cancelled: "Cancelled",
      "capacity-unavailable": "CapacityUnavailable",
      departed: "Departed",
      "drive-up-full": "DriveUpFull",
      "mode-ineligible": "ModeIneligible",
      "too-late": "TooLate",
    },
    TravelMode: {
      bicycle: "Bicycle",
      drive: "Drive",
      transit: "Transit",
      walk: "Walk",
    },
    TravelUncertaintyModelVersion: {
      "triangular-travel-v1": "TriangularTravelV1",
    },
  };
  const variant = variants[type]?.[value];
  // unknown literals prove generated response types drifted
  if (!variant) {
    throw new Error(`unknown ${type} literal: ${value}`);
  }
  return `${type}::${variant}`;
}

// map a nullable number into its generated rust option
function rustNullableNumber(value) {
  return value === null ? "None" : `Some(${rustNumber(value)})`;
}

// generate one fill range expression
function rustFillRange(value) {
  return value === null
    ? "None"
    : `Some(FillTimingCapacityFillRange { earliest: ${rustNullableNumber(value.earliest)}, latest: ${rustNullableNumber(value.latest)} })`;
}

// generate one capacity expression while retaining extension presence
function rustCapacity(value) {
  // explicit null is distinct from an omitted projection field
  if (value === null) {
    return "None";
  }
  const projection = Object.hasOwn(value, "projection")
    ? `Some(FillTimingCapacityProjection { rate: FillTimingCapacityProjectionRate { maximum: ${rustNumber(value.projection.rate.maximum)}, minimum: ${rustNumber(value.projection.rate.minimum)}, most_likely: ${rustNumber(value.projection.rate.mostLikely)} }, total_spaces: ${rustNumber(value.projection.totalSpaces)} })`
    : "None";
  const prior =
    value.priorKind === null
      ? "None"
      : `Some(${rustEnum("FillTimingCapacityPriorKind", value.priorKind)})`;
  return `Some(FillTimingCapacity {
    anchor_age_seconds: ${rustNullableNumber(value.anchorAgeSeconds)},
    anchor_at: ${rustNullableNumber(value.anchorAt)},
    confidence: ${rustEnum("FillTimingCapacityConfidence", value.confidence)},
    fill_at: ${rustNullableNumber(value.fillAt)},
    fill_range: ${rustFillRange(value.fillRange)},
    model_version: ${rustEnum("FillTimingCapacityModelVersion", value.modelVersion)},
    observed_spaces_at_anchor: ${rustNullableNumber(value.observedSpacesAtAnchor)},
    predicted_spaces_at_arrival: ${rustNullableNumber(value.predictedSpacesAtArrival)},
    prior_kind: ${prior},
    projection: ${projection},
    state: ${rustEnum("FillTimingCapacityState", value.state)},
  })`;
}

// generate one selected sailing expression
function rustSailing(value) {
  // explicit null distinguishes an unavailable outcome
  if (value === null) {
    return "None";
  }
  const sailingId = Object.hasOwn(value, "sailingId")
    ? `Some(${rustString(value.sailingId)}.into())`
    : "None";
  return `Some(RecommendedSailing {
    sailing_id: ${sailingId},
    capacity: ${rustCapacity(value.capacity)},
    meets_operator_advice: ${value.meetsOperatorAdvice},
    operator_advice_seconds: ${rustNumber(value.operatorAdviceSeconds)},
    operator_cutoff_seconds: ${rustNumber(value.operatorCutoffSeconds)},
    projected_departure_at: ${rustNumber(value.projectedDepartureAt)},
    scheduled_departure_at: ${rustNumber(value.scheduledDepartureAt)},
    timing_assessment: ${rustEnum("RecommendedSailingTimingAssessment", value.timingAssessment)},
    vessel_name: ${rustString(value.vesselName)}.into(),
  })`;
}

// generate one complete outcome expression
function rustOutcome(value) {
  const reason = Object.hasOwn(value, "reason")
    ? `Some(${rustEnum("RecommendationFailureReason", value.reason)})`
    : "None";
  const skipped = value.skipped
    .map(
      (entry) =>
        `RecommendationOutcomeSkipped { departure_at: ${rustNumber(entry.departureAt)}, reason: ${rustEnum("SailingSkipReason", entry.reason)} }`
    )
    .join(", ");
  return `RecommendationOutcome {
    reason: ${reason},
    result: ${rustEnum("RecommendationOutcomeResult", value.result)},
    sailing: ${rustSailing(value.sailing)},
    skipped: vec![${skipped}],
  }`;
}

// generate one sailing chance expression
function rustChance(value) {
  const range =
    value.depletionRateRange === null
      ? "None"
      : `Some(SailingAssessmentChanceDepletionRateRange { minimum: ${rustNumber(value.depletionRateRange.minimum)}, most_likely: ${rustNumber(value.depletionRateRange.mostLikely)}, maximum: ${rustNumber(value.depletionRateRange.maximum)} })`;
  const forecast = Object.hasOwn(value, "forecastFullProbability")
    ? `Some(${rustNumber(value.forecastFullProbability)})`
    : "None";
  const probabilities = value.probabilities
    .map((number) => (number === null ? "None" : `Some(${rustNumber(number)})`))
    .join(", ");
  const timing = value.timingProbabilities.map(rustNumber).join(", ");
  return `SailingAssessmentChance {
    basis: ${rustEnum("SailingAssessmentChanceBasis", value.basis)},
    capacity_probability: ${rustNullableNumber(value.capacityProbability)},
    depletion_rate_range: ${range},
    forecast_full_probability: ${forecast},
    model_version: ${rustEnum("SailingAssessmentChanceModelVersion", value.modelVersion)},
    probabilities: vec![${probabilities}],
    timing_probabilities: vec![${timing}],
  }`;
}

// generate one complete assessment expression
function rustAssessment(value) {
  const eligibility =
    value.eligibilityReason === null
      ? "None"
      : `Some(${rustEnum("SailingAssessmentEligibilityReason", value.eligibilityReason)})`;
  const spaces =
    value.spacesAtArrivalRange === null
      ? "None"
      : `Some(SailingAssessmentSpacesAtArrivalRange { minimum: ${rustNumber(value.spacesAtArrivalRange.minimum)}, maximum: ${rustNumber(value.spacesAtArrivalRange.maximum)} })`;
  return `SailingAssessment {
    sailing_id: ${rustString(value.sailingId)}.into(),
    capacity: ${rustCapacity(value.capacity)},
    meets_operator_advice: ${value.meetsOperatorAdvice},
    operator_advice_seconds: ${rustNumber(value.operatorAdviceSeconds)},
    operator_cutoff_seconds: ${rustNumber(value.operatorCutoffSeconds)},
    projected_departure_at: ${rustNumber(value.projectedDepartureAt)},
    scheduled_departure_at: ${rustNumber(value.scheduledDepartureAt)},
    timing_assessment: ${rustEnum("RecommendedSailingTimingAssessment", value.timingAssessment)},
    vessel_name: ${rustString(value.vesselName)}.into(),
    eligibility_reason: ${eligibility},
    chance: ${rustChance(value.chance)},
    spaces_at_arrival_range: ${spaces},
  }`;
}

// generate one outer optional nullable value
function rustOptionalNullable(object, field, valueExpression) {
  // missing and explicit null have different generated rust representations
  if (!Object.hasOwn(object, field)) {
    return "None";
  }
  return object[field] === null
    ? "Some(None)"
    : `Some(Some(${valueExpression(object[field])}))`;
}

// generate one exact typed response fixture from actual service output
function rustResponse(name, value) {
  const bands = value.bufferOutcomeBands
    .map(
      (band) => `BufferOutcomeBand {
        maximum_buffer_minutes: ${rustNumber(band.maximumBufferMinutes)},
        minimum_buffer_minutes: ${rustNumber(band.minimumBufferMinutes)},
        outcome: ${rustOutcome(band.outcome)},
      }`
    )
    .join(",\n");
  const assessments = Object.hasOwn(value, "sailingAssessments")
    ? `Some(vec![${value.sailingAssessments.map(rustAssessment).join(",\n")}])`
    : "None";
  const trafficLevel = rustOptionalNullable(value, "trafficLevel", (entry) =>
    rustEnum("SailingRecommendationResponseTrafficLevel", entry)
  );
  const uncertainty = rustOptionalNullable(
    value,
    "travelUncertainty",
    (entry) => `TravelUncertainty {
      earliest_arrival_at: ${rustNumber(entry.earliestArrivalAt)},
      latest_arrival_at: ${rustNumber(entry.latestArrivalAt)},
      model_version: ${rustEnum("TravelUncertaintyModelVersion", entry.modelVersion)},
      width_seconds: ${rustNumber(entry.widthSeconds)},
    }`
  );
  return `/// build one actual node ${name} response fixture
pub(super) fn node_${name.replaceAll("-", "_")}_response() -> SailingRecommendationResponse {
  SailingRecommendationResponse {
    arrival_at: ${rustNullableNumber(value.arrivalAt)},
    attribution: ${rustEnum("SailingRecommendationResponseAttribution", value.attribution)},
    buffer_outcome_bands: vec![${bands}],
    capacity_watermark: ${rustNullableNumber(value.capacityWatermark)},
    duration_seconds: ${rustNullableNumber(value.durationSeconds)},
    mode: ${rustEnum("TravelMode", value.mode)},
    outcome: ${rustOutcome(value.outcome)},
    partial_match: ${value.partialMatch},
    recommendation_as_of: ${rustNumber(value.recommendationAsOf)},
    revision: ${value.revision === null ? "None" : `Some(${rustString(value.revision)}.into())`},
    route_requested_at: ${rustNumber(value.routeRequestedAt)},
    source: ${rustEnum("SailingRecommendationResponseSource", value.source)},
    sailing_assessments: ${assessments},
    static_duration_seconds: ${rustOptionalNullable(value, "staticDurationSeconds", rustNumber)},
    traffic_aware: ${rustNullableNumber(value.trafficAware)},
    traffic_delay_seconds: ${rustOptionalNullable(value, "trafficDelaySeconds", rustNumber)},
    traffic_level: ${trafficLevel},
    travel_uncertainty: ${uncertainty},
    valid_until: ${rustNumber(value.validUntil)},
    warnings: vec![${value.warnings.map((warning) => `${rustString(warning)}.into()`).join(", ")}],
  }
}`;
}

// obtain every actual outcome before rendering either fixture format
async function actualCases() {
  const v2 = await runService("v2");
  const v1 = await runService("v1");
  const disabled = await runService("v2", { enabled: () => false });
  const providerError = await runService("v2", {
    getRoute: () => Promise.resolve({ ok: false, reason: "provider-timeout" }),
  });
  const scalarEdge = structuredClone(v2);
  scalarEdge.arrivalAt = Number.NaN;
  scalarEdge.capacityWatermark = Number.POSITIVE_INFINITY;
  scalarEdge.durationSeconds = -0;
  scalarEdge.validUntil = Number.NEGATIVE_INFINITY;
  scalarEdge.warnings = ['control\n"quote"\u0001\u2028'];
  return {
    disabled,
    "provider-error": providerError,
    "scalar-edge": scalarEdge,
    v1,
    v2,
  };
}

// emit byte fixtures or generated typed rust constructors
async function main() {
  const cases = await actualCases();
  // rust mode creates only typed fixtures from actual source output
  if (process.argv[2] === "--rust") {
    process.stdout.write(
      `// @generated by sailing_recommendation_wire_node_oracle.cjs --rust; do not edit.\n\nuse super::*;\n\n${Object.entries(
        cases
      )
        .filter(([name]) => name !== "scalar-edge")
        .map(([name, value]) => rustResponse(name, value))
        .join("\n\n")}\n`
    );
    return;
  }
  // reject unexpected modes instead of silently changing evidence
  if (process.argv.length !== 2) {
    throw new Error(
      "usage: sailing_recommendation_wire_node_oracle.cjs [--rust]"
    );
  }
  // preserve a deterministic case order for the checked-in fixture
  for (const [name, value] of Object.entries(cases)) {
    process.stdout.write(`${name}\t${JSON.stringify(value)}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`sailing recommendation wire oracle: ${error.stack}\n`);
  process.exitCode = 1;
});
