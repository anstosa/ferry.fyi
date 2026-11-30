"use strict";

const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");

// transpile one exact typescript authority over reviewed inert dependencies
function loadTypeScript(relative, dependencies) {
  const filename = path.join(ROOT, relative);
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
  // fail closed on source syntax drift
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((entry) => ts.flattenDiagnosticMessageText(entry.messageText, "\n"))
        .join("\n")
    );
  }
  const module = { exports: {} };
  // admit only the reviewed dependency graph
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

const addressContracts = loadTypeScript(
  "shared/contracts/addressSuggestions.ts",
  {}
);
const boardingRules = loadTypeScript("shared/data/boardingRules.ts", {
  "shared/contracts/sailingRecommendations": {},
  "shared/data/route-terminal-ids.json": JSON.parse(
    readFileSync(path.join(ROOT, "shared/data/route-terminal-ids.json"), "utf8")
  ),
});
const recommendationResponse = loadTypeScript(
  "shared/lib/sailingRecommendationResponse.ts",
  { "shared/contracts/sailingRecommendations": {} }
);
const sailing = loadTypeScript(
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
    "../../lib/terminalLocations": {
      terminalLocationService: { getBooth() {} },
    },
    "shared/contracts/addressSuggestions": addressContracts,
    "shared/contracts/sailingRecommendations": {},
    "shared/contracts/schedules": {},
    "shared/data/boardingRules": boardingRules,
    "shared/lib/sailingRecommendationResponse": recommendationResponse,
    "shared/lib/sailingRecommendationRevision": {
      getCapacityWatermark() {},
      getLegacySailingRecommendationRevision() {},
      getRecommendationServiceDate() {},
      getSailingRecommendationRevision() {},
    },
  }
);
const routes = loadTypeScript("server/lib/googleRoutes.ts", {
  "shared/contracts/addressSuggestions": addressContracts,
  "shared/contracts/sailingRecommendations": {},
  "~/lib/googleRoutesUsage": {},
});
const places = loadTypeScript("server/lib/googlePlaces.ts", {
  "./googleRoutes": routes,
  "./googleRoutesUsage": { googleRoutesUsageStore: {} },
  "./logger": { default: { info() {} } },
  "shared/contracts/addressSuggestions": addressContracts,
});

const destination = { latitude: 47.975, longitude: -122.349 };
const coordinateRequest = {
  mode: "drive",
  origin: { kind: "coordinates", latitude: 47.6, longitude: -122.3 },
};
const addressRequest = {
  mode: "drive",
  origin: { kind: "address", address: "Synthetic origin" },
};

// construct one reviewed land route with optional step replacement
function landRoute(steps = [{ travelMode: "DRIVE" }]) {
  return {
    duration: "600.25s",
    legs: [{ steps }],
    staticDuration: "540s",
    warnings: ["Use caution", 7],
  };
}

// execute the actual routes adapter without provider io and expose normalization only
async function routeCase(name, request, body) {
  const adapter = routes.createGoogleRoutesAdapter({
    apiKey: "server-key",
    async fetchImpl() {
      return new Response(JSON.stringify(body), { status: 200 });
    },
    now: () => new Date("2026-10-03T00:00:00Z"),
    usage: {
      async complete() {},
      async open() {
        return { month: "2026-10", sku: "compute_routes_pro" };
      },
    },
  });
  try {
    const result = await adapter.getGoogleRoute(request, destination);
    return `${name}\t${JSON.stringify(result)}`;
  } catch (error) {
    return `${name}\tthrows:${error?.constructor?.name ?? "Error"}`;
  }
}

// execute the actual places adapter without provider io and expose normalization only
async function placesCase(name, body) {
  const autocomplete = places.createGooglePlacesAutocomplete({
    apiKey: () => "server-key",
    enabled: () => true,
    async fetchImpl() {
      return new Response(JSON.stringify(body), { status: 200 });
    },
    now: () => new Date("2026-10-03T00:00:00Z"),
    usage: {
      async complete() {},
      async open() {
        return { month: "2026-10", sku: "autocomplete_requests" };
      },
    },
  });
  return `${name}\t${JSON.stringify(await autocomplete("Seattle"))}`;
}

