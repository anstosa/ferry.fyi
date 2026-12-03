"use strict";

const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const sourcePath = "server/lib/wsf/api.ts";
const source = fs.readFileSync(sourcePath, "utf8");
const parsed = ts.createSourceFile(
  sourcePath,
  source,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);

// remove only imports from the actual module
const executableSource = parsed.statements
  .filter((statement) => !ts.isImportDeclaration(statement))
  .map((statement) => statement.getText(parsed))
  .join("\n");

// reject source extraction drift
for (const required of [
  "const encodePathSegment",
  "const getLoggedUrl",
  "export const wsfRequest",
  "export const getWsfStatus",
]) {
  // bind the oracle to each behavior owner
  if (!executableSource.includes(required)) {
    throw new Error(`WSF source boundary drifted: ${required}`);
  }
}

const transpiled = ts.transpileModule(executableSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax errors before source execution
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

// load a fresh source module for one isolated observation
const loadModule = ({ environment, override, scenario }) => {
  const records = [];
  const moduleRecord = { exports: {} };
  const response = {
    ok:
      scenario.kind === "success" ||
      scenario.kind === "decode-error" ||
      scenario.kind === "json-timeout",
    status: scenario.status ?? 200,
    async json() {
      records.push(
        `json:offline=${moduleRecord.exports.getWsfStatus().offline}`
      );
      // preserve source decode rejection
      if (scenario.kind === "decode-error") {
        throw new Error("invalid json");
      }
      // preserve abort while json is pending
      if (scenario.kind === "json-timeout") {
        const error = new Error("aborted");
        error.name = "AbortError";
        throw error;
      }
      return { ok: true };
    },
    async text() {
      records.push(
        `text:offline=${moduleRecord.exports.getWsfStatus().offline}`
      );
      // preserve abort while error text is pending
      if (scenario.kind === "text-timeout") {
        const error = new Error("aborted");
        error.name = "AbortError";
        throw error;
      }
      return "upstream body";
    },
  };
  const context = {
    AbortController,
    Error,
    Promise,
    URL,
    clearTimeout() {
      records.push("clear-timeout");
    },
    exports: moduleRecord.exports,
    fetch(url, init) {
      records.push(`fetch:${url}`);
      records.push(`method:${init.method}`);
      records.push(`accept:${init.headers.Accept}`);
      // preserve actual catch paths
      if (scenario.kind === "timeout") {
        const error = new Error("aborted");
        error.name = "AbortError";
        return Promise.reject(error);
      }
      if (scenario.kind === "transport") {
        return Promise.reject(new Error("socket failed"));
      }
      return Promise.resolve(response);
    },
    logger: {
      error(message) {
        records.push(`log:${message}`);
      },
    },
    module: moduleRecord,
    process: {
      env: {
        NODE_ENV: environment,
        WSDOT_API_KEY: "fake key&x",
        ...(override === undefined ? {} : { WSF_TIMEOUT_MS: override }),
      },
    },
    setTimeout(_callback, delay) {
      records.push(`timeout:${String(delay)}`);
      return { delay };
    },
  };
  vm.runInNewContext(transpiled.outputText, context, {
    filename: sourcePath,
  });
  return { exports: moduleRecord.exports, records };
};

const requestCases = [
  [
    "vessels-space",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/one two",
  ],
  [
    "vessel-cache",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/cacheflushdate",
  ],
  [
    "vessel-locations",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vessellocations",
  ],
  [
    "vessel-verbose",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose",
  ],
  [
    "terminal-cache",
    "https://www.wsdot.wa.gov/ferries/api/terminals/rest/cacheflushdate",
  ],
  [
    "terminal-verbose",
    "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalverbose",
  ],
  [
    "terminal-space",
    "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalsailingspace",
  ],
  ["cameras", "https://www.wsdot.wa.gov/ferries/vesselwatch/Cameras.ashx"],
  [
    "schedule-range",
    "https://www.wsdot.wa.gov/ferries/api/schedule/rest/validdaterange",
  ],
  [
    "schedule-mates",
    "https://www.wsdot.wa.gov/ferries/api/schedule/rest/terminalsandmates/2026-11-24",
  ],
  [
    "schedule-route",
    "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-24/7/3",
  ],
  [
    "schedule",
    "https://www.wsdot.wa.gov/ferries/api/schedule/rest/schedule/2026-11-24/7/3",
  ],
  [
    "fare-terminals",
    "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminals/2026-11-24",
  ],
  [
    "fare-range",
    "https://www.wsdot.wa.gov/ferries/api/fares/rest/validdaterange",
  ],
  [
    "fare-mates",
    "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalmates/2026-11-24/7",
  ],
  [
    "fare-combos",
    "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalcomboverbose/2026-11-24",
  ],
  [
    "fare-cache",
    "https://www.wsdot.wa.gov/ferries/api/fares/rest/cacheflushdate",
  ],
  [
    "fare-items",
    "https://www.wsdot.wa.gov/ferries/api/fares/rest/farelineitems/2026-11-24/7/3/true",
  ],
  [
    "fare-totals",
    "https://www.wsdot.wa.gov/ferries/api/fares/rest/faretotals/2026-11-24/7/3/true/1,9/2,4",
  ],
  ["unicode", "https://www.wsdot.wa.gov/ferries/api/vessels/rest/Puyallup ☃"],
  ["encoded-slash", "https://www.wsdot.wa.gov/ferries/api/vessels/rest/a%2Fb"],
  [
    "dot-normalized",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/a/../vesselverbose",
  ],
  [
    "userinfo-port",
    "https://user:secret@www.wsdot.wa.gov:444/ferries/api/vessels/rest/vesselverbose",
  ],
  [
    "empty-query",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose?",
  ],
  [
    "empty-fragment",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose#",
  ],
  [
    "empty-query-fragment",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose?#",
  ],
];

const invalidCases = [
  ["foreign", "https://example.test/internal"],
  ["http", "http://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose"],
  [
    "query",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest?target=internal",
  ],
  ["fragment", "https://www.wsdot.wa.gov/ferries/api/vessels/rest#internal"],
  [
    "malformed-percent",
    "https://www.wsdot.wa.gov/ferries/api/vessels/rest/%zz",
  ],
  ["relative", "/ferries/api/vessels/rest/vesselverbose"],
];

// emit all source observations in stable order
const main = async () => {
  const output = [];

  // execute all current caller and normalization paths
  for (const [name, input] of requestCases) {
    const runtime = loadModule({
      environment: "production",
      scenario: { kind: "success" },
    });
    const value = await runtime.exports.wsfRequest(input);
    const fetchRecord = runtime.records.find((record) =>
      record.startsWith("fetch:")
    );
    output.push(
      [
        "request",
        name,
        fetchRecord?.slice("fetch:".length),
        runtime.records
          .find((record) => record.startsWith("timeout:"))
          ?.slice(8),
        runtime.records.includes("method:GET") ? "GET" : "-",
        runtime.records.includes("accept:application/json")
          ? "application/json"
          : "-",
        value?.ok === true ? "value" : "-",
      ].join("\t")
    );
  }

  // prove invalid inputs fail before a physical handoff
  for (const [name, input] of invalidCases) {
    const runtime = loadModule({
      environment: "production",
      scenario: { kind: "success" },
    });
    let kind = "none";
    try {
      await runtime.exports.wsfRequest(input);
    } catch (error) {
      kind = error instanceof URIError ? "URIError" : error.name;
    }
    output.push(
      [
        "invalid",
        name,
        kind,
        runtime.records.some((record) => record.startsWith("fetch:"))
          ? "fetch"
          : "no-fetch",
      ].join("\t")
    );
  }

  const lifecycleCases = [
    ["success", "production", undefined, 200],
    ["decode-error", "production", undefined, 200],
    ["json-timeout", "production", undefined, 200],
    ["http", "development", undefined, 503],
    ["text-timeout", "development", undefined, 503],
    ["timeout", "production", "1250.5", undefined],
    ["transport", "development", undefined, undefined],
  ];

  // observe status ordering and timer cleanup on each terminal path
  for (const [kind, environment, override, status] of lifecycleCases) {
    const runtime = loadModule({
      environment,
      override,
      scenario: { kind, status },
    });
    runtime.exports.setWsfCoreReady(true);
    runtime.exports.setWsfWarming(false);
    const value = await runtime.exports.wsfRequest(
      "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose"
    );
    const state = runtime.exports.getWsfStatus();
    const clearCount = runtime.records.filter(
      (record) => record === "clear-timeout"
    ).length;
    // finally clears the request timer exactly once
    if (clearCount !== 1) {
      throw new Error(`unexpected timer clear count: ${clearCount}`);
    }
    output.push(
      [
        "lifecycle",
        kind,
        `offline=${state.offline}`,
        `core=${state.coreReady}`,
        `warming=${state.warming}`,
        runtime.records.find((record) => record.startsWith("timeout:")),
        runtime.records.find(
          (record) => record.startsWith("json:") || record.startsWith("text:")
        ) ?? "body:none",
        runtime.records.includes("clear-timeout") ? "cleared" : "not-cleared",
        value === undefined ? "unavailable" : "value",
      ].join("\t")
    );
  }

  process.stdout.write(`${output.join("\n")}\n`);
};

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
