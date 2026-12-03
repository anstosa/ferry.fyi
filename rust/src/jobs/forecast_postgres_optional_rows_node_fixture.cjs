"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");
const {
  QueryInterface,
} = require("sequelize/lib/dialects/abstract/query-interface");
const ts = require("typescript");
const { DateTime, Interval } = require("luxon");

const ROOT = path.resolve(__dirname, "../../..");
const DEMAND_CALENDAR_SOURCE = path.join(ROOT, "server/lib/demandCalendar.ts");
const FORECAST_SOURCE = path.join(ROOT, "server/lib/forecast.ts");
const FORECAST_DAYPART_SOURCE = path.join(
  ROOT,
  "server/lib/forecastDaypart.ts"
);
const DEMAND_MODEL_SOURCE = path.join(ROOT, "server/models/DemandEvent.ts");
const CALIBRATION_MODEL_SOURCE = path.join(
  ROOT,
  "server/models/ForecastCalibration.ts"
);
const MATH_SOURCE = path.join(ROOT, "shared/lib/math.ts");
const INITIAL_MIGRATION = path.join(
  ROOT,
  "server/migrations/20260704000300-create-demand-events-and-forecast-calibrations.js"
);
const DAYPART_MIGRATION = path.join(
  ROOT,
  "server/migrations/20260704000500-add-forecast-calibration-daypart.js"
);
const FIXTURE_TIME = 1_783_771_200;
const KNOWN_EVENT_TYPES = new Set(["school-break", "sports", "summer-weekend"]);
const KNOWN_DAYPARTS = new Set([
  "all",
  "evening",
  "midday",
  "morning",
  "overnight",
]);

// parse one authoritative TypeScript source with its original filename
const parseSource = (filename) => {
  const text = fs.readFileSync(filename, "utf8");
  return {
    file: ts.createSourceFile(filename, text, ts.ScriptTarget.Latest, true),
    text,
  };
};

// collect exact variable declarations by identifier name
const variableDeclarations = (parsed, name) => {
  const matches = [];
  // inspect the complete actual source syntax tree
  const visit = (node) => {
    // retain only the requested initialized identifier declaration
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === name &&
      node.initializer
    ) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  return matches;
};

// require one exact actual initializer before executing the source fragment
const uniqueInitializer = (parsed, name) => {
  const matches = variableDeclarations(parsed, name);
  // source duplication or removal invalidates the reviewed fragment
  if (matches.length !== 1) {
    throw new Error(
      `expected one ${name} declaration, found ${matches.length}`
    );
  }
  return matches[0].initializer.getText(parsed.file);
};

