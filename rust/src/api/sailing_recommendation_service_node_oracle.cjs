"use strict";

const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./sailing_recommendation_service_node_oracle.cjs")
);
const ROOT = path.resolve(HERE, "../../..");

// Transpile one exact source module against a closed inert dependency graph.
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // Reject compiler diagnostics from the exact service source.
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
  // Admit only the reviewed orchestration dependencies below.
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier))
      throw new Error(`unreviewed service oracle dependency: ${specifier}`);
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const addressContracts = loadTypeScript(
  "shared/contracts/addressSuggestions.ts",
  {}
);
const googleRoutesSource = loadTypeScript("server/lib/googleRoutes.ts", {
  "shared/contracts/addressSuggestions": addressContracts,
  "shared/contracts/sailingRecommendations": {},
  "~/lib/googleRoutesUsage": {},
});

// Construct the canonical sanitized unavailable result used by the source.
function unavailableRecommendation(mode, reason, asOf) {
  return {
    arrivalAt: null,
    attribution: "Google Maps",
    bufferOutcomeBands: [],
    capacityWatermark: null,
    durationSeconds: null,
    mode,
    outcome: {
      reason,
      result:
        reason === "schedule-unavailable"
          ? "schedule-unavailable"
          : "routing-unavailable",
      sailing: null,
      skipped: [],
    },
    partialMatch: false,
    recommendationAsOf: asOf,
    revision: null,
    routeRequestedAt: asOf,
    source: "google-routes",
    sailingAssessments: [],
    staticDurationSeconds: null,
    trafficAware: null,
    trafficDelaySeconds: null,
    trafficLevel: null,
    travelUncertainty: null,
    validUntil: asOf,
    warnings: [],
  };
}

const serviceSource = loadTypeScript(
  "server/services/public/sailingRecommendations.ts",
  {
    "../../lib/fillTiming": {},
    "../../lib/googleRoutes": googleRoutesSource,
    "../../lib/logger": { default: { info() {}, warn() {} } },
    "../../lib/sailingChance": {
      createTravelUncertainty: ({ routeRequestedAt }) => ({
        earliestArrivalAt: routeRequestedAt,
        latestArrivalAt: routeRequestedAt,
        modelVersion: "triangular-travel-v1",
        widthSeconds: 0,
      }),
    },
    "../../lib/sailingRecommendations": {
      buildRecommendationBands: () => [
        {
          maximumBufferMinutes: 60,
          minimumBufferMinutes: 0,
          outcome: {
            result: "recommended",
            sailing: {
              capacity: {
                anchorAt: null,
                confidence: "low",
                modelVersion: "fill-linear-v1",
                priorKind: "zero-prior",
                projection: { rate: {}, totalSpaces: 120 },
                state: "available",
              },
            },
            skipped: [],
          },
        },
      ],
      buildSailingAssessments: () => [],
    },
    "../../lib/terminalLocations": {
      terminalLocationService: {
        getBooth() {
          throw new Error("oracle must inject booth reader");
        },
      },
    },
    "shared/contracts/addressSuggestions": { isGooglePlaceId: () => true },
    "shared/contracts/sailingRecommendations": {},
    "shared/contracts/schedules": {},
    "shared/data/boardingRules": { isRecommendationDirection: () => true },
    "shared/lib/sailingRecommendationResponse": { unavailableRecommendation },
    "shared/lib/sailingRecommendationRevision": {
      getCapacityWatermark: () => null,
      getLegacySailingRecommendationRevision: (schedule) =>
        `legacy:${schedule.revision}`,
      getRecommendationServiceDate: () => "date",
      getSailingRecommendationRevision: (schedule) =>
        `current:${schedule.revision}`,
    },
  }
);

const trip = {
  arrivingTerminalId: "5",
  bufferMinutes: 0,
  departingTerminalId: "14",
  mode: "drive",
  origin: { kind: "coordinates", latitude: 47.6, longitude: -122.3 },
};

