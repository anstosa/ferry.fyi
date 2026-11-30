"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./public_content_read_actual_oracle.cjs")
);
const REPOSITORY_ROOT = path.resolve(HERE, "../../..");

let activeCase;
let trace = [];

// transpile one exact source module against an explicit closed dependency set
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(REPOSITORY_ROOT, relativePath);
  const result = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject syntax failures in the exact current source
  if (result.diagnostics?.length) {
    throw new Error(
      result.diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const module = { exports: {} };
  const exports = module.exports;
  // admit only the reviewed source closure
  function load(specifier) {
    // reject every undeclared runtime dependency
    if (!Object.hasOwn(dependencies, specifier)) {
      throw new Error(`unreviewed public-content dependency: ${specifier}`);
    }
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const objects = loadTypeScript("shared/lib/objects.ts", {
  "./arrays": {
    // preserve only inert definitions required while evaluating this source module
    isArray: Array.isArray,
    isEmpty(value) {
      return value.length === 0;
    },
  },
});

// create one externally settled model call
function deferred() {
  let reject;
  let resolve;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, reject, resolve };
}

const SiteControl = {
  // verify and start the source singleton call without hidden persistence behavior
  findOrCreate(options) {
    trace.push("site:start");
    assert.deepEqual(options, {
      defaults: {
        crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
        key: "public",
        leaderboardIndexingEnabled: true,
        leaderboardSharingEnabled: true,
        maintenanceEnabled: false,
        maintenanceMessage: "",
      },
      where: { key: "public" },
    });
    return activeCase.site.promise;
  },
};

const Announcement = {
  // verify and start the exact public query without a database adapter
  findAll(options) {
    trace.push("announcements:start");
    assert.deepEqual(options, {
      attributes: ["id", "title", "body"],
      order: [
        ["updatedAt", "DESC"],
        ["id", "ASC"],
      ],
      where: { published: true },
    });
    return activeCase.announcements.promise;
  },
};

const { getPublicContent } = loadTypeScript(
  "server/services/public/content.ts",
  {
    "shared/lib/objects": objects,
    "~/models/Announcement": { Announcement },
    "~/models/SiteControl": { SiteControl },
  }
);

// build one successful private model row around the exact public fields
function siteRow(crawlerPolicy) {
  return {
    adsEnabled: false,
    crawlerPolicy,
    key: "public",
    leaderboardIndexingEnabled: false,
    leaderboardSharingEnabled: true,
    maintenanceEnabled: true,
    maintenanceMessage: "Use the Anacortes alternate",
    privateRevision: 91,
  };
}

// bind one pair of independently started model promises
function bindCase() {
  activeCase = {
    announcements: deferred(),
    site: deferred(),
  };
  trace = [];
}

// prove exact output allowlisting, source order, and current normalization
async function successfulProjection() {
  bindCase();
  const running = getPublicContent();
  assert.deepEqual(trace, ["site:start", "announcements:start"]);
  activeCase.announcements.resolve([
    {
      body: "new body",
      id: "b",
      published: true,
      title: "new",
      updatedAt: "2026-11-25T18:00:00.000Z",
    },
    {
      body: "tie body",
      id: "a",
      published: true,
      title: "tie",
      updatedAt: "2026-11-25T18:00:00.000Z",
    },
  ]);
  activeCase.site.resolve([
    siteRow({
      aiCrawlers: "disallow",
      disallowPaths: ["/logout", "/account", "/logout"],
    }),
    false,
  ]);
  const output = await running;
  assert.deepEqual(output, {
    announcements: [
      { body: "new body", id: "b", title: "new" },
      { body: "tie body", id: "a", title: "tie" },
    ],
    crawlerPolicy: {
      aiCrawlers: "disallow",
      disallowPaths: ["/account", "/logout"],
    },
    leaderboardIndexingEnabled: false,
    leaderboardSharingEnabled: true,
    maintenance: {
      enabled: true,
      message: "Use the Anacortes alternate",
    },
  });
  process.stdout.write(`PUBLIC_CONTENT\tvalid\t${JSON.stringify(output)}\n`);
}

// prove every invalid successful JSON value defaults as one whole policy
async function invalidPolicyDefaults() {
  const invalid = [
    undefined,
    null,
    { aiCrawlers: "sometimes", disallowPaths: [] },
    { aiCrawlers: "disallow", disallowPaths: ["/admin", null] },
    { aiCrawlers: "allow", disallowPaths: ["/private"] },
  ];
  // evaluate the actual parser through the public owner for each invalid shape
  for (const crawlerPolicy of invalid) {
    bindCase();
    const running = getPublicContent();
    activeCase.site.resolve([siteRow(crawlerPolicy), false]);
    activeCase.announcements.resolve([]);
    const output = await running;
    assert.deepEqual(output.crawlerPolicy, {
      aiCrawlers: "allow",
      disallowPaths: [],
    });
  }
}

// prove a first-branch rejection does not prevent or cancel the second start
async function siteFailureKeepsAnnouncementCustody() {
  bindCase();
  const running = getPublicContent();
  assert.deepEqual(trace, ["site:start", "announcements:start"]);
  activeCase.site.reject(new Error("site read failed"));
  await assert.rejects(running, /site read failed/);
  activeCase.announcements.resolve([]);
  await activeCase.announcements.promise;
}

// prove a second-branch rejection leaves the first started operation independent
async function announcementFailureKeepsSiteCustody() {
  bindCase();
  const running = getPublicContent();
  assert.deepEqual(trace, ["site:start", "announcements:start"]);
  activeCase.announcements.reject(new Error("announcement read failed"));
  await assert.rejects(running, /announcement read failed/);
  activeCase.site.resolve([
    siteRow({ aiCrawlers: "allow", disallowPaths: [] }),
    false,
  ]);
  await activeCase.site.promise;
}

// run the closed source oracle without creating a listener or opening a database
async function main() {
  await successfulProjection();
  await invalidPolicyDefaults();
  await siteFailureKeepsAnnouncementCustody();
  await announcementFailureKeepsSiteCustody();
  process.stderr.write("public content actual source oracle passed\n");
}

// surface a closed-oracle failure without hiding its original stack
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
