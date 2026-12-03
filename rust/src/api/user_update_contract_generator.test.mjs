import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateUserUpdateContractSource } from "./user_update_contract_generator.mjs";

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
  json = JSON_SOURCE,
  supporter = SUPPORTER_SOURCE,
  user = USER_SOURCE,
} = {}) {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-user-update-"));
  fixtureRoots.push(root);
  const directory = path.join(root, "shared/contracts");
  fs.mkdirSync(directory, { recursive: true });
  const jsonPath = path.join(directory, "json.ts");
  const supporterPath = path.join(directory, "supporter.ts");
  const userPath = path.join(directory, "user.ts");
  fs.writeFileSync(jsonPath, json);
  fs.writeFileSync(supporterPath, supporter);
  fs.writeFileSync(userPath, user);
  return { jsonPath, supporterPath, userPath };
}

// remove only bounded compiler fixtures
test.after(() => {
  // clean every owned temporary root
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove source locations never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateUserUpdateContractSource(writeFixture()),
    generateUserUpdateContractSource(writeFixture())
  );
});

// preserve the complete update request and response graph
test("generation preserves user update types", () => {
  const generated = generateUserUpdateContractSource(writeFixture());
  assert.match(generated, /pub struct UserUpdatePayload \{/);
  assert.match(generated, /pub app_metadata: Option<AppMetadata>,/);
  assert.match(generated, /pub favorite_route_ids: Option<Vec<String>>,/);
  assert.match(generated, /pub struct CurrentUser \{/);
  assert.match(
    generated,
    /pub type AlertSubscriptions = Vec<\(String, Vec<AlertSubscriptionChannel>\)>;/
  );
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
  assert.doesNotMatch(generated, /pub enum JsonValue \{/);
});

// reject a new update field instead of silently discarding it
test("generation rejects widened update payloads", () => {
  const user = USER_SOURCE.replace(
    "export interface UserUpdatePayload {\n  app_metadata?: AppMetadata;\n  favoriteRouteIds?: string[];\n}",
    "export interface UserUpdatePayload {\n  app_metadata?: AppMetadata;\n  favoriteRouteIds?: string[];\n  privileged?: boolean;\n}"
  );
  assert.throws(
    () => generateUserUpdateContractSource(writeFixture({ user })),
    /UserUpdatePayload: expected fields/
  );
});

// reject request optionality drift
test("generation rejects required update metadata", () => {
  const user = USER_SOURCE.replace(
    "  app_metadata?: AppMetadata;\n  favoriteRouteIds?: string[];\n}",
    "  app_metadata: AppMetadata;\n  favoriteRouteIds?: string[];\n}"
  );
  assert.throws(
    () => generateUserUpdateContractSource(writeFixture({ user })),
    /UserUpdatePayload.app_metadata: expected optional AppMetadata/
  );
});

// retain fail-closed response graph validation from the reused generator
test("generation rejects response graph drift", () => {
  const user = USER_SOURCE.replace(
    '  | "wait-times";',
    '  | "wait-times"\n  | "private-debug";'
  );
  assert.throws(
    () => generateUserUpdateContractSource(writeFixture({ user })),
    /AlertSubscriptionChannel: expected/
  );
});

// retain source provenance independently of the reachable schema
test("source provenance changes independently of schema", () => {
  const original = generateUserUpdateContractSource(writeFixture());
  const mutated = generateUserUpdateContractSource(
    writeFixture({ user: `${USER_SOURCE}\n// provenance mutation\n` })
  );
  assert.notEqual(mutated, original);
  assert.match(mutated, /USER_UPDATE_SOURCE_SHA256/);
});
