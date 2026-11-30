"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const express = require("express");
const ts = require("typescript");

const HERE = path.dirname(
  require.resolve("./ios_migration_route_node_fixture.cjs")
);
const ROOT = path.resolve(HERE, "../../..");
const WSF_STATUS = { coreReady: true, offline: false, warming: false };
const PRIMARY_SUBJECT = "google-oauth2|google-user";

let activeCase;
let trace;

// retain actual middleware and handlers without opening a listener
function Router() {
  const routes = { middleware: [], gets: new Map(), posts: new Map() };
  return Object.assign(routes, {
    use(handler) {
      routes.middleware.push(handler);
    },
    get(route, handler) {
      routes.gets.set(route, [handler]);
    },
    post(route, ...handlers) {
      routes.posts.set(route, handlers);
    },
  });
}

// transpile one exact TypeScript source with reviewed inert dependencies
function loadTypeScript(relativePath, dependencies) {
  const filename = path.join(ROOT, relativePath);
  const compiled = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(compiled.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  // reject every dependency outside the closed fixture graph
  function load(specifier) {
    assert.ok(Object.hasOwn(dependencies, specifier), specifier);
    return dependencies[specifier];
  }
  compileFunction(
    compiled.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

const contract = loadTypeScript("shared/contracts/iosMigration.ts", {});
const controller = loadTypeScript("server/controllers/api/iosMigration.ts", {
  express: { Router },
  "express-rate-limit": require("express-rate-limit"),
  "shared/contracts/iosMigration": contract,
  "~/lib/auth0Admin": {
    async getAuth0UserInfo(token) {
      assert.equal(token, "secondary-token");
      trace.push("token-profile");
      return {
        email: "rider@example.com",
        emailVerified: true,
        subject: "auth0|database-user",
      };
    },
    async getAuth0UserProfile(subject) {
      trace.push(`profile:${subject}`);
      // preserve one private provider failure
      if (activeCase === "profile-failure") {
        throw new Error("private profile failure");
      }
      if (subject === "auth0|database-user") {
        return {
          email: "rider@example.com",
          emailVerified: true,
          identities: [
            {
              connection: "Username-Password-Authentication",
              provider: "auth0",
              userId: "database-user",
            },
          ],
          subject,
        };
      }
      return {
        email: "RIDER@EXAMPLE.COM",
        emailVerified: true,
        identities: [
          {
            connection: "google-oauth2",
            provider: "google-oauth2",
            userId: "google-user",
          },
        ],
        subject: PRIMARY_SUBJECT,
      };
    },
    async linkAuth0UserIdentity(subject, identity) {
      assert.equal(subject, PRIMARY_SUBJECT);
      assert.equal(identity.userId, "database-user");
      trace.push("link");
      return "linked";
    },
    async sendAuth0VerificationEmailForProvider(input) {
      assert.equal(input.email, "rider@example.com");
      trace.push("verification");
      return "sent";
    },
  },
});
const policy = loadTypeScript("server/lib/httpApiPolicy.ts", {
  "./wsf/api": {
    getWsfStatus() {
      trace.push("status");
      return WSF_STATUS;
    },
  },
  cors: require("cors"),
  "express-rate-limit": require("express-rate-limit"),
  "shared/lib/sailingRecommendationResponse": {
    unavailableRecommendation() {
      throw new Error("unrelated helper");
    },
  },
});
const { httpCachePolicy } = loadTypeScript("server/lib/httpCachePolicy.ts", {});
const router = controller.createIosMigrationRouter();
const app = express();
app.set("etag", "strong");

// build one socketless Express request and response pair
function transport(method, requestPath, body) {
  const request = Object.create(app.request);
  const response = Object.create(app.response);
  const headers = new Map();
  Object.assign(request, {
    app,
    body,
    connection: { encrypted: true, remoteAddress: "127.0.0.1" },
    headers: { host: "ferry.invalid" },
    method,
    originalUrl: requestPath,
    res: response,
    socket: { encrypted: true, remoteAddress: "127.0.0.1" },
    url: requestPath,
  });
  Object.defineProperty(response, "writableEnded", {
    value: false,
    writable: true,
  });
  Object.assign(response, {
    app,
    locals: { user: { sub: PRIMARY_SUBJECT } },
    req: request,
    statusCode: 200,
    getHeader(name) {
      return headers.get(name.toLowerCase());
    },
    setHeader(name, value) {
      headers.set(name.toLowerCase(), value);
    },
    removeHeader(name) {
      headers.delete(name.toLowerCase());
    },
    end(chunk, encoding) {
      assert.equal(this.writableEnded, false);
      this.writableEnded = true;
      this.wire = Buffer.from(chunk === undefined ? "" : chunk, encoding);
      this.emit("finish");
    },
  });
  return { request, response };
}

// invoke one middleware and retain completion or a forwarded error
async function invoke(handler, request, response) {
  let continued = false;
  let forwarded;
  await handler(request, response, (error) => {
    continued = error === undefined;
    forwarded = error;
  });
  return { continued, forwarded };
}

// execute the actual handler chain with inherited global policy
async function execute(name, method, route, body) {
  activeCase = name;
  trace = [];
  const pair = transport(method, `/api/ios-migration${route}`, body);
  httpCachePolicy(pair.request, pair.response, () => undefined);
  policy.wrapApiResponse(pair.request, pair.response, () => undefined);
  try {
    // router-wide cache policy precedes route-local handlers
    for (const middleware of router.middleware) {
      const result = await invoke(middleware, pair.request, pair.response);
      if (result.forwarded !== undefined) throw result.forwarded;
    }
    const handlers =
      method === "GET" || method === "HEAD"
        ? router.gets.get(route)
        : router.posts.get(route);
    // retain registration order for nested limiters and controllers
    for (const handler of handlers) {
      const result = await invoke(handler, pair.request, pair.response);
      if (result.forwarded !== undefined) throw result.forwarded;
      if (!result.continued || pair.response.writableEnded) break;
    }
  } catch (error) {
    policy.apiErrorHandler(error, pair.request, pair.response, () => undefined);
  }
  assert.equal(pair.response.writableEnded, true);
  return pair.response;
}

// emit exact response metadata and bytes for Rust comparison
function row(name, response) {
  return [
    name,
    response.statusCode,
    ...[
      "content-length",
      "etag",
      "cache-control",
      "cdn-cache-control",
      "surrogate-control",
      "content-type",
      "x-robots-tag",
      "ratelimit",
      "ratelimit-policy",
      "retry-after",
    ].map((key) => response.getHeader(key) ?? "-"),
    response.wire.toString("hex"),
    trace.join(",") || "-",
  ].join("\t");
}

// exercise successful reads/writes, validation, and shared failure ordering
async function main() {
  const cases = [
    ["status", "GET", "/status", undefined],
    ["status-head", "HEAD", "/status", undefined],
    ["verification", "POST", "/verification-email", {}],
    ["link", "POST", "/link", { secondaryAccessToken: "secondary-token" }],
    ["invalid-link", "POST", "/link", {}],
    ["profile-failure", "GET", "/status", undefined],
  ];
  // preserve fixture order
  for (const [name, method, route, body] of cases) {
    console.log(row(name, await execute(name, method, route, body)));
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
