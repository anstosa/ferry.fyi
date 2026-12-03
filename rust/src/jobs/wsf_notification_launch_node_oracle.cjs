"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedMillis = Date.parse("2026-11-24T12:00:00-08:00");
Settings.now = () => fixedMillis;
Settings.defaultZone = "UTC";

// parse one actual TypeScript module without running its imports
const parse = (relativePath) => {
  const filename = path.join(root, relativePath);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
};

// preserve production declarations while replacing only import wiring
const declarations = (relativePath) => {
  const source = parse(relativePath);
  return source.statements
    .filter((statement) => !ts.isImportDeclaration(statement))
    .map((statement) => statement.getText(source).replace(/^export\s+/, ""));
};

// extract exactly one named top-level variable declaration
const declaration = (relativePath, name) => {
  const source = parse(relativePath);
  const matching = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(matching.length, 1, `${relativePath}:${name}`);
  return `const ${matching[0].getText(source)};`;
};

// extract the original class method body and preserve its this receiver
const method = (relativePath, className, methodName) => {
  const source = parse(relativePath);
  const classes = source.statements
    .filter(ts.isClassDeclaration)
    .filter((item) => item.name?.getText(source) === className);
  assert.equal(classes.length, 1);
  const methods = classes[0].members
    .filter(ts.isMethodDeclaration)
    .filter((item) => item.name.getText(source) === methodName);
  assert.equal(methods.length, 1);
  return `async function ${methodName}() ${methods[0].body.getText(source)}`;
};

