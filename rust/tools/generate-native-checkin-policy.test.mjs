import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath, URL } from "node:url";

import { generateNativeCheckinPolicySource } from "./generate-native-checkin-policy.mjs";

const SOURCE = new URL(
  "../../shared/contracts/leaderboards.ts",
  import.meta.url
);
const NATIVE_CONTROLLER = new URL(
  "../../server/controllers/api/leaderboardAutomaticNative.ts",
  import.meta.url
);
const RECEIPTS = new URL(
  "../../server/services/leaderboardAutomaticCandidateReceipts.ts",
  import.meta.url
);
const TERMINAL_PROOF = new URL(
  "../../server/services/leaderboardAutomaticTerminalProof.ts",
  import.meta.url
);
const OUTPUT = new URL(
  "../src/contract/generated_native_checkin_policy.rs",
  import.meta.url
);
const GENERATOR = fileURLToPath(
  new URL("./generate-native-checkin-policy.mjs", import.meta.url)
);
const RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const canonical = fs.readFileSync(SOURCE, "utf8");
const canonicalNativeController = fs.readFileSync(NATIVE_CONTROLLER, "utf8");
const canonicalReceipts = fs.readFileSync(RECEIPTS, "utf8");
const canonicalTerminalProof = fs.readFileSync(TERMINAL_PROOF, "utf8");
const GENERATED_AUTOMATIC_TYPES = [
  "AutomaticCheckinAggregateOutcome",
  "AutomaticCheckinPermissionHealth",
  "AutomaticCheckinMonitorHealth",
  "AutomaticEnrollmentPlatform",
  "AutomaticEnrollmentCapabilityV1",
  "AutomaticEnrollmentBootstrapRequestV1",
  "AutomaticNativeEndpointUrlsV1",
  "AutomaticEnrollmentCredentialV1",
  "AutomaticEnrollmentDeviceV1",
  "AutomaticEnrollmentDevicesV1",
  "AutomaticEnrollmentDisableResultV1",
  "AutomaticEnrollmentDisableRequestV1",
  "AutomaticEnrollmentIdentityRequestV1",
  "AutomaticEnrollmentIdentityBindingV1",
  "AutomaticEnrollmentIdentityCheckV1",
  "AutomaticEnrollmentCleanupStageV1",
  "AutomaticEnrollmentCleanupCheckV1",
  "AutomaticEnrollmentCleanupClearV1",
  "AutomaticEnrollmentHealthUpdateV1",
  "AutomaticEnrollmentHealthResultV1",
  "AutomaticEnrollmentRotationRequestV1",
  "AutomaticNativePolicyStatusV1",
  "AutomaticNativeRevokeResultV1",
  "AutomaticTerminalCheckinCandidateV1",
  "AutomaticVesselCheckinCandidateV1",
  "AutomaticCheckinCandidateV1",
  "AutomaticCheckinResponseV1",
  "AutomaticEnrollmentStatusV1",
  "AutomaticEnrollmentPermissionResultV1",
  "AutomaticEnrollmentSettingsResultV1",
  "AutomaticTerminalRegionV1",
  "AutomaticNativeConfigV1",
];
const GENERATED_FOREGROUND_TYPES = [
  "ForegroundTerminalCheckInRequest",
  "ForegroundTerminalCheckInResult",
  "ForegroundTerminalPresenceResult",
  "LeaderboardCheckInStatus",
  "LeaderboardPreferences",
  "LeaderboardPreferencesUpdate",
  "VesselCheckInRequest",
  "VesselCheckInResult",
];
const SENSITIVE_GENERATED_TYPES = [
  "AutomaticEnrollmentBootstrapRequestV1",
  "AutomaticEnrollmentCredentialV1",
  "AutomaticEnrollmentHealthUpdateV1",
  "AutomaticEnrollmentRotationRequestV1",
];

// generate from one private compiler root without changing repository state
function generateFixture(t, source = canonical, policyOverrides = {}) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-native-checkin-policy-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const sourcePath = path.join(scratch, "leaderboards.ts");
  fs.writeFileSync(sourcePath, source);
  const options = { leaderboardsPath: sourcePath };
  // stage only explicitly mutated policy sources inside the private fixture
  for (const [option, value] of Object.entries(policyOverrides)) {
    const fixturePath = path.join(scratch, `${option}.ts`);
    fs.writeFileSync(fixturePath, value);
    options[`${option}Path`] = fixturePath;
  }
  return generateNativeCheckinPolicySource(options);
}

