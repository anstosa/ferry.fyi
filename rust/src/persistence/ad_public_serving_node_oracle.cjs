"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { createHash } = require("node:crypto");
const ts = require("typescript");

// compile the exact public serving source declarations with inert read effects
function actualSource(bindings) {
  const filename = path.resolve(
    __dirname,
    "../../../server/services/public/adTracking.ts"
  );
  const source = ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  const names = [
    "isMeasurementEnabled",
    "asCreative",
    "getPublicAdServingFingerprint",
    "getPublicAdServingState",
    "getServableAdCreative",
  ];
  const text = names
    .map((name) => {
      const nodes = source.statements.filter(
        (node) =>
          ts.isVariableStatement(node) &&
          node.declarationList.declarations.some(
            (declaration) => declaration.name.getText(source) === name
          )
      );
      assert.equal(nodes.length, 1);
      return nodes[0].getText(source);
    })
    .join("\n");
  const compiled = ts.transpileModule(text, {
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
  return exports;
}

// observe the actual fingerprint and state source, separate from token issuance
async function observe() {
  const trace = [];
  const placement = "schedule--3--7";
  const campaign = {
    id: "campaign",
    advertiserName: 'Island "Coffee"',
    headline: "Fuel\nup",
    body: "Café ☕\u0000",
    placementKey: placement,
    targetUrl: "https://example.invalid/menu",
  };
  let switchValue;
  let servable = true;
  let fail = false;
  class SourceDate extends Date {
    constructor(...args) {
      if (!args.length) trace.push("clock");
      super(...(args.length ? args : [100]));
    }
  }
  const { getPublicAdServingState, getServableAdCreative } = actualSource({
    Date: SourceDate,
    process: {
      env: {
        get AD_MEASUREMENT_ENABLED() {
          trace.push("switch");
          return switchValue;
        },
      },
    },
    getAdServingDecision: async (key, now) => {
      assert.equal(key, placement);
      assert.equal(now.getTime(), 100);
      trace.push("decision");
      if (fail) throw Error("read");
      return { campaign, servable };
    },
    createHash: (kind) => {
      assert.equal(kind, "sha256");
      return {
        update(value) {
          trace.push("hash");
          this.value = value;
          return this;
        },
        digest(encoding) {
          assert.equal(encoding, "hex");
          const digest = createHash("sha256").update(this.value).digest("hex");
          console.log(
            `AD_SERVING_HASH\t${JSON.stringify(this.value)}\t${digest}`
          );
          return digest;
        },
      };
    },
  });
  switchValue = "false";
  const disabled = await getPublicAdServingState(placement);
  assert.equal(disabled.creative, null);
  assert.equal(disabled.placementKey, placement);
  assert.deepEqual(trace.splice(0), ["clock", "switch", "hash"]);
  switchValue = "False";
  const enabled = await getPublicAdServingState(placement);
  assert.equal(enabled.creative.campaignId, "campaign");
  assert.deepEqual(trace.splice(0), ["clock", "switch", "decision", "hash"]);
  servable = false;
  const unavailable = await getPublicAdServingState(placement);
  assert.equal(unavailable.creative, null);
  assert.equal(unavailable.fingerprint, disabled.fingerprint);
  assert.deepEqual(trace.splice(0), ["clock", "switch", "decision", "hash"]);
  servable = true;
  assert.deepEqual(await getServableAdCreative(placement), enabled.creative);
  assert.deepEqual(trace.splice(0), ["clock", "switch", "decision", "hash"]);
  fail = true;
  await assert.rejects(getPublicAdServingState(placement), /read/);
  assert.deepEqual(trace.splice(0), ["clock", "switch", "decision"]);
  console.log("Actual public ad serving: 5 source cases");
}
observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