// expose one direct request-parser result with stable null rendering
function requestCase(name, value) {
  return `${name}\t${JSON.stringify(value)}`;
}

// build the one shared input inventory consumed by typescript and rust replay
function fixtureDefinitions() {
  const prediction = {
    placeId: "ChIJ_synthetic",
    text: { text: "Synthetic address, Seattle, WA" },
    structuredFormat: {
      mainText: { text: "Synthetic address" },
      secondaryText: { text: "Seattle, WA" },
    },
    unreviewedRaw: "must not survive",
  };
  const sailingBase = {
    arrivingTerminalId: "5",
    bufferMinutes: 15,
    departingTerminalId: "14",
    mode: "drive",
  };
  return [
    { kind: "route", name: "routes-primitive-root", request: "coordinate", body: 7 },
    { kind: "route", name: "routes-scalar-steps", request: "coordinate", body: {
      routes: [landRoute(7)],
    } },
    { kind: "route", name: "routes-object-step-ferry", request: "coordinate", body: {
      routes: [
        landRoute({
          navigationInstruction: { maneuver: "FERRY" },
          travelMode: "DRIVE",
        }),
      ],
    } },
    { kind: "route", name: "routes-null-root", request: "coordinate", body: null },
    { kind: "route", name: "routes-manual-before-null-route", request: "address", body: {
      routes: [null],
    } },
    { kind: "route", name: "routes-land-before-null-route", request: "coordinate", body: {
      routes: [landRoute(), null],
    } },
    { kind: "route", name: "routes-manual-empty-status", request: "address", body: {
      geocodingResults: { origin: { geocoderStatus: {} } },
      routes: [landRoute()],
    } },
    { kind: "route", name: "routes-manual-null-code", request: "address", body: {
      geocodingResults: { origin: { geocoderStatus: { code: null } } },
      routes: [landRoute()],
    } },
    { kind: "route", name: "routes-null-step", request: "coordinate", body: {
      routes: [landRoute([null])],
    } },
    { kind: "route", name: "routes-ferry-before-null-step", request: "coordinate", body: {
      routes: [
        landRoute([
          { navigationInstruction: { maneuver: "FERRY" }, travelMode: "DRIVE" },
          null,
        ]),
      ],
    } },
    { kind: "places", name: "places-normal", body: {
      raw: "must not survive",
      suggestions: [
        { placePrediction: prediction },
        { queryPrediction: { text: "ignored" } },
      ],
    } },
    { kind: "places", name: "places-null-suggestions", body: { suggestions: null } },
    { kind: "places", name: "places-null-secondary", body: {
      suggestions: [
        {
          placePrediction: {
            ...prediction,
            structuredFormat: {
              ...prediction.structuredFormat,
              secondaryText: { text: null },
            },
          },
        },
      ],
    } },
    { kind: "places", name: "places-wrong-secondary", body: {
      suggestions: [
        {
          placePrediction: {
            ...prediction,
            structuredFormat: {
              ...prediction.structuredFormat,
              secondaryText: { text: 7 },
            },
          },
        },
      ],
    } },
    { kind: "places", name: "places-over-limit", body: {
      suggestions: Array.from({ length: 6 }, () => ({
        placePrediction: prediction,
      })),
    } },
    { kind: "places", name: "places-scalar-root", body: 7 },
    { kind: "address", name: "address-exact", body: { input: "  Seattle  " } },
    { kind: "address", name: "address-expanded", body: { input: "Seattle", raw: true } },
    { kind: "address", name: "address-null", body: null },
    {
      kind: "sailing",
      name: "sailing-coordinate",
      body: {
        ...sailingBase,
        origin: { kind: "coordinates", latitude: 47.6, longitude: -122.3 },
      },
    },
    {
      kind: "sailing",
      name: "sailing-address",
      body: {
        ...sailingBase,
        origin: { address: "  Synthetic origin  ", kind: "address" },
      },
    },
    {
      kind: "sailing",
      name: "sailing-expanded-origin",
      body: {
        ...sailingBase,
        origin: { address: "Synthetic origin", kind: "address", raw: true },
      },
    },
    {
      kind: "sailing",
      name: "sailing-wrong-buffer-type",
      body: {
        ...sailingBase,
        bufferMinutes: "15",
        origin: { kind: "place", placeId: "ChIJ_synthetic" },
      },
    },
  ];
}

