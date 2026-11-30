"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const { convert } = require("html-to-text");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedMillis = Date.parse("2026-11-24T12:00:00-08:00");
Settings.now = () => fixedMillis;
const terminalCatalog = JSON.parse(
  fs.readFileSync(path.join(root, "shared/data/terminals.json"), "utf8")
);

// parse each source owner without executing its live imports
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

// preserve all original declarations apart from module import wiring
const declarations = (relativePath) => {
  const source = parse(relativePath);
  return source.statements
    .filter((statement) => !ts.isImportDeclaration(statement))
    .map((statement) => statement.getText(source).replace(/^export\s+/, ""));
};

// retain one exact source variable declaration
const declaration = (relativePath, name) => {
  const source = parse(relativePath);
  const selected = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(selected.length, 1, `${relativePath}:${name}`);
  return `const ${selected[0].getText(source)};`;
};

const effects = [];
const queryBodies = [];
let completeRecipients;
const recipientGate = new Promise((resolve) => {
  completeRecipients = resolve;
});
const persistenceEvents = [];
let persistedBody;
let completeFind;
const findGate = new Promise((resolve) => {
  completeFind = resolve;
});
const compiled = ts.transpileModule(
  [
    ...declarations("shared/lib/identity.ts"),
    ...["isObject", "isKeyOf", "entries", "values"].map((name) =>
      declaration("shared/lib/objects.ts", name)
    ),
    ...declarations("shared/contracts/bulletins.ts"),
    ...declarations("shared/lib/bulletins.ts"),
    ...["getPublicSsrHostProfile", "getStaticPublicSsrTerminalSlug"].map(
      (name) => declaration("shared/lib/ssrRouteMatch.ts", name)
    ),
    ...declarations("server/models/CacheableModel.ts"),
    ...declarations("server/models/Terminal.ts"),
    ...declarations("server/models/Bulletin.ts"),
    "return { Bulletin, Terminal };",
  ].join("\n"),
  {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      // match the installed server's class-field behavior
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);

const { Bulletin, Terminal } = compileFunction(compiled.outputText, [
  "DateTime",
  "convert",
  "TERMINAL_CATALOG",
  "TERMINAL_DATA_OVERRIDES",
  "getSubscribedTerminalPushMessages",
  "sendPush",
  "PersistedBulletin",
])(
  DateTime,
  convert,
  terminalCatalog,
  terminalCatalog,
  // keep the real constructor's detached recipient lookup pending
  (query) => {
    effects.push(`query:${query.channel}`);
    queryBodies.push(query.data.body);
    return recipientGate;
  },
  // record invocation without awaiting any provider
  () => {
    effects.push("push");
    return new Promise(() => {});
  },
  {
    // retain the source find await while the same cached model is updated
    findByPk() {
      persistenceEvents.push("find");
      return findGate;
    },
    async create(data) {
      persistenceEvents.push("insert");
      persistedBody = data.bodyText;
    },
  }
);

// hydrate only canonical alias records needed by the synthetic source fixture
Terminal.getOrCreate("14", { id: "14" });
Terminal.getOrCreate("5", { id: "5" });

const input = {
  bodyHTML: "<p>Fixture &amp; details</p>",
  date: fixedMillis / 1000 + 10,
  terminalId: "14",
  title: "MUK/CLI - Alert - Terminal closure",
  url: "/14/alerts?mode=fixture#note",
};

// project only the exact fields read by the public serialization and notification owners
const view = (bulletin, rawTitle) => [
  bulletin.id,
  rawTitle,
  bulletin.title,
  bulletin.bodyText,
  bulletin.level,
  bulletin.ignoreAll,
  Bulletin.getRoutePrefix(rawTitle),
  bulletin.url ?? null,
];

// exercise the real model cache, detached constructor notification, and in-place update
const cacheObservation = async () => {
  const index = Bulletin.generateIndex(input);
  const [created, wasCreated] = Bulletin.getOrUpdate(index, input);
  const createdView = view(created, created.rawTitle);
  const [updated, updateCreated] = Bulletin.getOrUpdate(index, {
    ...input,
    bodyHTML: "<p>Updated HTML</p>",
    bodyText: "Updated text",
    url: "https://ferry.fyi/14/alerts",
  });
  const updatedView = view(updated, updated.rawTitle);
  const before = effects.slice();
  assert.equal(wasCreated, true);
  assert.equal(updateCreated, false);
  assert.equal(created, updated);
  assert.deepEqual(before, ["query:service-alerts"]);
  completeRecipients([{ token: "synthetic-token" }]);
  // let the exact detached continuation invoke the inert queue
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(effects, ["query:service-alerts", "push"]);
  return [
    "bulletin-model-cache",
    [
      createdView,
      updatedView,
      wasCreated,
      updateCreated,
      created === updated,
      before,
      effects.slice(),
      Object.keys(Bulletin.getAll()),
      updated.serialize(),
    ],
  ];
};

// compare source title, alias, suppression, priority and body-text semantics
const normalizationObservation = () => {
  const cases = [
    { title: "MUK/CLI - Alert - Vessel delayed", bodyText: "Fixture" },
    { title: "Ferry Riders Opinion Group", bodyText: "Fixture" },
    { title: "The ferry is running very late", bodyText: "Fixture" },
    { title: "Extreme low tide cancellation", bodyText: "Fixture" },
    { title: "Customer survey", bodyText: "Fixture" },
    { title: "Parking notice", bodyText: "Fixture" },
    { title: "parking notice", bodyText: "Fixture" },
    { title: "Restroom outage", bodyText: "Fixture" },
    { title: "restroom outage", bodyText: "Fixture" },
    { title: "Restoom outage", bodyText: "Fixture" },
    { title: "restoom outage", bodyText: "Fixture" },
    { title: "MUK/Unknown/CLI - Alert - Service change", bodyText: "Fixture" },
    { title: "MUK / CLI - Alert - Service change", bodyText: "Fixture" },
    { title: "MUK/CLI - Service-Closures - Fixture", bodyText: "" },
    { title: "Ferry Riders. Opinion Group", bodyText: "Fixture" },
    { title: "running\rlate", bodyText: "Fixture" },
    { title: "running\u2028late", bodyText: "Fixture" },
    { title: "running\u2029late", bodyText: "Fixture" },
    { title: "running late", bodyText: "Fixture" },
    { title: "cancellation antidal", bodyText: "Fixture" },
    { title: "cancellation low tidepool", bodyText: "Fixture" },
    { title: "cancellation high tidepool", bodyText: "Fixture" },
    { title: "cancellation stide", bodyText: "Fixture" },
  ];
  return [
    "bulletin-normalization",
    cases.map((item) => {
      const normalized = Bulletin.normalizeInput({ ...input, ...item });
      return [
        normalized.title,
        normalized.level,
        normalized.ignoreAll,
        Bulletin.getRoutePrefix(item.title),
        normalized.bodyText,
      ];
    }),
  ];
};

// use the original WHATWG URL implementation and static slug authority
const urlObservation = () => {
  const cases = [
    { terminalId: "14", url: "/14/alerts?x=1#note" },
    { terminalId: "14", url: "14/alerts" },
    { terminalId: "14", url: "//ferry.fyi/14/alerts" },
    { terminalId: "14", url: "https://dev.ferry.fyi/14/alerts" },
    { terminalId: "14", url: "https://howmanyboats.today/14/alerts" },
    { terminalId: "14", url: "https://fixture.invalid/14/alerts" },
    { terminalId: "14", url: "/14/not-alerts" },
    { terminalId: "14", url: "http://[" },
    { terminalId: "14", url: "" },
    { terminalId: "99", url: "/99/alerts" },
    { terminalId: "14" },
  ];
  return [
    "bulletin-url-normalization",
    cases.map((item) => Bulletin.normalizeUrl(item) ?? null),
  ];
};

// preserve priority, newest-first ordering and stable ties
const sortObservation = () => {
  const cases = [
    { id: "info-new", level: "info", date: 9 },
    { id: "high-first", level: "high", date: 3 },
    { id: "low", level: "low", date: 20 },
    { id: "high-new", level: "high", date: 4 },
    { id: "high-second", level: "high", date: 3 },
    { id: "info-old", level: "info", date: 2 },
  ];
  return ["bulletin-sort", Bulletin.sort(cases).map((item) => item.id)];
};

// prove the actual source reads mutable fields only after its awaited find
const postFindObservation = async () => {
  const original = {
    ...input,
    bodyHTML: "<p>Original body</p>",
    url: "https://ferry.fyi/mukilteo/alerts",
  };
  const index = Bulletin.generateIndex(original);
  const [created] = Bulletin.getOrUpdate(index, original);
  const persistence = created.persistActive(fixedMillis / 1000 + 20);
  assert.deepEqual(persistenceEvents, ["find"]);
  const [updated, wasCreated] = Bulletin.getOrUpdate(index, {
    ...original,
    bodyHTML: "<p>Latest body</p>",
  });
  assert.equal(created, updated);
  assert.equal(wasCreated, false);
  completeFind(null);
  await persistence;
  completeRecipients([]);
  assert.deepEqual(queryBodies, ["Original body"]);
  assert.equal(persistedBody, "Latest body");
  return [
    "bulletin-post-find",
    [queryBodies[0], persistedBody, persistenceEvents],
  ];
};

// emit deterministic observations from the actual installed source model
const main = async () => {
  // this separate interleaving does not alter the accepted model trace
  if (process.argv[2] === "--post-find") {
    console.log(JSON.stringify(await postFindObservation()));
    return;
  }
  console.log(JSON.stringify(await cacheObservation()));
  console.log(JSON.stringify(normalizationObservation()));
  console.log(JSON.stringify(urlObservation()));
  console.log(JSON.stringify(sortObservation()));
};

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
