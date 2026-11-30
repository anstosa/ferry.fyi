"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { Op } = require("sequelize");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// Execute one actual TypeScript module against a closed inert dependency map.
function loadModule(relative, dependencies) {
  const filename = path.join(root, relative);
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  // refuse any dependency outside the reviewed closure.
  function load(specifier) {
    assert.ok(Object.hasOwn(dependencies, specifier), specifier);
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

// Observe actual monthly open/settle ordering without a database.
async function usageObservation() {
  const trace = [];
  const row = {
    attemptCount: 7999,
    knownFailureCount: 1,
    month: "2026-11",
    reached100At: null,
    reached80At: null,
    sku: "compute_routes_essentials",
    successCount: 7990,
    async increment(field) {
      trace.push(`increment:${field}`);
      this[field] += 1;
    },
    async reload() {
      trace.push("reload");
    },
    async save() {
      trace.push("save");
    },
  };
  const model = {
    sequelize: {
      async transaction(callback) {
        trace.push("begin");
        const value = await callback({ LOCK: { UPDATE: "UPDATE" } });
        trace.push("commit");
        return value;
      },
    },
    async findOrCreate(options) {
      trace.push(`findOrCreate:${options.where.month}:${options.where.sku}`);
      return [row, false];
    },
    async increment(field, options) {
      trace.push(`complete:${field}:${options.where.month}:${options.where.sku}`);
    },
    async findAll() {
      return [];
    },
    async destroy() {
      return 0;
    },
  };
  const source = loadModule("server/lib/googleRoutesUsage.ts", {
    sequelize: { Op },
    "~/models/GoogleRoutesUsageMonth": {
      GoogleRoutesUsageMonth: model,
    },
  });
  const store = source.createGoogleRoutesUsageStore({
    emitAlert: (alert) => trace.push(`alert:${alert.threshold}:${alert.estimatedBillable}`),
    model,
  });
  const at = new Date("2026-11-25T12:34:56.789Z");
  const handle = await store.open("compute_routes_essentials", at);
  await store.complete(handle, "success");
  const snapshot = source.toGoogleRoutesUsageSnapshot({
    attemptCount: 5,
    knownFailureCount: 1,
    month: "2026-11",
    sku: "compute_routes_pro",
    successCount: 2,
  });
  return {
    handle,
    month: source.getGoogleRoutesPacificMonth(at),
    snapshot,
    trace,
  };
}

// Observe exact causal read filters and safe-epoch row projection.
async function observationRead() {
  const queries = [];
  const rows = [
    {
      allocationGroupId: "00000000-0000-4000-8000-000000000001",
      arrivalId: "8",
      departureEstimateDriveUpSpaces: null,
      departureId: "12",
      departureTime: "1000",
      driveUpDisplayed: true,
      driveUpSpaces: 12,
      forecastFullProbability: null,
      forecastFullRisk: null,
      forecastSource: null,
      isCancelled: false,
      maxSpaceCount: 100,
      modelInputSchemaVersion: "capacity-input-v1",
      pollId: "00000000-0000-4000-8000-000000000002",
      projectedDepartureAt: null,
      providerReportedAt: null,
      receivedAt: "900",
      repairReason: null,
      reportingStartedAtReceipt: null,
      reportingStateAtReceipt: "inactive-all-open",
      reservableDisplayed: false,
      reservableSpaces: null,
      sourceKind: "wsf-direct",
      triggerAllocationGroupId: null,
      triggerPollId: null,
      usableForFillLabel: false,
      vesselId: "vessel",
    },
    {
      departureTime: "9007199254740993",
      receivedAt: "900",
    },
  ];
  const model = {
    async findAll(options) {
      queries.push({
        arrivalId: options.where.arrivalId,
        asOf: options.where.receivedAt[Op.lte],
        departureId: options.where.departureId,
        departureTimes: options.where.departureTime[Op.in],
        order: options.order,
      });
      return rows;
    },
  };
  const source = loadModule("server/lib/capacityObservations.ts", {
    sequelize: { Op },
    "~/lib/db": { db: {} },
    "~/models/CapacityObservation": { __esModule: true, default: model },
  });
  const empty = await source.readCapacityObservations({
    arrivalId: "8",
    asOf: 1,
    departureId: "12",
    departureTimes: [],
  });
  const observations = await source.readCapacityObservations({
    arrivalId: "8",
    asOf: 2500.75,
    departureId: "12",
    departureTimes: [1000, 2000],
  });
  return { empty, observations, queries };
}

Promise.all([usageObservation(), observationRead()])
  .then(([usage, observations]) => {
    process.stdout.write(`GOOGLE_USAGE\t${JSON.stringify(usage)}\n`);
    process.stdout.write(
      `FILL_OBSERVATIONS\t${JSON.stringify(observations)}\n`
    );
  })
  .catch((error) => {
    process.stderr.write(`${error.stack ?? error}\n`);
    process.exitCode = 1;
  });