test("terminal identity projection follows the canonical JSON object keys", (t) => {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-native-terminal-ids-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const source = path.join(scratch, "terminals.json");
  fs.writeFileSync(source, '{"20":{},"1":{},"4":{}}');
  const generated = generateNativeCheckinPolicySource({
    terminalsPath: source,
  });
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_TERMINAL_IDS: \[&str; 3\] = \["1", "4", "20"\];/
  );
  fs.writeFileSync(source, '{"01":{}}');
  assert.throws(
    () => generateNativeCheckinPolicySource({ terminalsPath: source }),
    /invalid canonical terminal identifier/
  );
});

test("canonical policy output is deterministic and current", (t) => {
  const generated = generateFixture(t);
  assert.equal(generated, generateFixture(t));
  assert.equal(generated, fs.readFileSync(OUTPUT, "utf8"));
  assert.match(generated, /AUTOMATIC_CHECKIN_SCHEMA_VERSION: u32 = 1;/);
  assert.match(generated, /AUTOMATIC_CHECKIN_CAPABILITY_VERSION: u32 = 1;/);
  assert.match(generated, /AUTOMATIC_CHECKIN_MAX_BODY_BYTES: usize = 4_096;/);
  assert.match(generated, /AUTOMATIC_CHECKIN_TERMINAL_IDS: \[&str; 19\]/);
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS: u64 = 43_200_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS: u64 = 120_000;/
  );
  assert.match(generated, /AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES: u32 = 24;/);
  assert.match(
    generated,
    /AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS: u64 = 60_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS: u64 = 300_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS: u64 = 300_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS: u32 = 100_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_NATIVE_SCOPES: \[AutomaticCheckinNativeScope; 4\]/
  );
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_OUTCOMES: \[AutomaticCheckinOutcome; 26\]/
  );
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS: \[AutomaticCheckinCredentialExpiryBucket; 5\]/
  );
  assert.match(generated, /"less_than_1_day" => Some\(Self::LessThan1Day\)/);
  assert.match(generated, /Self::PayloadTooLarge => "payload_too_large"/);
  assert.match(
    generated,
    /"unsupported_media_type" => Some\(Self::UnsupportedMediaType\)/
  );
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_AGGREGATE_OUTCOMES: \[AutomaticCheckinAggregateOutcome; 29\]/
  );
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_PERMISSION_HEALTH: \[AutomaticCheckinPermissionHealth; 6\]/
  );
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_MONITOR_HEALTH: \[AutomaticCheckinMonitorHealth; 12\]/
  );
  assert.match(
    generated,
    /pub android_sdk_int: OptionalProperty<NativeContractNumber>/
  );
  assert.match(
    generated,
    /pub revoked_at_ms: NullableValue<NativeContractNumber>/
  );
  assert.match(generated, /pub schema_version: AutomaticCheckinSchemaVersion/);
  assert.match(generated, /pub disabled: CanonicalTrue/);
  assert.match(
    generated,
    /pub enum AutomaticCheckinCandidateV1 \{\n\s{4}Terminal\(AutomaticTerminalCheckinCandidateV1\),\n\s{4}Vessel\(AutomaticVesselCheckinCandidateV1\)/
  );
  assert.match(generated, /pub struct AutomaticNativeConfigV1Detectors/);
  assert.match(generated, /pub struct AutomaticNativeConfigV1Parameters/);
  // require every newly reviewed canonical type to have one generated owner
  for (const name of GENERATED_AUTOMATIC_TYPES) {
    assert.match(generated, new RegExp(`pub (?:enum|struct) ${name}\\b`));
  }
  // require every reviewed foreground contract to have one generated owner
  for (const name of GENERATED_FOREGROUND_TYPES) {
    assert.match(generated, new RegExp(`pub struct ${name}\\b`));
  }
  assert.match(
    generated,
    /pub struct ForegroundTerminalCheckInRequest \{\n\s+pub accuracy_meters: NativeContractNumber,\n\s+pub latitude: NativeContractNumber,\n\s+pub longitude: NativeContractNumber,\n\s+pub observed_at: String,\n\s+pub terminal_id: String,\n\}/
  );
  assert.match(
    generated,
    /pub struct LeaderboardPreferencesUpdate \{\n\s+pub automatic_checkins_enabled: OptionalProperty<bool>,\n\s+pub display_name: OptionalProperty<String>,\n\s+pub notifications_enabled: OptionalProperty<bool>,\n\s+pub opted_out: OptionalProperty<bool>,\n\s+pub supporter_badge_visible: OptionalProperty<bool>,\n\s+pub use_full_name: OptionalProperty<bool>,\n\s+pub verbose_notifications_enabled: OptionalProperty<bool>,\n\s+pub initials: OptionalProperty<String>,\n\}/
  );
  assert.match(
    generated,
    /Self::SailingAlreadyCredited => "SAILING_ALREADY_CREDITED"/
  );
  // keep only credential-bearing structs off the blanket derived debug path
  for (const name of SENSITIVE_GENERATED_TYPES) {
    assert.match(
      generated,
      new RegExp(`#\\[derive\\(Clone, PartialEq\\)\\]\\npub struct ${name}\\b`)
    );
    assert.match(
      generated,
      new RegExp(`impl core::fmt::Debug for ${name} \\{`)
    );
  }
  assert.match(
    generated,
    /#\[derive\(Clone, Debug, PartialEq\)\]\npub struct AutomaticEnrollmentDeviceV1\b/
  );
});

