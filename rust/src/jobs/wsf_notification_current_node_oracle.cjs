"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");
const NOW = 1_795_550_400_000;
const EXPIRES = new Date(NOW + 300_000);
const DATA = {
  body: "Fixture sailing update.",
  date: "1795550400",
  terminalId: "16",
  title: "Fixture title",
  url: "/fixture/alerts"
};
const PROJECT = "fixture-project";
Settings.now = () => NOW;
Settings.defaultZone = "UTC";

// keep persistence and fanout within a fixed eligibility window
class FixtureDate extends Date {
  // reproduce Date construction with a default instant
  constructor(value = NOW) {
    super(value);
  }
}

// parse actual source without running its imports
function source(file) {
  const filename = path.join(ROOT, file);
  return ts.createSourceFile(
    filename,
    readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// retain source bodies and replace only their module wiring
function declarations(file, name) {
  const parsed = source(file);
  const statements = parsed.statements.filter(
    (part) => !ts.isImportDeclaration(part)
  );
  const selected = name
    ? statements.filter(
        (part) =>
          ts.isVariableStatement(part) &&
          part.declarationList.declarations.some(
            (item) => item.name.getText(parsed) === name
          )
      )
    : statements;
  // require each explicitly selected owner
  if (name) assert.equal(selected.length, 1, name);
  return selected.map((part) => part.getText(parsed).replace(/^export\s+/, ""));
}

// compile checked source against explicit synthetic effect bindings
function compile(statements, result, bindings = {}) {
  const built = ts.transpileModule(
    [...statements, `return ${result};`].join("\n"),
    {
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        useDefineForClassFields: false
      },
      reportDiagnostics: true
    }
  );
  assert.deepEqual(built.diagnostics, []);
  return compileFunction(
    built.outputText,
    Object.keys(bindings)
  )(...Object.values(bindings));
}

// compose the current matcher and recipient stream with separate stores
function recipientSource(settings, destinations) {
  const gt = Symbol("gt");
  const transaction = {};
  return compile(
    [
      ...declarations("shared/lib/objects.ts", "isObject"),
      ...declarations("shared/lib/alertSubscriptions.ts"),
      ...declarations("server/lib/alertMetadata.ts"),
      ...declarations(
        "server/services/notifications/followRules.ts",
        "exactLifecycleFollow"
      ),
      ...declarations(
        "server/services/notifications/installations.ts",
        "notificationDigest"
      ),
      ...declarations(
        "server/services/notifications/installations.ts",
        "notificationProject"
      ),
      ...declarations(
        "server/services/notifications/installations.ts",
        "readyAccountInstallationWhere"
      ),
      ...declarations("server/services/notifications/recipients.ts"),
      ...declarations("server/lib/pushSubscriptions.ts"),
      ...declarations("server/lib/pushMessage.ts")
    ],
    "{ getSubscribedTerminalPushMessages, createPushMessage }",
    {
      Date: FixtureDate,
      DateTime,
      createHash,
      Op: { gt },
      wsfCore: JSON.parse(
        readFileSync(path.join(ROOT, "shared/data/wsf-core.json"), "utf8")
      ),
      process: {
        env: {
          BASE_URL: "https://fixture.invalid",
          FIREBASE_PROJECT_ID: PROJECT
        }
      },
      db: { transaction: (callback) => callback(transaction) },
      // bind follow revisions to the same synthetic transaction
      lockSubjectAuthorization(subject, active) {
        assert.equal(active, transaction);
        assert.ok(settings.some((row) => row.subject === subject));
      },
      UserSettings: {
        // supply settings separately from destinations
        async findAll({ limit, order, where }) {
          assert.deepEqual(order, [["subject", "ASC"]]);
          assert.equal(limit, 32);
          assert.deepEqual(where, {});
          return settings;
        },
        // return current settings under the subject lock
        async findByPk(subject, { transaction: active }) {
          assert.equal(active, transaction);
          return settings.find((row) => row.subject === subject);
        }
      },
      NotificationFollowRuleRevision: {
        // return an already persisted exact instance
        async findOne({ transaction: active, where }) {
          assert.equal(active, transaction);
          assert.equal(
            where.ruleIdDigest,
            createHash("sha256").update("ride").digest("hex")
          );
          return { id: `revision:${where.subject}` };
        }
      },
      NotificationInstallation: {
        // apply the actual eligibility selectors to independent fixture devices
        async findAll({ attributes, order, where }) {
          assert.deepEqual(attributes, [
            "id",
            "tokenRevision",
            "bindingRevision"
          ]);
          assert.deepEqual(order, [["id", "ASC"]]);
          assert.equal(where.expiresAt[gt].getTime(), NOW);
          assert.equal(where.providerProject, PROJECT);
          assert.equal(where.targetKind, "fcm-token");
          assert.equal(where.targetRejectedAt, null);
          return destinations
            .filter(
              (row) =>
                row.subject === where.subject &&
                row.providerProject === where.providerProject &&
                row.targetKind === where.targetKind &&
                row.expiresAt > where.expiresAt[gt] &&
                row.targetRejectedAt === where.targetRejectedAt
            )
            .sort((a, b) => a.id.localeCompare(b.id));
        }
      }
    }
  );
}

// consume actual async work across verified, reversed, and legacy-only inputs
async function recipientObservation() {
  const rule = {
    id: "ride",
    channels: ["delays"],
    routeKey: "21:16",
    date: "2026-11-24",
    daysOfWeek: [2],
    startTime: "13:00",
    endTime: "13:00",
    terminalIds: ["16"]
  };
  const settings = [
    { subject: "fixture-1", appMetadata: { alertRules: [rule] } },
    {
      subject: "fixture-3",
      appMetadata: { alertRules: [{ ...rule, enabled: false }] }
    }
  ];
  const device = {
    subject: "fixture-1",
    providerProject: PROJECT,
    targetKind: "fcm-token",
    targetRejectedAt: null,
    expiresAt: EXPIRES,
    tokenRevision: 2,
    bindingRevision: 3
  };
  const destinations = [
    { ...device, id: "fixture-device-2" },
    { ...device, id: "fixture-device" },
    { ...device, id: "expired-device", expiresAt: new Date(NOW) },
    { ...device, id: "rejected-device", targetRejectedAt: new Date(NOW) },
    { ...device, id: "other-project", providerProject: "other-project" },
    { ...device, id: "capability-only", targetKind: "none" },
    { ...device, id: "disabled-device", subject: "fixture-3" }
  ];
  const actual = recipientSource(settings, destinations);
  const query = {
    data: DATA,
    expiresAt: EXPIRES,
    channel: "sailing-updates",
    currentTime: DateTime.fromMillis(NOW),
    departureTerminalId: "16",
    departureTimes: [NOW / 1000 + 3600],
    terminalIds: ["16", "21"],
    oneTimeOnly: true
  };
  const rows = [];
  // verify exact revision custody and the absence of a provider destination
  for await (const work of actual.getSubscribedTerminalPushMessages(query)) {
    assert.equal(work.kind, "account");
    assert.equal(work.scope.kind, "follow");
    assert.deepEqual(work.scope.revisions, ["revision:fixture-1"]);
    assert.deepEqual(work.expiresAt, EXPIRES);
    assert.deepEqual(work.data, DATA);
    assert.ok(!Object.hasOwn(work, "token") && !Object.hasOwn(work, "target"));
    const message = actual.createPushMessage(
      work.data,
      "synthetic-target",
      300,
      work.expiresAt
    );
    rows.push([
      work.subject,
      work.installationId,
      String(work.tokenRevision),
      String(work.bindingRevision),
      message.data.body,
      message.data.date,
      message.data.terminalId,
      message.data.title,
      message.data.url,
      message.notification.title,
      message.notification.body,
      String(message.android.priority === "high"),
      message.webpush.fcm_options.link
    ]);
  }
  assert.deepEqual(
    rows.map((row) => row[1]),
    ["fixture-device", "fixture-device-2"]
  );
  const reverse = await Array.fromAsync(
    actual.getSubscribedTerminalPushMessages({
      ...query,
      departureTerminalId: "21"
    })
  );
  assert.deepEqual(reverse, []);
  const legacy = recipientSource(
    [
      {
        subject: "fixture-1",
        appMetadata: { alertRules: [rule], fcmToken: "legacy-only" }
      }
    ],
    []
  );
  const legacyWork = await Array.fromAsync(
    legacy.getSubscribedTerminalPushMessages(query)
  );
  assert.deepEqual(legacyWork, []);
  const { url: _url, ...withoutUrl } = DATA;
  return [
    ["verified-recipients", rows],
    ["reverse-direction", reverse.length],
    ["legacy-only-settings", legacyWork.length],
    [
      "provider-payloads",
      [DATA, withoutUrl].map((data) =>
        actual.createPushMessage(data, "synthetic-target", 300, EXPIRES)
      )
    ]
  ];
}

// observe current short refresh under success, rejection, and manual modes
async function shortObservation() {
  const runs = [];
  // capture belongs only to a notifying launch
  for (const mode of ["success", "capture-error", "manual"]) {
    const effects = [];
    const run = compile(
      declarations("server/lib/wsf/index.ts", "runShortRefresh"),
      "runShortRefresh",
      {
        updateVesselStatus: async () => effects.push("vessel"),
        // keep the estimate owner on the empty-capacity fixture
        async updateCapacity() {
          effects.push("capacity");
          return [];
        },
        // an empty estimate input starts no physical work
        refreshEstimatesBestEffort: (schedules) =>
          assert.deepEqual(schedules, []),
        // preserve the capture ownership handoff and its returned failure
        async captureNotificationSource(capture) {
          assert.equal(capture, effects);
          effects.push("capture");
          // preserve finally effects after capture rejection
          if (mode === "capture-error")
            throw new Error("fixture capture failure");
        },
        refreshTideForecastsBestEffort: () => effects.push("tide"),
        refreshWeatherForecastsBestEffort: () => effects.push("weather")
      }
    );
    // distinguish capture rejection from asking for no capture
    if (mode === "capture-error")
      await assert.rejects(
        run({ notifications: effects }),
        /fixture capture failure/
      );
    else await run(mode === "manual" ? {} : { notifications: effects });
    runs.push(effects);
  }
  return ["short-refresh-order", runs];
}

// run the current bulletin guard and projection against known source rows
function bulletinObservation() {
  const parsed = source("server/models/Bulletin.ts");
  const model = parsed.statements.find(
    (part) => ts.isClassDeclaration(part) && part.name.text === "Bulletin"
  );
  const method = model.members.find(
    (part) =>
      ts.isMethodDeclaration(part) &&
      part.name.getText(parsed) === "notificationCandidate"
  );
  const actual = compile(
    [
      ...declarations("shared/contracts/bulletins.ts"),
      ...declarations("shared/lib/bulletins.ts"),
      `function candidate() ${method.body.getText(parsed)}`
    ],
    "candidate",
    { startupTime: NOW / 1000 }
  );
  const base = {
    bodyHTML: "",
    bodyText: "Synthetic wait body.",
    date: NOW / 1000 + 5,
    ignoreAll: false,
    level: "high",
    routePrefix: "All",
    terminalId: "16",
    title: "Three 1/2 Hour Wait"
  };
  const rows = [
    { ...base, date: NOW / 1000 - 1 },
    { ...base, level: "low" },
    { ...base, ignoreAll: true },
    base,
    {
      ...base,
      bodyText: "Synthetic closure body.",
      routePrefix: "SEA/BI",
      title: "Fixture route closure",
      url: "/fixture/alerts"
    }
  ];
  return [
    "bulletin-candidates",
    rows.map((row) => {
      const candidate = actual.call(row);
      // retain only cases that cross the source guard
      if (!candidate) return null;
      const { channel, data, terminalIds } = candidate;
      assert.deepEqual(terminalIds, [data.terminalId]);
      return [
        channel,
        data.title,
        data.body,
        data.date,
        data.terminalId,
        data.url ?? null
      ];
    })
  ];
}

// emit current recipient, provider, and launch observations without effects
async function main() {
  const rows = [
    ...(await recipientObservation()),
    await shortObservation(),
    bulletinObservation()
  ];
  // emit exactly one row per observation
  for (const row of rows) console.log(JSON.stringify(row));
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