// compile actual source bodies against explicit synthetic effect ports
const compile = (statements, returned, bindings = {}) => {
  const compiled = ts.transpileModule(
    [...statements, `return ${returned};`].join("\n"),
    {
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        // preserve installed server field semantics from register-esbuild
        useDefineForClassFields: false,
      },
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(
    compiled.outputText,
    Object.keys(bindings)
  )(...Object.values(bindings));
};

// exercise the actual cache owner's create/update/purge iteration contract
const cacheObservation = () => {
  const Schedule = compile(
    [
      declaration("shared/lib/identity.ts", "isNull"),
      ...declarations("server/models/CacheableModel.ts"),
      ...declarations("server/models/Schedule.ts"),
    ],
    "Schedule"
  );
  const first = Schedule.generateKey("16", "21", "2026-11-24");
  const second = Schedule.generateKey("21", "16", "2026-11-24");
  const third = Schedule.generateKey("1", "10", "2026-11-24");
  const [original] = Schedule.getOrCreate(first, { key: first, date: "first" });
  Schedule.getOrCreate(second, { key: second, date: "second" });
  Schedule.getOrCreate(third, { key: third, date: "third" });
  const initial = Object.keys(Schedule.getAll());
  const [replacement, wasCreated] = Schedule.getOrCreate(first, {
    key: first,
    date: "unused",
  });
  replacement.update({ date: "updated" });
  replacement.save();
  const updated = Object.keys(Schedule.getAll());
  const retained = replacement === original && !wasCreated;
  Schedule.purge();
  const empty = Object.keys(Schedule.getAll());
  Schedule.getOrCreate(third, { key: third, date: "reinserted" });
  const [reinserted] = Schedule.getOrCreate(first, {
    key: first,
    date: "reinserted",
  });
  const after = Object.keys(Schedule.getAll());
  const newIdentity = reinserted !== original && original.date === "updated";
  assert.deepEqual(initial, [first, second, third]);
  assert.deepEqual(updated, initial);
  assert.equal(retained, true);
  assert.deepEqual(empty, []);
  assert.deepEqual(after, [third, first]);
  assert.equal(newIdentity, true);
  return [
    "schedule-cache-order",
    [initial, updated, retained, empty, after, newIdentity],
  ];
};

// run the actual foreground short-refresh body under success, rejection and manual modes
const shortObservation = async () => {
  const runs = [];
  // each mode receives fresh synthetic effect state
  for (const mode of ["success", "cancellation-error", "manual"]) {
    const effects = [];
    const runShortRefresh = compile(
      [declaration("server/lib/wsf/index.ts", "runShortRefresh")],
      "runShortRefresh",
      {
        async updateVesselStatus() {
          effects.push("vessel");
        },
        async updateCapacity() {
          effects.push("capacity");
          return [];
        },
        refreshEstimatesBestEffort() {
          effects.push("estimate");
        },
        async loadNotificationSenders() {
          effects.push("load");
          return {
            async sendCancellationNotifications() {
              effects.push("cancellation");
              if (mode === "cancellation-error") {
                throw new Error("synthetic cancellation error");
              }
            },
            async sendDelayNotifications() {
              effects.push("delay");
            },
            async sendSailingLifecycleNotifications() {
              effects.push("lifecycle");
            },
          };
        },
        refreshTideForecastsBestEffort() {
          effects.push("tide");
        },
        refreshWeatherForecastsBestEffort() {
          effects.push("weather");
        },
      }
    );
    if (mode === "cancellation-error") {
      await assert.rejects(runShortRefresh(), /synthetic cancellation error/);
    } else {
      await runShortRefresh({ sendNotifications: mode !== "manual" });
    }
    runs.push(effects);
  }
  assert.deepEqual(runs, [
    [
      "vessel",
      "capacity",
      "estimate",
      "load",
      "cancellation",
      "delay",
      "lifecycle",
      "tide",
      "weather",
    ],
    [
      "vessel",
      "capacity",
      "estimate",
      "load",
      "cancellation",
      "tide",
      "weather",
    ],
    ["vessel", "capacity", "estimate", "tide", "weather"],
  ]);
  return ["short-refresh-order", runs];
};

// execute the actual bulletin method and shared subscription path with synthetic users
const bulletinObservation = async () => {
  const effects = [];
  const messages = [];
  const row = {
    subject: "fixture-bulletin",
    appMetadata: undefined,
    async update({ appMetadata }) {
      effects.push("write");
      this.appMetadata = appMetadata;
    },
  };
  const actual = compile(
    [
      declaration("shared/lib/objects.ts", "isObject"),
      ...declarations("shared/lib/alertSubscriptions.ts"),
      ...declarations("server/lib/alertMetadata.ts"),
      ...declarations("server/lib/pushMessage.ts"),
      ...declarations("server/lib/pushSubscriptions.ts"),
      ...declarations("shared/lib/bulletins.ts"),
      ...declarations("shared/contracts/bulletins.ts"),
      declaration("server/models/Bulletin.ts", "startupTime"),
      method("server/models/Bulletin.ts", "Bulletin", "sendPushes"),
    ],
    "{ sendPushes, createFullDayAlertRule }",
    {
      DateTime,
      wsfCore: JSON.parse(
        fs.readFileSync(path.join(root, "shared/data/wsf-core.json"), "utf8")
      ),
      UserSettings: {
        async findAll() {
          effects.push("scan");
          return [row];
        },
      },
      console: {
        warn() {
          effects.push("warn");
        },
      },
      process: { env: { BASE_URL: "https://fixture.invalid" } },
      // prove that the caller does not await the final submission promise
      sendPush(message) {
        effects.push("enqueue");
        messages.push(message);
        return new Promise(() => {});
      },
    }
  );
  row.appMetadata = {
    alertRules: [
      actual.createFullDayAlertRule({
        channels: ["wait-times", "service-alerts"],
        id: "fixture-rule",
        routeKey: "16:21",
        terminalIds: ["16"],
      }),
    ],
    fcmToken: "fixture-token",
  };
  const base = {
    bodyHTML: "",
    bodyText: "Synthetic wait body.",
    date: fixedMillis / 1000 + 5,
    ignoreAll: false,
    level: "high",
    routePrefix: "All",
    terminalId: "16",
    title: "Three 1/2 Hour Wait",
  };
  // the first three source guards must never reach settings or the queue
  for (const guarded of [
    { ...base, date: fixedMillis / 1000 - 1 },
    { ...base, level: "low" },
    { ...base, ignoreAll: true },
  ]) {
    await actual.sendPushes.call(guarded);
  }
  assert.deepEqual(effects, []);
  await actual.sendPushes.call(base);
  await actual.sendPushes.call({
    ...base,
    bodyText: "Synthetic closure body.",
    routePrefix: "SEA/BI",
    title: "Fixture route closure",
    url: "/fixture/alerts",
  });
  assert.deepEqual(effects, ["scan", "enqueue", "scan", "enqueue"]);
  assert.equal(messages.length, 2);
  // compare the exact payload fields and absence separately from object key order
  return [
    "bulletin-notifications",
    [
      effects,
      messages.map((message) => [
        message.data.title,
        message.data.body,
        message.data.date,
        message.data.terminalId,
        message.data.userId,
        message.token,
        Object.hasOwn(message.data, "url"),
        message.data.url ?? null,
        message.notification?.title ?? null,
        message.notification?.body ?? null,
        message.android?.priority ?? null,
        message.webpush?.fcmOptions?.link ?? null,
      ]),
    ],
  ];
};

// exercise exact source wait label and HTML chunk boundaries
const waitObservation = () => {
  const isWaitTimeBulletin = compile(
    declarations("shared/lib/bulletins.ts"),
    "isWaitTimeBulletin"
  );
  const cases = [
    { title: "45 Minute Wait" },
    { title: "WSF 3 Hr Wait" },
    { title: "45 Minutes Wait" },
    { title: "route 8 has 45 Min Wait" },
    { title: "someone Hour Wait" },
    { title: "Three 1/2 Hour Wait" },
    { title: "three  1/2 Hour Wait" },
    { title: "One 1/2 Hr Wait\rclosed" },
    { title: "Route\rOne Hour Wait" },
    { title: "Route\r45 Minute Wait" },
    { title: "", bodyHTML: "<b>45</b> Minute Wait" },
    { title: "", bodyHTML: "<b>45 Minute Wait</b>" },
    { title: "", bodyHTML: "45<em>Minute Wait" },
    { title: "45 Minute Wait\u2028" },
    { title: "45 Minute Wait\u2028closed" },
    { title: "route\u202945 Minute Wait" },
  ];
  return ["wait-time-classification", cases.map(isWaitTimeBulletin)];
};

// print the deterministic observations from actual source bodies
const main = async () => {
  console.log(JSON.stringify(cacheObservation()));
  console.log(JSON.stringify(await shortObservation()));
  console.log(JSON.stringify(await bulletinObservation()));
  console.log(JSON.stringify(waitObservation()));
};

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
