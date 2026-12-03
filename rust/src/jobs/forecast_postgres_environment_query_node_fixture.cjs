#!/usr/bin/env node
"use strict";

// extract actual environment reads and render inert Sequelize PostgreSQL plans

const fs = require("node:fs");
const path = require("node:path");
const ts = require("typescript");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");

const ROOT = path.resolve(__dirname, "../../..");

// stop on source, model, migration or generator drift
const assert = (condition, message) => {
  // surface the exact closed-fixture mismatch
  if (!condition) {
    throw new Error(message);
  }
};

// parse one repository source without importing application code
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

// find one named variable declaration through the complete syntax tree
const findVariable = (sourceFile, name) => {
  let match;
  // traverse without evaluating imports or database initialization
  const visit = (node) => {
    // retain only the requested declaration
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

// prove all three predicates and the weather concurrency boundary from source AST
const verifyReadAst = () => {
  const weatherFile = parseSource("server/lib/weather/capacityAdjustment.ts");
  const weather = compact(
    findVariable(weatherFile, "createWeatherAdjustmentContext"),
    weatherFile
  );
  assert(
    weather.includes(
      "WeatherForecast.findAll({where:{fetchedAt:{[Op.gte]:now.minus({hours:MAX_WEATHER_FORECAST_AGE_HOURS}).toSeconds()},forecastFor:{[Op.in]:forecastHours},terminalId:schedule.terminalId}})"
    ),
    "weather forecast AST predicates drifted"
  );
  assert(
    weather.includes(
      "WeatherCapacityAdjustment.findAll({where:{arrivalId:schedule.mateId,departureId:schedule.terminalId}})"
    ),
    "weather adjustment AST predicates drifted"
  );
  assert(
    weather.includes("Promise.all([WeatherForecast.findAll({where:{fetchedAt:"),
    "weather reads stopped together"
  );

  const tideFile = parseSource("server/lib/tides/context.ts");
  const tide = compact(
    findVariable(tideFile, "createTideForecastContext"),
    tideFile
  );
  assert(
    tide.includes(
      "TideForecast.findAll({where:{forecastFor:{[Op.in]:forecastHours},terminalId}})"
    ),
    "tide forecast AST predicates drifted"
  );
};

// return declared initializer attribute names from an actual model AST
const modelAttributes = (relativePath, className) => {
  const sourceFile = parseSource(relativePath);
  let attributes;
  // locate the requested static initializer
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

// prove every actual model attribute remains in the generator projection
const verifyModelAst = () => {
  assert(
    JSON.stringify(
      modelAttributes("server/models/WeatherForecast.ts", "WeatherForecast")
    ) ===
      JSON.stringify([
        "cloudCoverPercent",
        "fetchedAt",
        "forecastFor",
        "latitude",
        "longitude",
        "precipitationMm",
        "provider",
        "temperatureC",
        "terminalId",
        "timezone",
        "windGustKmh",
        "windSpeedKmh",
      ]),
    "WeatherForecast model attributes drifted"
  );
  assert(
    JSON.stringify(
      modelAttributes(
        "server/models/WeatherCapacityAdjustment.ts",
        "WeatherCapacityAdjustment"
      )
    ) ===
      JSON.stringify([
        "adjustmentSpaces",
        "arrivalId",
        "calculatedAt",
        "capacityType",
        "departureId",
        "effectSize",
        "isEnabled",
        "maxAdjustmentSpaces",
        "sampleSize",
        "weatherBucket",
      ]),
    "WeatherCapacityAdjustment model attributes drifted"
  );
  assert(
    JSON.stringify(
      modelAttributes("server/models/TideForecast.ts", "TideForecast")
    ) ===
      JSON.stringify([
        "datum",
        "fetchedAt",
        "forecastFor",
        "provider",
        "stationId",
        "terminalId",
        "timezone",
        "waterLevelM",
      ]),
    "TideForecast model attributes drifted"
  );
};

// prove predicate types, nullability, timestamps and indexes from migrations
const verifyMigrationAst = () => {
  const weatherFile = parseSource(
    "server/migrations/20260623041500-create-weather-tables.js"
  );
  const weather = compact(weatherFile, weatherFile);
  assert(
    weather.includes(
      'createTable("WeatherForecasts",{id:{allowNull:false,autoIncrement:true,primaryKey:true,type:Sequelize.INTEGER},terminalId:{allowNull:false,type:Sequelize.STRING},forecastFor:{allowNull:false,type:Sequelize.INTEGER},fetchedAt:{allowNull:false,type:Sequelize.INTEGER}'
    ),
    "WeatherForecasts key migration shape drifted"
  );
  assert(
    weather.includes(
      'createTable("WeatherCapacityAdjustments",{id:{allowNull:false,autoIncrement:true,primaryKey:true,type:Sequelize.INTEGER},departureId:{allowNull:false,type:Sequelize.STRING},arrivalId:{allowNull:false,type:Sequelize.STRING}'
    ),
    "WeatherCapacityAdjustments key migration shape drifted"
  );
  assert(
    weather.includes(
      'addIndex("WeatherForecasts",{fields:["terminalId","forecastFor","provider"]'
    ),
    "WeatherForecasts lookup index drifted"
  );
  assert(
    weather.includes(
      "createdAt:{allowNull:false,type:Sequelize.DATE},updatedAt:{allowNull:false,type:Sequelize.DATE}"
    ),
    "weather timestamps drifted"
  );

  const gustFile = parseSource(
    "server/migrations/20260626000100-add-weather-wind-gusts.js"
  );
  const gust = compact(gustFile, gustFile);
  assert(
    gust.includes(
      'addColumn("WeatherForecasts","windGustKmh",{type:Sequelize.FLOAT})'
    ),
    "WeatherForecast wind gust migration drifted"
  );

  const tideFile = parseSource(
    "server/migrations/20260626000200-create-tide-tables.js"
  );
  const tide = compact(tideFile, tideFile);
  assert(
    tide.includes(
      'createTable("TideForecasts",{id:{allowNull:false,autoIncrement:true,primaryKey:true,type:Sequelize.INTEGER},terminalId:{allowNull:false,type:Sequelize.STRING},stationId:{allowNull:false,type:Sequelize.STRING},forecastFor:{allowNull:false,type:Sequelize.INTEGER},fetchedAt:{allowNull:false,type:Sequelize.INTEGER}'
    ),
    "TideForecasts key migration shape drifted"
  );
  assert(
    tide.includes(
      'addIndex("TideForecasts",{fields:["terminalId","forecastFor","provider"]'
    ),
    "TideForecasts lookup index drifted"
  );
  assert(
    tide.includes(
      "createdAt:{allowNull:false,type:Sequelize.DATE},updatedAt:{allowNull:false,type:Sequelize.DATE}"
    ),
    "tide timestamps drifted"
  );
};

// create inert models matching actual attributes without loading the database module
const createModels = (sequelize) => {
  class WeatherForecast extends Model {}
  WeatherForecast.init(
    {
      cloudCoverPercent: DataTypes.FLOAT,
      fetchedAt: DataTypes.INTEGER,
      forecastFor: DataTypes.INTEGER,
      latitude: DataTypes.FLOAT,
      longitude: DataTypes.FLOAT,
      precipitationMm: DataTypes.FLOAT,
      provider: DataTypes.STRING,
      temperatureC: DataTypes.FLOAT,
      terminalId: DataTypes.STRING,
      timezone: DataTypes.STRING,
      windGustKmh: DataTypes.FLOAT,
      windSpeedKmh: DataTypes.FLOAT,
    },
    { modelName: "WeatherForecast", sequelize }
  );

  class WeatherCapacityAdjustment extends Model {}
  WeatherCapacityAdjustment.init(
    {
      adjustmentSpaces: DataTypes.FLOAT,
      arrivalId: DataTypes.STRING,
      calculatedAt: DataTypes.INTEGER,
      capacityType: DataTypes.STRING,
      departureId: DataTypes.STRING,
      effectSize: DataTypes.FLOAT,
      isEnabled: DataTypes.BOOLEAN,
      maxAdjustmentSpaces: DataTypes.FLOAT,
      sampleSize: DataTypes.INTEGER,
      weatherBucket: DataTypes.STRING,
    },
    { modelName: "WeatherCapacityAdjustment", sequelize }
  );

  class TideForecast extends Model {}
  TideForecast.init(
    {
      datum: DataTypes.STRING,
      fetchedAt: DataTypes.INTEGER,
      forecastFor: DataTypes.INTEGER,
      provider: DataTypes.STRING,
      stationId: DataTypes.STRING,
      terminalId: DataTypes.STRING,
      timezone: DataTypes.STRING,
      waterLevelM: DataTypes.FLOAT,
    },
    { modelName: "TideForecast", sequelize }
  );
  return { TideForecast, WeatherCapacityAdjustment, WeatherForecast };
};

// replace exact generator literals with typed positional parameters
const normalize = (sql, replacements) => {
  let normalized = sql.replace(/;$/u, "");
  // require every expected generator fragment before replacement
  for (const [source, target] of replacements) {
    assert(normalized.includes(source), `missing SQL fragment: ${source}`);
    normalized = normalized.replace(source, target);
  }
  return normalized;
};

// render the three actual reads through the inert PostgreSQL query generator
const generateProtocol = () => {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@localhost/fixture",
    { logging: false }
  );
  const { TideForecast, WeatherCapacityAdjustment, WeatherForecast } =
    createModels(sequelize);
  const generator = sequelize.dialect.queryGenerator;
  // mirror Model.findAll default attribute expansion before selectQuery
  const select = (model, options) =>
    generator.selectQuery(
      model.getTableName(),
      { attributes: Object.keys(model.rawAttributes), ...options },
      model
    );
  const hours = [1_900_000_000, 1_900_003_600];

  const weather = normalize(
    select(WeatherForecast, {
      where: {
        fetchedAt: { [Op.gte]: 1_899_978_400.25 },
        forecastFor: { [Op.in]: hours },
        terminalId: "dep",
      },
    }),
    [
      [
        '"WeatherForecast"."fetchedAt" >= 1899978400.25',
        '"WeatherForecast"."fetchedAt" >= $1::int4',
      ],
      [
        '"WeatherForecast"."forecastFor" IN (1900000000, 1900003600)',
        '"WeatherForecast"."forecastFor" = ANY($2::int4[])',
      ],
      [
        '"WeatherForecast"."terminalId" = \'dep\'',
        '"WeatherForecast"."terminalId" = $3::text',
      ],
    ]
  );
  const rules = normalize(
    select(WeatherCapacityAdjustment, {
      where: { arrivalId: "arr", departureId: "dep" },
    }),
    [
      [
        '"WeatherCapacityAdjustment"."arrivalId" = \'arr\'',
        '"WeatherCapacityAdjustment"."arrivalId" = $1::text',
      ],
      [
        '"WeatherCapacityAdjustment"."departureId" = \'dep\'',
        '"WeatherCapacityAdjustment"."departureId" = $2::text',
      ],
    ]
  );
  const tide = normalize(
    select(TideForecast, {
      where: { forecastFor: { [Op.in]: hours }, terminalId: "dep" },
    }),
    [
      [
        '"TideForecast"."forecastFor" IN (1900000000, 1900003600)',
        '"TideForecast"."forecastFor" = ANY($1::int4[])',
      ],
      [
        '"TideForecast"."terminalId" = \'dep\'',
        '"TideForecast"."terminalId" = $2::text',
      ],
    ]
  );

  const emptyMembership = select(TideForecast, {
    where: { forecastFor: { [Op.in]: [] }, terminalId: "dep" },
  });
  assert(
    emptyMembership.includes('"TideForecast"."forecastFor" IN (NULL)'),
    "empty source membership semantics drifted"
  );
  const invalidMembership = select(TideForecast, {
    where: {
      forecastFor: { [Op.in]: [Number.NaN, Number.POSITIVE_INFINITY] },
      terminalId: "dep",
    },
  });
  assert(
    invalidMembership.includes("IN (NaN, Infinity)"),
    "nonfinite source token behavior drifted"
  );

  return [
    `weather-forecasts\t${weather}\tint4:1899978401,int4[]:[1900000000, 1900003600],text:dep`,
    `weather-rules\t${rules}\ttext:arr,text:dep`,
    `tide-forecasts\t${tide}\tint4[]:[1900000000, 1900003600],text:dep`,
  ].join("\n");
};

// validate all inert authorities before emitting the closed protocol
const main = () => {
  verifyReadAst();
  verifyModelAst();
  verifyMigrationAst();
  const protocol = generateProtocol();
  // emit only for the isolated checker
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${protocol}\n`);
  }
};

main();
