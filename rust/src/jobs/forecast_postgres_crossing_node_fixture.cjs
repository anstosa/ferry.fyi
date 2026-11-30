"use strict";

const fs = require("node:fs");
const ts = require("typescript");

// stop on one source-contract mismatch
const fail = (message) => {
  throw new Error(message);
};

// parse one actual TypeScript source without loading application dependencies
const parseTypeScript = (path) =>
  ts.createSourceFile(
    path,
    fs.readFileSync(path, "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );

const modelPath = "server/models/Crossing.ts";
const modelFile = parseTypeScript(modelPath);
const initCalls = [];

// find the exact Sequelize initializer
const visit = (node) => {
  // capture only Crossing.init calls
  if (
    ts.isCallExpression(node) &&
    ts.isPropertyAccessExpression(node.expression) &&
    node.expression.expression.getText(modelFile) === "Crossing" &&
    node.expression.name.text === "init"
  ) {
    initCalls.push(node);
  }
  ts.forEachChild(node, visit);
};
visit(modelFile);
// reject ambiguous model extraction
if (initCalls.length !== 1) {
  fail(`expected one Crossing.init, found ${initCalls.length}`);
}
const modelObject = initCalls[0].arguments[0];
// require an inline model definition
if (!ts.isObjectLiteralExpression(modelObject)) {
  fail("Crossing.init model argument is not an object literal");
}
// collect model fields without importing the application
const actualModelFields = Object.fromEntries(
  modelObject.properties.map((property) => [
    property.name.getText(modelFile),
    property.initializer.getText(modelFile),
  ])
);
const expectedModelFields = {
  arrivalId: "DataTypes.INTEGER",
  departureDelta: "DataTypes.INTEGER",
  departureId: "DataTypes.INTEGER",
  departureTime: "DataTypes.INTEGER",
  driveUpCapacity: "DataTypes.INTEGER",
  capacityReportUpdatedAt: "DataTypes.INTEGER",
  capacityReportingStartedAt: "DataTypes.INTEGER",
  hasDriveUp: "DataTypes.BOOLEAN",
  hasReservations: "DataTypes.BOOLEAN",
  isCancelled: "DataTypes.BOOLEAN",
  reservableCapacity: "DataTypes.INTEGER",
  totalCapacity: "DataTypes.INTEGER",
  vesselId: "DataTypes.STRING",
  vesselName: "DataTypes.STRING",
};
// pin the complete PostgreSQL projection surface
if (JSON.stringify(actualModelFields) !== JSON.stringify(expectedModelFields)) {
  fail(`Crossing model fields drifted: ${JSON.stringify(actualModelFields)}`);
}

const createMigration = fs.readFileSync(
  "server/migrations/20190627021500-create-crossing.js",
  "utf8"
);
// read each inert migration as source text
const migrations = [
  "server/migrations/20190627031529-add-total-capacity.js",
  "server/migrations/20190630025148-add-departure-delta.js",
  "server/migrations/20260704000100-add-crossing-vessel.js",
  "server/migrations/20260704000200-add-crossing-capacity-report-updated-at.js",
  "server/migrations/20260831000100-add-crossing-capacity-reporting-started-at.js",
].map((path) => fs.readFileSync(path, "utf8"));
const compactCreate = createMigration.replace(/\s/gu, "");
const compactAdds = migrations.join("\n").replace(/\s/gu, "");
// pin the nonnull audit key declared by the actual table migration
if (
  !compactCreate.includes(
    "id:{allowNull:false,autoIncrement:true,primaryKey:true,type:Sequelize.INTEGER,}"
  )
) {
  fail("Crossings audit id migration drifted");
}
// pin the original nullable fields and their int4 or boolean SQL types
for (const obligation of [
  "arrivalId:{type:Sequelize.INTEGER,}",
  "departureId:{type:Sequelize.INTEGER,}",
  "departureTime:{type:Sequelize.INTEGER,}",
  "driveUpCapacity:{type:Sequelize.INTEGER,}",
  "reservableCapacity:{type:Sequelize.INTEGER,}",
  "hasDriveUp:{type:Sequelize.BOOLEAN,}",
  "hasReservations:{type:Sequelize.BOOLEAN,}",
  "isCancelled:{type:Sequelize.BOOLEAN,}",
]) {
  // reject migration nullability or type drift
  if (!compactCreate.includes(obligation)) {
    fail(`Crossings create migration drifted: ${obligation}`);
  }
}
// pin every later nullable model field to its actual migration
for (const obligation of [
  '"totalCapacity",Sequelize.INTEGER',
  '"departureDelta",Sequelize.INTEGER',
  '"vesselId",Sequelize.STRING',
  '"vesselName",Sequelize.STRING',
  '"capacityReportUpdatedAt",Sequelize.INTEGER',
  '"capacityReportingStartedAt",{allowNull:true,type:Sequelize.INTEGER,}',
]) {
  // reject omitted or retyped added fields
  if (!compactAdds.includes(obligation)) {
    fail(`Crossings add migration drifted: ${obligation}`);
  }
}

const forecast = fs
  .readFileSync("server/lib/forecast.ts", "utf8")
  .replace(/\s/gu, "");
// pin the route and lower-time predicates that exclude required SQL nulls
if (
  !forecast.includes(
    "constcrossingWhere={departureId:schedule.terminalId,arrivalId:schedule.mateId,};"
  ) ||
  !forecast.includes(
    "Crossing.findAll({where:{...crossingWhere,departureTime:{[Op.gte]:startTime},},})"
  )
) {
  fail("bounded historical Crossing query drifted");
}

// project actual SQL row shapes with JavaScript coercion semantics
const project = (row) => ({
  audit: `Number(${row.id.toFixed(1)})`,
  canonical: {
    arrivalId: String(row.arrivalId),
    departureId: String(row.departureId),
    departureTime: Number(row.departureTime),
    driveUpCapacity: Number(row.driveUpCapacity ?? 0),
    reservableCapacity: Number(row.reservableCapacity ?? 0),
    totalCapacity: Number(row.totalCapacity ?? 0),
    hasDriveUp: Boolean(row.hasDriveUp),
    hasReservations: Boolean(row.hasReservations),
    isCancelled: Boolean(row.isCancelled),
    capacityReportUpdatedAt: row.capacityReportUpdatedAt,
    capacityReportingStartedAt: row.capacityReportingStartedAt,
    vesselId: row.vesselId,
    vesselName: row.vesselName,
  },
  raw: {
    driveUpCapacity: row.driveUpCapacity,
    reservableCapacity: row.reservableCapacity,
    totalCapacity: row.totalCapacity,
  },
});

// render nested Rust option debug syntax for exact protocol comparison
const nestedOption = (value, quoted = false) =>
  value === null
    ? "Some(None)"
    : `Some(Some(${quoted ? JSON.stringify(value) : `${value}.0`}))`;

// render one Rust option debug token
const option = (value) => (value === null ? "None" : `Some(${value}.0)`);

const complete = project({
  id: 17,
  arrivalId: 14,
  departureId: 5,
  departureTime: 1_900_000_123,
  driveUpCapacity: 80,
  reservableCapacity: 20,
  totalCapacity: 100,
  hasDriveUp: true,
  hasReservations: false,
  isCancelled: true,
  capacityReportUpdatedAt: 1_900_000_100,
  capacityReportingStartedAt: 1_899_999_000,
  vesselId: "124",
  vesselName: "Kaleetan",
});
const nullable = project({
  id: 17,
  arrivalId: 14,
  departureId: 5,
  departureTime: 1_900_000_123,
  driveUpCapacity: null,
  reservableCapacity: null,
  totalCapacity: null,
  hasDriveUp: null,
  hasReservations: null,
  isCancelled: null,
  capacityReportUpdatedAt: null,
  capacityReportingStartedAt: null,
  vesselId: null,
  vesselName: null,
});
const lines = [
  `complete=arrival=${complete.canonical.arrivalId};departure=${complete.canonical.departureId};time=${complete.canonical.departureTime};audit=${complete.audit};drive=${complete.canonical.driveUpCapacity};reserve=${complete.canonical.reservableCapacity};total=${complete.canonical.totalCapacity};flags=${complete.canonical.hasDriveUp}/${complete.canonical.hasReservations}/${complete.canonical.isCancelled};report=${nestedOption(complete.canonical.capacityReportUpdatedAt)};started=${option(complete.canonical.capacityReportingStartedAt)};vessel=${nestedOption(complete.canonical.vesselId, true)}/${nestedOption(complete.canonical.vesselName, true)}`,
  `nullable=drive=${nullable.canonical.driveUpCapacity};reserve=${nullable.canonical.reservableCapacity};total=${nullable.canonical.totalCapacity};raw=${option(nullable.raw.driveUpCapacity)}/${option(nullable.raw.reservableCapacity)}/${option(nullable.raw.totalCapacity)};flags=${nullable.canonical.hasDriveUp}/${nullable.canonical.hasReservations}/${nullable.canonical.isCancelled};report=${nestedOption(nullable.canonical.capacityReportUpdatedAt)};started=${option(nullable.canonical.capacityReportingStartedAt)};vessel=${nestedOption(nullable.canonical.vesselId, true)}/${nestedOption(nullable.canonical.vesselName, true)}`,
];
process.stdout.write(`${lines.join("\n")}\n`);
