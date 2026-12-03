"use strict";

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { DataTypes, Model, Sequelize } = require("sequelize");
const { builtins, getTypeParser } = require("pg-types");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");
const WEATHER_SOURCE = path.join(
  ROOT,
  "server/lib/weather/capacityAdjustment.ts"
);
const TIDE_SOURCE = path.join(ROOT, "server/lib/tides/context.ts");
const WEATHER_MODEL_SOURCE = path.join(
  ROOT,
  "server/models/WeatherForecast.ts"
);
const RULE_MODEL_SOURCE = path.join(
  ROOT,
  "server/models/WeatherCapacityAdjustment.ts"
);
const TIDE_MODEL_SOURCE = path.join(ROOT, "server/models/TideForecast.ts");
const WEATHER_MIGRATION = path.join(
  ROOT,
  "server/migrations/20260623041500-create-weather-tables.js"
);
const GUST_MIGRATION = path.join(
  ROOT,
  "server/migrations/20260626000100-add-weather-wind-gusts.js"
);
const TIDE_MIGRATION = path.join(
  ROOT,
  "server/migrations/20260626000200-create-tide-tables.js"
);

// parse one authoritative TypeScript source with its original filename
const parseSource = (filename) =>
  ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.Latest,
    true
  );

// require one exact initialized identifier from actual source
const uniqueInitializer = (filename, name) => {
  const source = parseSource(filename);
  const matches = [];
  // inspect the complete source tree rather than matching generated text
  const visit = (node) => {
    // retain only the requested initialized identifier
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === name &&
      node.initializer
    ) {
      matches.push(node.initializer);
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  // source duplication or removal invalidates this closed fixture
  if (matches.length !== 1) {
    throw new Error(`expected one ${name}, found ${matches.length}`);
  }
  return matches[0].getText(source);
};

// transpile one actual TypeScript module against bounded inert dependencies
const loadTypeScriptModule = (filename, requireModule) => {
  const output = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2015,
      useDefineForClassFields: false,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject syntax or erasure failures instead of evaluating partial source
  if (output.diagnostics && output.diagnostics.length !== 0) {
    throw new Error(
      ts.formatDiagnosticsWithColorAndContext(output.diagnostics, {
        getCanonicalFileName: (value) => value,
        getCurrentDirectory: () => ROOT,
        getNewLine: () => "\n",
      })
    );
  }
  const module = { exports: {} };
  vm.compileFunction(output.outputText, ["require", "module", "exports"], {
    filename,
  })(requireModule, module, module.exports);
  return module.exports;
};

// load the three actual models without opening a PostgreSQL connection
const loadModels = () => {
  const sequelize = new Sequelize("postgres://unused:unused@127.0.0.1/unused", {
    logging: false,
  });
  const requireModelDependency = (specifier) => {
    // retain actual Sequelize datatype and Model behavior
    if (specifier === "sequelize") {
      return { DataTypes, Model };
    }
    // replace only the application's live database instance
    if (specifier === "~/lib/db") {
      return { db: sequelize };
    }
    throw new Error(`unexpected model import: ${specifier}`);
  };
  return {
    TideForecast: loadTypeScriptModule(
      TIDE_MODEL_SOURCE,
      requireModelDependency
    ).TideForecast,
    WeatherCapacityAdjustment: loadTypeScriptModule(
      RULE_MODEL_SOURCE,
      requireModelDependency
    ).WeatherCapacityAdjustment,
    WeatherForecast: loadTypeScriptModule(
      WEATHER_MODEL_SOURCE,
      requireModelDependency
    ).WeatherForecast,
  };
};

// execute the three actual private mapper initializers in one inert module
const loadMappers = () => {
  const fragment = `
    const mapAdjustmentRule = ${uniqueInitializer(
      WEATHER_SOURCE,
      "mapAdjustmentRule"
    )};
    const mapForecastWeather = ${uniqueInitializer(
      WEATHER_SOURCE,
      "mapForecastWeather"
    )};
    const mapForecastTide = ${uniqueInitializer(TIDE_SOURCE, "mapForecastTide")};
    module.exports = { mapAdjustmentRule, mapForecastWeather, mapForecastTide };
  `;
  const output = ts.transpileModule(fragment, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2015,
    },
    reportDiagnostics: true,
  });
  // reject a mapper fragment that no longer erases cleanly
  if (output.diagnostics && output.diagnostics.length !== 0) {
    throw new Error("actual mapper fragment did not transpile");
  }
  const module = { exports: {} };
  vm.compileFunction(output.outputText, ["module", "exports"])(
    module,
    module.exports
  );
  return module.exports;
};

