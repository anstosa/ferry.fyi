"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// extract exact top-level declarations from one production module
const extractDeclarations = (relativePath, names) => {
  const filename = path.join(root, relativePath);
  const parsed = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  const declarations = parsed.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  // require one exact source declaration for every selected owner
  return names.map((name) => {
    const matches = declarations.filter(
      (declaration) => declaration.name.getText(parsed) === name
    );
    assert.equal(matches.length, 1, `${relativePath}:${name}`);
    return `const ${matches[0].getText(parsed)};`;
  });
};

// transpile actual declarations and close over only inert explicit effects
const compileActual = (declarations, returned, parameters = []) => {
  const compiled = ts.transpileModule(
    [...declarations, `return ${returned};`].join("\n"),
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(compiled.outputText, parameters);
};

const mathDeclarations = extractDeclarations("shared/lib/math.ts", ["round"]);
const dateActual = compileActual(
  [
    ...mathDeclarations,
    ...extractDeclarations("shared/lib/identity.ts", ["isNull"]),
    ...extractDeclarations("server/lib/wsf/date.ts", [
      "wsfDateToTimestamp",
      "toWsfDate",
    ]),
  ],
  "{ wsfDateToTimestamp, toWsfDate }",
  ["DateTime"]
)(DateTime);

const projectedActual = compileActual(
  extractDeclarations("shared/lib/projectedTiming.ts", [
    "EARLY_DEPARTURE_TOLERANCE_SECONDS",
    "isValidDepartureObservation",
  ]),
  "{ EARLY_DEPARTURE_TOLERANCE_SECONDS, isValidDepartureObservation }"
)();

let events = [];
let mode = "success";
let observationBatches = [];
let uuidValues = [];
let schedules = new Map();
let previousCrossing;
let crossings = new Map();

const CapacityObservation = {
  // retain cloned insert rows and exact managed transaction options
  async bulkCreate(rows, options) {
    const kind = rows[0]?.sourceKind ?? "empty";
    events.push(`bulk:${kind}:${rows.length}`);
    assert.equal(options.ignoreDuplicates, true);
    assert.equal(options.transaction.id, "tx");
    observationBatches.push(rows);
    // direct insert rejection occurs before any crossing lookup
    if (mode === "direct-error" && kind === "wsf-direct") {
      throw new Error("direct-bulk");
    }
  },
};

const { insertCapacityObservations, CAPACITY_MODEL_INPUT_SCHEMA_VERSION } =
  compileActual(
    extractDeclarations("server/lib/capacityObservations.ts", [
      "CAPACITY_MODEL_INPUT_SCHEMA_VERSION",
      "insertCapacityObservations",
    ]),
    "{ insertCapacityObservations, CAPACITY_MODEL_INPUT_SCHEMA_VERSION }",
    ["CapacityObservation"]
  )(CapacityObservation);

const Schedule = {
  // preserve the production cache key call while keeping dates nonidentifying
  generateKey(departureId, arrivalId) {
    return `${departureId}:${arrivalId}`;
  },
  // expose only the held physical-group schedules
  getByIndex(key) {
    return schedules.get(key);
  },
};

const { getPreviousCrossing } = compileActual(
  extractDeclarations("server/lib/wsf/updateSchedules.ts", [
    "getPreviousCrossing",
  ]),
  "{ getPreviousCrossing }",
  ["Schedule", "toWsfDate"]
)(Schedule, dateActual.toWsfDate);

// assert the pinned installed model carries transaction options into bulk work
const sequelizeModelSource = fs.readFileSync(
  path.join(root, "node_modules/sequelize/lib/model.js"),
  "utf8"
);
assert.match(
  sequelizeModelSource,
  /static async bulkCreate\(records, options = \{\}\)/
);
assert.match(sequelizeModelSource, /recursiveBulkCreate\(instances, options\)/);

// assert the pinned transaction owner commits before managed publication
const sequelizeTransactionSource = fs.readFileSync(
  path.join(root, "node_modules/sequelize/lib/transaction.js"),
  "utf8"
);
assert.match(
  sequelizeTransactionSource,
  /await this\.sequelize\.getQueryInterface\(\)\.commitTransaction\(this, this\.options\);\s+this\.cleanup\(\);/
);
assert.match(
  sequelizeTransactionSource,
  /await this\.sequelize\.getQueryInterface\(\)\.rollbackTransaction\(this, this\.options\);\s+this\.cleanup\(\);/
);

// assert the pinned dialect owner emits physical commit and rollback statements
const sequelizeTransactionQuerySource = fs.readFileSync(
  path.join(
    root,
    "node_modules/sequelize/lib/dialects/abstract/query-generator/transaction.js"
  ),
  "utf8"
);
assert.match(sequelizeTransactionQuerySource, /return "COMMIT;";/);
assert.match(sequelizeTransactionQuerySource, /return "ROLLBACK;";/);

const db = {
  // model a managed transaction boundary without opening a database connection
  async transaction(callback) {
    const transaction = { id: "tx" };
    events.push("tx:begin");
    try {
      const result = await callback(transaction);
      events.push("tx:commit");
      return result;
    } catch (error) {
      events.push("tx:rollback");
      throw error;
    }
  },
};

const Crossing = {
  // select a created or existing route row after the direct bulk insert
  async findOrCreate(options) {
    const arrivalId = options.where.arrivalId;
    events.push(`find:${arrivalId}`);
    assert.equal(options.transaction.id, "tx");
    // crossing lookup rejection occurs after the direct observation batch
    if (mode === "crossing-error" && arrivalId === "2") {
      throw new Error("crossing-find");
    }
    return [crossings.get(arrivalId), arrivalId === "2"];
  },
  // apply the predecessor repair to durable rows inside the transaction
  async update(values, options) {
    events.push("repair-sql");
    assert.deepEqual(values, { driveUpCapacity: 0, reservableCapacity: 0 });
    assert.equal(options.transaction.id, "tx");
    assert.deepEqual(options.where, {
      arrivalId: "2",
      departureId: "1",
      departureTime: 1_999_996_400,
    });
  },
};

const Vessel = {
  // return one hydrated vessel for both physical arrival rows
  getByIndex(id) {
    assert.equal(id, "9");
    return {
      departedTime: null,
      departingTerminalId: "1",
      id,
      name: "Fixture Vessel",
      scheduledDepartureTime: 2_000_000_000,
    };
  },
};

const logger = {
  // keep source logging inert
  info() {},
};

// keep formatted log content outside the ordering observation
const formatLogBlock = () => "held-log";

// preserve one projected departure without exercising accepted forecast helpers
const getProjectedTiming = ({ slot }) => ({
  departureTime: { toSeconds: () => slot.time + 30 },
});

// return one held physical group without network activity
const wsfRequest = async () => {
  events.push("request");
  return [
    {
      DepartingSpaces: [
        {
          Departure: "/Date(2000000000000-0700)/",
          IsCancelled: false,
          SpaceForArrivalTerminals: [
            {
              ArrivalTerminalIDs: [2, 3],
              DisplayDriveUpSpace: true,
              DisplayReservableSpace: true,
              DriveUpSpaceCount: 5,
              MaxSpaceCount: 20,
              ReservableSpaceCount: 2,
            },
          ],
          VesselID: 9,
        },
      ],
      TerminalID: 1,
    },
  ];
};

// return the source-ordered poll and allocation identifiers
const randomUUID = () => uuidValues.shift();

const HeldDate = {
  // expose a fixed receive clock in milliseconds
  now: () => 2_000_001_000_000,
};

const capacityActual = compileActual(
  extractDeclarations("server/lib/wsf/updateCapacity.ts", [
    "API_SPACE",
    "rawCapacityCount",
    "getCapacityReportingState",
    "getProjectedDepartureAtReceipt",
    "buildDirectObservation",
    "buildRepairObservation",
    "getReportedCapacityComponent",
    "getReportedAvailableCapacity",
    "getCapacityReportingStartedAt",
    "getCrossingDepartureDelta",
    "updateCapacity",
  ]),
  "{ updateCapacity }",
  [
    "randomUUID",
    "EARLY_DEPARTURE_TOLERANCE_SECONDS",
    "getProjectedTiming",
    "isValidDepartureObservation",
    "CAPACITY_MODEL_INPUT_SCHEMA_VERSION",
    "insertCapacityObservations",
    "db",
    "logger",
    "formatLogBlock",
    "Crossing",
    "Schedule",
    "Vessel",
    "wsfRequest",
    "toWsfDate",
    "wsfDateToTimestamp",
    "getPreviousCrossing",
    "API_TERMINALS",
    "Date",
  ]
)(
  randomUUID,
  projectedActual.EARLY_DEPARTURE_TOLERANCE_SECONDS,
  getProjectedTiming,
  projectedActual.isValidDepartureObservation,
  CAPACITY_MODEL_INPUT_SCHEMA_VERSION,
  insertCapacityObservations,
  db,
  logger,
  formatLogBlock,
  Crossing,
  Schedule,
  Vessel,
  wsfRequest,
  dateActual.toWsfDate,
  dateActual.wsfDateToTimestamp,
  getPreviousCrossing,
  "https://www.wsdot.wa.gov/ferries/api/terminals/rest",
  HeldDate
);

// construct a current slot whose publication setters expose post-commit order
const currentSlot = (arrivalId) => {
  const slot = {
    estimate: {
      driveUpCapacity: 8,
      fullProbability: 0.25,
      fullRisk: "low",
      source: "fixture",
    },
    hasPassed: false,
    time: 2_000_000_000,
  };
  Object.defineProperty(slot, "crossing", {
    configurable: true,
    get: () => null,
    set: () => events.push(`publish-crossing:${arrivalId}`),
  });
  Object.defineProperty(slot, "vessel", {
    configurable: true,
    get: () => undefined,
    set: () => events.push(`publish-vessel:${arrivalId}`),
  });
  return slot;
};

// construct one route crossing with source-compatible model methods
const currentCrossing = (arrivalId) => ({
  capacityReportingStartedAt: null,
  departureDelta: arrivalId === "3" ? 10 : null,
  isEmpty: () => false,
  async update(values, options) {
    events.push(`crossing-update:${arrivalId}`);
    assert.equal(options.transaction.id, "tx");
    Object.assign(this, values);
  },
});

// reset every held cache and effect before one source invocation
const reset = (nextMode) => {
  events = [];
  mode = nextMode;
  observationBatches = [];
  uuidValues = ["poll-id", "group-id"];
  crossings = new Map([
    ["2", currentCrossing("2")],
    ["3", currentCrossing("3")],
  ]);
  let driveUpCapacity = 4;
  let reservableCapacity = 3;
  previousCrossing = {
    arrivalId: "2",
    capacityReportingStartedAt: 1_999_995_000,
    departureDelta: 12,
    departureId: "1",
    departureTime: 1_999_996_400,
    hasDriveUp: true,
    hasPassed: () => false,
    hasReservations: true,
    isCancelled: false,
    isFull: () => false,
    totalCapacity: 20,
    vesselId: "8",
  };
  Object.defineProperty(previousCrossing, "driveUpCapacity", {
    get: () => driveUpCapacity,
    set: (value) => {
      driveUpCapacity = value;
      events.push("cache-repair:drive");
    },
  });
  Object.defineProperty(previousCrossing, "reservableCapacity", {
    get: () => reservableCapacity,
    set: (value) => {
      reservableCapacity = value;
      events.push("cache-repair:reserve");
    },
  });
  const slot2 = currentSlot("2");
  const slot3 = currentSlot("3");
  const schedule2 = {
    getSlot: (time) =>
      time === 1_999_996_400 ? { crossing: previousCrossing } : slot2,
    key: "schedule-2",
    slots: [{ crossing: previousCrossing, time: 1_999_996_400 }, slot2],
  };
  const schedule3 = {
    getSlot: () => slot3,
    key: "schedule-3",
    slots: [slot3],
  };
  schedules = new Map([
    ["1:2", schedule2],
    ["1:3", schedule3],
  ]);
};

// execute one source scenario and retain its rejection token
const runScenario = async (scenario) => {
  reset(scenario);
  try {
    const result = await capacityActual.updateCapacity();
    return { result, error: null };
  } catch (error) {
    return { result: null, error: error.message };
  }
};

// execute all deterministic source observations
const observations = async () => {
  const lines = [];
  const success = await runScenario("success");
  assert.equal(success.error, null);
  assert.deepEqual(
    success.result.map(({ key }) => key),
    ["schedule-2", "schedule-3"]
  );
  assert.ok(events.indexOf("bulk:wsf-direct:2") < events.indexOf("find:2"));
  assert.ok(events.indexOf("tx:commit") < events.indexOf("cache-repair:drive"));
  assert.ok(events.indexOf("tx:commit") < events.indexOf("publish-crossing:2"));
  lines.push(`success\torder=${events.join(">")}`);
  assert.equal(observationBatches.length, 2);
  assert.deepEqual(
    observationBatches[0].map((row) => row.arrivalId),
    ["2", "3"]
  );
  assert.equal(observationBatches[0][0].allocationGroupId, "group-id");
  assert.equal(observationBatches[0][0].pollId, "poll-id");
  assert.equal(observationBatches[0][0].projectedDepartureAt, 2_000_000_030);
  assert.equal(
    observationBatches[1][0].repairReason,
    "delayed-predecessor-missing"
  );
  lines.push(
    "observations\tdirect=2:2,3\trepair=1:2\tgroup=group-id\tpoll=poll-id"
  );
  assert.equal(previousCrossing.driveUpCapacity, 0);
  assert.equal(previousCrossing.reservableCapacity, 0);
  assert.equal(crossings.get("3").departureDelta, 10);
  lines.push("models\tcreated=1\tupdated=1\trepaired=1\tcached=0,0");

  const directError = await runScenario("direct-error");
  assert.equal(directError.error, "direct-bulk");
  assert.deepEqual(events, [
    "request",
    "tx:begin",
    "bulk:wsf-direct:2",
    "tx:rollback",
  ]);
  lines.push(`direct-error\torder=${events.join(">")}\tpublished=0`);

  const crossingError = await runScenario("crossing-error");
  assert.equal(crossingError.error, "crossing-find");
  assert.deepEqual(events, [
    "request",
    "tx:begin",
    "bulk:wsf-direct:2",
    "find:2",
    "tx:rollback",
  ]);
  lines.push(`crossing-error\torder=${events.join(">")}\tpublished=0`);
  return lines;
};

// emit only deterministic ASCII protocol lines
if (process.argv.includes("--emit")) {
  observations().then((lines) => process.stdout.write(`${lines.join("\n")}\n`));
} else {
  observations().then((lines) => {
    assert.equal(lines.length, 5);
    process.stdout.write(
      `WSF capacity group oracle: ${lines.length} groups passed\n`
    );
  });
}
