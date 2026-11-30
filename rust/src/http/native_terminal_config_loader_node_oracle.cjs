"use strict";

const { Buffer } = require("node:buffer");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const serviceSource = fs.readFileSync(
  "server/services/leaderboardAutomaticNativeConfig.ts",
  "utf8"
);
const terminalData = JSON.parse(
  fs.readFileSync("shared/data/terminals.json", "utf8")
);
const sourceFile = ts.createSourceFile(
  "leaderboardAutomaticNativeConfig.ts",
  serviceSource,
  ts.ScriptTarget.ESNext,
  true,
  ts.ScriptKind.TS
);

// extract one exact top-level declaration by name
const declarationText = (name) => {
  const found = sourceFile.statements.find((statement) => {
    if (
      ts.isClassDeclaration(statement) ||
      ts.isFunctionDeclaration(statement)
    ) {
      return statement.name?.text === name;
    }
    return (
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => declaration.name.getText(sourceFile) === name
      )
    );
  });
  if (!found) {
    throw new Error(`terminal config declaration drifted: ${name}`);
  }
  return found.getText(sourceFile);
};

const extracted = [
  "AutomaticTerminalConfigError",
  "compareTerminalIds",
  "isRecord",
  "requireBudget",
  "configGenerationNumber",
  "canonicalRegionBytes",
  "regionContentHash",
  "canonicalRegionJson",
  "validateRegionSet",
  "hydrateStoredConfig",
  "loadAutomaticTerminalConfigGeneration",
  "loadCurrentAutomaticTerminalConfig",
]
  .map(declarationText)
  .join("\n");

const terminalIds = Object.keys(terminalData);
const projectionSource = `
let generationTrace = null;
const JSON = {
  parse(value) {
    if (generationTrace !== null) generationTrace.push("parse");
    return parseJson(value);
  },
  stringify: stringifyJson,
};
const createHash = (...arguments_) => {
  if (generationTrace !== null) generationTrace.push("hash");
  return injectedCreateHash(...arguments_);
};
const AUTOMATIC_TERMINAL_CONFIG_SCHEMA_VERSION = 1;
const ANDROID_AUTOMATIC_TERMINAL_REGION_BUDGET = 100;
const IOS_AUTOMATIC_TERMINAL_REGION_BUDGET = 20;
const defaultPlatformBudgets = {
  androidRegionBudget: ANDROID_AUTOMATIC_TERMINAL_REGION_BUDGET,
  iosRegionBudget: IOS_AUTOMATIC_TERMINAL_REGION_BUDGET,
};
const expectedTerminalIds = new Set(${JSON.stringify(terminalIds)});
const Op = { lte: Symbol("lte") };
const isSafeUnsignedInteger = (value) => Number.isSafeInteger(value) && value >= 0;
const isPositiveUint32 = (value) =>
  isSafeUnsignedInteger(value) && value > 0 && value <= 0xffffffff;
const isIdentifier = (value) =>
  typeof value === "string" &&
  value.length > 0 &&
  Buffer.byteLength(value, "utf8") <= 128 &&
  !/[\\u0000-\\u001f\\u007f]/u.test(value);
const canonicalAutomaticTerminalRegionBytesV1 = (regions) => {
  const seen = new Set();
  let generation = null;
  for (const region of regions) {
    if (
      !isSafeUnsignedInteger(region.configGeneration) ||
      region.configGeneration === 0 ||
      !Number.isInteger(region.latitudeE7) ||
      region.latitudeE7 < -900000000 ||
      region.latitudeE7 > 900000000 ||
      !Number.isInteger(region.longitudeE7) ||
      region.longitudeE7 < -1800000000 ||
      region.longitudeE7 > 1800000000 ||
      !isPositiveUint32(region.radiusMillimeters) ||
      !isIdentifier(region.terminalId) ||
      seen.has(region.terminalId) ||
      (generation !== null && generation !== region.configGeneration)
    ) {
      throw new Error("invalid automatic terminal regions");
    }
    seen.add(region.terminalId);
    generation = region.configGeneration;
  }
  const canonical = [...regions]
    .sort((left, right) =>
      Buffer.compare(Buffer.from(left.terminalId), Buffer.from(right.terminalId))
    )
    .map(({ latitudeE7, longitudeE7, radiusMillimeters, terminalId }) => ({
      latitudeE7,
      longitudeE7,
      radiusMillimeters,
      terminalId,
    }));
  return Buffer.from(JSON.stringify(canonical));
};
let rows = [];
let readFailure = false;
let observedQuery = null;
const proofTransaction = { identity: 42 };
const LeaderboardAutomaticTerminalConfig = {
  async findOne(query) {
    observedQuery = query;
    if (readFailure) {
      throw new Error("read failed");
    }
    const now = query.where.activatedAt[Op.lte].getTime();
    return (
      rows
        .filter((row) => row.activatedAt.getTime() <= now)
        .sort((left, right) => Number(right.configGeneration) - Number(left.configGeneration))[0] ??
      null
    );
  },
  async findByPk(generation, options) {
    generationTrace.push("read");
    if (options?.transaction !== proofTransaction) {
      throw new Error("historical read escaped supplied transaction");
    }
    if (readFailure) {
      throw new Error("read failed");
    }
    return (
      rows.find((row) => Number(row.configGeneration) === generation) ?? null
    );
  },
};
${extracted}
const execute = async (fixtureRows, budgets, now, failRead) => {
  rows = fixtureRows;
  readFailure = failRead;
  observedQuery = null;
  generationTrace = null;
  try {
    const loaded = await loadCurrentAutomaticTerminalConfig(budgets, new Date(now));
    if (
      JSON.stringify(observedQuery.order) !== JSON.stringify([["configGeneration", "DESC"]]) ||
      observedQuery.where.activatedAt[Op.lte].getTime() !== now
    ) {
      throw new Error("query drifted");
    }
    return { loaded };
  } catch (error) {
    if (error instanceof AutomaticTerminalConfigError) {
      return { code: error.code };
    }
    return { readError: true };
  }
};
const executeGeneration = async (fixtureRows, budgets, generation, failRead) => {
  rows = fixtureRows;
  readFailure = failRead;
  generationTrace = [];
  const finish = (result) => {
    const trace = generationTrace;
    generationTrace = null;
    return { ...result, trace };
  };
  try {
    const loaded = await loadAutomaticTerminalConfigGeneration(
      generation,
      budgets,
      proofTransaction
    );
    return finish({ loaded });
  } catch (error) {
    if (error instanceof AutomaticTerminalConfigError) {
      return finish({ code: error.code });
    }
    return finish({ readError: true });
  }
};
module.exports = { execute, executeGeneration };
`;

