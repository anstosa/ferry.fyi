"use strict";

const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");

// Transpile one exact source module over an explicit inert dependency graph.
function loadTypeScript(relative, dependencies) {
  const filename = path.join(ROOT, relative);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((entry) => ts.flattenDiagnosticMessageText(entry.messageText, "\n"))
        .join("\n")
    );
  }
  const module = { exports: {} };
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

const address = loadTypeScript("shared/contracts/addressSuggestions.ts", {});
const routes = loadTypeScript("server/lib/googleRoutes.ts", {
  "shared/contracts/addressSuggestions": address,
  "shared/contracts/sailingRecommendations": {},
  "~/lib/googleRoutesUsage": {},
});
const places = loadTypeScript("server/lib/googlePlaces.ts", {
  "./googleRoutes": routes,
  "./googleRoutesUsage": { googleRoutesUsageStore: {} },
  "./logger": { info() {} },
  "shared/contracts/addressSuggestions": address,
});

const destination = { latitude: 47.975, longitude: -122.349 };
const drive = {
  mode: "drive",
  origin: { kind: "coordinates", latitude: 47.6, longitude: -122.3 },
};

// Construct one land route with only reviewed response fields.
function landRoute(duration = "600s") {
  return {
    duration,
    legs: [{ steps: [{ navigationInstruction: { maneuver: "TURN_LEFT" }, travelMode: "DRIVE" }] }],
    staticDuration: "540.25s",
    warnings: ["Use caution", 7],
  };
}

// Run one Routes fixture and expose only normalized result, ordering, and request shape.
async function routeCase(name, response) {
  const events = [];
  let sent;
  const readJson = response.json.bind(response);
  // expose the real adapter's post-settlement body read without provider I/O
  response.json = async () => {
    events.push("body");
    return readJson();
  };
  const result = await routes
    .createGoogleRoutesAdapter({
      apiKey: "server-key",
      usage: {
        async open() {
          events.push("open");
          return { month: "2026-10", sku: "compute_routes_pro" };
        },
        async complete(_handle, outcome) {
          events.push(`complete-${outcome}`);
        },
      },
      now: () => new Date("2026-10-03T00:00:00Z"),
      async fetchImpl(url, options) {
        events.push("send");
        sent = { url, options };
        return response;
      },
    })
    .getGoogleRoute(drive, destination);
  return [
    name,
    JSON.stringify(result),
    events.join(","),
    sent?.url ?? "-",
    String(sent?.options?.body ?? "-"),
    sent?.options?.headers?.["X-Goog-FieldMask"] ?? "-",
  ].join("\t");
}

// Run one Places fixture and expose only normalized result, ordering, and request shape.
async function placesCase(name, response) {
  const events = [];
  let sent;
  const readJson = response.json.bind(response);
  // expose the real adapter's post-settlement body read without provider I/O
  response.json = async () => {
    events.push("body");
    return readJson();
  };
  const result = await places.createGooglePlacesAutocomplete({
    apiKey: () => "server-key",
    enabled: () => true,
    now: () => new Date("2026-10-03T00:00:00Z"),
    usage: {
      async open() {
        events.push("open");
        return { month: "2026-10", sku: "autocomplete_requests" };
      },
      async complete(_handle, outcome) {
        events.push(`complete-${outcome}`);
      },
    },
    async fetchImpl(url, options) {
      events.push("send");
      sent = { url, options };
      return response;
    },
  })("Seattle");
  return [
    name,
    JSON.stringify(result),
    events.join(","),
    sent?.url ?? "-",
    String(sent?.options?.body ?? "-"),
    sent?.options?.headers?.["X-Goog-FieldMask"] ?? "-",
  ].join("\t");
}

async function main() {
  const prediction = {
    placeId: "ChIJ_synthetic",
    text: { text: "Synthetic address, Seattle, WA" },
    structuredFormat: {
      mainText: { text: "Synthetic address" },
      secondaryText: { text: "Seattle, WA" },
    },
  };
  const rows = [
    await routeCase(
      "routes-success",
      new Response(JSON.stringify({ routes: [landRoute()] }), { status: 200 })
    ),
    await routeCase("routes-quota", new Response(null, { status: 429 })),
    await routeCase("routes-malformed", new Response("not-json", { status: 200 })),
    await placesCase(
      "places-success",
      new Response(
        JSON.stringify({
          suggestions: [
            { placePrediction: prediction },
            { placePrediction: prediction },
            { queryPrediction: { text: "ignored" } },
          ],
        }),
        { status: 200 }
      )
    ),
    await placesCase("places-quota", new Response(null, { status: 429 })),
    await placesCase("places-malformed", new Response("not-json", { status: 200 })),
  ];
  process.stdout.write(`${rows.join("\n")}\n`);
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
