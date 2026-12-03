"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const ROOT = process.env.REPO_ROOT ?? path.resolve(__dirname, "../../..");
const NOW = new Date("2026-01-20T12:00:00.000Z");
const NOW_SECONDS = Math.floor(NOW.getTime() / 1000);

// transpile one actual TypeScript module against a closed inert dependency set
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0, relativePath);
  const moduleRecord = { exports: {} };
  // reject every dependency outside the reviewed closure
  function load(specifier) {
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed public fare dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(moduleRecord.exports, load, moduleRecord, filename, path.dirname(filename));
  return moduleRecord.exports;
}

// extract the exact canonical-selection initializer without loading Sequelize
function canonicalFareSelections() {
  const filename = path.join(ROOT, "server/lib/fares.ts");
  const parsed = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = [];
  // inspect every declaration for the one reviewed owner symbol
  function visit(node) {
    if (
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === "canonicalFareSelections" &&
      node.initializer
    ) {
      declarations.push(node.initializer.getText(parsed));
    }
    ts.forEachChild(node, visit);
  }
  visit(parsed);
  assert.equal(declarations.length, 1);
  const result = ts.transpileModule(`module.exports = ${declarations[0]};`, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const moduleRecord = { exports: {} };
  compileFunction(result.outputText, ["module", "exports"])(
    moduleRecord,
    moduleRecord.exports
  );
  return moduleRecord.exports;
}

const defaults = loadTypeScript("shared/lib/fareDefaults.ts", {});
const canonical = canonicalFareSelections();
const trace = [];
const warnings = [];
let catalogFind;
let quoteProvider;

const catalogStore = {
  // retain scenario-controlled exact catalog reads
  async find(input) {
    trace.push(
      `catalog:${input.departingTerminalId}:${input.arrivingTerminalId}`
    );
    return catalogFind ? catalogFind(input) : undefined;
  },
  async save() {
    trace.push("catalog-save");
  },
};
const quoteStore = {
  // force live quotes while preserving exact cache-read order
  async findExact(input) {
    trace.push(`quote-cache:${input.lineItems[0]?.fareLineItemId ?? 0}`);
    return [];
  },
  async save(quote) {
    trace.push(`quote-save:${quote.request.lineItems[0]?.fareLineItemId ?? 0}`);
  },
};
const adapter = {
  async getCatalog(input) {
    trace.push(
      `provider-catalog:${input.departingTerminalId}:${input.arrivingTerminalId}`
    );
    throw new Error("unexpected catalog provider");
  },
  async getQuote(input) {
    trace.push(`provider-quote:${input.lineItems[0]?.fareLineItemId ?? 0}`);
    return quoteProvider(input);
  },
};
const serviceModule = loadTypeScript("server/services/public/fares.ts", {
  "../../lib/fareCache": {
    warmFareCatalogInBackground() {
      trace.push("catalog-warm");
    },
    warmFareQuoteInBackground() {
      trace.push("quote-warm");
    },
  },
  "../../lib/fares": {
    FARE_CACHE_FRESH_SECONDS: 6 * 60 * 60,
    FARE_CACHE_STALE_SECONDS: 7 * 24 * 60 * 60,
    canonicalFareSelections: canonical,
    sequelizeFareCatalogStore: catalogStore,
    sequelizeFareQuoteStore: quoteStore,
  },
  "../../lib/logger": {
    warn(message, fields) {
      warnings.push({ fields, message });
    },
  },
  "../../lib/wsf/fares": { createFareAdapter: () => adapter },
  "shared/lib/fareCollectionPolicy": {
    FARE_COLLECTION_POLICY: [],
    validateFareCollectionPolicy() {
      throw new Error("policy validation reached without stored candidates");
    },
  },
  "shared/lib/fareDefaults": defaults,
});

// construct one exact source freshness generation
function freshness(age = 0) {
  return {
    fetchedAt: NOW_SECONDS - age,
    policyVersion: "policy-1",
    sourceCacheFlushDate: "generation-1",
    validFrom: "2026-01-01",
    validThrough: "2026-12-31",
  };
}

const trip = {
  arrivingTerminalId: "21",
  departingTerminalId: "16",
  roundTrip: true,
  tripDate: "2026-01-20",
};

// construct the two strict labels including both Unicode source alternatives
function catalog(request = trip) {
  return {
    collectionDescription: null,
    fares: [
      {
        amount: 11.35,
        category: "Passenger",
        directionIndependent: false,
        id: 101,
        label: "Adult (age 19 – 64)",
      },
      {
        amount: 40.5,
        category: "Vehicle",
        directionIndependent: false,
        id: 201,
        label: "Vehicle Under 22’ (standard veh) & Driver",
      },
    ],
    freshness: freshness(),
    kind: "catalog",
    request,
  };
}

// return explicit official totals for one exact selection
function quote(input) {
  const vehicle = input.lineItems[0].fareLineItemId === 201;
  return {
    freshness: freshness(),
    kind: "quote",
    request: input,
    totals: [
      {
        amount: vehicle ? 20.25 : 11.35,
        briefDescription: "Depart",
        description: "Departure fare",
        type: "depart",
      },
      {
        amount: vehicle ? 40.5 : 11.35,
        briefDescription: "Total",
        description: "Round-trip total",
        type: "total",
      },
    ],
  };
}

// reset one scenario without rebuilding the actual service module
function reset() {
  trace.length = 0;
  warnings.length = 0;
  catalogFind = undefined;
  quoteProvider = quote;
}

// emit compact stable observations from the actual source service
async function main() {
  reset();
  let service = serviceModule.createPublicFareQueryService({
    adapter,
    catalogStore,
    now: () => NOW,
    policyEntries: [],
    quoteStore,
  });
  const rates = await service.getDefaultRates(
    { catalog: catalog(), kind: "catalog" },
    trip
  );
  assert.equal(rates.passenger.oneWay.amount, 11.35);
  assert.equal(rates.standardVehicle.roundTrip.amount, 40.5);
  process.stdout.write(
    `PUBLIC_FARE_SERVICE\tcatalog-rates\t${rates.passenger.oneWay.amount}\t${rates.standardVehicle.roundTrip.amount}\t${trace.join(",")}\n`
  );

  reset();
  quoteProvider = async (input) => {
    // one exceptional category must not erase the independent result
    if (input.lineItems[0].fareLineItemId === 101) {
      throw new Error("apiaccesscode=private");
    }
    return quote(input);
  };
  service = serviceModule.createPublicFareQueryService({
    adapter,
    catalogStore,
    now: () => NOW,
    policyEntries: [],
    quoteStore,
  });
  const partial = await service.getDefaultRates(
    { catalog: catalog(), kind: "catalog" },
    trip
  );
  assert.equal(partial.passenger.oneWay, null);
  assert.equal(partial.standardVehicle.roundTrip.amount, 40.5);
  assert.equal(warnings.length, 1);
  assert.doesNotMatch(JSON.stringify(warnings), /private/);
  process.stdout.write(
    `PUBLIC_FARE_SERVICE\tcategory-failure\t${warnings[0].fields.category}\t${partial.standardVehicle.roundTrip.amount}\n`
  );

  reset();
  catalogFind = async () => catalog();
  service = serviceModule.createPublicFareQueryService({
    adapter,
    catalogStore,
    now: () => NOW,
    policyEntries: [],
    quoteStore,
  });
  const outbound = {
    arrivingTerminalId: "16",
    departingTerminalId: "21",
    roundTrip: true,
    tripDate: trip.tripDate,
  };
  const noFare = {
    freshness: freshness(60),
    kind: "no-fare",
    message: "No fare",
    request: outbound,
    sourceUrl: null,
  };
  const reverse = await service.getDefaultRates(
    { kind: "no-fare", noFare },
    outbound
  );
  assert.equal(reverse.passenger.oneWay.amount, 0);
  assert.equal(reverse.standardVehicle.roundTrip.amount, 40.5);
  process.stdout.write(
    `PUBLIC_FARE_SERVICE\tno-fare-reverse\t${reverse.passenger.oneWay.amount}\t${reverse.standardVehicle.roundTrip.amount}\t${trace[0]}\n`
  );

  reset();
  const unavailable = await service.getDefaultRates(
    { kind: "unavailable", reason: "policy" },
    trip
  );
  assert.equal(unavailable, undefined);
  assert.deepEqual(trace, []);
  process.stdout.write("PUBLIC_FARE_SERVICE\tunavailable\tno-effects\n");
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