const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of executing a partial service closure
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  Buffer,
  Date,
  Error,
  Map,
  Number,
  Object,
  Promise,
  Set,
  String,
  injectedCreateHash: createHash,
  parseJson: JSON.parse,
  stringifyJson: JSON.stringify,
  exports: moduleRecord.exports,
  module: moduleRecord,
});
const { execute, executeGeneration } = moduleRecord.exports;

const sortedIds = [...terminalIds].sort((left, right) =>
  Buffer.compare(Buffer.from(left), Buffer.from(right))
);
const baseGeometry = sortedIds.map((terminalId, index) => ({
  latitudeE7: 470000000 + index,
  longitudeE7: -1220000000 - index,
  radiusMillimeters: 304800,
  terminalId,
}));
const canonicalJson = JSON.stringify(baseGeometry);
const canonicalHash = createHash("sha256").update(canonicalJson).digest("hex");
const budgets = { androidRegionBudget: 100, iosRegionBudget: 20 };

// construct one isolated durable row
const row = (overrides = {}) => ({
  activatedAt: new Date(1000),
  configGeneration: "7",
  contentHash: canonicalHash,
  generatedAt: new Date(900),
  regionJson: canonicalJson,
  retainUntil: new Date(10000),
  schemaVersion: 1,
  ...overrides,
});

// encode one actual service result without fixture object identity
const token = (observed) => {
  if (observed.code) {
    return `error:${observed.code}`;
  }
  if (observed.readError) {
    return "read-error";
  }
  const loaded = observed.loaded;
  return `ok;generation=${loaded.configGeneration};hash=${loaded.contentHash};times=${loaded.activatedAt.getTime()}:${loaded.generatedAt.getTime()}:${loaded.retainUntil.getTime()};schema=${loaded.schemaVersion};regions=${loaded.regions.length};first=${loaded.regions[0].terminalId};last=${loaded.regions.at(-1).terminalId};json-bytes=${Buffer.byteLength(loaded.regionJson)}`;
};

