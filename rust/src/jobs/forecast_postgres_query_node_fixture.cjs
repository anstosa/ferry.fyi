#!/usr/bin/env node
"use strict";

// extract real TypeScript reads and render them through inert Sequelize PostgreSQL generation

const fs = require("node:fs");
const path = require("node:path");
const ts = require("typescript");
const { DataTypes, Model, Op, Sequelize, col, fn } = require("sequelize");

const ROOT = path.resolve(__dirname, "../../..");

// fail closed on source or generator drift
const assert = (condition, message) => {
  // distinguish fixture drift from a Rust protocol mismatch
  if (!condition) {
    throw new Error(message);
  }
};

// parse one TypeScript or JavaScript source without evaluating it
const parseSource = (relativePath) => {
  const absolutePath = path.join(ROOT, relativePath);
  return ts.createSourceFile(
    absolutePath,
    fs.readFileSync(absolutePath, "utf8"),
    ts.ScriptTarget.ESNext,
    true,
    relativePath.endsWith(".ts") ? ts.ScriptKind.TS : ts.ScriptKind.JS
  );
};

// find one named variable declaration through the parsed syntax tree
const findVariable = (sourceFile, name) => {
  let match;
  // traverse without importing the server module or its database
  const visit = (node) => {
    // retain the exact named declaration
    if (
      ts.isVariableDeclaration(node) &&
      node.name.getText(sourceFile) === name
    ) {
      match = node;
      return;
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  assert(match?.initializer, `missing AST variable initializer: ${name}`);
  return match;
};

// remove formatting while retaining parsed syntax tokens
const compact = (node, sourceFile) =>
  node
    .getText(sourceFile)
    .replace(/\s+/gu, "")
    .replace(/,([}\]])/gu, "$1");

// prove all six read calls and exact predicates from the real forecast AST
const verifyForecastAst = () => {
  const sourceFile = parseSource("server/lib/forecast.ts");
  const update = compact(
    findVariable(sourceFile, "updateEstimates"),
    sourceFile
  );
  assert(
    update.includes(
      "Crossing.findAll({where:{...crossingWhere,departureTime:{[Op.gte]:startTime}}})"
    ),
    "historical crossing AST predicate drifted"
  );
  assert(
    update.includes("findHistoricalRecordSummary(crossingWhere)"),
    "historical summary AST call drifted"
  );

  const summary = compact(
    findVariable(sourceFile, "findHistoricalRecordSummary"),
    sourceFile
  );
  assert(
    summary.includes("Crossing.count({where})") &&
      summary.includes('Crossing.min("departureTime",{where})') &&
      summary.includes('Crossing.max("departureTime",{where})'),
    "history aggregate AST calls drifted"
  );
  assert(
    summary.includes("Promise.all([Crossing.count({where}),Crossing.min"),
    "history aggregates stopped together"
  );

  const demand = compact(
    findVariable(sourceFile, "findDemandEvents"),
    sourceFile
  );
  assert(
    demand.includes(
      "DemandEvent.findAll({where:{startsAt:{[Op.gte]:startTime,[Op.lte]:endTime}}})"
    ),
    "inclusive demand AST predicates drifted"
  );

  const calibrations = compact(
    findVariable(sourceFile, "findForecastCalibrations"),
    sourceFile
  );
  assert(
    calibrations.includes(
      'ForecastCalibration.findAll({order:[["year","DESC"]],where:{arrivalId,departureId}})'
    ),
    "calibration AST filter or order drifted"
  );
};

