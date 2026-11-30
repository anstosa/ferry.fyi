#!/usr/bin/env node
"use strict";

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(root, "shared/lib/observability.ts");

// load the actual source through an inert commonjs compilation
function loadAuthority() {
  const source = fs.readFileSync(sourcePath, "utf8");
  const compiled = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: sourcePath,
    reportDiagnostics: true,
  });
  // reject any syntax diagnostic before evaluation
  if (compiled.diagnostics?.length) {
    throw new Error("observability authority transpilation failed");
  }
  const module = Object.assign(Object.create(null), {
    exports: Object.create(null),
  });
  const sandbox = Object.assign(Object.create(null), {
    exports: module.exports,
    module,
  });
  const context = vm.createContext(sandbox, {
    codeGeneration: { strings: false, wasm: false },
    name: "ferry-observability-authority",
  });
  const script = new vm.Script(compiled.outputText, {
    filename: sourcePath,
  });
  script.runInContext(context, {
    timeout: 1_000,
  });
  return { authority: module.exports, context, module, sandbox };
}

// verify benign context configuration and one ordinary source result
function selfTest() {
  const { authority, context, module, sandbox } = loadAuthority();
  // require null-prototype custody objects around commonjs exports
  if (
    Object.getPrototypeOf(sandbox) !== null ||
    Object.getPrototypeOf(module) !== null ||
    Object.getPrototypeOf(module.exports) !== null
  ) {
    throw new Error(
      "observability sandbox custody objects are not null-prototype"
    );
  }
  let stringsDisabled = false;
  try {
    new vm.Script('eval("1")').runInContext(context, { timeout: 100 });
  } catch (error) {
    stringsDisabled =
      error?.name === "EvalError" &&
      error.message ===
        "Code generation from strings disallowed for this context";
  }
  // require the configured string-code-generation denial
  if (!stringsDisabled) {
    throw new Error("observability sandbox string code generation is enabled");
  }
  let wasmDisabled = false;
  try {
    new vm.Script(
      "new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0]))"
    ).runInContext(context, { timeout: 100 });
  } catch (error) {
    wasmDisabled =
      error?.name === "CompileError" &&
      error.message ===
        "WebAssembly.Module(): Wasm code generation disallowed by embedder";
  }
  // require the configured wasm-code-generation denial
  if (!wasmDisabled) {
    throw new Error("observability sandbox wasm code generation is enabled");
  }
  // require normal source execution inside the same bounded context
  if (authority.rate(1, 2) !== 0.5) {
    throw new Error("observability sandbox normal source execution failed");
  }
}

// preserve javascript numeric edge cases in one stable token
function encodeNumber(value) {
  // distinguish reachable non-json numeric states
  if (Number.isNaN(value)) return "NaN";
  if (value === Infinity) return "Infinity";
  if (value === -Infinity) return "-Infinity";
  if (Object.is(value, -0)) return "-0";
  return String(value);
}

// encode the closed result grammar without json's null normalization
function encode(value) {
  // retain each primitive result distinctly
  if (value === undefined) return "undefined";
  if (value === null) return "null";
  if (typeof value === "number") return encodeNumber(value);
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "string") return JSON.stringify(value);
  // preserve array order if a future case uses one
  if (Array.isArray(value)) return `[${value.map(encode).join(",")}]`;
  // preserve source insertion order for returned object fields
  if (typeof value === "object") {
    return `{${Object.keys(value)
      .map((key) => `${key}:${encode(value[key])}`)
      .join(",")}}`;
  }
  throw new Error(`unsupported oracle value: ${typeof value}`);
}

// turn one success or exact error into a protocol row
function observe(name, action) {
  try {
    return `${name}\t${encode(action())}`;
  } catch (error) {
    return `${name}\terror:${JSON.stringify(error.message)}`;
  }
}