// require one exact type alias before trusting a closed string enum
const uniqueTypeAlias = (parsed, name) => {
  const matches = [];
  // inspect every declaration in the actual model source
  const visit = (node) => {
    // retain only the requested type alias
    if (ts.isTypeAliasDeclaration(node) && node.name.text === name) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  // alias duplication or removal invalidates the row projection
  if (matches.length !== 1) {
    throw new Error(`expected one ${name} type alias, found ${matches.length}`);
  }
  return matches[0].type.getText(parsed.file);
};

// verify the actual source boundaries represented by the Rust row types
const verifySourceShape = () => {
  const forecast = parseSource(FORECAST_SOURCE);
  const demandRead = uniqueInitializer(forecast, "findDemandEvents");
  const calibrationRead = uniqueInitializer(
    forecast,
    "findForecastCalibrations"
  );
  const historyRead = uniqueInitializer(
    forecast,
    "findHistoricalRecordSummary"
  );
  const missingTable = uniqueInitializer(
    forecast,
    "isMissingOptionalTableError"
  );
  // require the inclusive event window, exact descending order and parent SQLSTATE
  for (const snippet of [
    "[Op.gte]: startTime",
    "[Op.lte]: endTime",
    'order: [["year", "DESC"]]',
    "!calibrationByDaypart.has(calibration.daypart)",
    'persistedCalibrations.get(daypart) ?? persistedCalibrations.get("all")',
  ]) {
    // missing source semantics would make unknown-value elision unsafe
    if (
      !`${demandRead}\n${calibrationRead}\n${forecast.text}`.includes(snippet)
    ) {
      throw new Error(`forecast optional-row source drifted: ${snippet}`);
    }
  }
  // independent count, minimum and maximum reads must retain Sequelize number results
  for (const snippet of [
    "Crossing.count({ where })",
    'Crossing.min("departureTime", { where })',
    'Crossing.max("departureTime", { where })',
  ]) {
    // reject aggregation or replacement of any independently settled query
    if (!historyRead.includes(snippet)) {
      throw new Error(`history aggregate source drifted: ${snippet}`);
    }
  }
  // optional-table fallback recognition remains outside the row decoder
  if (!missingTable.includes('typedError.parent?.code === "42P01"')) {
    throw new Error("optional-table SQLSTATE source drifted");
  }
  const eventType = uniqueTypeAlias(
    parseSource(DEMAND_MODEL_SOURCE),
    "DemandEventType"
  );
  // a new persisted event variant requires an explicit Rust enum decision
  if (eventType !== '"school-break" | "sports" | "summer-weekend"') {
    throw new Error(`DemandEventType drifted: ${eventType}`);
  }
  const daypart = uniqueTypeAlias(
    parseSource(FORECAST_DAYPART_SOURCE),
    "ForecastDaypart"
  );
  // a new lookup key requires an explicit Rust enum decision
  if (daypart !== '"all" | "evening" | "midday" | "morning" | "overnight"') {
    throw new Error(`ForecastDaypart drifted: ${daypart}`);
  }
};

// transpile and execute one actual TypeScript module with bounded imports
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
  // reject syntax or erasure failures instead of evaluating a partial oracle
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

// load the actual shared math and demand-calendar modules without server startup
const loadDemandCalendar = () => {
  const math = loadTypeScriptModule(MATH_SOURCE, (specifier) => {
    throw new Error(`unexpected shared math import: ${specifier}`);
  });
  return loadTypeScriptModule(DEMAND_CALENDAR_SOURCE, (specifier) => {
    // supply only actual runtime dependencies retained after type erasure
    if (specifier === "luxon") {
      return { DateTime, Interval };
    }
    // bind the actual transpiled shared helper implementation
    if (specifier === "shared/lib/math") {
      return math;
    }
    throw new Error(`unexpected demand-calendar import: ${specifier}`);
  });
};

// load the actual Sequelize model declarations against a disconnected instance
const loadModels = (sequelize) => {
  const requireModelDependency = (specifier) => {
    // retain real Sequelize model and datatype behavior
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
    DemandEvent: loadTypeScriptModule(
      DEMAND_MODEL_SOURCE,
      requireModelDependency
    ).DemandEvent,
    ForecastCalibration: loadTypeScriptModule(
      CALIBRATION_MODEL_SOURCE,
      requireModelDependency
    ).ForecastCalibration,
  };
};

// execute the two actual private forecast readers with injected model boundaries
const loadForecastReaders = (DemandEvent, ForecastCalibration) => {
  const parsed = parseSource(FORECAST_SOURCE);
  const fragment = `
    const isMissingOptionalTableError = ${uniqueInitializer(
      parsed,
      "isMissingOptionalTableError"
    )};
    const findDemandEvents = ${uniqueInitializer(parsed, "findDemandEvents")};
    const findForecastCalibrations = ${uniqueInitializer(
      parsed,
      "findForecastCalibrations"
    )};
    module.exports = { findDemandEvents, findForecastCalibrations };
  `;
  const output = ts.transpileModule(fragment, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2015,
      useDefineForClassFields: false,
    },
    fileName: FORECAST_SOURCE,
    reportDiagnostics: true,
  });
  // reject a changed private fragment that TypeScript can no longer erase
  if (output.diagnostics && output.diagnostics.length !== 0) {
    throw new Error("forecast optional-row fragments did not transpile");
  }
  const module = { exports: {} };
  const logger = { info: () => undefined };
  vm.compileFunction(
    output.outputText,
    ["DemandEvent", "ForecastCalibration", "Op", "logger", "module", "exports"],
    { filename: FORECAST_SOURCE }
  )(DemandEvent, ForecastCalibration, Op, logger, module, module.exports);
  return module.exports;
};