test("generated credential-bearing debug output redacts every raw value", (t) => {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-native-redacted-debug-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  fs.writeFileSync(path.join(scratch, "generated.rs"), generateFixture(t));
  const harness = String.raw`#[allow(dead_code)]
#[path = "generated.rs"]
mod generated;

use generated::*;

fn verify(rendered: String, secret: &str, visible: &str) {
    assert!(!rendered.contains(secret));
    assert!(rendered.contains("<redacted>"));
    assert!(rendered.contains(visible));
}

fn main() {
    let bootstrap = AutomaticEnrollmentBootstrapRequestV1 {
        android_sdk_int: OptionalProperty::Missing,
        capability_version: AutomaticCheckinCapabilityVersion,
        installation_nonce: "bootstrap-secret-sentinel".into(),
        platform: AutomaticEnrollmentPlatform::Android,
        replaces_enrollment_id: OptionalProperty::Value("visible-replacement".into()),
        schema_version: AutomaticCheckinSchemaVersion,
    };
    verify(format!("{bootstrap:?}"), "bootstrap-secret-sentinel", "visible-replacement");

    let credential = AutomaticEnrollmentCredentialV1 {
        bearer_token: "bearer-secret-sentinel".into(),
        enrollment_id: "visible-enrollment".into(),
        expires_at_ms: 1.0,
        rotate_after_ms: 2.0,
        schema_version: AutomaticCheckinSchemaVersion,
        scopes: Vec::new(),
        server_policy_generation: 3.0,
        urls: AutomaticNativeEndpointUrlsV1 {
            candidates: "candidates".into(),
            config: "config".into(),
            enrollment: "enrollment".into(),
            status: "status".into(),
        },
    };
    verify(format!("{credential:?}"), "bearer-secret-sentinel", "visible-enrollment");

    let health = AutomaticEnrollmentHealthUpdateV1 {
        detector_enabled: true,
        health: AutomaticEnrollmentDeviceV1Health::Healthy,
        installation_nonce: "health-secret-sentinel".into(),
        schema_version: AutomaticCheckinSchemaVersion,
    };
    verify(format!("{health:?}"), "health-secret-sentinel", "Healthy");

    let rotation = AutomaticEnrollmentRotationRequestV1 {
        installation_nonce: "rotation-secret-sentinel".into(),
        schema_version: AutomaticCheckinSchemaVersion,
    };
    verify(
        format!("{rotation:?}"),
        "rotation-secret-sentinel",
        "AutomaticCheckinSchemaVersion",
    );
}
`;
  const harnessPath = path.join(scratch, "redacted-debug.rs");
  const binaryPath = path.join(scratch, "redacted-debug");
  fs.writeFileSync(harnessPath, harness);
  const compile = spawnSync(
    RUSTC,
    ["--edition=2024", "-D", "warnings", harnessPath, "-o", binaryPath],
    { encoding: "utf8" }
  );
  assert.equal(compile.status, 0, compile.stderr);
  const execute = spawnSync(binaryPath, [], { encoding: "utf8" });
  assert.equal(execute.status, 0, execute.stderr);
});