// pin Sequelize model fields and the PostgreSQL OIDs returned by these migrations
const verifyDatabaseShape = (models) => {
  const expected = [
    [models.WeatherForecast, "forecastFor", "INTEGER"],
    [models.WeatherForecast, "cloudCoverPercent", "FLOAT"],
    [models.WeatherForecast, "precipitationMm", "FLOAT"],
    [models.WeatherForecast, "temperatureC", "FLOAT"],
    [models.WeatherForecast, "windGustKmh", "FLOAT"],
    [models.WeatherForecast, "windSpeedKmh", "FLOAT"],
    [models.WeatherCapacityAdjustment, "adjustmentSpaces", "FLOAT"],
    [models.WeatherCapacityAdjustment, "capacityType", "VARCHAR(255)"],
    [models.WeatherCapacityAdjustment, "isEnabled", "BOOLEAN"],
    [models.WeatherCapacityAdjustment, "maxAdjustmentSpaces", "FLOAT"],
    [models.WeatherCapacityAdjustment, "sampleSize", "INTEGER"],
    [models.WeatherCapacityAdjustment, "weatherBucket", "VARCHAR(255)"],
    [models.TideForecast, "forecastFor", "INTEGER"],
    [models.TideForecast, "stationId", "VARCHAR(255)"],
    [models.TideForecast, "waterLevelM", "FLOAT"],
  ];
  // validate every selected model field through Sequelize's actual dialect types
  for (const [model, field, sql] of expected) {
    const actual = model.rawAttributes[field]?.type.toSql();
    // a missing or retyped projection invalidates the Rust driver row
    if (actual !== sql) {
      throw new Error(`${model.name}.${field} type drifted: ${actual}`);
    }
  }
  const oids = {
    bool: builtins.BOOL,
    float8: builtins.FLOAT8,
    int4: builtins.INT4,
    varchar: builtins.VARCHAR,
  };
  // PostgreSQL FLOAT without precision resolves to float8 in the table schema
  if (
    JSON.stringify(oids) !==
    JSON.stringify({ bool: 16, float8: 701, int4: 23, varchar: 1043 })
  ) {
    throw new Error(`pg OID surface drifted: ${JSON.stringify(oids)}`);
  }
  const weatherMigration = fs
    .readFileSync(WEATHER_MIGRATION, "utf8")
    .replace(/\s/gu, "");
  const gustMigration = fs
    .readFileSync(GUST_MIGRATION, "utf8")
    .replace(/\s/gu, "");
  const tideMigration = fs
    .readFileSync(TIDE_MIGRATION, "utf8")
    .replace(/\s/gu, "");
  // require exact selected-column nullability and migration datatypes
  for (const obligation of [
    "forecastFor:{allowNull:false,type:Sequelize.INTEGER,}",
    "temperatureC:{type:Sequelize.FLOAT,}",
    "cloudCoverPercent:{type:Sequelize.FLOAT,}",
    "windSpeedKmh:{type:Sequelize.FLOAT,}",
    "precipitationMm:{type:Sequelize.FLOAT,}",
    "weatherBucket:{allowNull:false,type:Sequelize.STRING,}",
    "capacityType:{allowNull:false,type:Sequelize.STRING,}",
    "adjustmentSpaces:{allowNull:false,type:Sequelize.FLOAT,}",
    "sampleSize:{allowNull:false,type:Sequelize.INTEGER,}",
    "maxAdjustmentSpaces:{allowNull:false,type:Sequelize.FLOAT,}",
    "isEnabled:{allowNull:false,defaultValue:false,type:Sequelize.BOOLEAN,}",
  ]) {
    // reject nullable or physical-type drift in weather tables
    if (!weatherMigration.includes(obligation)) {
      throw new Error(`weather migration drifted: ${obligation}`);
    }
  }
  // the later gust column intentionally remains nullable
  if (
    !gustMigration.includes(
      '"WeatherForecasts","windGustKmh",{type:Sequelize.FLOAT,}'
    )
  ) {
    throw new Error("weather gust migration drifted");
  }
  for (const obligation of [
    "stationId:{allowNull:false,type:Sequelize.STRING,}",
    "forecastFor:{allowNull:false,type:Sequelize.INTEGER,}",
    "waterLevelM:{type:Sequelize.FLOAT,}",
  ]) {
    // reject nullable or physical-type drift in tide tables
    if (!tideMigration.includes(obligation)) {
      throw new Error(`tide migration drifted: ${obligation}`);
    }
  }
};

