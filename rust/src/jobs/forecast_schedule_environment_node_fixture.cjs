// execute actual weather and tide context mapping over held query rows
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// extract exact top-level declarations without loading model or database modules
function extract(relative, names) {
  const filename = path.join(root, relative);
  const source = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = source.statements
    .filter(ts.isVariableStatement)
    // retain only original top-level variable declarations
    .flatMap((statement) => [...statement.declarationList.declarations]);
  // require one exact source declaration for every dependency
  return names.map((name) => {
    const matches = declarations.filter(
      (item) => item.name.getText(source) === name
    );
    assert.equal(matches.length, 1, name);
    return `const ${matches[0].getText(source)};`;
  });
}

const source = [
  ...extract("server/lib/weather/capacityAdjustment.ts", [
    "MAX_WEATHER_FORECAST_AGE_HOURS",
    "mapAdjustmentRule",
    "mapForecastWeather",
    "createWeatherAdjustmentContext",
  ]),
  ...extract("server/lib/tides/context.ts", [
    "mapForecastTide",
    "createTideForecastContext",
  ]),
  ...extract("server/lib/forecast.ts", [
    "getLowestTideLevel",
    "getSlotTide",
    "getHighTemperatureC",
    "getSlotWeather",
  ]),
  "return { createWeatherAdjustmentContext, createTideForecastContext, getSlotTide, getHighTemperatureC, getSlotWeather };",
].join("\n");
const compiled = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
  reportDiagnostics: true,
});
assert.deepEqual(compiled.diagnostics, []);

let active;
const calls = { adjustments: 0, tides: 0, weather: 0 };
const Op = { gte: Symbol("gte"), in: Symbol("in") };
const WeatherForecast = {
  // return rows already filtered by the original database query
  findAll: async () => {
    calls.weather += 1;
    return active.weatherRows;
  },
};
const WeatherCapacityAdjustment = {
  // return route rules in original result order
  findAll: async () => {
    calls.adjustments += 1;
    return active.ruleRows;
  },
};
const TideForecast = {
  // reproduce one independently ordered query result per terminal
  findAll: async ({ where }) => {
    calls.tides += 1;
    return active.tideRows.filter((row) => row.terminalId === where.terminalId);
  },
};
const runtime = compileFunction(compiled.outputText, [
  "Op",
  "WeatherForecast",
  "WeatherCapacityAdjustment",
  "TideForecast",
])(Op, WeatherForecast, WeatherCapacityAdjustment, TideForecast);

// preserve arbitrary hour values including SameValueZero cases
function slotTime(hour) {
  return { startOf: () => ({ toSeconds: () => hour }) };
}

