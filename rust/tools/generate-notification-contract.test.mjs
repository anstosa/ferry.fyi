import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  generateNotificationContract,
  NOTIFICATION_DATA_NAMES
} from "./generate-notification-contract.mjs";

const source = fs.readFileSync(
  new URL("../../shared/contracts/notifications.ts", import.meta.url),
  "utf8"
);
const generatedPath = new URL(
  "../src/contract/generated_notifications.rs",
  import.meta.url
);

// preserve checked-in types and exact source binding count
test("generates each notification data binding deterministically", () => {
  const output = generateNotificationContract(source);
  assert.equal(output, fs.readFileSync(generatedPath, "utf8"));
  const names = [
    ...output.matchAll(
      /^\/\/ Source binding: shared\/contracts\/notifications\.ts#(\w+)$/gmu
    )
  ]
    .map((match) => match[1])
    .sort();
  assert.deepEqual(names, [...NOTIFICATION_DATA_NAMES].sort());
  assert.equal(names.length, 29);
});

// reflect edits to numeric values, object keys, and type optionality
test("derives limits, field names, variants and requiredness from TypeScript", () => {
  const mutation = source
    .replace("24 * 60 * 60 * 1000", "12 * 60 * 60 * 1000")
    .replace(
      'account: "/api/notifications/account"',
      'devices: "/api/notifications/devices"'
    )
    .replace(
      '= "web" | "android" | "ios"',
      '= "web" | "android" | "ios" | "other"'
    )
    .replace("expectedTokenRevision?: number", "expectedTokenRevision: number")
    .replace("tripId: string", "crossingId: string")
    .replace('status: "pending"', 'status: "waiting"');
  const output = generateNotificationContract(mutation);
  assert.match(output, /NOTIFICATION_ANONYMOUS_IDLE_MS: u64 = 43200000;/u);
  assert.match(output, /NOTIFICATION_ACCOUNT_IDLE_MS: u64 = 3888000000;/u);
  assert.match(output, /devices: "\/api\/notifications\/devices"/u);
  assert.match(output, /"other" => Some\(Self::Other\)/u);
  assert.doesNotMatch(output, /expected_token_revision: Option<i32>/u);
  assert.match(output, /crossing_id: String/u);
  assert.match(output, /Waiting \{ attempt_id: String \}/u);
  assert.match(output, /Self::Waiting \{ \.\. \} => "waiting"/u);
});

// reject executable code and unsupported response algebra
test("rejects unsupported or drifted schema shapes", () => {
  assert.throws(
    () =>
      generateNotificationContract(source + "\nexport const unexpected = 7"),
    /exports/u
  );
  assert.throws(
    () =>
      generateNotificationContract(
        source.replace("target: string;", "target: Record<string, string>;")
      ),
    /literal type/u
  );
  assert.throws(
    () =>
      generateNotificationContract(
        source.replace('status: "pending"', 'phase: "pending"')
      ),
    /response discriminator/u
  );
  assert.throws(
    () => generateNotificationContract(source.replace("8192", "Math.random()")),
    /unsupported notification constant/u
  );
});

// check that rust can instantiate the generated wire types
test("compiles and executes the generated Rust data without dependencies", (context) => {
  const scratch = fs.mkdtempSync(
    path.join(os.tmpdir(), "ferry-notification-contract-")
  );
  context.after(() => fs.rmSync(scratch, { force: true, recursive: true }));
  const sourceFile = path.join(scratch, "contract.rs");
  fs.writeFileSync(
    sourceFile,
    `
#[path = ${JSON.stringify(fileURLToPath(generatedPath))}]
pub mod generated;
use generated::*;

#[test]
fn uses_closed_wire_shapes() {
    let request = NotificationChallengeRequest {
        attempt_id: "fixture".to_owned(),
        expected_installation_id: None,
        expected_token_revision: None,
        platform: NotificationPlatform::Ios,
        target: "fixture-target".to_owned()
    };
    assert_eq!(request.platform.as_str(), "ios");
    assert_eq!(NotificationPlatform::parse("other"), None);
    assert_eq!(NotificationRequestError::InvalidRequest.as_str(), "invalid_request");
    assert_eq!(NotificationTripResponseStatus::Active.as_str(), "active");
    assert_eq!(NOTIFICATION_PATHS.account, "/api/notifications/account");
    assert_eq!(NOTIFICATION_ACCOUNT_IDLE_MS, 90 * NOTIFICATION_ANONYMOUS_IDLE_MS);
    assert_eq!(NOTIFICATION_MAX_BODY_BYTES, 8192);
    let response = NotificationChallengeResponse::Pending { attempt_id: request.attempt_id };
    assert_eq!(response.status(), "pending");
    assert_eq!(NotificationInstallationResponse::Unregistered.status(), "unregistered");
    assert!(matches!(response, NotificationChallengeResponse::Pending { .. }));
    let renewal = NotificationRefreshRequest {
        expected_installation_id: "generation".to_owned(),
        expected_token_revision: 1,
        target: "fixture-target".to_owned()
    };
    assert_eq!(renewal.expected_installation_id, "generation");
    let trip = NotificationTripRequest {
        expected_installation_id: renewal.expected_installation_id,
        arrival_terminal_id: "5".to_owned(),
        departure_terminal_id: "14".to_owned(),
        vessel_id: "7".to_owned(),
        departed_at: 1
    };
    assert_eq!(trip.expected_installation_id, "generation");
    let failure = NotificationProofFailureResponse {
        error: NotificationProofFailureResponseError::Paused,
        proof_disposition: NotificationProofFailureResponseProofDisposition::NotSubmitted,
        retry_at_ms: 1000
    };
    assert_eq!(failure.error.as_str(), "paused");
    assert_eq!(failure.proof_disposition.as_str(), "not-submitted");
}
`
  );
  const binary = path.join(scratch, "contract");
  const build = spawnSync(
    "rustc",
    ["--edition", "2024", "--test", "-D", "warnings", "-o", binary, sourceFile],
    { encoding: "utf8", timeout: 15_000 }
  );
  assert.equal(build.status, 0, build.stderr);
  const run = spawnSync(binary, [], { encoding: "utf8", timeout: 5_000 });
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /1 passed; 0 failed/u);
});
