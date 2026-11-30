// hash the installed typescript camera definitions without starting the server
const { createHash } = require("node:crypto");
const {
  getOpenaiCameraDefinitions,
} = require("../../server/lib/openaiCameraPlanning.ts");
const {
  OPENAI_CAMERA_PROMPT,
  OPENAI_CAMERA_PROMPT_VERSION,
} = require("../../server/lib/openaiCameraPrompt.ts");

const source = JSON.stringify({
  model: "fixture-camera-model",
  detail: "auto",
  prompt: OPENAI_CAMERA_PROMPT,
  promptVersion: OPENAI_CAMERA_PROMPT_VERSION,
  definitions: getOpenaiCameraDefinitions(),
});
process.stdout.write(createHash("sha256").update(source).digest("hex"));
