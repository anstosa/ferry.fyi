"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedMillis = Date.parse("2026-11-24T12:00:00-08:00");
const sailingTime = DateTime.fromISO("2026-11-24T13:00:00-08:00", {
  zone: "America/Los_Angeles",
});
Settings.now = () => fixedMillis;
const wsfCore = JSON.parse(
  fs.readFileSync(path.join(root, "shared/data/wsf-core.json"), "utf8")
);

// read actual source declarations without executing imports
const source = (relativePath) => {
  const filename = path.join(root, relativePath);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
};

// retain the source body and remove only module wiring
const declarations = (relativePath) => {
  const parsed = source(relativePath);
  return parsed.statements
    .filter((statement) => {
      return !ts.isImportDeclaration(statement);
    })
    .map((statement) => statement.getText(parsed).replace(/^export\s+/, ""));
};

const objectSource = source("shared/lib/objects.ts");
const objectGuard = objectSource.statements.filter((statement) => {
  return (
    ts.isVariableStatement(statement) &&
    statement.declarationList.declarations.some(
      (declaration) => declaration.name.getText(objectSource) === "isObject"
    )
  );
});
assert.equal(objectGuard.length, 1);

// build the original rule, metadata, message, and subscription code together
const compiled = ts.transpileModule(
  [
    objectGuard[0].getText(objectSource).replace(/^export\s+/, ""),
    ...declarations("shared/lib/alertSubscriptions.ts"),
    ...declarations("server/lib/alertMetadata.ts"),
    ...declarations("server/lib/pushMessage.ts"),
    ...declarations("server/lib/pushSubscriptions.ts"),
    "return { normalizeAppMetadata, hasAppMetadataChanged, getSubscribedTerminalPushMessages, removeCompletedOneTimeSailingAlertRules, hasAlertRuleSubscription };",
  ].join("\n"),
  {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);

// construct a raw persisted rule with indexed and unknown fields
const rawRule = (id, disabled = false) => ({
  2: "second",
  extra: { z: 1, a: null },
  nickname: "  fixture ride  ",
  channels: ["delays", "invalid", "delays"],
  id,
  routeKey: "21:16",
  date: "2026-11-24",
  daysOfWeek: [2, 2],
  startTime: "13:00",
  endTime: "13:00",
  terminalIds: ["16", "16", "unrelated"],
  ...(disabled ? { enabled: false } : {}),
  1: "first",
});

const effects = [];
const rows = [
  ["fixture-1", { alertRules: [rawRule("ride")], fcmToken: "fixture-token" }],
  [
    "fixture-2",
    {
      alertSubscriptions: { "16:21": ["delays", "delays"] },
      subscribedTerminals: ["16"],
      tickets: ["ticket-fixture", 2],
    },
  ],
  [
    "fixture-3",
    { alertRules: [rawRule("disabled", true)], fcmToken: "fixture-disabled" },
  ],
  [
    "fixture-4",
    { subscribedTerminals: ["unmapped"], fcmToken: null, unknown: 7 },
  ],
].map(([subject, appMetadata]) => ({
  subject,
  appMetadata,
  // persist each synthetic update before moving to the next row
  async update({ appMetadata: updated }) {
    effects.push(`write:${subject}`);
    this.appMetadata = updated;
  },
}));

const UserSettings = {
  // preserve returned row order and record each separate scan
  async findAll() {
    effects.push("scan");
    return rows;
  },
};
const consolePort = {
  // record warnings without invoking a real logging or delivery service
  warn(message, subject) {
    assert.equal(message, "Subscribed user without FCM Token");
    effects.push(`warn:${subject}`);
  },
};
const original = compileFunction(compiled.outputText, [
  "DateTime",
  "wsfCore",
  "UserSettings",
  "console",
  "process",
])(DateTime, wsfCore, UserSettings, consolePort, {
  env: { BASE_URL: "https://fixture.invalid" },
});

// run normalization, recipient lookup, and completed-sailing scan in source order
const main = async () => {
  const raw = rows[0].appMetadata;
  const normalized = original.normalizeAppMetadata(raw);
  assert.equal(original.hasAppMetadataChanged(raw, normalized), true);
  assert.equal(
    original.hasAppMetadataChanged(
      normalized,
      original.normalizeAppMetadata(normalized)
    ),
    false
  );
  const data = {
    body: "Fixture sailing update.",
    date: String(fixedMillis / 1000),
    terminalId: "16",
    title: "Fixture title",
    url: "/fixture/alerts",
  };
  const query = {
    channel: "sailing-updates",
    currentTime: DateTime.fromMillis(fixedMillis),
    data,
    departureTerminalId: "16",
    departureTimes: [sailingTime.toSeconds()],
    oneTimeOnly: true,
    terminalIds: ["16", "21"],
  };
  const lifecycle = await original.getSubscribedTerminalPushMessages(query);
  assert.deepEqual(
    lifecycle.map((message) => message.data.userId),
    ["fixture-1"]
  );
  const delays = await original.getSubscribedTerminalPushMessages({
    ...query,
    channel: "delays",
    oneTimeOnly: false,
  });
  assert.deepEqual(delays, lifecycle);
  await original.removeCompletedOneTimeSailingAlertRules({
    routeKey: "16:21",
    sailingTime,
    terminalId: "16",
  });
  assert.deepEqual(rows[0].appMetadata.alertRules, []);
  assert.deepEqual(rows[2].appMetadata.alertRules, []);
  const after = await original.getSubscribedTerminalPushMessages(query);
  assert.deepEqual(after, []);
  console.log(JSON.stringify(["normalized", normalized]));
  console.log(JSON.stringify(["messages", lifecycle]));
  console.log(JSON.stringify(["effects", effects]));
  console.log(
    JSON.stringify(["remaining", rows.map((row) => row.appMetadata)])
  );
  // preserve the supplied clock's civil weekday/time while comparing the Pacific date
  const midnightRule = {
    ...rawRule("utc-civil"),
    channels: ["delays"],
    routeKey: "16:21",
    terminalIds: ["16"],
    daysOfWeek: [3],
    startTime: "01:00",
    endTime: "01:00",
  };
  const utcCivilTime = DateTime.fromISO("2026-11-25T01:00:00Z", {
    zone: "UTC",
  });
  const midnightQuery = {
    channel: "delays",
    terminalIds: ["16", "21"],
    departureTerminalId: "16",
  };
  const suppliedUtc = original.hasAlertRuleSubscription([midnightRule], {
    ...midnightQuery,
    currentTime: utcCivilTime,
  });
  const suppliedPacific = original.hasAlertRuleSubscription([midnightRule], {
    ...midnightQuery,
    currentTime: utcCivilTime.setZone("America/Los_Angeles"),
  });
  const departurePacific = original.hasAlertRuleSubscription([midnightRule], {
    ...midnightQuery,
    departureTimes: [utcCivilTime.toSeconds()],
    currentTime: utcCivilTime,
  });
  Settings.defaultZone = "UTC";
  Settings.now = () => utcCivilTime.toMillis();
  const defaultLocal = original.hasAlertRuleSubscription(
    [midnightRule],
    midnightQuery
  );
  // an invalid supplied DateTime remains supplied and cannot select the local default
  const invalidSupplied = original.hasAlertRuleSubscription([midnightRule], {
    ...midnightQuery,
    currentTime: DateTime.invalid("fixture invalid"),
  });
  assert.deepEqual(
    [
      suppliedUtc,
      suppliedPacific,
      departurePacific,
      defaultLocal,
      invalidSupplied,
    ],
    [true, false, false, true, false]
  );
  console.log(
    JSON.stringify([
      "time-zones",
      [
        suppliedUtc,
        suppliedPacific,
        departurePacific,
        defaultLocal,
        invalidSupplied,
      ],
    ])
  );
};

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
