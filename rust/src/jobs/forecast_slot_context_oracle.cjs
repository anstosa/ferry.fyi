"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const helperStart = forecastSource.indexOf("const getLowestTideLevel = (");
const helperEnd = forecastSource.indexOf("// fahrenheit temperature", helperStart);
const delayDeclaration = forecastSource.match(
  /^const DELAY_DISRUPTION_SECONDS = .*;$/mu
)?.[0];

// fail closed before compiling anything except the exact current helper block
if (helperStart < 0 || helperEnd < 0 || !delayDeclaration) {
  throw new Error("forecast slot context source boundaries drifted");
}

const helperSource = forecastSource.slice(helperStart, helperEnd);
const projectionSource = `${delayDeclaration}\n${helperSource}\nmodule.exports = { getLowestTideLevel, getSlotTide, getHighTemperatureC, getSlotWeather, isDisrupted, getConfidence, getSource };`;
const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of silently testing a changed extraction
if (transpiled.diagnostics?.length) {
  const diagnosticText = ts.formatDiagnosticsWithColorAndContext(
    transpiled.diagnostics,
    {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    }
  );
  throw new Error(diagnosticText);
}

const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;

// encode binary64 bits so NaN, infinities, and signed zero remain observable
const numberToken = (value) => {
  if (value === null) {
    return "n";
  }
  // NaN payload and sign bits are not part of the ECMAScript numeric contract
  if (Number.isNaN(value)) {
    return "nan";
  }
  const buffer = new ArrayBuffer(8);
  const view = new DataView(buffer);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};

// retain the separate JavaScript omitted and null states
const optionalNumberToken = (value) =>
  value === undefined ? "u" : numberToken(value);

// encode static station fixtures with an explicit string marker
const stationToken = (value) =>
  value === undefined ? "u" : `s:${value}`;

// encode the complete tide projection in contract field order
const tideToken = (value) => {
  if (value === undefined) {
    return "u";
  }
  return [
    `arrivalStation=${stationToken(value.arrivalStationId)}`,
    `arrivalWater=${optionalNumberToken(value.arrivalWaterLevelM)}`,
    `lowest=${optionalNumberToken(value.lowestWaterLevelM)}`,
    `station=s:${value.stationId}`,
    `water=${numberToken(value.waterLevelM)}`,
  ].join(";");
};

// encode the complete weather projection in contract field order
const weatherToken = (value) => {
  if (value === undefined) {
    return "u";
  }
  return [
    `cloud=${numberToken(value.cloudCoverPercent)}`,
    `high=${numberToken(value.highTemperatureC)}`,
    `precip=${numberToken(value.precipitationMm)}`,
    `temperature=${numberToken(value.temperatureC)}`,
    `gust=${numberToken(value.windGustKmh)}`,
    `wind=${numberToken(value.windSpeedKmh)}`,
  ].join(";");
};

// execute all three decision helpers against the same exact crossing inputs
const decisionToken = (historical, crossing) => {
  const disrupted = helpers.isDisrupted(crossing);
  return [
    Number(disrupted),
    helpers.getConfidence(historical, crossing, disrupted),
    helpers.getSource(historical, crossing, disrupted),
  ].join(";");
};

// build deterministic fixtures from the transpiled current TypeScript bodies
const buildLines = () => {
  const departureNull = { stationId: "depart", waterLevelM: null };
  const departureNegativeZero = { stationId: "depart", waterLevelM: -0 };
  const departureNaN = { stationId: "depart", waterLevelM: Number.NaN };
  const departureTwo = { stationId: "depart", waterLevelM: 2 };
  const arrivalPositiveZero = { stationId: "arrive", waterLevelM: 0 };
  const arrivalOne = { stationId: "arrive", waterLevelM: 1 };
  const arrivalNegativeThree = { stationId: "arrive", waterLevelM: -3 };
  const nullWeather = {
    cloudCoverPercent: null,
    precipitationMm: null,
    temperatureC: null,
    windGustKmh: null,
    windSpeedKmh: null,
  };
  const detailedWeather = {
    cloudCoverPercent: Number.NaN,
    precipitationMm: -0,
    temperatureC: 7.5,
    windGustKmh: Number.POSITIVE_INFINITY,
    windSpeedKmh: -12,
  };
  const temperatureWeather = (temperatureC) => ({
    ...nullWeather,
    temperatureC,
  });
  const noDelta = { departureDelta: null, isCancelled: false };
  const historyTwo = { sampleSize: 2 };
  const historyThree = { sampleSize: 3 };
  const historyFive = { sampleSize: 5 };
  const historyNaN = { sampleSize: Number.NaN };
  return [
    `lowest/absent=${numberToken(helpers.getLowestTideLevel())}`,
    `lowest/arrival=${numberToken(helpers.getLowestTideLevel(undefined, arrivalOne))}`,
    `lowest/ordered=${numberToken(helpers.getLowestTideLevel(departureTwo, arrivalNegativeThree))}`,
    `lowest/nan=${numberToken(helpers.getLowestTideLevel(departureNaN, arrivalOne))}`,
    `lowest/signed-zero=${numberToken(helpers.getLowestTideLevel(departureNegativeZero, arrivalPositiveZero))}`,
    `tide/absent=${tideToken(helpers.getSlotTide())}`,
    `tide/departure-null=${tideToken(helpers.getSlotTide(departureNull))}`,
    `tide/arrival-only=${tideToken(helpers.getSlotTide(undefined, arrivalOne))}`,
    `tide/both=${tideToken(helpers.getSlotTide(departureNegativeZero, arrivalPositiveZero))}`,
    `tide/nan=${tideToken(helpers.getSlotTide(departureNaN, arrivalOne))}`,
    `high/absent=${numberToken(helpers.getHighTemperatureC())}`,
    `high/null=${numberToken(helpers.getHighTemperatureC(new Map([[0, nullWeather]])))}`,
    `high/negative-zero=${numberToken(helpers.getHighTemperatureC(new Map([[0, temperatureWeather(-0)]])))}`,
    `high/positive-zero=${numberToken(helpers.getHighTemperatureC(new Map([[0, temperatureWeather(-0)], [1, temperatureWeather(0)]])))}`,
    `high/ordered=${numberToken(helpers.getHighTemperatureC(new Map([[0, temperatureWeather(-5)], [1, temperatureWeather(-2)]])))}`,
    `high/nan=${numberToken(helpers.getHighTemperatureC(new Map([[0, temperatureWeather(Number.NaN)], [1, temperatureWeather(10)]])))}`,
    `weather/absent=${weatherToken(helpers.getSlotWeather(undefined, 12))}`,
    `weather/null=${weatherToken(helpers.getSlotWeather(nullWeather, null))}`,
    `weather/detailed=${weatherToken(helpers.getSlotWeather(detailedWeather, 0))}`,
    `decision/absent=${decisionToken(null, undefined)}`,
    `decision/cancelled=${decisionToken(historyFive, { departureDelta: Number.NaN, isCancelled: true })}`,
    `decision/below-threshold=${decisionToken(historyFive, { departureDelta: 899.999, isCancelled: false })}`,
    `decision/positive-threshold=${decisionToken(historyFive, { departureDelta: 900, isCancelled: false })}`,
    `decision/negative-threshold=${decisionToken(historyFive, { departureDelta: -900, isCancelled: false })}`,
    `decision/nan-delta=${decisionToken(null, { departureDelta: Number.NaN, isCancelled: false })}`,
    `decision/live-only=${decisionToken(null, noDelta)}`,
    `decision/history-two=${decisionToken(historyTwo, undefined)}`,
    `decision/history-three=${decisionToken(historyThree, undefined)}`,
    `decision/blended-five=${decisionToken(historyFive, noDelta)}`,
    `decision/blended-nan=${decisionToken(historyNaN, noDelta)}`,
  ];
};

const lines = buildLines();

// reject accidental fixture loss before emitting or reporting success
if (lines.length !== 30) {
  throw new Error(`forecast slot context fixture count drifted: ${lines.length}`);
}

// emit only the protocol when the cross-language checker requests it
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    `forecast slot context oracle: ${lines.length} exact-source cases passed\n`
  );
}
