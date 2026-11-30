#!/usr/bin/env node
"use strict";

// Read current TypeScript sources directly without importing runtime credentials or packages.
const fs = require("node:fs");
const path = require("node:path");

const ROOT = path.resolve(__dirname, "../../..");

// Load one reviewed repository source as inert text.
const source = (relativePath) =>
  fs.readFileSync(path.join(ROOT, relativePath), "utf8");

const operations = source("server/lib/admin/operations.ts");
const configuration = source("server/lib/openaiCameraConfiguration.ts");
const pipeline = source("server/lib/openaiCameraPipeline.ts");
const runtime = source("server/lib/openaiCameraRuntime.ts");
const server = source("server/server.ts");

// Require one exact marker before using its source position as parity evidence.
const uniqueIndex = (text, marker) => {
  const first = text.indexOf(marker);
  // missing or duplicate markers cannot silently redefine the fixture contract
  if (first < 0 || text.indexOf(marker, first + marker.length) >= 0) {
    throw new Error(`expected one source marker: ${marker}`);
  }
  return first;
};

const runtimeMarkers = [
  "const configuration = getOpenaiCameraConfiguration();",
  "if (!configuration.active)",
  "const definitions = getOpenaiCameraDefinitions();",
  "const client = new OpenaiCameraImageClient({",
  "const provider = new OpenaiCameraProvider({",
  "const inferenceKey = getOpenaiCameraInferenceKey(",
  "const pipeline = new OpenaiCameraPipeline({",
  "await pipeline.run();",
];
// Project every construction marker into its direct source order.
const runtimeOrder = runtimeMarkers.map((marker) => uniqueIndex(runtime, marker));
// runtime construction order must remain strictly increasing
if (!runtimeOrder.every((position, index) => index === 0 || runtimeOrder[index - 1] < position)) {
  throw new Error("OpenAI camera runtime construction order changed");
}

const pipelineMarkers = [
  "if (this.inProgress) {\n      return this.inProgress;\n    }",
  "this.inProgress = this.runScheduledRound().finally(() =>",
  "const slot = getOpenaiCameraSlot(this.now());",
  "if (this.now() - slot > 30_000)",
  "await this.options.store.beginRound(slot)",
];
// Project local joining and durable claim markers into their direct source order.
const pipelineOrder = pipelineMarkers.map((marker) => uniqueIndex(pipeline, marker));
// local joining and off-tick admission must precede the durable slot claim
if (!pipelineOrder.every((position, index) => index === 0 || pipelineOrder[index - 1] < position)) {
  throw new Error("OpenAI camera scheduled admission order changed");
}

// Emit only non-secret parity facts consumed by the focused Rust checker.
process.stdout.write(
  `${JSON.stringify({
    operation: operations.includes('"openai-camera-line-detection-refresh": {'),
    adminAllowed: operations.includes(
      '"openai-camera-line-detection-refresh": {\n    adminAllowed: true,'
    ),
    fixedLease: operations.includes(
      "OPENAI_CAMERA_SLOT_MS -\n          10_000"
    ),
    runtimeOrder: runtimeMarkers,
    dedicatedConfiguration:
      configuration.includes('process.env.OPENAI_CAMERA_ENABLED === "true"') &&
      configuration.includes('"OPENAI_CAMERA_API_KEY"') &&
      configuration.includes('"OPENAI_CAMERA_MODEL"') &&
      configuration.includes('"OPENAI_CAMERA_PREPROCESSOR_ENDPOINT"'),
    pipelineOrder: pipelineMarkers,
    recurringSchedule:
      server.includes(
        "{ minute: OPENAI_CAMERA_SCHEDULE_MINUTES, second: 0 }"
      ) &&
      server.includes('safeScheduledTask("OpenAI camera pipeline"'),
  })}\n`
);
