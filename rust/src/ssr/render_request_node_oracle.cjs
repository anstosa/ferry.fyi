"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { URL } = require("node:url");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(
  path.dirname(require.resolve("./render_request_node_oracle.cjs")),
  "../../.."
);

// read only the requested checked-in TypeScript source
function source(filename) {
  return fs.readFileSync(path.join(root, filename), "utf8");
}

// evaluate the smallest actual source boundary and refuse any runtime dependency
function load(filename, data) {
  const exports = {};
  const output = ts.transpileModule(data, {
    fileName: filename,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  compileFunction(output, ["exports", "require"], { filename })(
    exports,
    (name) => {
      assert.fail(`fixture imported runtime dependency: ${name}`);
    }
  );
  return exports;
}

// extract the exact source renderer call instead of restating its object shape
function loadRuntimeHandoff() {
  const filename = "server/ssr/documentRuntime.ts";
  const parsed = ts.createSourceFile(
    filename,
    source(filename),
    ts.ScriptTarget.ES2022,
    true
  );
  const definition = parsed.statements.find(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (decl) => decl.name.getText(parsed) === "renderSnapshotDocument"
      )
  );
  assert.ok(definition);
  return load(filename, `export ${definition.getText(parsed)}`)
    .renderSnapshotDocument;
}

const protocolPath = "server/ssr/renderer/protocol.ts";
const { assertSsrRendererRenderEnvelope } = load(
  protocolPath,
  source(protocolPath)
);
const renderSnapshotDocument = loadRuntimeHandoff();

// encode fixture cells independently of escaped whitespace and JSON delimiters
function hex(value) {
  return Buffer.from(value, "utf8").toString("hex");
}

// generate synthetic origin, path, clock, template, and snapshot inputs
function cases() {
  const rows = [];
  for (const [origin, host] of [
    ["https://ferry.fyi", "ferry.fyi"],
    ["https://dev.ferry.fyi:4040", "ferry.fyi"],
    ["http://localhost:4040", "ferry.fyi"],
    ["https://ferry.fyi.", "ferry.fyi"],
    ["https://howmanyboats.today", "howmanyboats.today"],
  ]) {
    for (const [pathname, query] of [
      ["/", ""],
      ["/404", ""],
      ["/seattle/bainbridge", "date=2026-11-23"],
      ["/map%20fixture", "window=one+two&mode=%3Ctext%3E"],
      ["/about", ""],
    ]) {
      for (const [clock, template] of [
        [0, ""],
        [17, '<div id="root">\\</div>'],
        [1775000000000, "controls\x00\x01\b\f\n\r\t emoji 😀 \u2028\u2029"],
        [8640000000000000, "<p>fixture</p>"],
      ]) {
        rows.push([
          `case-${rows.length}`,
          origin,
          host,
          pathname,
          query,
          clock,
          `render:${rows.length}`,
          template,
          { inert: ["😀", null, { n: 0 }] },
        ]);
      }
    }
  }
  return rows;
}

// compare the actual runtime-to-renderer input under the canonical wire validator
async function expected(row) {
  const [
    id,
    origin,
    host,
    pathname,
    query,
    clock,
    correlationId,
    template,
    snapshot,
  ] = row;
  const canonical = new URL(pathname, origin);
  canonical.search = query;
  const input = await renderSnapshotDocument(
    {
      template,
      renderer: { renderPublicSsrDocument: (body) => Promise.resolve(body) },
    },
    {
      now: new Date(clock),
      requestUrl: canonical.toString(),
      seoBaseUrl: canonical.origin,
      seoHost: host,
      seoPathname: canonical.pathname,
      snapshot,
    }
  );
  const admitted = assertSsrRendererRenderEnvelope({
    correlationId,
    input,
    kind: "render",
    protocolVersion: 1,
  });
  return `${id}\t${canonical.toString()}\t${hex(JSON.stringify(admitted.input))}`;
}

// leave both peers with deterministic source-shaped records
async function main() {
  for (const row of cases()) {
    if (process.argv[2] === "--inputs") {
      const values = [
        ...row.slice(0, -2),
        hex(row.at(-2)),
        hex(JSON.stringify(row.at(-1))),
      ];
      process.stdout.write(`${values.join("\t")}\n`);
    } else {
      process.stdout.write(`${await expected(row)}\n`);
    }
  }
}

void main();
