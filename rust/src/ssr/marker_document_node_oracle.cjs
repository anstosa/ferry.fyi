// execute the canonical marker assembler through closed fixture imports
const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const ts = require("typescript");

const root = path.resolve(
  path.dirname(require.resolve("./marker_document_node_oracle.cjs")),
  "../../.."
);

// transpile one canonical source file behind an explicit import boundary
function loadSource(relativePath, bindings = {}) {
  const filename = path.join(root, relativePath);
  const source = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
  }).outputText;
  const exports = {};
  // reject any import outside the marker's fixed fixture graph
  function resolve(name) {
    assert.ok(Object.hasOwn(bindings, name), `unexpected import: ${name}`);
    return bindings[name];
  }
  Function("require", "exports", source)(resolve, exports);
  return exports;
}

const contracts = loadSource("shared/contracts/ssrDocument.ts");
const markerSource = loadSource("shared/lib/ssrDocumentTemplate.ts", {
  "./ssrValidation": {
    // marker assembly must never validate or retain a public snapshot
    assertPublicSsrSnapshot() {
      throw new Error("marker fixture touched snapshot validation");
    },
  },
  "shared/contracts/ssrDocument": contracts,
});
const assemble = markerSource.assemblePublicSsrMarkerDocument;
assert.equal(typeof assemble, "function");
const modes = ["private", "callback", "disabled", "failure"];
// prove every fixture mode remains in the canonical public contract
for (const mode of modes) {
  assert.ok(contracts.PUBLIC_SSR_DOCUMENT_MODES.includes(mode));
}

// decode complete big-endian template frames
function decodeFrames(input) {
  const frames = [];
  let cursor = 0;
  // consume each bounded template frame
  while (cursor < input.length) {
    // require a complete length prefix
    assert.ok(cursor + 4 <= input.length, "truncated frame length");
    const length = input.readUInt32BE(cursor);
    cursor += 4;
    // require the declared frame body
    assert.ok(cursor + length <= input.length, "truncated frame body");
    frames.push(input.subarray(cursor, cursor + length).toString("utf8"));
    cursor += length;
  }
  return frames;
}

// encode one opaque output frame
function frame(payload) {
  const length = Buffer.allocUnsafe(4);
  length.writeUInt32BE(payload.length);
  return Buffer.concat([length, payload]);
}

// encode a successful warmed four-document result
function success(template) {
  const parts = [Buffer.from("S")];
  // assemble every non-snapshot mode from the same template
  for (const mode of modes) {
    const document = Buffer.from(assemble(template, mode));
    const length = Buffer.allocUnsafe(4);
    length.writeUInt32BE(document.length);
    parts.push(length, document);
  }
  return Buffer.concat(parts);
}

// map only the canonical controlled failures to stable tags
function observe(template) {
  try {
    return success(template);
  } catch (error) {
    // preserve the shared controlled boundary failure
    if (
      error?.message ===
      "SSR document template is missing a required document boundary"
    ) {
      return Buffer.from("B");
    }
    // preserve the shared controlled root-close failure
    if (
      error?.message === "SSR document template is missing #root closing tag"
    ) {
      return Buffer.from("R");
    }
    throw error;
  }
}

const templates = decodeFrames(readFileSync(0));
const output = [];
// observe each template independently without a filesystem template root
for (const template of templates) {
  output.push(frame(observe(template)));
}
process.stdout.write(Buffer.concat(output));
