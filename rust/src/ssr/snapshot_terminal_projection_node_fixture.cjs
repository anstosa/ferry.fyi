"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { convert: actualConvert } = require("html-to-text");
const { DateTime } = require("luxon");
const ts = require("typescript");

const HTML_CONSTRUCTION =
  "<p>Use the <strong>south lane</strong> &amp; follow signs.</p><p>Expect delays.</p>";
const HTML_WAIT =
  "<p>Arrive <strong>early</strong> &amp; check conditions.</p><p>Allow extra time.</p>";
const HTML_SPACED = "  <div> spaced&nbsp;text </div>  ";
const HTML_BREAK = "<p>line one<br>line two</p>";
const HTML_VISIBLE = "<script>private()</script><p>Visible</p>";

const cases = [
  ["minimal", "minimal", "2026-07-28"],
  ["html", "html", "2026-07-28"],
  ["full", "full", "2026-07-28"],
  ["empty-address", "empty-address", "2026-07-28"],
  ["nonfinite", "nonfinite", "2026-07-28"],
];

// Load only the exact current terminal projector declaration.
function loadProjection(convert) {
  const filename = "/fixture/publicSnapshot.ts";
  const source = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    source,
    ts.ScriptTarget.ES2022,
    true
  );
  const definitions = parsed.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => declaration.name.getText(parsed) === "toTerminal"
      )
  );
  assert.equal(definitions.length, 1, "terminal projector boundary drifted");
  const exact = definitions[0].getText(parsed);
  const result = ts.transpileModule(
    `${exact}\nmodule.exports = { toTerminal };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // reject syntax drift instead of silently changing the closed fixture
  if (result.diagnostics?.length) {
    throw new Error(
      ts.formatDiagnosticsWithColorAndContext(result.diagnostics, {
        getCanonicalFileName: (value) => value,
        getCurrentDirectory: () => "/fixture",
        getNewLine: () => "\n",
      })
    );
  }
  const moduleRecord = { exports: {} };
  compileFunction(
    result.outputText,
    ["module", "exports", "require", "convert", "DateTime"],
    { filename }
  )(
    moduleRecord,
    moduleRecord.exports,
    (name) => assert.fail(`closed projector imported dependency: ${name}`),
    convert,
    DateTime
  );
  return moduleRecord.exports.toTerminal;
}

// Build all three exact bulletin enum values in canonical field order.
function bulletins() {
  return [
    {
      bodyHTML: "<p>Low</p>",
      bodyText: "Low",
      date: 1_785_000_000,
      level: "low",
      routePrefix: "cli-muk",
      terminalId: "5",
      title: "Low notice",
    },
    {
      bodyHTML: "<p>Info</p>",
      bodyText: "Info",
      date: 1_785_000_001,
      level: "info",
      routePrefix: "cli-muk",
      terminalId: "5",
      title: "Info notice",
      url: "https://ferry.fyi/info",
    },
    {
      bodyHTML: "<p>High</p>",
      bodyText: "High",
      date: 1_785_000_002,
      level: "high",
      routePrefix: "cli-muk",
      terminalId: "5",
      title: "High notice",
    },
  ];
}

// Build typed camera fixtures in canonical property order.
function cameras() {
  return [
    {
      carCapacity: 20,
      carsToBoat: null,
      id: "camera-1",
      image: {
        url: "https://ferry.fyi/camera-1.jpg",
        width: 1280,
        height: 720,
      },
      isActive: true,
      location: { latitude: 47.9, longitude: -122.3 },
      orderFromTerminal: 1,
      owner: { name: "WSDOT", url: "https://wsdot.wa.gov" },
      terminalId: "5",
      title: "Holding lanes",
    },
    {
      carCapacity: null,
      carsToBoat: 3,
      id: "camera-2",
      image: {
        url: "https://ferry.fyi/camera-2.jpg",
        width: 640,
        height: 480,
      },
      isActive: false,
      location: { latitude: 48, longitude: -122.4 },
      orderFromTerminal: 2,
      owner: null,
      terminalId: "5",
      title: "Approach",
    },
  ];
}

// Build route fixtures covering dates, finite guards and array guards.
function routes() {
  return {
    valid: {
      abbreviation: "CLI-MUK",
      averageVehicleCapacity: 100,
      crossingTime: 20,
      date: "2024-02-29",
      description: "Clinton to Mukilteo",
      galleyHours: [
        {
          vesselPosition: 1,
          days: [1, 3, 5],
          startTime: "06:00",
          endTime: "09:00",
        },
      ],
      id: "route-valid",
      normalVehicleCapacity: 120,
      normalVehicleMaxCapacity: 144,
      terminalIds: ["5", "14"],
    },
    "invalid-leap": {
      abbreviation: "CLI-MUK",
      averageVehicleCapacity: Number.POSITIVE_INFINITY,
      crossingTime: 21,
      date: "2026-02-29",
      description: "Invalid leap date",
      galleyHours: [],
      id: "route-invalid",
      normalVehicleCapacity: Number.NaN,
      terminalIds: ["5", "14"],
    },
    "invalid-shape": {
      abbreviation: "CLI-MUK",
      crossingTime: 22,
      date: "2026-7-01",
      description: "Invalid shape",
      id: "route-shape",
      normalVehicleCapacity: -0,
      normalVehicleMaxCapacity: 0,
      terminalIds: ["5", "14"],
    },
  };
}

// Build wait-time fixtures with string and non-string guard cases.
function waitTimes() {
  return [
    {
      description: HTML_WAIT,
      time: 1_688_212_800,
      title: "Clinton / Mukilteo",
    },
    { description: 17, time: 1_688_212_801, title: null },
    { description: "", time: 1_688_212_802 },
  ];
}

// Build one typed source terminal without application or provider state.
function fixture(mode) {
  const terminal = {
    abbreviation: "CLI",
    bulletins: [],
    cameras: [],
    hasElevator: false,
    hasFood: false,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: true,
    id: "5",
    info: {},
    location: { latitude: 47.9, longitude: -122.3 },
    name: "Clinton",
    popularity: 1,
    waitTimes: [],
  };
  // vary only typed fields admitted by the exact terminal projector
  switch (mode) {
    case "minimal":
      break;
    case "html":
      terminal.info = {
        construction: HTML_CONSTRUCTION,
        food: 17,
        parking: HTML_SPACED,
      };
      terminal.waitTimes = waitTimes();
      break;
    case "full":
      terminal.bulletins = bulletins();
      terminal.cameras = cameras();
      terminal.hasElevator = true;
      terminal.hasFood = true;
      terminal.hasOverheadLoading = true;
      terminal.info = {
        ada: HTML_BREAK,
        bicycle: null,
        security: HTML_VISIBLE,
      };
      terminal.location = {
        address: {
          city: "Clinton",
          line1: "64 South Ferry Dock Road",
          state: "WA",
          zip: "98236",
        },
        latitude: 47.9,
        link: "https://maps.example/clinton",
        longitude: -122.3,
      };
      terminal.mates = [
        { abbreviation: "MUK", id: "14", name: "Mukilteo" },
        { abbreviation: "COU", id: "11", name: "Coupeville" },
      ];
      terminal.popularity = 9;
      terminal.routes = routes();
      terminal.terminalUrl = "https://ferry.fyi/clinton/terminal";
      terminal.vesselWatchUrl = "https://ferry.fyi/clinton/vessels";
      terminal.waitTimes = waitTimes();
      break;
    case "empty-address":
      terminal.location.address = {};
      terminal.mates = [];
      terminal.routes = {};
      break;
    case "nonfinite":
      terminal.bulletins = [
        {
          bodyHTML: "",
          bodyText: "",
          date: Number.NaN,
          level: "info",
          routePrefix: "",
          terminalId: "5",
          title: "Nonfinite",
        },
      ];
      terminal.cameras = [
        {
          carCapacity: Number.POSITIVE_INFINITY,
          carsToBoat: Number.NEGATIVE_INFINITY,
          id: "camera-nonfinite",
          image: {
            url: "",
            width: Number.POSITIVE_INFINITY,
            height: Number.NaN,
          },
          isActive: true,
          location: {
            latitude: Number.NaN,
            longitude: Number.POSITIVE_INFINITY,
          },
          orderFromTerminal: Number.NEGATIVE_INFINITY,
          owner: null,
          terminalId: "5",
          title: "Nonfinite",
        },
      ];
      terminal.location.latitude = Number.NaN;
      terminal.location.longitude = Number.POSITIVE_INFINITY;
      terminal.popularity = Number.NEGATIVE_INFINITY;
      break;
    default:
      assert.fail(`bad terminal mode: ${mode}`);
  }
  return terminal;
}

// Encode exact output bytes without JSON or tab ambiguity.
function hex(value) {
  return Buffer.from(value, "utf8").toString("hex");
}

// Execute one exact source fixture and retain converter call order.
function observe([id, mode, routeDate]) {
  const calls = [];
  const convert = (html, options) => {
    assert.deepEqual(options, { preserveNewlines: true, wordwrap: false });
    calls.push(html);
    return actualConvert(html, options);
  };
  const project = loadProjection(convert);
  const output = project(fixture(mode), routeDate);
  const trace = calls.length === 0 ? "-" : calls.map(hex).join(",");
  return `${id}\t${trace}\t${hex(JSON.stringify(output))}`;
}

// Emit either the shared matrix or exact-source observations.
function main() {
  // keep the shared case order stable for both implementations
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${cases.map((row) => row.join("\t")).join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  process.stdout.write(`${cases.map(observe).join("\n")}\n`);
}

main();
