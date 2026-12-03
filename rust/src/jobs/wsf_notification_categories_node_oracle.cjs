"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedNowMillis = Date.parse("2026-11-24T12:00:00-08:00");
const fixedNowSeconds = fixedNowMillis / 1_000;

process.env.BASE_URL = "https://fixture.invalid";
process.env.TZ = "America/Los_Angeles";
Settings.now = () => fixedNowMillis;
Date.now = () => fixedNowMillis;

// parse one pinned TypeScript behavior owner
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

// extract every executable declaration while removing only module wiring
const executableStatements = (relativePath) => {
  const source = parse(relativePath);
  return source.statements
    .filter((statement) => {
      // supplied inert ports replace imports without rewriting source logic
      return !ts.isImportDeclaration(statement);
    })
    .map((statement) => statement.getText(source).replace(/^export\s+/, ""));
};

// extract exact top-level variable declarations from one shared helper owner
const declarations = (relativePath, names) => {
  const source = parse(relativePath);
  const variables = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  return names.map((name) => {
    const matches = variables.filter(
      (declaration) => declaration.name.getText(source) === name
    );
    assert.equal(matches.length, 1, `${relativePath}:${name}`);
    return `const ${matches[0].getText(source)};`;
  });
};

// transpile actual declarations and close over only explicit inert effects
const compileActual = (statements, returned, parameters) => {
  const compiled = ts.transpileModule(
    [...statements, `return ${returned};`].join("\n"),
    {
      compilerOptions: { target: ts.ScriptTarget.ES2022 },
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(compiled.outputText, parameters);
};

const valuesDeclaration = declarations("shared/lib/objects.ts", ["values"]);
const dateDeclaration = declarations("server/lib/wsf/date.ts", ["toWsfDate"]);

const terminals = new Map([
  [
    "10",
    {
      hasOverheadLoading: true,
      id: "10",
      location: { latitude: 47.6, longitude: -122.4 },
      name: "Alpha",
      slug: "alpha",
    },
  ],
  [
    "20",
    {
      hasOverheadLoading: false,
      id: "20",
      location: { latitude: 47.7, longitude: -122.5 },
      name: "Beta",
      slug: "beta",
    },
  ],
]);

let schedules = [];
let vessels = new Map();
let effects = [];
let queries = [];

const Schedule = {
  // expose synthetic schedules through the real cache shape
  getAll() {
    return Object.fromEntries(
      schedules.map((schedule, index) => [String(index), schedule])
    );
  },
};

const Terminal = {
  // preserve canonical terminal lookup behavior
  getByIndex(id) {
    return terminals.get(String(id));
  },
};

const Vessel = {
  // preserve canonical current-vessel lookup behavior
  getByIndex(id) {
    return vessels.get(String(id));
  },
};

// capture the exact recipient query without loading user settings
const getSubscribedTerminalPushMessages = async (query) => {
  queries.push(structuredClone(query));
  effects.push(`query:${query.channel}`);
  return [{ id: `${query.channel}-1` }, { id: `${query.channel}-2` }];
};

// capture source-ordered push dispatch without a provider
const sendPush = async (message) => {
  effects.push(`push:${message.id}`);
};

// capture arrived one-time cleanup after all pushes settle
const removeCompletedOneTimeSailingAlertRules = async (cleanup) => {
  effects.push(
    `cleanup:${cleanup.routeKey}:${cleanup.sailingTime.toSeconds()}:${cleanup.terminalId}`
  );
};

const cancellation = compileActual(
  [
    ...executableStatements("shared/lib/tidalCancellationRisk.ts"),
    ...valuesDeclaration,
    ...dateDeclaration,
    ...executableStatements("server/lib/cancellationNotifications.ts"),
  ],
  "{ getCancellationNotificationEvents, resetCancellationNotificationState, sendCancellationNotifications }",
  [
    "DateTime",
    "Schedule",
    "Terminal",
    "getSubscribedTerminalPushMessages",
    "sendPush",
  ]
)(DateTime, Schedule, Terminal, getSubscribedTerminalPushMessages, sendPush);

const delay = compileActual(
  [
    ...declarations("shared/lib/identity.ts", [
      "isNull",
      "isUndefined",
      "isNil",
    ]),
    ...declarations("shared/lib/math.ts", ["round", "constrain"]),
    ...valuesDeclaration,
    ...executableStatements("shared/lib/projectedTiming.ts"),
    ...executableStatements("server/lib/delayNotifications.ts"),
  ],
  "{ getDelayNotificationEvents, resetDelayNotificationState, sendDelayNotifications }",
  [
    "DateTime",
    "Schedule",
    "Terminal",
    "getSubscribedTerminalPushMessages",
    "sendPush",
  ]
)(DateTime, Schedule, Terminal, getSubscribedTerminalPushMessages, sendPush);

const lifecycle = compileActual(
  [
    ...valuesDeclaration,
    ...dateDeclaration,
    ...declarations("shared/lib/alertSubscriptions.ts", [
      "getRouteSubscriptionKey",
    ]),
    ...executableStatements("server/lib/sailingLifecycleNotifications.ts"),
  ],
  "{ getSailingLifecycleNotificationEvents, resetSailingLifecycleNotificationState, sendSailingLifecycleNotifications }",
  [
    "DateTime",
    "Schedule",
    "Terminal",
    "VesselModel",
    "getSubscribedTerminalPushMessages",
    "removeCompletedOneTimeSailingAlertRules",
    "sendPush",
  ]
)(
  DateTime,
  Schedule,
  Terminal,
  Vessel,
  getSubscribedTerminalPushMessages,
  removeCompletedOneTimeSailingAlertRules,
  sendPush
);

// reset captured inert effects between category observations
const resetEffects = () => {
  effects = [];
  queries = [];
};

// render one query without retaining any recipient or notification identity
const querySummary = (query) =>
  [
    query.channel,
    query.departureTerminalId,
    query.departureTimes.join(","),
    query.terminalIds.join(","),
    query.oneTimeOnly ?? false,
    query.data.title,
    query.data.body,
    query.data.url,
    query.data.date,
  ].join("|");

// execute cancellation transition, formatting, query, and dispatch source
const runCancellation = async () => {
  resetEffects();
  cancellation.resetCancellationNotificationState();
  const slot = {
    cancellationReason: null,
    crossing: { isCancelled: false },
    hasPassed: false,
    mateId: "20",
    tide: null,
    time: fixedNowSeconds + 3_600,
    weather: null,
  };
  schedules = [
    {
      date: "2026-11-24",
      mateId: "20",
      slots: [slot],
      terminalId: "10",
    },
  ];
  assert.deepEqual(cancellation.getCancellationNotificationEvents(), []);
  slot.crossing.isCancelled = true;
  await cancellation.sendCancellationNotifications();
  assert.equal(queries.length, 1);
  return `cancellation\tquery=${querySummary(queries[0])}\teffects=${effects.join(
    ">"
  )}`;
};

// execute delay threshold escalation and recovery over actual projected timing
const runDelay = async () => {
  resetEffects();
  delay.resetDelayNotificationState();
  const time = fixedNowSeconds + 3_600;
  const slot = {
    crossing: null,
    hasPassed: false,
    mateId: "20",
    time,
    vessel: {
      gpsDelay: {
        delaySeconds: 20 * 60,
        signals: { scheduledDepartureTime: time },
      },
      id: "v1",
      name: "Fixture Vessel",
    },
  };
  schedules = [
    { date: "2026-11-24", mateId: "20", slots: [slot], terminalId: "10" },
  ];
  assert.deepEqual(delay.getDelayNotificationEvents(), []);
  slot.vessel.gpsDelay.delaySeconds = 35 * 60;
  await delay.sendDelayNotifications();
  slot.vessel.gpsDelay.delaySeconds = 0;
  await delay.sendDelayNotifications();
  assert.equal(queries.length, 2);
  return `delay\tescalation=${querySummary(queries[0])}\trecovery=${querySummary(
    queries[1]
  )}\teffects=${effects.join(">")}`;
};

// execute lifecycle arrival deduplication, route query, dispatch, and cleanup
const runLifecycle = async () => {
  resetEffects();
  lifecycle.resetSailingLifecycleNotificationState();
  const time = fixedNowSeconds - 1_200;
  const slot = {
    arrivalTime: fixedNowSeconds - 60,
    crossing: { isCancelled: false },
    mateId: "20",
    time,
    vessel: { id: "v2", name: "Fixture Vessel" },
  };
  schedules = [
    { date: "2026-11-24", mateId: "20", slots: [slot], terminalId: "10" },
  ];
  vessels = new Map([
    [
      "v2",
      {
        arrivingTerminalId: "20",
        departedTime: null,
        departingTerminalId: "10",
        dockedTime: fixedNowSeconds - 30,
        estimatedArrivalTime: fixedNowSeconds - 60,
        id: "v2",
        isAtDock: true,
        location: { latitude: 47.7, longitude: -122.5 },
        name: "Fixture Vessel",
      },
    ],
  ]);
  await lifecycle.sendSailingLifecycleNotifications();
  await lifecycle.sendSailingLifecycleNotifications();
  assert.equal(queries.length, 1);
  schedules = [];
  assert.deepEqual(lifecycle.getSailingLifecycleNotificationEvents(), []);
  schedules = [
    { date: "2026-11-24", mateId: "20", slots: [slot], terminalId: "10" },
  ];
  await lifecycle.sendSailingLifecycleNotifications();
  assert.equal(queries.length, 2);
  return `lifecycle\tquery=${querySummary(queries[0])}\treplayed=${querySummary(
    queries[1]
  )}\teffects=${effects.join(">")}`;
};

// observe the actual lifecycle cache-read order around service-day and cancellation guards
const runLifecycleCacheOrder = () => {
  const observed = [];
  lifecycle.resetSailingLifecycleNotificationState();
  const originalSchedule = Schedule.getAll;
  const originalTerminal = Terminal.getByIndex;
  const originalVessel = Vessel.getByIndex;
  const originalLocal = DateTime.local;
  // instrument only the synthetic source authorities, not the event predicates
  Schedule.getAll = () => {
    observed.push("cache");
    return originalSchedule();
  };
  Terminal.getByIndex = (id) => {
    observed.push(`terminal:${id}`);
    return originalTerminal(id);
  };
  Vessel.getByIndex = (id) => {
    observed.push(`vessel:${id}`);
    return originalVessel(id);
  };
  DateTime.local = (...args) => {
    observed.push("clock");
    return originalLocal(...args);
  };
  // a current valid slot and a missing-terminal slot must each read all three models
  const slot = (id, isCancelled) => ({
    crossing: { isCancelled },
    time: fixedNowSeconds + 100,
    vessel: { id, name: "Fixture Vessel" },
  });
  schedules = [
    {
      date: "2026-11-23",
      terminalId: "10",
      mateId: "20",
      slots: [slot("off", false)],
    },
    {
      date: "2026-11-24",
      terminalId: "20",
      mateId: "10",
      slots: [slot("cancelled", true)],
    },
    {
      date: "2026-11-24",
      terminalId: "10",
      mateId: "20",
      slots: [slot("v3", false)],
    },
    {
      date: "2026-11-24",
      terminalId: "missing",
      mateId: "20",
      slots: [slot("v4", false)],
    },
  ];
  vessels = new Map();
  assert.deepEqual(lifecycle.getSailingLifecycleNotificationEvents(), []);
  return JSON.stringify(["lifecycle-cache-order", observed]);
};

// observe actual route URL interpolation when no static terminal slug exists
const runTerminalDirectorySlug = () => {
  const delayUrl = compileActual(
    declarations("server/lib/delayNotifications.ts", ["getScheduleUrl"]),
    "getScheduleUrl",
    ["process"]
  )(process);
  const cancellationUrl = compileActual(
    declarations("server/lib/cancellationNotifications.ts", ["getRoutePath"]),
    "getRoutePath",
    ["process"]
  )(process);
  const lifecycleUrl = compileActual(
    declarations("server/lib/sailingLifecycleNotifications.ts", [
      "getSailingUrl",
    ]),
    "getSailingUrl",
    ["process", "URL"]
  )(process, URL);
  const unknown = {};
  const mate = { slug: "beta" };
  const event = { routeDate: "2026-11-24", time: fixedNowSeconds };
  const slug = (url) => new URL(url).pathname.split("/")[1];
  return JSON.stringify([
    "notification-terminal-directory-slug",
    [
      slug(delayUrl(unknown, mate)),
      slug(cancellationUrl(unknown, mate)),
      slug(lifecycleUrl(unknown, mate, event)),
    ],
  ]);
};

// emit deterministic source observations for the Rust differential checker
const main = async () => {
  // preserve the default and existing cache-order source observations
  if (process.argv[2] === "--terminal-directory-slug") {
    process.stdout.write(`${runTerminalDirectorySlug()}\n`);
    return;
  }
  // the separate cache-order observation does not alter accepted default source traces
  if (process.argv[2] === "--lifecycle-cache-order") {
    process.stdout.write(`${runLifecycleCacheOrder()}\n`);
    return;
  }
  const output = [
    await runCancellation(),
    await runDelay(),
    await runLifecycle(),
  ];
  process.stdout.write(`${output.join("\n")}\n`);
};

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
