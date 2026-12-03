#!/usr/bin/env node
"use strict";

/* global __dirname */

const fs = require("node:fs");
const moduleApi = require("node:module");
const path = require("node:path");
const process = require("node:process");
const readline = require("node:readline");
const typescript = require("typescript");

const repositoryRoot = path.resolve(__dirname, "../../..");
process.env.NODE_PATH = [repositoryRoot, process.env.NODE_PATH]
  .filter(Boolean)
  .join(path.delimiter);
moduleApi.Module._initPaths();

// load the canonical typescript modules without a second implementation
require.extensions[".ts"] = (loadedModule, filename) => {
  const source = fs.readFileSync(filename, "utf8");
  const compiled = typescript.transpileModule(source, {
    compilerOptions: {
      esModuleInterop: true,
      module: typescript.ModuleKind.CommonJS,
      moduleResolution: typescript.ModuleResolutionKind.Node10,
      target: typescript.ScriptTarget.ES2022,
    },
    fileName: filename,
  });
  loadedModule._compile(compiled.outputText, filename);
};

const { DateTime } = require("luxon");
const { getProjectedTiming } = require(
  path.join(repositoryRoot, "shared/lib/projectedTiming.ts")
);

// encode binary64 results without losing invalid or signed-zero values
function encodeNumber(value) {
  // preserve invalid numbers explicitly
  if (Number.isNaN(value)) {
    return { kind: "nan" };
  }
  // preserve infinities explicitly
  if (!Number.isFinite(value)) {
    return { kind: value > 0 ? "positive-infinity" : "negative-infinity" };
  }
  return {
    kind: "finite",
    negativeZero: Object.is(value, -0),
    value,
  };
}

// run the checked-in source with an explicit clock sequence
function evaluate(input) {
  const observations = input.nowSeconds;
  let observationIndex = 0;
  const originalLocal = DateTime.local;
  DateTime.local = () => {
    // require every source clock observation to be supplied
    if (observationIndex >= observations.length) {
      throw new Error("projected timing clock sequence exhausted");
    }
    const observedAt = observations[observationIndex];
    observationIndex += 1;
    return DateTime.fromSeconds(observedAt);
  };
  try {
    const slot = input.schedule[input.slotIndex];
    const timing = getProjectedTiming({ schedule: input.schedule, slot });
    return {
      clockObservations: observationIndex,
      delayMins: encodeNumber(timing.delayMins),
      departureSeconds: encodeNumber(timing.departureTime.toSeconds()),
    };
  } catch (error) {
    return {
      clockObservations: observationIndex,
      throw: {
        message: error instanceof Error ? error.message : String(error),
        name: error instanceof Error ? error.name : "Unknown",
      },
    };
  } finally {
    DateTime.local = originalLocal;
  }
}

const lines = readline.createInterface({ input: process.stdin });
lines.on("line", (line) => {
  // ignore deliberate blank separators
  if (line.trim() === "") {
    return;
  }
  process.stdout.write(`${JSON.stringify(evaluate(JSON.parse(line)))}\n`);
});