test("canonical automatic enrollment fields propagate without losing presence semantics", (t) => {
  const mutated = canonical
    .replace(
      "export interface AutomaticEnrollmentSettingsResultV1 {",
      "export interface AutomaticEnrollmentSettingsResultV1 {\n  reviewNote?: string | null;"
    )
    .replace(
      '  "unsupported_os",\n] as const;',
      '  "unsupported_os",\n  "operator_review",\n] as const;'
    );
  const generated = generateFixture(t, mutated);
  assert.match(
    generated,
    /pub review_note: OptionalProperty<NullableValue<String>>/
  );
  assert.match(generated, /Self::OperatorReview => "operator_review"/);
});

test("automatic export, indexed health, and candidate tag drift fail closed", (t) => {
  const extraExport = `${canonical}\nexport interface AutomaticUnreviewedV1 { value: string; }\n`;
  const indexedDrift = canonical.replace(
    'health: AutomaticEnrollmentDeviceV1["health"];',
    'health: AutomaticEnrollmentDeviceV1["platform"];'
  );
  const candidateTagDrift = canonical.replace(
    'kind: "terminal";',
    'kind: "dock";'
  );
  assert.throws(
    () => generateFixture(t, extraExport),
    /contract export set changed without generator review/
  );
  assert.throws(
    () => generateFixture(t, indexedDrift),
    /unsupported indexed contract type/
  );
  assert.throws(
    () => generateFixture(t, candidateTagDrift),
    /expected exact terminal candidate tag/
  );
});

test("foreground exports and preference partial semantics fail closed", (t) => {
  const hiddenStatus = canonical.replace(
    "export interface LeaderboardCheckInStatus",
    "interface LeaderboardCheckInStatus"
  );
  const detachedPartial = canonical.replace(
    "Partial<LeaderboardPreferences> &",
    "LeaderboardPreferences &"
  );
  const requiredInitials = canonical.replace(
    "  initials?: string;",
    "  initials: string;"
  );
  assert.throws(
    () => generateFixture(t, hiddenStatus),
    /LeaderboardCheckInStatus: expected one local exported interface or type alias/
  );
  assert.throws(
    () => generateFixture(t, detachedPartial),
    /expected built-in Partial<LeaderboardPreferences> intersection/
  );
  assert.throws(
    () => generateFixture(t, requiredInitials),
    /expected distinct optional update fields/
  );
});

test("credential expiry buckets come only from the indexed canonical tuple", (t) => {
  const extra = canonical.replace(
    '  "seven_days_or_more",',
    '  "seven_days_or_more",\n  "review_required",'
  );
  const detached = canonical.replace(
    "(typeof AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS)[number]",
    '"expired" | "less_than_1_day" | "less_than_7_days" | "seven_days_or_more" | "unavailable"'
  );
  assert.match(
    generateFixture(t, extra),
    /Self::ReviewRequired => "review_required"/
  );
  assert.throws(
    () => generateFixture(t, detached),
    /expected exact \(typeof AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS\)\[number\] alias/
  );
});

test("new automatic tuple aliases remain compiler-bound indexed types", (t) => {
  const detachedPermission = canonical.replace(
    "(typeof AUTOMATIC_CHECKIN_PERMISSION_HEALTH)[number]",
    '"authorized" | "denied" | "limited_accuracy" | "not_determined" | "restricted" | "unsupported_os"'
  );
  const detachedAggregate = canonical.replace(
    "...AUTOMATIC_CHECKIN_OUTCOMES,",
    '"authentication_failed",'
  );
  assert.throws(
    () => generateFixture(t, detachedPermission),
    /expected exact \(typeof AUTOMATIC_CHECKIN_PERMISSION_HEALTH\)\[number\] alias/
  );
  assert.throws(
    () => generateFixture(t, detachedAggregate),
    /expected AUTOMATIC_CHECKIN_OUTCOMES spread/
  );
});