// return declared init attribute names from a real model AST
const modelAttributes = (relativePath, className) => {
  const sourceFile = parseSource(relativePath);
  let attributes;
  // locate the requested static init call
  const visit = (node) => {
    // extract only the model attribute object
    if (
      ts.isCallExpression(node) &&
      node.expression.getText(sourceFile) === `${className}.init`
    ) {
      const object = node.arguments[0];
      assert(
        ts.isObjectLiteralExpression(object),
        `${className} init is not an object`
      );
      attributes = object.properties.map((property) =>
        property.name.getText(sourceFile)
      );
      return;
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  assert(attributes, `missing ${className}.init AST`);
  return attributes;
};

// prove every real model attribute remains in the generator model
const verifyModelAst = () => {
  assert(
    JSON.stringify(modelAttributes("server/models/Crossing.ts", "Crossing")) ===
      JSON.stringify([
        "arrivalId",
        "departureDelta",
        "departureId",
        "departureTime",
        "driveUpCapacity",
        "capacityReportUpdatedAt",
        "capacityReportingStartedAt",
        "hasDriveUp",
        "hasReservations",
        "isCancelled",
        "reservableCapacity",
        "totalCapacity",
        "vesselId",
        "vesselName",
      ]),
    "Crossing model attributes drifted"
  );
  assert(
    JSON.stringify(
      modelAttributes("server/models/DemandEvent.ts", "DemandEvent")
    ) ===
      JSON.stringify([
        "endsAt",
        "eventType",
        "location",
        "pressure",
        "source",
        "sourceId",
        "startsAt",
        "title",
      ]),
    "DemandEvent model attributes drifted"
  );
  assert(
    JSON.stringify(
      modelAttributes(
        "server/models/ForecastCalibration.ts",
        "ForecastCalibration"
      )
    ) ===
      JSON.stringify([
        "arrivalId",
        "calculatedAt",
        "daypart",
        "departureId",
        "fullBias",
        "highMissRate",
        "lowMissRate",
        "mae",
        "p90",
        "routeClass",
        "sampleSize",
        "year",
      ]),
    "ForecastCalibration model attributes drifted"
  );
};

// prove PostgreSQL predicate types and nullability from parsed migrations
const verifyMigrationAst = () => {
  const crossingFile = parseSource(
    "server/migrations/20190627021500-create-crossing.js"
  );
  const crossing = compact(crossingFile, crossingFile);
  assert(
    crossing.includes("departureTime:{type:Sequelize.INTEGER}") &&
      crossing.includes("departureId:{type:Sequelize.INTEGER}") &&
      crossing.includes("arrivalId:{type:Sequelize.INTEGER}"),
    "Crossings int4 migration shape drifted"
  );

  const optionalFile = parseSource(
    "server/migrations/20260704000300-create-demand-events-and-forecast-calibrations.js"
  );
  const optional = compact(optionalFile, optionalFile);
  assert(
    optional.includes("startsAt:{allowNull:false,type:Sequelize.INTEGER}"),
    "DemandEvents startsAt migration shape drifted"
  );
  assert(
    optional.includes("departureId:{allowNull:false,type:Sequelize.STRING}") &&
      optional.includes("arrivalId:{allowNull:false,type:Sequelize.STRING}") &&
      optional.includes("year:{allowNull:false,type:Sequelize.INTEGER}"),
    "ForecastCalibrations route or year migration shape drifted"
  );

  const additiveMigrations = [
    "server/migrations/20190627031529-add-total-capacity.js",
    "server/migrations/20190630025148-add-departure-delta.js",
    "server/migrations/20260704000100-add-crossing-vessel.js",
    "server/migrations/20260704000200-add-crossing-capacity-report-updated-at.js",
    "server/migrations/20260704000500-add-forecast-calibration-daypart.js",
    "server/migrations/20260831000100-add-crossing-capacity-reporting-started-at.js",
  ];
  // parse each migration that completes the current model surface
  for (const relativePath of additiveMigrations) {
    const sourceFile = parseSource(relativePath);
    assert(
      sourceFile.statements.length > 0,
      `empty migration AST: ${relativePath}`
    );
  }
};

// create inert models matching real model attributes without loading the db module
const createModels = (sequelize) => {
  class Crossing extends Model {}
  Crossing.init(
    {
      arrivalId: DataTypes.INTEGER,
      departureDelta: DataTypes.INTEGER,
      departureId: DataTypes.INTEGER,
      departureTime: DataTypes.INTEGER,
      driveUpCapacity: DataTypes.INTEGER,
      capacityReportUpdatedAt: DataTypes.INTEGER,
      capacityReportingStartedAt: DataTypes.INTEGER,
      hasDriveUp: DataTypes.BOOLEAN,
      hasReservations: DataTypes.BOOLEAN,
      isCancelled: DataTypes.BOOLEAN,
      reservableCapacity: DataTypes.INTEGER,
      totalCapacity: DataTypes.INTEGER,
      vesselId: DataTypes.STRING,
      vesselName: DataTypes.STRING,
    },
    { modelName: "Crossing", sequelize }
  );

  class DemandEvent extends Model {}
  DemandEvent.init(
    {
      endsAt: DataTypes.INTEGER,
      eventType: DataTypes.STRING,
      location: DataTypes.STRING,
      pressure: DataTypes.FLOAT,
      source: DataTypes.STRING,
      sourceId: DataTypes.STRING,
      startsAt: DataTypes.INTEGER,
      title: DataTypes.STRING,
    },
    { modelName: "DemandEvent", sequelize }
  );

  class ForecastCalibration extends Model {}
  ForecastCalibration.init(
    {
      arrivalId: DataTypes.STRING,
      calculatedAt: DataTypes.INTEGER,
      daypart: DataTypes.STRING,
      departureId: DataTypes.STRING,
      fullBias: DataTypes.FLOAT,
      highMissRate: DataTypes.FLOAT,
      lowMissRate: DataTypes.FLOAT,
      mae: DataTypes.FLOAT,
      p90: DataTypes.FLOAT,
      routeClass: DataTypes.STRING,
      sampleSize: DataTypes.INTEGER,
      year: DataTypes.INTEGER,
    },
    { modelName: "ForecastCalibration", sequelize }
  );
  return { Crossing, DemandEvent, ForecastCalibration };
};

// replace generator literals with typed positional parameters
const normalize = (sql, replacements) => {
  let normalized = sql.replace(/;$/u, "");
  // require every expected generator literal before replacing it
  for (const [source, target] of replacements) {
    assert(
      normalized.includes(source),
      `missing generated SQL fragment: ${source}`
    );
    normalized = normalized.replace(source, target);
  }
  return normalized;
};

// render all six independently generated PostgreSQL reads in source order
const generateProtocol = () => {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@localhost/fixture",
    {
      logging: false,
    }
  );
  const { Crossing, DemandEvent, ForecastCalibration } =
    createModels(sequelize);
  const generator = sequelize.dialect.queryGenerator;
  // mirror Model.findAll default attribute expansion before selectQuery
  const select = (model, options) =>
    generator.selectQuery(
      model.getTableName(),
      { attributes: Object.keys(model.rawAttributes), ...options },
      model
    );

  const historical = normalize(
    select(Crossing, {
      where: {
        departureId: "5",
        arrivalId: "14",
        departureTime: { [Op.gte]: 123.25 },
      },
    }),
    [
      [
        '"Crossing"."departureId" = \'5\'',
        '"Crossing"."departureId" = $1::text::int4',
      ],
      [
        '"Crossing"."arrivalId" = \'14\'',
        '"Crossing"."arrivalId" = $2::text::int4',
      ],
      [
        '"Crossing"."departureTime" >= 123.25',
        '"Crossing"."departureTime" >= $3::int4',
      ],
    ]
  );
  // retain the aggregate expression while applying the same route predicate
  const routeAggregate = (aggregate, alias) =>
    normalize(
      generator.selectQuery(
        Crossing.getTableName(),
        {
          attributes: [[aggregate, alias]],
          where: { arrivalId: "14", departureId: "5" },
        },
        Crossing
      ),
      [
        [
          '"Crossing"."departureId" = \'5\'',
          '"Crossing"."departureId" = $1::text::int4',
        ],
        [
          '"Crossing"."arrivalId" = \'14\'',
          '"Crossing"."arrivalId" = $2::text::int4',
        ],
      ]
    );
  const count = routeAggregate(fn("count", col("*")), "count");
  const minimum = routeAggregate(fn("min", col("departureTime")), "min");
  const maximum = routeAggregate(fn("max", col("departureTime")), "max");
  const demand = normalize(
    select(DemandEvent, {
      where: { startsAt: { [Op.gte]: 100.2, [Op.lte]: 200.8 } },
    }),
    [
      [
        '"DemandEvent"."startsAt" >= 100.2',
        '"DemandEvent"."startsAt" >= $1::int4',
      ],
      [
        '"DemandEvent"."startsAt" <= 200.8',
        '"DemandEvent"."startsAt" <= $2::int4',
      ],
    ]
  );
  const calibration = normalize(
    select(ForecastCalibration, {
      order: [["year", "DESC"]],
      where: { arrivalId: "arr", departureId: "dep" },
    }),
    [
      [
        '"ForecastCalibration"."departureId" = \'dep\'',
        '"ForecastCalibration"."departureId" = $1::text',
      ],
      [
        '"ForecastCalibration"."arrivalId" = \'arr\'',
        '"ForecastCalibration"."arrivalId" = $2::text',
      ],
    ]
  );
  return [
    `historical-crossings\t${historical}\ttext:5,text:14,int4:124`,
    `history-count\t${count}\ttext:5,text:14`,
    `history-minimum\t${minimum}\ttext:5,text:14`,
    `history-maximum\t${maximum}\ttext:5,text:14`,
    `demand-events\t${demand}\tint4:101,int4:200`,
    `calibrations\t${calibration}\ttext:dep,text:arr`,
  ].join("\n");
};

// validate every inert input before emitting the closed protocol
const main = () => {
  verifyForecastAst();
  verifyModelAst();
  verifyMigrationAst();
  const protocol = generateProtocol();
  // only the isolated checker consumes fixture output
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${protocol}\n`);
  }
};

main();
