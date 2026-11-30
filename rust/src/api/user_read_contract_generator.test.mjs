import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateUserReadContractSource } from "./user_read_contract_generator.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const USER_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/user.ts"),
  "utf8"
);
const SUPPORTER_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/supporter.ts"),
  "utf8"
);
const JSON_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/json.ts"),
  "utf8"
);
const fixtureRoots = [];

// write one bounded canonical graph in private memory
function writeFixture({
  foreign,
  json = JSON_SOURCE,
  supporter = SUPPORTER_SOURCE,
  user = USER_SOURCE,
} = {}) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-user-read-"));
  fixtureRoots.push(root);
  const directory = path.join(root, "shared/contracts");
  fs.mkdirSync(directory, { recursive: true });
  const jsonPath = path.join(directory, "json.ts");
  const supporterPath = path.join(directory, "supporter.ts");
  const userPath = path.join(directory, "user.ts");
  fs.writeFileSync(jsonPath, json);
  fs.writeFileSync(supporterPath, supporter);
  fs.writeFileSync(userPath, user);
  // allow same-spelled imported types to test compiler provenance
  if (foreign) fs.writeFileSync(path.join(directory, "foreign.ts"), foreign);
  return { jsonPath, supporterPath, userPath };
}

// remove only bounded compiler fixtures
test.after(() => {
  // clean every owned temporary root
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove source locations never enter output
test("generation is path independent", () => {
  assert.equal(
    generateUserReadContractSource(writeFixture()),
    generateUserReadContractSource(writeFixture())
  );
});

// preserve the complete route-reachable user graph
test("generation preserves current user types", () => {
  const generated = generateUserReadContractSource(writeFixture());
  assert.match(generated, /pub struct CurrentUser \{/);
  assert.match(generated, /pub struct AppMetadata \{/);
  assert.match(
    generated,
    /pub use crate::contract::generated_alert_subscriptions::AlertSubscriptionChannel;/
  );
  assert.match(
    generated,
    /pub use crate::contract::generated_seo::\{JsonObject, JsonValue\};/
  );
  assert.match(
    generated,
    /pub use crate::contract::generated_supporter::\{SupporterLifecycleState, SupporterSummary\};/
  );
  assert.doesNotMatch(generated, /pub struct SupporterSummary \{/);
  assert.doesNotMatch(generated, /pub enum AlertSubscriptionChannel \{/);
  assert.doesNotMatch(generated, /pub enum JsonValue \{/);
  assert.match(generated, /pub user_metadata: Option<JsonObject>,/);
});

// reject new account fields instead of silently omitting them
test("generation rejects widened current users", () => {
  const user = USER_SOURCE.replace(
    "  user_metadata?: UserMetadata;",
    "  user_metadata?: UserMetadata;\n  rawIdentity?: string;"
  );
  assert.throws(
    () => generateUserReadContractSource(writeFixture({ user })),
    /CurrentUser: expected fields/
  );
});

// reject supporter privacy and availability drift
test("generation rejects supporter optionality drift", () => {
  const supporter = SUPPORTER_SOURCE.replace(
    "  adsEnabled: boolean;",
    "  adsEnabled?: boolean;"
  );
  assert.throws(
    () => generateUserReadContractSource(writeFixture({ supporter })),
    /SupporterSummary\.adsEnabled: expected required boolean/
  );
});

// reject new unhandled alert channel literals
test("generation rejects alert channel drift", () => {
  const user = USER_SOURCE.replace(
    '  | "wait-times";',
    '  | "wait-times"\n  | "private-debug";'
  );
  assert.throws(
    () => generateUserReadContractSource(writeFixture({ user })),
    /AlertSubscriptionChannel: expected/
  );
});

// retain source provenance independently of schema
test("source provenance changes independently of schema", () => {
  const original = generateUserReadContractSource(writeFixture());
  const mutated = generateUserReadContractSource(
    writeFixture({ user: `${USER_SOURCE}\n// provenance mutation\n` })
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /USER_READ_SOURCE_SHA256/);
});

test("generation rejects type-correct drift in the recursive JSON schema", () => {
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          json: JSON_SOURCE.replace(
            "number | string",
            "number | string | bigint"
          ),
        })
      ),
    /JsonScalar: expected boolean, null, number and string/
  );
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          json: JSON_SOURCE.replace("JsonValue[]", "JsonScalar[]"),
        })
      ),
    /JsonValue: expected JsonScalar, JsonValue\[\] and JsonObject/
  );
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          json: JSON_SOURCE.replace(
            "[key: string]: JsonValue;",
            "[key: string]: JsonScalar;"
          ),
        })
      ),
    /JsonObject: expected one string index to JsonValue/
  );
});

test("generation rejects a changed string map and metadata alias", () => {
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          user: USER_SOURCE.replace("[key: string]:", "[key: number]:"),
        })
      ),
    /CurrentUser: expected a single string index signature/
  );
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          user: USER_SOURCE.replace(
            "UserMetadata = JsonObject",
            "UserMetadata = string"
          ),
        })
      ),
    /UserMetadata: expected canonical JsonObject/
  );
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          user: `type Record<K, V> = { [key: string]: V };\n${USER_SOURCE}`,
        })
      ),
    /AlertSubscriptions: expected built-in Record/
  );
});

test("generation rejects a structurally equivalent foreign alias and inherited fields", () => {
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          foreign: JSON_SOURCE,
          user: USER_SOURCE.replace('from "./json"', 'from "./foreign"'),
        })
      ),
    /UserMetadata: expected canonical JsonObject/
  );
  assert.throws(
    () =>
      generateUserReadContractSource(
        writeFixture({
          user: USER_SOURCE.replace(
            "interface AlertRule {",
            "interface AlertRule extends PrivateRule {"
          ).concat("\ninterface PrivateRule { internal: string; }"),
        })
      ),
    /AlertRule: unexpected heritage or generics/
  );
});

test("public Rust generation rejects non-exported TS declarations", () => {
  // test public aliases and objects that still type-check inside their module
  for (const [kind, name] of [
    ["interface", "CurrentUser"],
    ["interface", "AppMetadata"],
    ["type", "AlertSubscriptions"],
    ["type", "UserMetadata"],
  ]) {
    const user = USER_SOURCE.replace(
      `export ${kind} ${name}`,
      `${kind} ${name}`
    );
    assert.throws(
      () => generateUserReadContractSource(writeFixture({ user })),
      new RegExp(`${name}: canonical declaration must remain exported`)
    );
  }
});