test("numeric policy mutations propagate without evaluating source", (t) => {
  const mutated = canonical
    .replace(
      "AUTOMATIC_CHECKIN_SCHEMA_VERSION = 1",
      "AUTOMATIC_CHECKIN_SCHEMA_VERSION = 2"
    )
    .replace(
      "AUTOMATIC_CHECKIN_CAPABILITY_VERSION = 1",
      "AUTOMATIC_CHECKIN_CAPABILITY_VERSION = 3"
    )
    .replace(
      "AUTOMATIC_CHECKIN_MAX_BODY_BYTES = 4096",
      "AUTOMATIC_CHECKIN_MAX_BODY_BYTES = 8192"
    )
    .replace(
      "AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS = 12 * 60 * 60 * 1000",
      "AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS = 13 * 60 * 60 * 1000"
    );
  const generated = generateFixture(t, mutated);
  assert.match(generated, /AUTOMATIC_CHECKIN_SCHEMA_VERSION: u32 = 2;/);
  assert.match(generated, /AUTOMATIC_CHECKIN_CAPABILITY_VERSION: u32 = 3;/);
  assert.match(generated, /AUTOMATIC_CHECKIN_MAX_BODY_BYTES: usize = 8_192;/);
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS: u64 = 46_800_000;/
  );
  assert.notEqual(generated, fs.readFileSync(OUTPUT, "utf8"));
});

test("service policy constants come from unique top-level numeric AST declarations", (t) => {
  const nativeController = canonicalNativeController
    .replace(
      "AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS = 2 * 60_000",
      "AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS = 3 * 60_000"
    )
    .replace(
      "AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES = 24",
      "AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES = 48"
    );
  const receipts = canonicalReceipts
    .replace(
      "AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS = 60_000",
      "AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS = 90_000"
    )
    .replace(
      "AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS = 5 * 60_000",
      "AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS = 6 * 60_000"
    )
    .replace(
      "AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS = 5 * 60_000",
      "AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS = 7 * 60_000"
    );
  const terminalProof = canonicalTerminalProof.replace(
    "AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS = 100_000",
    "AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS = 125_000"
  );
  const generated = generateFixture(t, canonical, {
    nativeController,
    receipts,
    terminalProof,
  });
  assert.match(
    generated,
    /AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS: u64 = 180_000;/
  );
  assert.match(generated, /AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES: u32 = 48;/);
  assert.match(
    generated,
    /AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS: u64 = 90_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_RECEIPT_PROVISIONAL_TRANSPORT_MS: u64 = 360_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_RECEIPT_PROVISIONAL_CLOCK_MS: u64 = 420_000;/
  );
  assert.match(
    generated,
    /AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS: u32 = 125_000;/
  );
  assert.notEqual(generated, fs.readFileSync(OUTPUT, "utf8"));
});

test("service policy duplicates, mutable declarations, ranges, and expressions fail closed", (t) => {
  const duplicate = canonicalNativeController.replace(
    "const AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES = 24;",
    "const AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES = 24;\nconst AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES = 25;"
  );
  const mutable = canonicalReceipts.replace(
    "export const AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS = 60_000;",
    "export let AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS = 60_000;"
  );
  const oversized = canonicalTerminalProof.replace(
    "AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS = 100_000",
    "AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS = 4_294_967_296"
  );
  const executable = canonicalNativeController.replace(
    "AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS = 2 * 60_000",
    "AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS = Math.max(120_000, 1)"
  );
  assert.throws(
    () => generateFixture(t, canonical, { nativeController: duplicate }),
    /expected one top-level numeric const declaration/
  );
  assert.throws(
    () => generateFixture(t, canonical, { receipts: mutable }),
    /expected one top-level numeric const declaration/
  );
  assert.throws(
    () => generateFixture(t, canonical, { terminalProof: oversized }),
    /outside the selected Rust range/
  );
  assert.throws(
    () => generateFixture(t, canonical, { nativeController: executable }),
    /unsupported integer expression/
  );
});

