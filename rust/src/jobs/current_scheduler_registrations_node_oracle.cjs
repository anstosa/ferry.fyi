"use strict";

const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const serverSource = fs.readFileSync("server/server.ts", "utf8");
const serverFile = ts.createSourceFile(
  "server.ts",
  serverSource,
  ts.ScriptTarget.ESNext,
  true,
  ts.ScriptKind.TS
);

// extract one exact variable or function declaration by name
const declarationText = (name) => {
  let found;
  // inspect only top-level declarations from the actual startup module
  for (const statement of serverFile.statements) {
    if (
      ts.isFunctionDeclaration(statement) &&
      statement.name?.text === name
    ) {
      found = statement.getText(serverFile);
      break;
    }
    if (
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => declaration.name.getText(serverFile) === name
      )
    ) {
      found = statement.getText(serverFile);
      break;
    }
  }
  if (!found) {
    throw new Error(`scheduler declaration drifted: ${name}`);
  }
  return found;
};

const extractedNames = [
  "STARTUP_MAINTENANCE_DELAY_MS",
  "beginOperationInBackground",
  "scheduleTodayFareCatalogWarmup",
  "scheduleAdExposureCleanup",
  "scheduleSupporterMaintenance",
  "deferStartupMaintenance",
  "scheduleAutomaticLeaderboardCleanup",
  "startWsfCacheRefreshJobs",
  "startScheduler",
  "scheduleBoatMaintenance",
  "startServer",
];
const extractedSource = extractedNames.map(declarationText).join("\n");

// fail closed if the extracted closure no longer covers the owner branch
if (
  !extractedSource.includes("if (shouldRunScheduler())") ||
  !extractedSource.includes("initializeWsfSeed()")
) {
  throw new Error("scheduler startup extraction drifted");
}

const projectionSource = `
let capturedEvents = [];
let activeEvent = null;
let schedulerOwner = false;
const OPENAI_CAMERA_SCHEDULE_MINUTES = [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55];
const directLabels = new Map([
  ["expired ad exposure cleanup", "ad-exposure-cleanup"],
  ["automatic leaderboard cleanup", "automatic-leaderboard-cleanup"],
  ["supporter reconciliation recovery", "supporter-reconciliation-recovery"],
  ["supporter action window cleanup", "supporter-action-window-cleanup"],
]);
const logger = {
  error() {},
  info(message) {
    const prefix = "Starting deferred startup maintenance: ";
    if (activeEvent && typeof message === "string" && message.startsWith(prefix)) {
      activeEvent.name = message.slice(prefix.length);
    }
  },
};
const serverBackgroundRegistry = {
  runTask(task) {
    return Promise.resolve().then(task);
  },
  trackTimer(timeout) {
    timeout.event.tracked = true;
  },
};
const safeScheduledTask = (name, callback) => ({ callback, name });
const runOperationInBackground = (operation) => {
  if (activeEvent) {
    activeEvent.task = \`owner:\${operation}\`;
  } else {
    capturedEvents.push({
      name: operation === "wsf-refresh" ? "warm web caches" : "warm scheduler caches",
      task: \`owner:\${operation}\`,
      timing: "immediate",
    });
  }
  return Promise.resolve();
};
const scheduleJob = (spec, wrapped) => {
  const direct = directLabels.get(wrapped.name);
  const event = {
    name: wrapped.name,
    spec,
    task: direct ? \`direct:\${direct}\` : null,
    timing: "scheduled",
  };
  capturedEvents.push(event);
  if (!direct) {
    activeEvent = event;
    wrapped.callback();
    activeEvent = null;
  }
  if (!event.task) {
    throw new Error(\`uncaptured scheduled task: \${wrapped.name}\`);
  }
};
const setTimeout = (callback, delay) => {
  const event = {
    delay,
    name: null,
    task: null,
    timing: "deferred",
    tracked: false,
    unref: false,
  };
  capturedEvents.push(event);
  activeEvent = event;
  callback();
  activeEvent = null;
  if (!event.task && event.name) {
    const direct = directLabels.get(event.name);
    if (direct) {
      event.task = \`direct:\${direct}\`;
    }
  }
  if (!event.task || !event.name) {
    throw new Error("uncaptured deferred task");
  }
  return {
    event,
    unref() {
      event.unref = true;
    },
  };
};
const runAutomaticLeaderboardCleanup = async () => {};
const initializeWsfSeed = () => {
  capturedEvents.push({
    name: "initialize WSF seed",
    task: "direct:initialize-wsf-seed",
    timing: "immediate",
  });
};
const reportRuntimeLifecycleTelemetry = () => {};
const loadProductionSsrArtifacts = async () => ({});
const createSsrRuntime = async () => ({});
const createReadinessController = () => ({ markInitialized() {} });
const createStaticRouter = () => {};
const createApp = () => ({ listen(_port, callback) { callback(); return {}; } });
const db = { close: async () => {}, query: async () => [] };
const dbInit = Promise.resolve();
const attachProcessSignalHandlers = () => {};
const createServerLifecycle = () => ({});
const shouldRunScheduler = () => schedulerOwner;
const cleanupProviderActionWindows = async () => {};
const processPendingSupporterWork = async () => {};
${extractedSource}
const capture = async (owner) => {
  capturedEvents = [];
  activeEvent = null;
  schedulerOwner = owner;
  await startServer();
  return capturedEvents;
};
module.exports = { capture };
`;