// Execute one service case and project only causal public and telemetry state.
async function runCase(name, configure = () => {}) {
  const trace = [],
    telemetry = [];
  let schedules = 0,
    routes = 0,
    observations = 0;
  const state = {
    enabled: true,
    admitted: true,
    malformedResponse: false,
    observationFault: false,
    route: {
      ok: true,
      value: {
        durationSeconds: 800,
        partialMatch: false,
        routeRequestedAt: 1000,
        staticDurationSeconds: 600,
        trafficAware: true,
        warnings: [],
      },
    },
    scheduleRevisions: ["one", "one", "one"],
    version: "v2",
  };
  configure(state);
  const service = serviceSource.createSailingRecommendationService({
    admitCall: () => {
      trace.push("admit");
      return state.admitted;
    },
    enabled: () => {
      trace.push("enabled");
      return state.enabled;
    },
    getAccessPoint: async () => {
      trace.push("booth");
      return { latitude: 47.6, longitude: -122.3 };
    },
    getObservations: async () => {
      trace.push("observations");
      observations += 1;
      if (state.observationFault) throw new Error("private detail");
      return [];
    },
    getRoute: async (request, destination) => {
      trace.push("provider");
      routes += 1;
      // execute one ordinary malformed response through the actual provider adapter
      if (state.malformedResponse) {
        return googleRoutesSource
          .createGoogleRoutesAdapter({
            apiKey: "server-key",
            async fetchImpl() {
              return new Response(
                JSON.stringify({
                  routes: [
                    {
                      duration: "600s",
                      legs: [{ steps: [null] }],
                    },
                  ],
                }),
                { status: 200 }
              );
            },
            now: () => new Date(1_000_000),
            usage: {
              async complete() {},
              async open() {
                return { month: "1970-01", sku: "compute_routes_pro" };
              },
            },
          })
          .getGoogleRoute(request, destination);
      }
      return state.route;
    },
    getSchedule: () => {
      trace.push("schedule");
      const revision = state.scheduleRevisions[schedules++] ?? "one";
      return { date: "date", revision, slots: [{ time: 2000 }] };
    },
    now: () => {
      trace.push("now");
      return 1000;
    },
    telemetry: (event) => telemetry.push(event),
  });
  const response = await service(trip, state.version);
  const event = telemetry[0];
  return [
    name,
    response.outcome.reason ?? "-",
    response.outcome.result,
    event.providerOutcome,
    event.failureStage ?? "-",
    routes,
    schedules,
    observations,
    response.trafficDelaySeconds ?? "-",
    response.trafficLevel ?? "-",
    response.revision ?? "-",
    trace.join(","),
  ].join("\t");
}

// Emit a stable differential inventory over every orchestration branch.
async function main() {
  const rows = [];
  rows.push(await runCase("success"));
  rows.push(
    await runCase("disabled", (state) => {
      state.enabled = false;
    })
  );
  rows.push(
    await runCase("quota", (state) => {
      state.admitted = false;
    })
  );
  rows.push(
    await runCase("provider_failure", (state) => {
      state.route = { ok: false, reason: "provider-timeout" };
    })
  );
  rows.push(
    await runCase("malformed_response", (state) => {
      state.malformedResponse = true;
    })
  );
  rows.push(
    await runCase("observation_fault", (state) => {
      state.observationFault = true;
    })
  );
  rows.push(
    await runCase("stale_revision", (state) => {
      state.scheduleRevisions = ["one", "one", "two"];
    })
  );
  rows.push(
    await runCase("legacy", (state) => {
      state.version = "v1";
    })
  );
  process.stdout.write(
    [
      "case\treason\tresult\tprovider\tfailure_stage\troutes\tschedules\tobservations\ttraffic_delay\ttraffic_level\trevision\ttrace",
      ...rows,
      "",
    ].join("\n")
  );
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
