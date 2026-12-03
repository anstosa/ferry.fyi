"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

// extract only the real coordinator declaration with closed inert effects
function actualSource(bindings) {
  const filename = path.resolve(__dirname, "../../../server/lib/supporter.ts");
  const source = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = source.statements.filter(
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (declaration) =>
          declaration.name.getText(source) === "reconcileSupporterSubject"
      )
  );
  assert.equal(declarations.length, 1);
  const compiled = ts.transpileModule(declarations[0].getText(source), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(compiled.diagnostics.length, 0);
  const exports = {};
  compileFunction(compiled.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports.reconcileSupporterSubject;
}

// execute the real awaited source scope sequence, duplicates, and early failures
async function observe() {
  const trace = [];
  let scopes = [];
  let failRequest;
  let failRun;
  const scope = (environment, providerProjectKey) => ({
    environment,
    providerProjectKey,
  });
  const source = actualSource({
    getOrCreateSupporterCustomer: async (subject, issued) => {
      assert.equal(subject, "subject");
      assert.equal(issued, 1.5);
      trace.push("admit");
      return { id: "customer" };
    },
    getRuntimeAuthority: async (subject) => {
      assert.equal(subject, "subject");
      trace.push("authority");
      return { generation: "2", scopes };
    },
    requestSupporterReconcile: async (id, environment, key) => {
      assert.equal(id, "customer");
      trace.push(`request:${environment}:${key}`);
      if (key === failRequest) throw Error("request");
      return "3";
    },
    runSupporterReconcile: async ({
      customerId,
      environment,
      providerProjectKey,
    }) => {
      assert.equal(customerId, "customer");
      trace.push(`run:${environment}:${providerProjectKey}`);
      if (providerProjectKey === failRun) throw Error("run");
    },
    getSupporterStatus: async (subject, issued) => {
      assert.equal(subject, "subject");
      assert.equal(issued, 1.5);
      trace.push("status");
      return { revision: "v1:2:1" };
    },
  });
  scopes = [
    scope("production", "a"),
    scope("sandbox", "b"),
    scope("production", "a"),
  ];
  assert.deepEqual(await source("subject", 1.5), { revision: "v1:2:1" });
  assert.deepEqual(trace.splice(0), [
    "admit",
    "authority",
    "request:production:a",
    "run:production:a",
    "request:sandbox:b",
    "run:sandbox:b",
    "request:production:a",
    "run:production:a",
    "status",
  ]);
  scopes = [];
  await source("subject", 1.5);
  assert.deepEqual(trace.splice(0), ["admit", "authority", "status"]);
  scopes = [
    scope("production", "a"),
    scope("sandbox", "b"),
    scope("production", "a"),
  ];
  failRequest = "b";
  await assert.rejects(source("subject", 1.5), /request/);
  assert.deepEqual(trace.splice(0), [
    "admit",
    "authority",
    "request:production:a",
    "run:production:a",
    "request:sandbox:b",
  ]);
  failRequest = undefined;
  failRun = "b";
  await assert.rejects(source("subject", 1.5), /run/);
  assert.deepEqual(trace.splice(0), [
    "admit",
    "authority",
    "request:production:a",
    "run:production:a",
    "request:sandbox:b",
    "run:sandbox:b",
  ]);
  console.log("Actual supporter reconciliation: 4 source cases");
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
