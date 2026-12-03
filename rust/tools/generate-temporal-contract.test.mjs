import assert from "node:assert/strict";
import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath } from "node:url";

import ts from "typescript";

import {
  TemporalContractGenerationError,
  generateTemporalContractSource,
} from "./generate-temporal-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const INVENTORY_PATH = path.join(
  ROOT,
  "docs/backend-inventory/shared-contract-inventory.json"
);
const OUTPUT_PATH = path.join(ROOT, "rust/src/contract/generated_temporal.rs");

// hash one exact declaration fixture
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// update one mutation fixture's canonical declaration fingerprint
function inventoryForMutations(relativePath, interfaceNames, sourceText) {
  const inventory = JSON.parse(fs.readFileSync(INVENTORY_PATH, "utf8"));
  const source = ts.createSourceFile(
    relativePath,
    sourceText,
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  // update every selected declaration shifted by the same mutation
  for (const interfaceName of interfaceNames) {
    const declaration = source.statements.find(
      (statement) =>
        ts.isInterfaceDeclaration(statement) &&
        statement.name.text === interfaceName
    );
    assert.ok(declaration, `missing ${interfaceName} mutation declaration`);
    const position = source.getLineAndCharacterOfPosition(
      declaration.getStart(source)
    );
    const tuple = [
      relativePath,
      "InterfaceDeclaration",
      interfaceName,
      position.line + 1,
      position.character + 1,
      sha256(declaration.getText(source)),
    ];
    const row = inventory.bindings.find(
      (item) => item.id === `${relativePath}#${interfaceName}`
    );
    assert.ok(row, `missing ${interfaceName} inventory row`);
    row.bindingDeclarations = [tuple];
    row.canonicalDeclarations = [tuple];
  }
  return JSON.stringify(inventory);
}

// update one selected declaration for the common single-interface mutation case
function inventoryForMutation(relativePath, interfaceName, sourceText) {
  return inventoryForMutations(relativePath, [interfaceName], sourceText);
}

test("canonical temporal generation matches the checked-in Rust", () => {
  assert.equal(
    generateTemporalContractSource(),
    fs.readFileSync(OUTPUT_PATH, "utf8")
  );
});

test("emits explicit Luxon and JavaScript Date semantic domains", () => {
  const generated = generateTemporalContractSource();

  assert.match(generated, /pub enum LuxonZonedDateTime/u);
  assert.match(generated, /pub utc_offset_minutes: f64,/u);
  assert.match(generated, /pub enum JavaScriptDateInstant/u);
  assert.match(generated, /pub struct AlertRuleMatchInput/u);
  assert.match(generated, /pub struct SailingAlertRuleInput/u);
  assert.match(generated, /pub struct ProjectedTiming/u);
  assert.match(generated, /pub struct SsrRefreshWindow/u);
  assert.doesNotMatch(generated, /serde_json|JsonValue|opaque/iu);
});

test("rejects unreviewed source declaration drift", () => {
  const relativePath = "shared/lib/projectedTiming.ts";
  const original = fs.readFileSync(path.join(ROOT, relativePath), "utf8");
  const mutated = original.replace(
    "delayMins: number;",
    "delayMins: number;\n  drifted?: string;"
  );

  assert.throws(
    () =>
      generateTemporalContractSource({
        sourceTexts: { [relativePath]: mutated },
      }),
    (error) =>
      error instanceof TemporalContractGenerationError &&
      /inventory declaration fingerprint drifted/u.test(error.message)
  );
});

test("rejects a reviewed declaration with an unsupported construct", () => {
  const relativePath = "shared/lib/projectedTiming.ts";
  const original = fs.readFileSync(path.join(ROOT, relativePath), "utf8");
  const mutated = original.replace(
    "delayMins: number;",
    "delayMins: number;\n  unsupported?: Promise<string>;"
  );
  const inventoryText = inventoryForMutation(
    relativePath,
    "ProjectedTiming",
    mutated
  );

  assert.throws(
    () =>
      generateTemporalContractSource({
        inventoryText,
        sourceTexts: { [relativePath]: mutated },
      }),
    (error) =>
      error instanceof TemporalContractGenerationError &&
      /unsupported type Promise<string>/u.test(error.message)
  );
});

test("compiler AST optionality changes alter the generated Rust shape", () => {
  const relativePath = "shared/lib/alertSubscriptions.ts";
  const original = fs.readFileSync(path.join(ROOT, relativePath), "utf8");
  const mutated = original.replace(
    "currentTime?: DateTime;",
    "currentTime: DateTime;"
  );
  const inventoryText = inventoryForMutation(
    relativePath,
    "AlertRuleMatchInput",
    mutated
  );
  const generated = generateTemporalContractSource({
    inventoryText,
    sourceTexts: { [relativePath]: mutated },
  });

  assert.match(generated, /pub current_time: LuxonZonedDateTime,/u);
  assert.doesNotMatch(
    generated,
    /pub current_time: Option<LuxonZonedDateTime>,/u
  );
});

test("rejects redirected AlertSubscriptionChannel authority", () => {
  const relativePath = "shared/lib/alertSubscriptions.ts";
  const original = fs.readFileSync(path.join(ROOT, relativePath), "utf8");
  const mutated = original.replace(
    'import type { AlertRule, AlertSubscriptionChannel } from "../contracts/user";',
    'import type { AlertRule, AlertSubscriptionChannel as CanonicalAlertSubscriptionChannel } from "../contracts/user";\ntype AlertSubscriptionChannel = CanonicalAlertSubscriptionChannel;'
  );
  const inventoryText = inventoryForMutations(
    relativePath,
    ["AlertRuleMatchInput", "SailingAlertRuleInput"],
    mutated
  );

  assert.throws(
    () =>
      generateTemporalContractSource({
        inventoryText,
        sourceTexts: { [relativePath]: mutated },
      }),
    (error) =>
      error instanceof TemporalContractGenerationError &&
      /must resolve to shared\/contracts\/user\.ts#AlertSubscriptionChannel/u.test(
        error.message
      )
  );
});

