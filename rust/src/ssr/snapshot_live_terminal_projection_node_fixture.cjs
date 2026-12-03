"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { convert } = require("html-to-text");
const { DateTime } = require("luxon");
const ts = require("typescript");

const ROOT = process.env.REPO_ROOT ?? "/fixture";
const paths = {
  bulletin: `${ROOT}/server/models/Bulletin.ts`,
  camera: `${ROOT}/server/models/Camera.ts`,
  locations: `${ROOT}/server/lib/terminalLocations.ts`,
  route: `${ROOT}/server/models/Route.ts`,
  snapshot: `${ROOT}/server/ssr/publicSnapshot.ts`,
  terminal: `${ROOT}/server/models/Terminal.ts`,
};

// collect nested syntax nodes in source traversal order
function collect(root, predicate) {
  const matches = [];
  // retain source order while inspecting the closed declaration
  function visit(node) {
    // collect only reviewed boundary nodes
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// parse one reviewed TypeScript source file
function parse(filename) {
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact variable statement by name
function variable(filename, name) {
  const parsed = parse(filename);
  const matches = collect(
    parsed,
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (declaration) => declaration.name.getText(parsed) === name
      )
  );
  assert.equal(matches.length, 1, `${name} declaration drifted`);
  return matches[0].getText(parsed);
}

// return explicit fields from one CacheableModel.serialize object
function serializeKeys(filename, className) {
  const parsed = parse(filename);
  const classes = collect(
    parsed,
    (node) => ts.isClassDeclaration(node) && node.name?.text === className
  );
  assert.equal(classes.length, 1, `${className} class drifted`);
  const methods = classes[0].members.filter(
    (member) =>
      ts.isMethodDeclaration(member) &&
      member.name.getText(parsed) === "serialize"
  );
  assert.equal(methods.length, 1, `${className}.serialize drifted`);
  const calls = collect(
    methods[0],
    (node) =>
      ts.isCallExpression(node) &&
      node.expression.getText(parsed) === "CacheableModel.serialize" &&
      ts.isObjectLiteralExpression(node.arguments[0])
  );
  assert.equal(calls.length, 1, `${className} serialize object drifted`);
  return calls[0].arguments[0].properties
    .filter(
      (property) =>
        ts.isPropertyAssignment(property) ||
        ts.isShorthandPropertyAssignment(property)
    )
    .map((property) => property.name.getText(parsed));
}

// freeze model property order and source bulletin suppression
function assertModels() {
  assert.deepEqual(serializeKeys(paths.camera, "Camera"), [
    "carCapacity",
    "carsToBoat",
    "id",
    "image",
    "isActive",
    "location",
    "orderFromTerminal",
    "owner",
    "terminalId",
    "title",
  ]);
  assert.deepEqual(serializeKeys(paths.route, "Route"), [
    "id",
    "abbreviation",
    "date",
    "description",
    "crossingTime",
    "terminalIds",
    "averageVehicleCapacity",
    "galleyHours",
    "normalVehicleCapacity",
    "normalVehicleMaxCapacity",
  ]);
  assert.deepEqual(serializeKeys(paths.bulletin, "Bulletin"), [
    "bodyHTML",
    "bodyText",
    "date",
    "level",
    "routePrefix",
    "terminalId",
    "title",
  ]);
  assert.deepEqual(serializeKeys(paths.terminal, "Terminal"), [
    "abbreviation",
    "bulletins",
    "cameras",
    "hasElevator",
    "hasOverheadLoading",
    "hasRestroom",
    "hasWaitingRoom",
    "hasFood",
    "id",
    "info",
    "location",
    "name",
    "waitTimes",
    "popularity",
    "routes",
    "vesselWatchUrl",
    "terminalUrl",
  ]);
  assert.match(
    fs.readFileSync(paths.terminal, "utf8"),
    /\.filter\(\(\{ ignoreAll \}\) => !ignoreAll\)/
  );
}

// compile only the exact projector and dock overlay without mounting services
function actualBoundary() {
  assertModels();
  const source = [
    variable(paths.snapshot, "toTerminal"),
    variable(paths.locations, "applyTerminalDocks"),
  ].join("\n");
  const compiled = ts.transpileModule(
    `${source}\nmodule.exports = { toTerminal, applyTerminalDocks };`,
    {
      fileName: paths.snapshot,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // reject syntax drift instead of changing the fixture
  if (compiled.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(compiled.diagnostics, ROOT, "\n"));
  }
  const record = { exports: {} };
  compileFunction(
    compiled.outputText,
    ["module", "exports", "require", "convert", "DateTime"],
    { filename: paths.snapshot }
  )(
    record,
    record.exports,
    (name) => assert.fail(`closed source import: ${name}`),
    convert,
    DateTime
  );
  return record.exports;
}

const { applyTerminalDocks, toTerminal } = actualBoundary();

// build the already-serialized model values retained by the Rust cache fixture
function terminal() {
  return {
    abbreviation: "CLI",
    bulletins: [
      {
        bodyHTML: "<p>Body</p>",
        bodyText: "Body",
        date: 1_785_000_000,
        level: "high",
        routePrefix: "CLI",
        terminalId: "5",
        title: "Fixture bulletin",
        url: "https://ferry.fyi/clinton/alerts",
      },
    ],
    cameras: [
      {
        carCapacity: 136,
        carsToBoat: null,
        id: "camera-1",
        image: {
          url: "https://images.test/camera.jpg",
          width: 1280,
          height: 720,
        },
        isActive: false,
        location: { latitude: 47.9, longitude: -122.3 },
        orderFromTerminal: 1,
        owner: { name: "WSDOT", url: "https://wsdot.test" },
        terminalId: "5",
        title: "Holding",
      },
    ],
    hasElevator: false,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: true,
    hasFood: true,
    id: "5",
    info: {
      ada: null,
      airport: "",
      bicycle: "<p>Bike <strong>lane</strong></p>",
      construction: undefined,
      food: "Food",
      lost: null,
      motorcycle: undefined,
      parking: "Parking",
      security: undefined,
      train: undefined,
      truck: undefined,
    },
    location: {
      link: "https://maps.test/clinton",
      latitude: 47.9,
      longitude: -122.3,
      address: {
        line1: "64 Ferry Dock Road",
        line2: null,
        city: "Clinton",
        state: "WA",
        zip: "98236",
      },
    },
    name: "Clinton",
    waitTimes: [
      {
        title: "CLI / MUK",
        description: "<p>Arrive<br>early</p>",
        time: 1_688_212_800,
      },
    ],
    mates: [{ abbreviation: "MUK", id: "14", name: "Mukilteo" }],
    popularity: 0.173,
    routes: {
      "route-1": {
        id: "route-1",
        abbreviation: "CLI-MUK",
        date: "2026-02-29",
        description: "Clinton to Mukilteo",
        crossingTime: 20,
        terminalIds: ["5", "14"],
        averageVehicleCapacity: 100,
        galleyHours: undefined,
        normalVehicleCapacity: Number.POSITIVE_INFINITY,
        normalVehicleMaxCapacity: 144,
      },
    },
    vesselWatchUrl: "https://vessels.test/5",
    terminalUrl: "https://wsdot.test/terminal/5",
  };
}

// execute one exact source projection after the actual recursive dock overlay
function linked() {
  const docked = applyTerminalDocks(terminal(), {
    5: { latitude: 47.98, longitude: -122.35 },
  });
  return JSON.stringify(toTerminal(docked, "2026-07-28"));
}

// expose deterministic input and observation modes to the isolated verifier
if (process.argv[2] === "--inputs") {
  process.stdout.write("linked\n");
} else if (process.argv[2] === "--observe") {
  process.stdout.write(`LIVE_TERMINAL_CASE linked\t${linked()}\n`);
} else {
  assert.fail("expected --inputs or --observe");
}