test("scope and outcome mutations change exact Rust cases", (t) => {
  const mutated = canonical
    .replace(
      '  "automatic-checkins:enrollment:revoke",',
      '  "automatic-checkins:enrollment:revoke",\n  "automatic-checkins:telemetry:read",'
    )
    .replace(
      '  "vessel_not_found",',
      '  "vessel_not_found",\n  "review_required",'
    );
  const generated = generateFixture(t, mutated);
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_NATIVE_SCOPES: \[AutomaticCheckinNativeScope; 5\]/
  );
  assert.match(generated, /TelemetryRead,/);
  assert.match(
    generated,
    /AUTOMATIC_CHECKIN_OUTCOMES: \[AutomaticCheckinOutcome; 27\]/
  );
  assert.match(generated, /ReviewRequired,/);
  assert.match(generated, /Self::ReviewRequired => "review_required"/);
});

test("tuple widening, alias drift, duplicates, and executable expressions fail closed", (t) => {
  const widenedScopes = canonical.replace(
    '  "automatic-checkins:enrollment:revoke",\n] as const;',
    '  "automatic-checkins:enrollment:revoke",\n];'
  );
  const copiedAlias = canonical.replace(
    "(typeof AUTOMATIC_CHECKIN_NATIVE_SCOPES)[number]",
    '"automatic-checkins:config:read" | "automatic-checkins:status:read" | "automatic-checkins:candidates:write" | "automatic-checkins:enrollment:revoke"'
  );
  const duplicateOutcome = canonical.replace(
    '  "authentication_failed",',
    '  "authentication_failed",\n  "authentication_failed",'
  );
  const executableBodyCap = canonical.replace(
    "AUTOMATIC_CHECKIN_MAX_BODY_BYTES = 4096",
    "AUTOMATIC_CHECKIN_MAX_BODY_BYTES = Math.pow(2, 12)"
  );
  assert.throws(
    () => generateFixture(t, widenedScopes),
    /expected compiler readonly tuple type/
  );
  assert.throws(
    () => generateFixture(t, copiedAlias),
    /expected exact \(typeof AUTOMATIC_CHECKIN_NATIVE_SCOPES\)\[number\] alias/
  );
  assert.throws(
    () => generateFixture(t, duplicateOutcome),
    /duplicate string literal/
  );
  assert.throws(
    () => generateFixture(t, executableBodyCap),
    /unsupported integer expression/
  );
});

test("compiler errors and missing reviewed exports stop generation", (t) => {
  const invalid = canonical.replace(
    'export type AutomaticEnrollmentPlatform = "android" | "ios";',
    "export type AutomaticEnrollmentPlatform = MissingPlatform;"
  );
  const missing = canonical.replace(
    "export const AUTOMATIC_CHECKIN_OUTCOMES",
    "const AUTOMATIC_CHECKIN_OUTCOMES"
  );
  assert.throws(
    () => generateFixture(t, invalid),
    /typescript compiler rejected native check-in policy/
  );
  assert.throws(
    () => generateFixture(t, missing),
    /AUTOMATIC_CHECKIN_OUTCOMES: expected one local exported constant/
  );
});

test("stored output passes CLI drift check and pinned isolated Rust compilation", (t) => {
  const check = spawnSync(process.execPath, [GENERATOR, "--check"], {
    cwd: fileURLToPath(new URL("../..", import.meta.url)),
    encoding: "utf8",
  });
  assert.equal(check.status, 0, check.stderr);
  assert.match(check.stdout, /Rust native check-in policy is current/);

  const scratch = fs.mkdtempSync("/dev/shm/ferry-native-checkin-compile-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const metadata = path.join(scratch, "native-checkin-policy.rmeta");
  const compile = spawnSync(
    "/usr/bin/unshare",
    [
      "--user",
      "--map-current-user",
      "--net",
      "--pid",
      "--fork",
      RUSTC,
      "--crate-name",
      "generated_native_checkin_policy",
      "--crate-type",
      "lib",
      "--edition=2024",
      "-D",
      "warnings",
      "--emit=metadata",
      fileURLToPath(OUTPUT),
      "-o",
      metadata,
    ],
    {
      cwd: fileURLToPath(new URL("../..", import.meta.url)),
      encoding: "utf8",
      env: {
        LC_ALL: "C",
        PATH: "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin:/usr/bin:/bin",
      },
    }
  );
  assert.equal(compile.status, 0, compile.stderr);
  assert.ok(fs.statSync(metadata).size > 0);
});