// verify migration nullability and the model datatypes used by PostgreSQL parsing
const verifySchemas = async (DemandEvent, ForecastCalibration) => {
  const tables = new Map();
  const firstMigration = require(INITIAL_MIGRATION);
  await firstMigration.up(
    {
      // retain the complete declared table for focused assertions
      createTable: async (name, columns) => tables.set(name, columns),
      // indexes do not alter projected scalar datatypes
      addIndex: async () => undefined,
    },
    require("sequelize")
  );
  const daypartMigration = require(DAYPART_MIGRATION);
  let daypartColumn;
  await daypartMigration.up(
    {
      // retain the added daypart column without mutating a live schema
      addColumn: async (_table, _name, column) => {
        daypartColumn = column;
      },
      // index replacement does not alter projected scalar datatypes
      addIndex: async () => undefined,
      // index replacement does not alter projected scalar datatypes
      removeIndex: async () => undefined,
    },
    require("sequelize")
  );
  const demandColumns = tables.get("DemandEvents");
  const calibrationColumns = tables.get("ForecastCalibrations");
  // all projected persisted fields are non-null in the authoritative migrations
  for (const [columns, names] of [
    [demandColumns, ["endsAt", "eventType", "pressure", "startsAt", "title"]],
    [calibrationColumns, ["fullBias", "year"]],
  ]) {
    // verify each projected field rather than relying on Model shorthand defaults
    for (const name of names) {
      assert.equal(
        columns[name].allowNull,
        false,
        `${name} migration nullability`
      );
    }
  }
  assert.equal(daypartColumn.allowNull, false);
  assert.equal(daypartColumn.defaultValue, "all");
  assert.equal(DemandEvent.rawAttributes.endsAt.type.toSql(), "INTEGER");
  assert.equal(
    DemandEvent.rawAttributes.eventType.type.toSql(),
    "VARCHAR(255)"
  );
  assert.equal(DemandEvent.rawAttributes.pressure.type.toSql(), "FLOAT");
  assert.equal(DemandEvent.rawAttributes.startsAt.type.toSql(), "INTEGER");
  assert.equal(DemandEvent.rawAttributes.title.type.toSql(), "VARCHAR(255)");
  assert.equal(
    ForecastCalibration.rawAttributes.daypart.type.toSql(),
    "VARCHAR(255)"
  );
  assert.equal(
    ForecastCalibration.rawAttributes.fullBias.type.toSql(),
    "FLOAT"
  );
  assert.equal(ForecastCalibration.rawAttributes.year.type.toSql(), "INTEGER");
};

// spell one JavaScript number by its exact binary64 payload
const bits = (value) => {
  const buffer = Buffer.allocUnsafe(8);
  buffer.writeDoubleBE(value);
  return buffer.toString("hex");
};

// apply the disconnected Sequelize PostgreSQL parser selected for one OID
const parsePostgresValue = (sequelize, oid, value) =>
  sequelize.connectionManager.getTypeParser(oid, "text")(value);

// execute the actual Sequelize integer raw-select coercion after pg parsing
const rawIntegerAggregate = async (sequelize, oid, value) => {
  const queryInterface = Object.create(QueryInterface.prototype);
  queryInterface.queryGenerator = {
    selectQuery: () => "SELECT held aggregate",
  };
  queryInterface.sequelize = {
    query: async () => ({
      aggregate:
        value === null ? null : parsePostgresValue(sequelize, oid, value),
    }),
  };
  return queryInterface.rawSelect(
    "Crossings",
    { dataType: new DataTypes.INTEGER(), plain: true },
    "aggregate",
    null
  );
};