// expose exact IEEE-754 bits for comparison with Rust
const bits = (value) => {
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return view.getBigUint64(0, false).toString(16).padStart(16, "0");
};

// encode one nullable number without coercing null to zero
const optionBits = (value) => (value === null ? "null" : bits(value));

const models = loadModels();
const mappers = loadMappers();
verifyDatabaseShape(models);

const parseFloat8 = getTypeParser(builtins.FLOAT8, "text");
const parseInt4 = getTypeParser(builtins.INT4, "text");
const parseVarchar = getTypeParser(builtins.VARCHAR, "text");
const parseBool = getTypeParser(builtins.BOOL, "text");
const weatherModels = [
  models.WeatherForecast.build(
    {
      cloudCoverPercent: parseFloat8("NaN"),
      forecastFor: parseInt4(`${-2147483648}`),
      precipitationMm: parseFloat8("-0"),
      temperatureC: null,
      windGustKmh: parseFloat8("Infinity"),
      windSpeedKmh: parseFloat8("-12.5"),
    },
    { isNewRecord: false, raw: true }
  ),
  models.WeatherForecast.build(
    {
      cloudCoverPercent: null,
      forecastFor: parseInt4(`${-2147483648}`),
      precipitationMm: null,
      temperatureC: parseFloat8("7.25"),
      windGustKmh: null,
      windSpeedKmh: parseFloat8("-Infinity"),
    },
    { isNewRecord: false, raw: true }
  ),
];
const ruleModels = [
  models.WeatherCapacityAdjustment.build(
    {
      adjustmentSpaces: parseFloat8("NaN"),
      capacityType: parseVarchar("future-capacity"),
      isEnabled: parseBool("TRUE"),
      maxAdjustmentSpaces: parseFloat8("-0"),
      sampleSize: parseInt4(`${2147483647}`),
      weatherBucket: parseVarchar("future-bucket"),
    },
    { isNewRecord: false, raw: true }
  ),
  models.WeatherCapacityAdjustment.build(
    {
      adjustmentSpaces: parseFloat8("-4.5"),
      capacityType: parseVarchar("driveUp"),
      isEnabled: parseBool("FALSE"),
      maxAdjustmentSpaces: parseFloat8("Infinity"),
      sampleSize: parseInt4(`${-2147483648}`),
      weatherBucket: parseVarchar("future-bucket"),
    },
    { isNewRecord: false, raw: true }
  ),
];
const tideModels = [
  models.TideForecast.build(
    {
      forecastFor: parseInt4(`${2147483647}`),
      stationId: parseVarchar("9447130"),
      waterLevelM: null,
    },
    { isNewRecord: false, raw: true }
  ),
  models.TideForecast.build(
    {
      forecastFor: parseInt4(`${2147483647}`),
      stationId: parseVarchar("future-station"),
      waterLevelM: parseFloat8("NaN"),
    },
    { isNewRecord: false, raw: true }
  ),
];

const lines = [];
// retain physical weather sequence while invoking the actual mapper
weatherModels.forEach((model, index) => {
  const row = mappers.mapForecastWeather(model);
  lines.push(
    `weather;${index};${bits(model.forecastFor)};${optionBits(
      row.cloudCoverPercent
    )};${optionBits(row.precipitationMm)};${optionBits(
      row.temperatureC
    )};${optionBits(row.windGustKmh)};${optionBits(row.windSpeedKmh)}`
  );
});
// retain unknown strings and duplicate buckets through the actual mapper
ruleModels.forEach((model, index) => {
  const row = mappers.mapAdjustmentRule(model);
  lines.push(
    `rule;${index};${bits(row.adjustmentSpaces)};${row.capacityType};${
      row.isEnabled
    };${bits(row.maxAdjustmentSpaces)};${bits(row.sampleSize)};${
      row.weatherBucket
    }`
  );
});
// retain physical tide sequence while invoking the actual mapper
tideModels.forEach((model, index) => {
  const row = mappers.mapForecastTide(model);
  lines.push(
    `tide;${index};${bits(model.forecastFor)};${row.stationId};${optionBits(
      row.waterLevelM
    )}`
  );
});
process.stdout.write(`${lines.join("\n")}\n`);
