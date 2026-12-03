"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DateTime, Settings } = require("luxon");
const { convert } = require("html-to-text");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedMillis = Date.parse("2026-11-25T12:00:00-08:00");
Settings.now = () => fixedMillis;
const terminalCatalog = JSON.parse(
  fs.readFileSync(path.join(root, "shared/data/terminals.json"), "utf8")
);

// parse one installed source owner without executing its imports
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

// retain every non-module declaration from one source owner
const declarations = (relativePath) => {
  const source = parse(relativePath);
  return source.statements
    .filter(
      (statement) =>
        !ts.isImportDeclaration(statement) &&
        !ts.isExportDeclaration(statement)
    )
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

const posts = [];

// capture the installed Express registration without opening a listener
const Router = () => ({
  use() {
    return this;
  },
  post(route, handler) {
    posts.push([route, handler]);
    return this;
  },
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
    ...declarations("server/models/Bulletin.ts"),
    ...[
      "applyApiErrorHeaders",
      "isWrappedApiBody",
      "wrapApiBody",
      "wrapApiResponse",
    ].map((name) => declaration("server/lib/httpApiPolicy.ts", name)),
    ...["NO_STORE_CACHE_CONTROL", "DISCOVERY_PATHS"].map((name) =>
      declaration("server/lib/httpCachePolicy.ts", name)
    ),
    ...["classifyHttpCache", "httpCachePolicy"].map((name) =>
      declaration("server/lib/httpCachePolicy.ts", name)
    ),
    ...declarations("server/controllers/api/debug.ts"),
    "return { Bulletin, httpCachePolicy, wrapApiResponse };",
  ].join("\n"),
  {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);

const { Bulletin, httpCachePolicy, wrapApiResponse } = compileFunction(
  compiled.outputText,
  [
  "DateTime",
  "convert",
  "TERMINAL_CATALOG",
  "getSubscribedTerminalPushMessages",
  "sendPush",
  "PersistedBulletin",
  "Terminal",
  "Op",
  "UniqueConstraintError",
  "Router",
  "createCameraDetectionDebuggerRouter",
  "getWsfStatus",
]
)(
  DateTime,
  convert,
  terminalCatalog,
  // old fixtures must stop before recipient access
  () => {
    throw new Error("recipient access must remain inert");
  },
  // old fixtures must stop before queue access
  () => {
    throw new Error("notification queue must remain inert");
  },
  {},
  // route-free fixture titles must not resolve terminal aliases
  {
    getByAlias() {
      throw new Error("alias access must remain inert");
    },
  },
  {},
  class UniqueConstraintError extends Error {},
  Router,
  () => ({}),
  () => ({ coreReady: true, offline: false, warming: false }),
  { filename: path.join(root, "server/controllers/api/debug.ts") }
);

assert.equal(posts.length, 1);
assert.equal(posts[0][0], "/alert");
const handler = posts[0][1];

// invoke the actual async handler with only its inert request and response surfaces
const invoke = async (body) => {
  let sent;
  const returned = await handler(
    { body },
    {
      send(value) {
        sent = value;
        return value;
      },
    }
  );
  assert.strictEqual(returned, sent);
  return sent;
};

// emit only stable public fields and the exact process-local cache key
const trace = (label, bulletin) =>
  console.log(
    `TRACE ${JSON.stringify([
      label,
      [
        bulletin.bodyHTML,
        bulletin.bodyText,
        bulletin.date,
        bulletin.level,
        bulletin.routePrefix,
        bulletin.terminalId,
        bulletin.title,
        bulletin.url ?? null,
        Object.keys(Bulletin.getAll()),
      ],
    ])}`
  );

// invoke the installed live-cache and ordinary-envelope middleware around the handler
const invokeWrapped = async (body) => {
  const headers = {};
  const response = {
    statusCode: 200,
    set(name, value) {
      // preserve both Express set overloads used by these exact middleware owners
      if (typeof name === "object") {
        Object.assign(headers, name);
      } else {
        headers[name] = value;
      }
      return this;
    },
    type(value) {
      headers["Content-Type"] =
        value === "application/json"
          ? "application/json; charset=utf-8"
          : value;
      return this;
    },
    send(value) {
      this.transmitted = value;
      return this;
    },
  };
  httpCachePolicy({ path: "/api/debug/alert" }, response, () => undefined);
  wrapApiResponse({}, response, () => undefined);
  const returned = await handler({ body }, response);
  assert.strictEqual(returned, response);
  return {
    headers,
    representation: response.transmitted,
    status: response.statusCode,
  };
};

// emit the exact ordinary response bytes and route-owned live metadata
const wireTrace = (label, observation) =>
  console.log(
    `TRACE ${JSON.stringify([
      label,
      observation.status,
      observation.headers["Content-Type"],
      observation.headers["Cache-Control"],
      observation.headers["CDN-Cache-Control"],
      observation.headers["Surrogate-Control"],
      JSON.parse(observation.representation),
    ])}`
  );

// exercise creation and a same-index request with replacement data
const main = async () => {
  Bulletin.purge();
  const original = {
    bodyHTML: "<p>Original</p>",
    bodyText: "Original",
    date: 1000,
    terminalId: "14",
    title: "Fixture bulletin",
  };
  const created = await invoke(original);
  trace("development-alert-create", created);
  const existing = await invoke({
    ...original,
    bodyHTML: "<p>Replacement</p>",
    bodyText: "Replacement",
  });
  assert.deepEqual(existing, created);
  trace("development-alert-existing", existing);

  Bulletin.purge();
  const wireCreated = await invokeWrapped(original);
  wireTrace("development-alert-wire-create", wireCreated);
  const wireExisting = await invokeWrapped({
    ...original,
    bodyHTML: "<p>Replacement</p>",
    bodyText: "Replacement",
  });
  assert.equal(wireExisting.representation, wireCreated.representation);
  wireTrace("development-alert-wire-existing", wireExisting);
};

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