// execute branch-complete exact-source observations
function protocol(authority) {
  const lines = [];
  const add = (name, action) => lines.push(observe(name, action));
  // nearest-rank percentile and reachable undefined behavior
  add("percentile-empty", () => authority.percentile([], 0.5));
  add("percentile-zero", () => authority.percentile([3, 1, 2], 0));
  add("percentile-middle", () => authority.percentile([3, 1, 2], 0.5));
  add("percentile-one", () => authority.percentile([3, 1, 2], 1));
  add("percentile-nan-quantile", () => authority.percentile([3, 1, 2], NaN));
  add("percentile-infinite-quantile", () =>
    authority.percentile([3, 1, 2], Infinity)
  );
  add("percentile-nan-value", () => authority.percentile([1, NaN], 0.5));
  add("percentile-infinite-value", () =>
    authority.percentile([1, Infinity], 0.5)
  );
  add("percentile-signed-zero", () => authority.percentile([-0, 0], 0));

  // safe-integer rate validation and signed-zero division
  add("rate-half", () => authority.rate(1, 2));
  add("rate-signed-zero", () => authority.rate(-0, 2));
  add("rate-zero-denominator", () => authority.rate(0, -0));
  add("rate-negative", () => authority.rate(-1, 2));
  add("rate-fraction", () => authority.rate(0.5, 2));
  add("rate-nan", () => authority.rate(NaN, 2));
  add("rate-infinite", () => authority.rate(1, Infinity));
  add("rate-unsafe", () => authority.rate(1, 9_007_199_254_740_992));
  add("rate-reversed", () => authority.rate(3, 2));
  add("rate-safe-boundary", () =>
    authority.rate(9_007_199_254_740_991, 9_007_199_254_740_991)
  );

  // availability results and each exact exception class
  add("availability-reportable", () =>
    authority.calculateAvailability({
      observedAttempts: 95,
      scheduledAttempts: 100,
      successfulAttempts: 90,
    })
  );
  add("availability-exclusions", () =>
    authority.calculateAvailability({
      evidencedMonitorOutageAttempts: 5,
      observedAttempts: 80,
      plannedMaintenanceAttempts: 10,
      scheduledAttempts: 100,
      successfulAttempts: 79,
    })
  );
  add("availability-empty", () =>
    authority.calculateAvailability({
      observedAttempts: 0,
      scheduledAttempts: 0,
      successfulAttempts: -0,
    })
  );
  add("availability-invalid-count", () =>
    authority.calculateAvailability({
      observedAttempts: 1.5,
      scheduledAttempts: 2,
      successfulAttempts: 1,
    })
  );
  add("availability-exclusions-error", () =>
    authority.calculateAvailability({
      evidencedMonitorOutageAttempts: 2,
      observedAttempts: 0,
      plannedMaintenanceAttempts: 1,
      scheduledAttempts: 2,
      successfulAttempts: 0,
    })
  );
  add("availability-inconsistent", () =>
    authority.calculateAvailability({
      observedAttempts: 3,
      scheduledAttempts: 2,
      successfulAttempts: 1,
    })
  );

  // source age ordering nullish and Date.parse breadth
  add("source-age-valid", () =>
    authority.calculateSourceAge({
      retrievedAt: "2026-11-25T12:00:00.000Z",
      sourceTimestamp: "2026-11-25T11:59:00.000Z",
    })
  );
  add("source-age-future", () =>
    authority.calculateSourceAge({
      retrievedAt: "2026-11-25T12:00:00.000Z",
      sourceTimestamp: "2026-11-25T12:00:00.001Z",
    })
  );
  add("source-age-invalid-retrieval", () =>
    authority.calculateSourceAge({
      retrievedAt: "not-a-date",
      sourceTimestamp: null,
    })
  );
  add("source-age-null", () =>
    authority.calculateSourceAge({
      retrievedAt: "2026-11-25T12:00:00.000Z",
      sourceTimestamp: null,
    })
  );
  add("source-age-undefined", () =>
    authority.calculateSourceAge({
      retrievedAt: "2026-11-25T12:00:00.000Z",
      sourceTimestamp: undefined,
    })
  );
  add("source-age-invalid-source", () =>
    authority.calculateSourceAge({
      retrievedAt: "2026-11-25T12:00:00.000Z",
      sourceTimestamp: "not-a-date",
    })
  );
  add("source-age-js-whitespace", () =>
    authority.calculateSourceAge({
      retrievedAt: "\ufeff",
      sourceTimestamp: "2026-11-25T12:00:00.000Z",
    })
  );
  add("source-age-date-only", () =>
    authority.calculateSourceAge({
      retrievedAt: "2026-11-25",
      sourceTimestamp: "2026-11-24",
    })
  );

  const operation = (changes = {}) => ({
    cadenceMs: 60_000,
    endedAt: "2026-11-25T11:59:30.000Z",
    leaseExpiresAt: "2026-11-25T12:01:00.000Z",
    startedAt: "2026-11-25T11:59:00.000Z",
    status: "succeeded",
    ...changes,
  });
  const now = "2026-11-25T12:00:00.000Z";
  // operation lag validation status and strict cadence branches
  add("operation-invalid-now", () =>
    authority.calculateOperationLag(operation(), "not-a-date")
  );
  add("operation-zero-cadence", () =>
    authority.calculateOperationLag(operation({ cadenceMs: 0 }), now)
  );
  add("operation-nan-cadence", () =>
    authority.calculateOperationLag(operation({ cadenceMs: NaN }), now)
  );
  add("operation-idle-never-run", () =>
    authority.calculateOperationLag(
      operation({
        endedAt: null,
        leaseExpiresAt: null,
        startedAt: null,
        status: "idle",
      }),
      now
    )
  );
  add("operation-running-no-start", () =>
    authority.calculateOperationLag(
      operation({ startedAt: null, status: "running" }),
      now
    )
  );
  add("operation-running-no-lease", () =>
    authority.calculateOperationLag(
      operation({
        leaseExpiresAt: null,
        startedAt: "2026-11-25T12:00:01.000Z",
        status: "running",
      }),
      now
    )
  );
  add("operation-running-expired", () =>
    authority.calculateOperationLag(
      operation({
        leaseExpiresAt: "2026-11-25T12:00:00.000Z",
        startedAt: "2026-11-25T12:00:01.000Z",
        status: "running",
      }),
      now
    )
  );
  add("operation-running-future-start", () =>
    authority.calculateOperationLag(
      operation({
        startedAt: "2026-11-25T12:00:01.000Z",
        status: "running",
      }),
      now
    )
  );
  add("operation-future-end", () =>
    authority.calculateOperationLag(
      operation({ endedAt: "2026-11-25T12:00:01.000Z" }),
      now
    )
  );
  add("operation-failed", () =>
    authority.calculateOperationLag(operation({ status: "failed" }), now)
  );
  add("operation-succeeded-boundary", () =>
    authority.calculateOperationLag(
      operation({ endedAt: "2026-11-25T11:59:00.000Z" }),
      now
    )
  );
  add("operation-overdue", () =>
    authority.calculateOperationLag(
      operation({ endedAt: "2026-11-25T11:58:59.999Z" }),
      now
    )
  );
  add("operation-idle-with-end", () =>
    authority.calculateOperationLag(operation({ status: "idle" }), now)
  );
  return lines.join("\n");
}

// emit only for the explicit closed checker mode
if (process.argv.length === 3 && process.argv[2] === "--emit") {
  process.stdout.write(`${protocol(loadAuthority().authority)}\n`);
} else if (process.argv.length === 3 && process.argv[2] === "--self-test") {
  selfTest();
} else {
  process.stderr.write(
    "usage: observability_node_oracle.cjs [--emit|--self-test]\n"
  );
  process.exitCode = 1;
}