const transpiled = ts.transpileModule(projectionSource, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of executing a partial startup closure
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const moduleRecord = { exports: {} };
const environment = {};
vm.runInNewContext(transpiled.outputText, {
  Error,
  Promise,
  __dirname: "server",
  exports: moduleRecord.exports,
  module: moduleRecord,
  process: {
    env: environment,
    exit() {},
    kill() {},
    pid: 1,
  },
});
const { capture } = moduleRecord.exports;

// encode one actual inert registration in the Rust protocol shape
const eventToken = (event) => {
  if (event.timing === "immediate") {
    return `immediate|${event.name}|${event.task}`;
  }
  if (event.timing === "deferred") {
    return `deferred|${event.name}|${event.task}|delay=${event.delay}|tracked=${Number(event.tracked)}|unref=${Number(event.unref)}`;
  }
  const hour = event.spec.hour ?? "*";
  const minute = Array.isArray(event.spec.minute)
    ? event.spec.minute.join(",")
    : (event.spec.minute ?? "*");
  const zone = event.spec.tz ?? "server-local";
  return `scheduled|${event.name}|${event.task}|hour=${hour}|minute=${minute}|second=${event.spec.second}|tz=${zone}`;
};

const cases = [
  ["passive-none", false, {}],
  ["owner-none", true, {}],
  [
    "passive-google",
    false,
    {
      AWS_REGION: "region",
      GOOGLE_MONITORING_PROJECT_ID: "project",
      GOOGLE_WORKLOAD_IDENTITY_PROVIDER: "provider",
    },
  ],
  [
    "owner-google",
    true,
    {
      AWS_REGION: "region",
      GOOGLE_MONITORING_PROJECT_ID: "project",
      GOOGLE_WORKLOAD_IDENTITY_PROVIDER: "provider",
    },
  ],
  [
    "owner-missing-project",
    true,
    {
      AWS_REGION: "region",
      GOOGLE_WORKLOAD_IDENTITY_PROVIDER: "provider",
    },
  ],
  [
    "owner-missing-provider",
    true,
    { AWS_REGION: "region", GOOGLE_MONITORING_PROJECT_ID: "project" },
  ],
  [
    "owner-empty-region",
    true,
    {
      AWS_REGION: "",
      GOOGLE_MONITORING_PROJECT_ID: "project",
      GOOGLE_WORKLOAD_IDENTITY_PROVIDER: "provider",
    },
  ],
];

// execute cases serially because each actual startup closure reads process.env
const run = async () => {
  const lines = [];
  // preserve the reviewed case and source registration order
  for (const [name, owner, config] of cases) {
    for (const key of Object.keys(environment)) {
      delete environment[key];
    }
    Object.assign(environment, config);
    const events = await capture(owner);
    // preserve the exact captured registration index
    events.forEach((event, index) => {
      lines.push(`${name}|${index}|${eventToken(event)}`);
    });
  }
  if (lines.length !== 137) {
    throw new Error(`scheduler registration fixture drift: ${lines.length}`);
  }
  if (process.argv.includes("--emit")) {
    process.stdout.write(`${lines.join("\n")}\n`);
    return;
  }
  process.stdout.write(
    `current scheduler registrations oracle: ${lines.length} observations passed\n`
  );
};

run();