test("rejects local aliases for Luxon DateTime", () => {
  const relativePath = "shared/lib/projectedTiming.ts";
  const original = fs.readFileSync(path.join(ROOT, relativePath), "utf8");
  const mutated = original.replace(
    'import { DateTime } from "luxon";',
    'import { DateTime as CanonicalDateTime } from "luxon";\ntype DateTime = CanonicalDateTime;\nconst DateTime = CanonicalDateTime;'
  );
  const inventoryText = inventoryForMutation(
    relativePath,
    "ProjectedTiming",
    mutated
  );

  assert.throws(
    () =>
      generateTemporalContractSource({
        inventoryText,
        sourceTexts: { [relativePath]: mutated },
      }),
    (error) =>
      error instanceof TemporalContractGenerationError &&
      /must resolve to node_modules\/@types\/luxon\/src\/datetime\.d\.ts#DateTime/u.test(
        error.message
      )
  );
});

test("rejects a local alias for global JavaScript Date", () => {
  const relativePath = "shared/lib/ssrRefreshWindow.ts";
  const original = fs.readFileSync(path.join(ROOT, relativePath), "utf8");
  const mutated = original.replace(
    'import { DateTime } from "luxon";',
    'import { DateTime } from "luxon";\ntype Date = InstanceType<typeof globalThis.Date>;'
  );
  const inventoryText = inventoryForMutation(
    relativePath,
    "SsrRefreshWindow",
    mutated
  );

  assert.throws(
    () =>
      generateTemporalContractSource({
        inventoryText,
        sourceTexts: { [relativePath]: mutated },
      }),
    (error) =>
      error instanceof TemporalContractGenerationError &&
      /Date must resolve to the global JavaScript Date interface/u.test(
        error.message
      )
  );
});

test("rejects semantic mapping policy drift independently of source bytes", () => {
  const inventory = JSON.parse(fs.readFileSync(INVENTORY_PATH, "utf8"));
  const row = inventory.bindings.find(
    (item) => item.id === "shared/lib/ssrRefreshWindow.ts#SsrRefreshWindow"
  );
  assert.ok(row);
  row.review.semanticMappings[0].targetDomain = "OpaqueDate";

  assert.throws(
    () =>
      generateTemporalContractSource({
        inventoryText: JSON.stringify(inventory),
      }),
    (error) =>
      error instanceof TemporalContractGenerationError &&
      /semantic mapping review drifted/u.test(error.message)
  );
});

test("generated temporal types compile strictly without dependencies", () => {
  const scratch = fs.mkdtempSync(
    path.join(os.tmpdir(), "ferry-temporal-contract-")
  );
  const wrapper = path.join(scratch, "lib.rs");
  const artifact = path.join(scratch, "libtemporal.rlib");
  const source = `
mod contract {
    pub mod generated_alert_subscriptions {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum AlertSubscriptionChannel { Delays }
    }
}
include!(${JSON.stringify(OUTPUT_PATH)});
`;
  fs.writeFileSync(wrapper, source);
  try {
    const result = spawnSync(
      "rustc",
      [
        "--crate-type=lib",
        "--edition=2024",
        "-Dwarnings",
        "-o",
        artifact,
        wrapper,
      ],
      { encoding: "utf8" }
    );
    assert.equal(result.status, 0, `${result.stdout}${result.stderr}`);
  } finally {
    fs.rmSync(scratch, { force: true, recursive: true });
  }
});

test("the nonmutating CLI check accepts exact generated bytes", () => {
  const result = spawnSync(
    process.execPath,
    [path.join(ROOT, "rust/tools/generate-temporal-contract.mjs"), "--check"],
    { cwd: ROOT, encoding: "utf8" }
  );

  assert.equal(result.status, 0, `${result.stdout}${result.stderr}`);
  assert.match(result.stdout, /Rust temporal contract is current/u);
});
