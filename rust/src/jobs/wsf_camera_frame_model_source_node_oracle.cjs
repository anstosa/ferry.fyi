#!/usr/bin/env node
"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");
const SOURCE = path.join(ROOT, "server/services/public/cameras.ts");

// Extract the actual public frame service without importing live model singletons.
const declaration = (name) => {
  const parsed = ts.createSourceFile(
    SOURCE,
    fs.readFileSync(SOURCE, "utf8"),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  const declarations = parsed.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const matches = declarations.filter(
    (candidate) => candidate.name.getText(parsed) === name
  );
  assert.equal(matches.length, 1, `actual ${name} declaration`);
  return `const ${matches[0].getText(parsed)};`;
};

// Execute the exact service against inert model and tracker ports.
const observe = async () => {
  const compiled = ts.transpileModule(
    [
      declaration("getPublicCameraFrames"),
      "return getPublicCameraFrames;",
    ].join("\n"),
    { compilerOptions: { target: ts.ScriptTarget.ES2022 } }
  );
  assert.deepEqual(compiled.diagnostics ?? [], []);
  const lookups = [];
  const sources = [];
  const cameras = new Map([
    ["10", { id: "10", image: { url: "https://frames/10.jpg" } }],
    ["2", { id: "2", image: { url: "https://frames/2.jpg" } }],
  ]);
  const Camera = {
    getByIndex(cameraId) {
      lookups.push(cameraId);
      return cameras.get(cameraId) ?? null;
    },
  };
  const getCameraFrameStatuses = async (selected) => {
    sources.push(...selected.map(({ id, image }) => [id, image.url]));
    return Object.fromEntries(
      selected.map(({ id }) => [id, { frameUpdatedAt: id === "2" ? 20 : 10 }])
    );
  };
  const getPublicCameraFrames = compileFunction(compiled.outputText, [
    "Camera",
    "getCameraFrameStatuses",
  ])(Camera, getCameraFrameStatuses);
  const result = await getPublicCameraFrames(["missing", "10", "2", "10"]);
  assert.equal(result.sourceUpdatedAt, 10);
  return [
    "camera-frame-model-source",
    { lookups, sources, sourceUpdatedAt: result.sourceUpdatedAt },
  ];
};

observe()
  .then((value) => process.stdout.write(`TRACE ${JSON.stringify(value)}\n`))
  .catch((error) => {
    process.stderr.write(`${error.stack ?? error}\n`);
    process.exitCode = 1;
  });
