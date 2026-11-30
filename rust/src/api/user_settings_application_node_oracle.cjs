"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const subject = "fixture-subject";

// transpile one reviewed TypeScript module through a closed dependency map
function loadTypeScript(relative, dependencies) {
  const filename = path.join(root, relative);
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  // reject imports outside the reviewed source closure
  function load(specifier) {
    assert.ok(Object.hasOwn(dependencies, specifier), specifier);
    return dependencies[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const objects = {
  isObject(value) {
    return typeof value === "object" && value !== null;
  },
};
const alertSubscriptions = loadTypeScript("shared/lib/alertSubscriptions.ts", {
  luxon: require("luxon"),
});
const alertMetadata = loadTypeScript("server/lib/alertMetadata.ts", {
  "shared/data/wsf-core.json": require(
    path.join(root, "shared/data/wsf-core.json")
  ),
  "shared/lib/alertSubscriptions": alertSubscriptions,
  "shared/lib/objects": objects,
});
const tickets = loadTypeScript("shared/lib/tickets.ts", {
  "../data/terminals.json": require(
    path.join(root, "shared/data/terminals.json")
  ),
  "../data/wsf-core.json": require(
    path.join(root, "shared/data/wsf-core.json")
  ),
});

// load the actual router while retaining only its three registered callbacks
function controller(fixture) {
  const handlers = {};
  const router = {
    delete(route, handler) {
      handlers[`DELETE ${route}`] = handler;
    },
    get(route, handler) {
      handlers[`GET ${route}`] = handler;
    },
    post(route, handler) {
      handlers[`POST ${route}`] = handler;
    },
  };
  const module = loadTypeScript("server/controllers/api/user.ts", {
    express: { Router: () => router },
    "shared/contracts/user": {},
    "shared/lib/objects": objects,
    "shared/lib/tickets": tickets,
    "~/lib/accountDeletion": {
      ContinuingBillingAcknowledgementRequiredError: class extends Error {},
      async deleteFerryUserAccount() {
        assert.fail("account deletion reached settings oracle");
      },
    },
    "~/lib/alertMetadata": alertMetadata,
    "~/lib/supporter": {
      async getSupporterSummaryForSubject(value) {
        assert.equal(value, subject);
        fixture.trace.push("supporter");
        return {
          active: false,
          activeUntil: null,
          adsEnabled: false,
          lifecycleState: "none",
          resolved: true,
          revision: "v1:0:1",
        };
      },
    },
    "~/lib/wsf/userTicketCache": {
      async deleteUnsavedUserTickets(value, ids) {
        assert.equal(value, subject);
        fixture.trace.push(`prune:${ids.join("|")}`);
      },
    },
    "~/models/UserSettings": {
      UserSettings: {
        async findOrCreate(options) {
          assert.deepEqual(options, {
            defaults: { appMetadata: {}, favoriteRouteIds: [], subject },
            where: { subject },
          });
          fixture.trace.push("find");
          return [fixture.settings, false];
        },
      },
    },
  });
  assert.equal(module.userRouter, router);
  return handlers;
}

// invoke one actual route callback with the verified subject response boundary
async function invoke(handler, body) {
  let sent;
  const response = {
    locals: { user: { sub: subject } },
    send(value) {
      sent = value;
      return value;
    },
  };
  await handler({ body }, response);
  return sent;
}

// prove get migration retains the loaded row and orders its supporter read last
async function observeRead() {
  const fixture = {
    trace: [],
    settings: {
      appMetadata: { legacy: true, tickets: ["saved"] },
      favoriteRouteIds: ["Z", "a", "Z"],
      subject,
      async update(value) {
        assert.equal(this, fixture.settings);
        fixture.trace.push("update");
        this.appMetadata = value.appMetadata;
      },
    },
  };
  const handlers = controller(fixture);
  const response = await invoke(handlers["GET /"], undefined);
  assert.deepEqual(fixture.trace, ["find", "update", "supporter"]);
  assert.deepEqual(response.app_metadata, { tickets: ["saved"] });
  assert.deepEqual(response.favoriteRouteIds, ["a", "Z"]);
  process.stdout.write(
    "USER_SETTINGS_APPLICATION\tread\tfind-update-supporter\tsame-row\n"
  );
}

// prove post reuses the loaded row then prunes canonical saved lookup IDs
async function observeUpdate() {
  const fixture = {
    trace: [],
    settings: {
      appMetadata: { fcmToken: "old", tickets: ["old"] },
      favoriteRouteIds: [],
      subject,
      async update(value) {
        assert.equal(this, fixture.settings);
        fixture.trace.push("update");
        this.appMetadata = value.appMetadata;
        this.favoriteRouteIds = value.favoriteRouteIds ?? this.favoriteRouteIds;
      },
    },
  };
  const handlers = controller(fixture);
  const response = await invoke(handlers["POST /"], {
    app_metadata: { tickets: ["qr:ticket%2D1"] },
    favoriteRouteIds: ["é", "e\u0301", "é", "Z", "a", "A", "ä"],
  });
  assert.deepEqual(fixture.trace, [
    "find",
    "update",
    "prune:ticket-1",
    "supporter",
  ]);
  assert.deepEqual(response.favoriteRouteIds, [
    "a",
    "A",
    "ä",
    "é",
    "e\u0301",
    "Z",
  ]);
  assert.deepEqual(response.app_metadata, {
    fcmToken: "old",
    tickets: ["qr:ticket%2D1"],
  });
  process.stdout.write(
    "USER_SETTINGS_APPLICATION\tupdate\tfind-update-prune-supporter\tcanonical-ticket-id\n"
  );
}

Promise.resolve()
  .then(observeRead)
  .then(observeUpdate)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