// encode every binary64 value without JSON normalization
function number(value) {
  // null is distinct from every numeric payload
  if (value === null || value === undefined) {
    return "n";
  }
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// encode generated weather field order
function weatherToken(value) {
  // undefined means the property is omitted from the slot
  if (value === undefined) {
    return "u";
  }
  return [
    "w",
    number(value.cloudCoverPercent),
    number(value.highTemperatureC),
    number(value.precipitationMm),
    number(value.temperatureC),
    number(value.windGustKmh),
    number(value.windSpeedKmh),
  ].join(":");
}

// encode optional arrival fields separately from nullable level fields
function tideToken(value) {
  // undefined means neither terminal had a row
  if (value === undefined) {
    return "u";
  }
  const arrivalLevel =
    value.arrivalWaterLevelM === undefined
      ? "u"
      : `p${number(value.arrivalWaterLevelM)}`;
  return [
    "t",
    value.arrivalStationId ?? "u",
    arrivalLevel,
    number(value.lowestWaterLevelM),
    value.stationId,
    number(value.waterLevelM),
  ].join(":");
}

const weatherA = {
  cloudCoverPercent: 20,
  precipitationMm: 0,
  temperatureC: 10,
  windGustKmh: 15,
  windSpeedKmh: 8,
};
const weatherB = {
  cloudCoverPercent: 70,
  precipitationMm: 1,
  temperatureC: -0,
  windGustKmh: 30,
  windSpeedKmh: 20,
};
const weatherReplacement = {
  cloudCoverPercent: null,
  precipitationMm: 3,
  temperatureC: 20,
  windGustKmh: null,
  windSpeedKmh: 40,
};
const weatherZero = {
  cloudCoverPercent: 95,
  precipitationMm: null,
  temperatureC: 30,
  windGustKmh: 60,
  windSpeedKmh: null,
};
const weatherNan = {
  cloudCoverPercent: 50,
  precipitationMm: 2,
  temperatureC: 8,
  windGustKmh: 20,
  windSpeedKmh: 10,
};
const rules = [
  {
    adjustmentSpaces: -3,
    capacityType: "driveUp",
    isEnabled: true,
    maxAdjustmentSpaces: 10,
    sampleSize: 12,
    weatherBucket: "temperature:mild",
  },
  {
    adjustmentSpaces: 2,
    capacityType: "reservable",
    isEnabled: true,
    maxAdjustmentSpaces: 10,
    sampleSize: 12,
    weatherBucket: "precipitation:light",
  },
];

const fixtures = [
  {
    name: "missing-terminal",
    terminalPresent: false,
    hours: [100],
    weatherRows: [{ forecastFor: 100, ...weatherA }],
    ruleRows: rules,
    tideRows: [
      { terminalId: "11", forecastFor: 100, stationId: "D", waterLevelM: 1 },
      { terminalId: "17", forecastFor: 100, stationId: "A", waterLevelM: null },
    ],
    queries: [["11", "17", 100]],
  },
  {
    name: "empty",
    terminalPresent: true,
    hours: [],
    weatherRows: [{ forecastFor: 100, ...weatherA }],
    ruleRows: rules,
    tideRows: [
      { terminalId: "11", forecastFor: 100, stationId: "D", waterLevelM: 1 },
    ],
    queries: [["11", "17", 100]],
  },
  {
    name: "mapped",
    terminalPresent: true,
    hours: [100, 200, Number.NaN, -0],
    weatherRows: [
      { forecastFor: 100, ...weatherA },
      { forecastFor: 200, ...weatherB },
      { forecastFor: 100, ...weatherReplacement },
      { forecastFor: Number.NaN, ...weatherA },
      { forecastFor: Number.NaN, ...weatherNan },
      { forecastFor: 0, ...weatherA },
      { forecastFor: -0, ...weatherZero },
    ],
    ruleRows: rules,
    tideRows: [
      { terminalId: "11", forecastFor: 100, stationId: "D1", waterLevelM: 1 },
      { terminalId: "11", forecastFor: 100, stationId: "D2", waterLevelM: -0 },
      { terminalId: "17", forecastFor: 100, stationId: "A", waterLevelM: 2 },
      {
        terminalId: "17",
        forecastFor: Number.NaN,
        stationId: "AN1",
        waterLevelM: null,
      },
      {
        terminalId: "17",
        forecastFor: Number.NaN,
        stationId: "AN2",
        waterLevelM: -3,
      },
      { terminalId: "11", forecastFor: -0, stationId: "DZ", waterLevelM: 4 },
      {
        terminalId: "99",
        forecastFor: 100,
        stationId: "ignored",
        waterLevelM: 9,
      },
    ],
    queries: [
      ["11", "17", 100],
      ["11", "17", 200],
      ["11", "17", Number.NaN],
      ["11", "17", -0],
      ["88", "17", 100],
    ],
  },
];

// run original context builders then the original per-slot projection functions
async function execute(fixture) {
  active = fixture;
  calls.adjustments = 0;
  calls.tides = 0;
  calls.weather = 0;
  const slotTimes = fixture.hours.map(slotTime);
  const schedule = { terminalId: "11", mateId: "17" };
  const context = await runtime.createWeatherAdjustmentContext({
    now: { minus: () => ({ toSeconds: () => 0 }) },
    schedule,
    slotTimes,
    terminal: fixture.terminalPresent ? { id: "11" } : null,
  });
  const tideContexts = new Map();
  // source orchestration queries the first-seen terminal set sequentially
  for (const terminalId of ["11", "17"]) {
    tideContexts.set(
      terminalId,
      await runtime.createTideForecastContext({ slotTimes, terminalId })
    );
  }
  const high = runtime.getHighTemperatureC(context?.forecastsByHour);
  const outputs = fixture.queries.map(([departure, arrival, hour]) => {
    const weather = runtime.getSlotWeather(
      context?.forecastsByHour.get(hour),
      high
    );
    const tide = runtime.getSlotTide(
      tideContexts.get(departure)?.forecastsByHour.get(hour),
      tideContexts.get(arrival)?.forecastsByHour.get(hour)
    );
    return `${weatherToken(weather)}|${tideToken(tide)}`;
  });
  // weather returns before database work when the terminal is absent
  if (fixture.name === "missing-terminal") {
    assert.deepEqual(calls, { adjustments: 0, tides: 2, weather: 0 });
  }
  // every empty-slot context returns before its database work
  if (fixture.name === "empty") {
    assert.deepEqual(calls, { adjustments: 0, tides: 0, weather: 0 });
  }
  return [
    fixture.name,
    context === null ? "n" : "p",
    number(high),
    ...outputs,
  ].join("\t");
}

// emit a stable complete corpus for the Rust differential
async function main() {
  for (const fixture of fixtures) {
    console.log(await execute(fixture));
  }
}

// fail closed on source, guard, or projection drift
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