// execute one shared fixture through its actual typescript owner
async function runFixture(fixture) {
  switch (fixture.kind) {
    case "route":
      return routeCase(
        fixture.name,
        fixture.request === "address" ? addressRequest : coordinateRequest,
        fixture.body
      );
    case "places":
      return placesCase(fixture.name, fixture.body);
    case "address":
      return requestCase(
        fixture.name,
        places.parseAddressSuggestionInput(fixture.body)
      );
    case "sailing":
      return requestCase(
        fixture.name,
        sailing.parseSailingRecommendationRequest(fixture.body)
      );
    default:
      throw new Error(`unknown fixture kind: ${fixture.kind}`);
  }
}

// encode one reviewed ascii string as a shared rust literal
function rustString(value) {
  // current provider and request fixtures intentionally avoid unicode codegen ambiguity
  if (!/^[\x20-\x7e]*$/.test(value)) {
    throw new Error("non-ascii fixture string requires reviewed rust escaping");
  }
  return JSON.stringify(value);
}

// encode one ordinary decoded-json fixture into the rust replay value tree
function rustValue(value) {
  // preserve json null independently from missing object fields
  if (value === null) {
    return "Value::Null";
  }
  // preserve dense array order and every ordinary element
  if (Array.isArray(value)) {
    return `Value::Array(vec![${value.map(rustValue).join(",")}])`;
  }
  switch (typeof value) {
    case "boolean":
      return `Value::Bool(${String(value)})`;
    case "number":
      // rust requires an explicit float suffix for integral json numbers
      return `Value::Number(${
        Number.isInteger(value) ? `${Object.is(value, -0) ? "-0" : String(value)}.0` : String(value)
      })`;
    case "string":
      return `Value::String(${rustString(value)}.into())`;
    case "object":
      return `Value::Object(vec![${Object.entries(value)
        .map(
          ([key, entry]) =>
            `(${rustString(key)}.into(),${rustValue(entry)})`
        )
        .join(",")}])`;
    default:
      throw new Error(`unsupported ordinary fixture value: ${typeof value}`);
  }
}

// encode one shared fixture descriptor for the standalone rust driver
function rustFixture(fixture) {
  const body = rustValue(JSON.parse(JSON.stringify(fixture.body)));
  switch (fixture.kind) {
    case "route":
      return `Fixture::Route{name:${rustString(fixture.name)},request:RouteRequestKind::${
        fixture.request === "address" ? "Address" : "Coordinate"
      },body:${body}}`;
    case "places":
      return `Fixture::Places{name:${rustString(fixture.name)},body:${body}}`;
    case "address":
      return `Fixture::Address{name:${rustString(fixture.name)},body:${body}}`;
    case "sailing":
      return `Fixture::Sailing{name:${rustString(fixture.name)},body:${body}}`;
    default:
      throw new Error(`unknown fixture kind: ${fixture.kind}`);
  }
}

// render rust source from the exact in-memory fixtures used above
function rustFixtures(fixtures) {
  return `pub(super) fn generated_fixtures()->Vec<Fixture>{vec![${fixtures
    .map(rustFixture)
    .join(",")}]}\n`;
}

// run typescript rows or emit the same fixtures for rust differential replay
async function main() {
  const fixtures = fixtureDefinitions();
  // code generation is local output and performs no provider operation
  if (process.argv[2] === "--rust-fixtures") {
    process.stdout.write(rustFixtures(fixtures));
    return;
  }
  const rows = [];
  // retain the shared fixture order in the frozen oracle rows
  for (const fixture of fixtures) {
    rows.push(await runFixture(fixture));
  }
  process.stdout.write(`${rows.join("\n")}\n`);
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
