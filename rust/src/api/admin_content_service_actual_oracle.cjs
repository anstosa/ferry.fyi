"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./admin_content_service_actual_oracle.cjs")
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
      throw new Error(`unreviewed admin-content dependency: ${specifier}`);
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
    // retain only inert definitions required while evaluating objects.ts
    isArray: Array.isArray,
    isEmpty(value) {
      return value.length === 0;
    },
  },
});

// create one externally settled operation without a database or listener
function deferred() {
  let reject;
  let resolve;
  const promise = new Promise((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, reject, resolve };
}

// construct one mutable model-like announcement instance
function announcementRow(values) {
  return {
    ...values,
    // preserve instance update timing and returned live values
    async update(update) {
      trace.push(["announcement:update", update]);
      Object.assign(this, update);
      return this;
    },
  };
}

// construct one mutable model-like site-control instance
function siteRow(overrides = {}) {
  return {
    adsEnabled: false,
    crawlerPolicy: { aiCrawlers: "allow", disallowPaths: [] },
    key: "public",
    leaderboardIndexingEnabled: true,
    leaderboardSharingEnabled: true,
    maintenanceEnabled: false,
    maintenanceMessage: "",
    ...overrides,
    // apply the source instance update before its fields are projected
    async update(update) {
      trace.push(["site:update", update]);
      Object.assign(this, update);
      return this;
    },
  };
}

const Announcement = {
  // distinguish the exact public and owner announcement query shapes
  findAll(options) {
    // public source selects attributes and filters publication state
    if (Object.hasOwn(options, "attributes")) {
      assert.deepEqual(options, {
        attributes: ["id", "title", "body"],
        order: [
          ["updatedAt", "DESC"],
          ["id", "ASC"],
        ],
        where: { published: true },
      });
      trace.push(["announcements:public", options]);
      return activeCase.publicAnnouncements.promise;
    }
    assert.deepEqual(options, {
      order: [
        ["updatedAt", "DESC"],
        ["id", "ASC"],
      ],
    });
    trace.push(["announcements:admin", options]);
    return activeCase.adminAnnouncements.promise;
  },

  // retain exact defaults and where selector without performing persistence
  async findOrCreate(options) {
    trace.push(["announcement:findOrCreate", options]);
    const row = announcementRow(options.defaults);
    activeCase.announcementRow = row;
    return [row, activeCase.createAnnouncement];
  },
};

const SiteControl = {
  // share the actual singleton request between public reads and mutations
  findOrCreate(options) {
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
    trace.push(["site:findOrCreate", options]);
    // the read case exposes an externally controlled Promise-all branch
    if (activeCase.siteRead) {
      return activeCase.siteRead.promise;
    }
    activeCase.site = activeCase.site ?? siteRow();
    return Promise.resolve([activeCase.site, activeCase.createSite]);
  },
};

const publicContent = loadTypeScript("server/services/public/content.ts", {
  "shared/lib/objects": objects,
  "~/models/Announcement": { Announcement },
  "~/models/SiteControl": { SiteControl },
});

const adminContent = loadTypeScript("server/lib/admin/content.ts", {
  crypto: {
    // record UUID generation independently from later validation
    randomUUID() {
      trace.push(["uuid"]);
      return "123e4567-e89b-42d3-a456-426614174000";
    },
  },
  "shared/lib/objects": objects,
  "~/models/Announcement": { Announcement },
  "~/models/SiteControl": { SiteControl },
  "~/services/public/content": publicContent,
});

// bind fresh inert model operations for one oracle case
function bindCase({ read = false, site = undefined } = {}) {
  activeCase = {
    adminAnnouncements: deferred(),
    announcementRow: undefined,
    createAnnouncement: false,
    createSite: false,
    publicAnnouncements: deferred(),
    site,
    siteRead: read ? deferred() : undefined,
  };
  trace = [];
}

// prove exact Promise-all starts and owner-only publication projection
async function adminReadProjection() {
  bindCase({ read: true });
  const running = adminContent.getAdminContent();
  assert.deepEqual(
    trace.map(([kind]) => kind),
    ["site:findOrCreate", "announcements:public", "announcements:admin"]
  );
  activeCase.publicAnnouncements.resolve([]);
  activeCase.siteRead.resolve([
    siteRow({
      crawlerPolicy: {
        aiCrawlers: "disallow",
        disallowPaths: ["/logout", "/account", "/logout"],
      },
      leaderboardIndexingEnabled: false,
      maintenanceEnabled: true,
      maintenanceMessage: "Public notice",
    }),
    false,
  ]);
  activeCase.adminAnnouncements.resolve([
    {
      body: "Newest body",
      id: "b",
      privateField: 91,
      published: false,
      title: "Newest",
    },
    {
      body: "Tie body",
      id: "a",
      published: true,
      title: "Tie",
    },
  ]);
  const output = await running;
  assert.deepEqual(output, {
    announcements: [
      { body: "Newest body", id: "b", published: false, title: "Newest" },
      { body: "Tie body", id: "a", published: true, title: "Tie" },
    ],
    crawlerPolicy: {
      aiCrawlers: "disallow",
      disallowPaths: ["/account", "/logout"],
    },
    leaderboardIndexingEnabled: false,
    leaderboardSharingEnabled: true,
    maintenance: { enabled: true, message: "Public notice" },
  });
  process.stdout.write(`ADMIN_CONTENT\tread\t${JSON.stringify(output)}\n`);
}

// prove UUID timing, JavaScript trim, UTF-16 guards, and two-step persistence
async function announcementMutations() {
  bindCase();
  await assert.rejects(
    adminContent.createAnnouncement({
      body: "body",
      published: false,
      title: " \ufeff ",
    }),
    /Invalid announcement/
  );
  assert.deepEqual(trace, [["uuid"]]);

  bindCase();
  const output = await adminContent.createAnnouncement({
    body: " \nBody\u2029 ",
    published: true,
    title: " \ufeffNotice\u00a0 ",
  });
  assert.deepEqual(output, {
    body: "Body",
    id: "123e4567-e89b-42d3-a456-426614174000",
    published: true,
    title: "Notice",
  });
  assert.deepEqual(trace, [
    ["uuid"],
    [
      "announcement:findOrCreate",
      {
        defaults: {
          body: "Body",
          id: "123e4567-e89b-42d3-a456-426614174000",
          published: true,
          title: "Notice",
        },
        where: { id: "123e4567-e89b-42d3-a456-426614174000" },
      },
    ],
    [
      "announcement:update",
      { body: "Body", published: true, title: "Notice" },
    ],
  ]);

  bindCase();
  await assert.rejects(
    adminContent.saveAnnouncement("id", {
      body: "",
      published: false,
      title: "😀".repeat(91),
    }),
    /Invalid announcement/
  );
  assert.deepEqual(trace, []);
  process.stdout.write(`ADMIN_CONTENT\tannouncement\t${JSON.stringify(output)}\n`);
}

// prove raw maintenance length and normalized stored update fields
async function maintenanceMutation() {
  bindCase();
  await assert.rejects(
    adminContent.setMaintenance({
      enabled: true,
      message: ` ${"x".repeat(499)} `,
    }),
    /Invalid maintenance banner/
  );
  assert.deepEqual(trace, []);

  bindCase();
  const output = await adminContent.setMaintenance({
    enabled: true,
    message: " \ufeffBrief\u00a0 ",
  });
  assert.deepEqual(output, { enabled: true, message: "Brief" });
  assert.deepEqual(trace.at(-1), [
    "site:update",
    { maintenanceEnabled: true, maintenanceMessage: "Brief" },
  ]);
  process.stdout.write(`ADMIN_CONTENT\tmaintenance\t${JSON.stringify(output)}\n`);
}

// prove generated path ordering, duplicate removal, and strict invalidation
async function crawlerMutation() {
  bindCase();
  const output = await adminContent.setCrawlerPolicy({
    action: "update-crawler-policy",
    aiCrawlers: "disallow",
    disallowPaths: ["/logout", "/account", "/logout"],
    target: "site:crawler-policy",
  });
  assert.deepEqual(output, {
    aiCrawlers: "disallow",
    disallowPaths: ["/account", "/logout"],
  });
  assert.deepEqual(trace.at(-1), ["site:update", { crawlerPolicy: output }]);

  bindCase();
  await assert.rejects(
    adminContent.setCrawlerPolicy({
      aiCrawlers: "disallow",
      disallowPaths: ["/private"],
    }),
    /Invalid crawler policy/
  );
  assert.deepEqual(trace, []);
  process.stdout.write(`ADMIN_CONTENT\tcrawler\t${JSON.stringify(output)}\n`);
}

// prove focused discovery update and actual instance projection
async function leaderboardMutation() {
  bindCase();
  const output = await adminContent.setLeaderboardDiscovery({
    indexingEnabled: false,
    sharingEnabled: true,
  });
  assert.deepEqual(output, { indexingEnabled: false, sharingEnabled: true });
  assert.deepEqual(trace.at(-1), [
    "site:update",
    { leaderboardIndexingEnabled: false, leaderboardSharingEnabled: true },
  ]);
  process.stdout.write(`ADMIN_CONTENT\tleaderboard\t${JSON.stringify(output)}\n`);
}

// prove combined validation occurs before one complete singleton update
async function siteSettingsMutation() {
  bindCase();
  const output = await adminContent.saveSiteSettings({
    crawlerPolicy: {
      aiCrawlers: "disallow",
      disallowPaths: ["/logout", "/account"],
    },
    leaderboardIndexingEnabled: false,
    leaderboardSharingEnabled: true,
    maintenance: { enabled: true, message: " Site notice " },
  });
  assert.deepEqual(output, {
    crawlerPolicy: {
      aiCrawlers: "disallow",
      disallowPaths: ["/account", "/logout"],
    },
    leaderboardIndexingEnabled: false,
    leaderboardSharingEnabled: true,
    maintenance: { enabled: true, message: "Site notice" },
  });
  assert.deepEqual(trace.at(-1), [
    "site:update",
    {
      crawlerPolicy: output.crawlerPolicy,
      leaderboardIndexingEnabled: false,
      leaderboardSharingEnabled: true,
      maintenanceEnabled: true,
      maintenanceMessage: "Site notice",
    },
  ]);

  bindCase();
  await assert.rejects(
    adminContent.saveSiteSettings({
      crawlerPolicy: { aiCrawlers: "allow", disallowPaths: ["/private"] },
      leaderboardIndexingEnabled: true,
      leaderboardSharingEnabled: true,
      maintenance: { enabled: false, message: "" },
    }),
    /Invalid site settings/
  );
  assert.deepEqual(trace, []);
  process.stdout.write(`ADMIN_CONTENT\tsettings\t${JSON.stringify(output)}\n`);
}

// run the closed source oracle without a listener, network call, or database
async function main() {
  await adminReadProjection();
  await announcementMutations();
  await maintenanceMutation();
  await crawlerMutation();
  await leaderboardMutation();
  await siteSettingsMutation();
  process.stderr.write("admin content service actual source oracle passed\n");
}

// surface a closed-oracle failure without hiding its original stack
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