// evaluate one actual hydrate/load mutation
const evaluate = async (name) => {
  let fixtureRows = [row()];
  let fixtureBudgets = budgets;
  let now = 2000;
  let failRead = false;
  // mutate only the durable fact owned by this case
  switch (name) {
    case "latest-active":
      fixtureRows = [
        row({ configGeneration: "6", activatedAt: new Date(500) }),
        row(),
        row({ configGeneration: "8", activatedAt: new Date(3000) }),
      ];
      break;
    case "numeric-generation":
      fixtureRows = [row({ configGeneration: 7 })];
      break;
    case "missing":
      fixtureRows = [];
      break;
    case "future-only":
      fixtureRows = [row({ activatedAt: new Date(3000) })];
      break;
    case "read-failure":
      failRead = true;
      break;
    case "invalid-generation-zero":
      fixtureRows = [row({ configGeneration: "0" })];
      break;
    case "invalid-generation-fraction":
      fixtureRows = [row({ configGeneration: "7.5" })];
      break;
    case "stale-schema":
      fixtureRows = [row({ schemaVersion: 2 })];
      break;
    case "invalid-json":
      fixtureRows = [row({ regionJson: "{" })];
      break;
    case "non-array":
      fixtureRows = [row({ regionJson: "{}" })];
      break;
    case "empty-array":
      fixtureRows = [row({ regionJson: "[]" })];
      break;
    case "malformed-record": {
      const geometry = JSON.parse(canonicalJson);
      geometry[0].extra = true;
      fixtureRows = [row({ regionJson: JSON.stringify(geometry) })];
      break;
    }
    case "duplicate": {
      const geometry = JSON.parse(canonicalJson);
      geometry[1].terminalId = geometry[0].terminalId;
      fixtureRows = [row({ regionJson: JSON.stringify(geometry) })];
      break;
    }
    case "invalid-coordinate": {
      const geometry = JSON.parse(canonicalJson);
      geometry[0].latitudeE7 = 900000001;
      fixtureRows = [row({ regionJson: JSON.stringify(geometry) })];
      break;
    }
    case "invalid-radius": {
      const geometry = JSON.parse(canonicalJson);
      geometry[0].radiusMillimeters = 0;
      fixtureRows = [row({ regionJson: JSON.stringify(geometry) })];
      break;
    }
    case "radius-above-uint32": {
      const geometry = JSON.parse(canonicalJson);
      geometry[0].radiusMillimeters = 4294967296;
      fixtureRows = [row({ regionJson: JSON.stringify(geometry) })];
      break;
    }
    case "incomplete": {
      const geometry = JSON.parse(canonicalJson);
      geometry.pop();
      fixtureRows = [row({ regionJson: JSON.stringify(geometry) })];
      break;
    }
    case "over-budget":
      fixtureBudgets = { androidRegionBudget: 18, iosRegionBudget: 20 };
      break;
    case "reordered": {
      const geometry = JSON.parse(canonicalJson).reverse();
      fixtureRows = [row({ regionJson: JSON.stringify(geometry) })];
      break;
    }
    case "whitespace":
      fixtureRows = [row({ regionJson: `${canonicalJson} ` })];
      break;
    case "hash-mismatch":
      fixtureRows = [row({ contentHash: "0".repeat(64) })];
      break;
    case "uppercase-hash":
      fixtureRows = [row({ contentHash: canonicalHash.toUpperCase() })];
      break;
    default:
      throw new Error(`unknown loader fixture: ${name}`);
  }
  return `${name}=${token(await execute(fixtureRows, fixtureBudgets, now, failRead))}`;
};

const names = [
  "latest-active",
  "numeric-generation",
  "missing",
  "future-only",
  "read-failure",
  "invalid-generation-zero",
  "invalid-generation-fraction",
  "stale-schema",
  "invalid-json",
  "non-array",
  "empty-array",
  "malformed-record",
  "duplicate",
  "invalid-coordinate",
  "invalid-radius",
  "radius-above-uint32",
  "incomplete",
  "over-budget",
  "reordered",
  "whitespace",
  "hash-mismatch",
  "uppercase-hash",
];

const generationNames = [
  "generation-exact",
  "generation-earlier-than-latest",
  "generation-missing",
  "generation-read-failure",
  "generation-invalid-zero",
  "generation-invalid-fraction",
  "generation-invalid-unsafe",
  "generation-stale-schema",
  "generation-hash-mismatch",
];

// evaluate one exact source historical-generation lookup
const evaluateGeneration = async (name) => {
  let fixtureRows = [row()];
  let generation = 7;
  let failRead = false;
  // mutate only the generation read or stored fact named by this case
  switch (name) {
    case "generation-exact":
      break;
    case "generation-earlier-than-latest":
      fixtureRows = [
        row({
          activatedAt: new Date(500),
          configGeneration: "6",
          generatedAt: new Date(400),
          retainUntil: new Date(9000),
        }),
        row(),
      ];
      generation = 6;
      break;
    case "generation-missing":
      generation = 9;
      break;
    case "generation-read-failure":
      failRead = true;
      break;
    case "generation-invalid-zero":
      generation = 0;
      break;
    case "generation-invalid-fraction":
      generation = 7.5;
      break;
    case "generation-invalid-unsafe":
      generation = Number.MAX_SAFE_INTEGER + 1;
      break;
    case "generation-stale-schema":
      fixtureRows = [row({ schemaVersion: 2 })];
      break;
    case "generation-hash-mismatch":
      fixtureRows = [row({ contentHash: "0".repeat(64) })];
      break;
    default:
      throw new Error(`unknown generation loader fixture: ${name}`);
  }
  const observed = await executeGeneration(
    fixtureRows,
    budgets,
    generation,
    failRead
  );
  return `${name}=${token(observed)};trace=${observed.trace.join(",")}`;
};

// run sequentially because the extracted service uses one inert database stub
const run = async () => {
  const lines = [];
  // preserve fixture order for byte-exact Rust comparison
  for (const name of names) {
    lines.push(await evaluate(name));
  }
  // preserve historical fixture order after the already reviewed current reads
  for (const name of generationNames) {
    lines.push(await evaluateGeneration(name));
  }
  if (lines.length !== 31) {
    throw new Error(
      `native terminal config loader fixture drift: ${lines.length}`
    );
  }
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
    return;
  }
  process.stdout.write(
    `native terminal config loader oracle: ${lines.length} durable-read cases passed\n`
  );
};

run();