// run actual source fragments and emit the held Rust comparison protocol
const main = async () => {
  verifySourceShape();
  const sequelize = new Sequelize("postgres://held:held@localhost/held", {
    logging: false,
  });
  const { DemandEvent, ForecastCalibration } = loadModels(sequelize);
  await verifySchemas(DemandEvent, ForecastCalibration);
  const parseInteger = (value) => parsePostgresValue(sequelize, 23, value);
  const parseFloat = (value) => parsePostgresValue(sequelize, 701, value);
  const parseString = (value) => parsePostgresValue(sequelize, 1043, value);
  const demandRows = [
    DemandEvent.build(
      {
        endsAt: parseInteger(`${FIXTURE_TIME + 300}`),
        eventType: parseString("ignored-new-event"),
        pressure: parseFloat("0.35"),
        startsAt: parseInteger(`${FIXTURE_TIME - 600}`),
        title: parseString("ignored"),
      },
      { isNewRecord: false, raw: true }
    ),
    DemandEvent.build(
      {
        endsAt: parseInteger(`${FIXTURE_TIME + 400}`),
        eventType: parseString("school-break"),
        pressure: parseFloat("0.2"),
        startsAt: parseInteger(`${FIXTURE_TIME - 600}`),
        title: parseString("first school"),
      },
      { isNewRecord: false, raw: true }
    ),
    DemandEvent.build(
      {
        endsAt: parseInteger(`${FIXTURE_TIME + 401}`),
        eventType: parseString("sports"),
        pressure: parseFloat("NaN"),
        startsAt: parseInteger(`${FIXTURE_TIME - 500}`),
        title: parseString("Seattle Storm"),
      },
      { isNewRecord: false, raw: true }
    ),
    DemandEvent.build(
      {
        endsAt: parseInteger(`${FIXTURE_TIME + 402}`),
        eventType: parseString("summer-weekend"),
        pressure: -0,
        startsAt: parseInteger(`${FIXTURE_TIME - 499}`),
        title: parseString(""),
      },
      { isNewRecord: false, raw: true }
    ),
  ];
  const calibrationRows = [
    ForecastCalibration.build(
      {
        daypart: parseString("morning"),
        fullBias: parseFloat("1.125"),
        year: parseInteger("2026"),
      },
      { isNewRecord: false, raw: true }
    ),
    ForecastCalibration.build(
      {
        daypart: parseString("future-daypart"),
        fullBias: parseFloat("9"),
        year: parseInteger("2026"),
      },
      { isNewRecord: false, raw: true }
    ),
    ForecastCalibration.build(
      {
        daypart: parseString("morning"),
        fullBias: parseFloat("0.875"),
        year: parseInteger("2025"),
      },
      { isNewRecord: false, raw: true }
    ),
    ForecastCalibration.build(
      {
        daypart: parseString("all"),
        fullBias: parseFloat("NaN"),
        year: parseInteger("2024"),
      },
      { isNewRecord: false, raw: true }
    ),
  ];
  // inject deterministic database results while retaining actual reader logic
  DemandEvent.findAll = async (options) => {
    assert.equal(options.where.startsAt[Op.gte], FIXTURE_TIME - 700);
    assert.equal(options.where.startsAt[Op.lte], FIXTURE_TIME + 700);
    return demandRows;
  };
  // inject SQL-ordered rows while retaining actual newest-wins map logic
  ForecastCalibration.findAll = async (options) => {
    assert.deepEqual(options.order, [["year", "DESC"]]);
    assert.deepEqual(options.where, {
      arrivalId: "14",
      departureId: "5",
    });
    return calibrationRows;
  };
  const readers = loadForecastReaders(DemandEvent, ForecastCalibration);
  const persistedDemand = await readers.findDemandEvents(
    FIXTURE_TIME - 700,
    FIXTURE_TIME + 700
  );
  const recognizedDemand = persistedDemand.filter((row) =>
    KNOWN_EVENT_TYPES.has(row.eventType)
  );
  const time = DateTime.fromSeconds(FIXTURE_TIME, { zone: "UTC" });
  assert.deepEqual(
    [time.year, time.month, time.day, time.hour, time.weekday],
    [2026, 7, 11, 12, 6]
  );
  const profile = loadDemandCalendar().getDemandCalendarProfile({
    arrivalId: "14",
    departureId: "5",
    events: persistedDemand,
    time,
  });
  const persistedCalibrations = await readers.findForecastCalibrations(
    "5",
    "14"
  );
  assert.equal(persistedCalibrations.size, 3);
  const recognizedCalibrations = new Map(
    [...persistedCalibrations].filter(([daypart]) =>
      KNOWN_DAYPARTS.has(daypart)
    )
  );
  const morning = recognizedCalibrations.get("morning");
  const all = recognizedCalibrations.get("all");
  const count = await rawIntegerAggregate(sequelize, 20, "9223372036854775807");
  const minimum = await rawIntegerAggregate(sequelize, 23, `${-2_147_483_648}`);
  const maximum = await rawIntegerAggregate(sequelize, 23, `${2_147_483_647}`);
  const emptyMinimum = await rawIntegerAggregate(sequelize, 23, null);
  console.log(
    [
      "demand",
      recognizedDemand.length,
      recognizedDemand[0].eventType,
      recognizedDemand[0].startsAt,
      recognizedDemand[0].endsAt,
      bits(recognizedDemand[0].pressure),
      recognizedDemand[0].title,
      bits(profile.schoolBreakPressure),
      bits(profile.sportsEventPressure),
      bits(profile.totalPressure),
    ].join(";")
  );
  console.log(
    [
      "calibration",
      recognizedCalibrations.size,
      morning.year,
      bits(morning.fullBias),
      all.year,
      bits(all.fullBias),
    ].join(";")
  );
  console.log(
    [
      "aggregates",
      bits(count),
      bits(minimum),
      bits(maximum),
      emptyMinimum === null,
    ].join(";")
  );
  await sequelize.close();
};

// surface fixture failures through the bounded checker process
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
