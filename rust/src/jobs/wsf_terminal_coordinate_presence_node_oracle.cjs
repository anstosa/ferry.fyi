#!/usr/bin/env node
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(__dirname, "../../..");
const terminalSource = fs.readFileSync(
  path.join(root, "server/lib/wsf/updateTerminals.ts"),
  "utf8"
);
const lifecycleSource = fs.readFileSync(
  path.join(root, "server/lib/sailingLifecycleNotifications.ts"),
  "utf8"
);

assert.match(terminalSource, /latitude: TerminalData\.Latitude/);
assert.match(terminalSource, /longitude: TerminalData\.Longitude/);
assert.match(lifecycleSource, /second\.latitude - first\.latitude/);
assert.match(lifecycleSource, /second\.longitude - first\.longitude/);

// Mirror the actual raw property assignments before source JSON serialization.
const location = (row) => ({
  latitude: row.Latitude,
  longitude: row.Longitude,
});

const absent = JSON.stringify(location({}));
const explicitNull = JSON.stringify(
  location({ Latitude: null, Longitude: null })
);
const finite = JSON.stringify(location({ Latitude: 47.6, Longitude: -122.5 }));
assert.equal(absent, "{}");
assert.equal(explicitNull, '{"latitude":null,"longitude":null}');
assert.equal(finite, '{"latitude":47.6,"longitude":-122.5}');

// Exercise the exact subtraction coercion used by getDistanceMiles.
const subtract = (coordinate) => coordinate - 1;
assert.equal(Number.isNaN(subtract(undefined)), true);
assert.equal(subtract(null), -1);
assert.equal(subtract(3), 2);

process.stdout.write(
  `terminal-coordinate\twire=${absent}|${explicitNull}|${finite}\tarithmetic=NaN|-1|2\n`
);
