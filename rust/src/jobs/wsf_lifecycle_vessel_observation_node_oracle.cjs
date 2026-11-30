"use strict";

const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(
  root,
  "server/lib/sailingLifecycleNotifications.ts"
);
const expectedSourceSha256 =
  "ca56799195527ce5a01341f250cf11940c834b1ad82aaf1ce70c671d5feea45c";

// parse the actual lifecycle source
const sourceText = fs.readFileSync(sourcePath, "utf8");
const source = ts.createSourceFile(
  sourcePath,
  sourceText,
  ts.ScriptTarget.ES2022,
  true,
  ts.ScriptKind.TS
);

// select one exact actual declaration
const declaration = (name) => {
  const selected = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(selected.length, 1, name);
  return `const ${selected[0].getText(source)};`;
};

// compile only actual pure lifecycle helpers
const compileActual = (bindings) => {
  const names = [
    "BOARDING_DOCK_GRACE_SECONDS",
    "MAX_PRE_DEPARTURE_SECONDS",
    "MAX_POST_ARRIVAL_SECONDS",
    "TERMINAL_DISTANCE_MILES",
    "EARTH_RADIUS_MILES",
    "normalizeTimestampSeconds",
    "toRadians",
    "getDistanceMiles",
    "isVesselNearTerminal",
    "isAtDepartureDock",
    "isAtArrivalDock",
    "getEstimatedArrivalTime",
    "isInActiveSailingWindow",
    "getSailingLifecycleKey",
    "getSailingLifecycleCandidate",
  ];
  const compiled = ts.transpileModule(
    [...names.map(declaration), "return getSailingLifecycleCandidate;"].join(
      "\n"
    ),
    {
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        useDefineForClassFields: false,
      },
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(
    compiled.outputText,
    Object.keys(bindings)
  )(...Object.values(bindings));
};

// verify source provenance before behavior
assert.equal(
  crypto.createHash("sha256").update(sourceText).digest("hex"),
  expectedSourceSha256
);

const terminals = new Map([
  [
    "7",
    {
      id: "7",
      location: { latitude: 47.602, longitude: -122.339 },
    },
  ],
  [
    "8",
    {
      id: "8",
      location: { latitude: 47.81, longitude: -122.38 },
    },
  ],
]);
const current = { id: "74", name: "Current metadata" };
const candidates = new Map([["74", current]]);
const candidate = compileActual({
  Terminal: {
    // read fixture terminal identity
    getByIndex(id) {
      return terminals.get(id);
    },
  },
  VesselModel: {
    // read the retained current model
    getByIndex(id) {
      return candidates.get(id);
    },
  },
});
const schedule = {
  date: "2026-11-24",
  mateId: "8",
  terminalId: "7",
};
const slot = {
  arrivalTime: 2_000,
  crossing: null,
  time: 1_000,
  vessel: {
    arrivingTerminalId: 8,
    departedTime: 1_001,
    departingTerminalId: 7,
    dockedTime: 1_900,
    estimatedArrivalTime: 1_900,
    id: "74",
    isAtDock: true,
    location: { latitude: 47.602, longitude: -122.339 },
    name: "Stale schedule snapshot",
  },
};

// current metadata suppresses the stale schedule snapshot
const metadataOnly = candidate({ now: 1_000, schedule, slot });
assert.equal(metadataOnly.vesselName, "Current metadata");
assert.equal(metadataOnly.departedTime, null);
assert.equal(metadataOnly.dockedTime, null);
assert.equal(metadataOnly.estimatedArrivalTime, 2_000);
assert.equal(metadataOnly.isAtDepartureDock, false);
assert.equal(metadataOnly.isAtArrivalDock, false);

// explicit null and falsey values follow source guards
Object.assign(current, {
  arrivingTerminalId: null,
  departedTime: null,
  departingTerminalId: 0,
  dockedTime: null,
  estimatedArrivalTime: 0,
  gpsDelay: null,
  isAtDock: false,
  location: { latitude: 0, longitude: 0 },
});
const falsey = candidate({ now: 1_000, schedule, slot });
assert.equal(falsey.departedTime, null);
assert.equal(falsey.dockedTime, null);
assert.equal(falsey.estimatedArrivalTime, 2_000);
assert.equal(falsey.isAtDepartureDock, false);
assert.equal(falsey.isAtArrivalDock, false);

// same-object updates are read on every candidate build
Object.assign(current, {
  arrivingTerminalId: 8,
  departedTime: 1_001,
  departingTerminalId: 7,
  dockedTime: 0,
  estimatedArrivalTime: 1_900,
  gpsDelay: undefined,
  isAtDock: true,
  location: { latitude: 47.602, longitude: -122.339 },
  name: "Current status",
});
const updated = candidate({ now: 1_001, schedule, slot });
assert.equal(updated.vesselName, "Current status");
assert.equal(updated.departedTime, 1_001);
assert.equal(updated.dockedTime, null);
assert.equal(updated.estimatedArrivalTime, 1_900);
assert.equal(updated.isAtDepartureDock, true);
assert.equal(updated.isAtArrivalDock, true);

// expose the actual candidate fields for the integrated Rust actor differential
const observe = (value) => [
  value.vesselName,
  value.departedTime,
  value.dockedTime,
  value.estimatedArrivalTime,
  value.isAtDepartureDock,
  value.isAtArrivalDock,
];
console.log(
  JSON.stringify([
    "lifecycle-current-model",
    [metadataOnly, falsey, updated].map(observe),
  ])
);
