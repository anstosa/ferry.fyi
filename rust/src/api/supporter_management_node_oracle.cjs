"use strict";

const assert = require("node:assert/strict");
const { createHmac } = require("node:crypto");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { compileFunction } = require("node:vm");

const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");
const SUBJECT = "auth0|supporter";
const WSF = { coreReady: true, offline: false, warming: false };

// transpile only current production source with explicitly injected owners
function execute(source, dependencies, filename) {
  const output = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(output.diagnostics?.length ?? 0, 0, filename);
  const runtime = { exports: {}, ...dependencies };
  const names = Object.keys(runtime);
  return compileFunction(output.outputText, names, { filename })(
    ...names.map((name) => runtime[name])
  );
}

// select named top-level declarations without translating their behavior
function select(relative, names) {
  const filename = path.join(ROOT, relative);
  const parsed = ts.createSourceFile(
    filename,
    readFileSync(filename, "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
  const selected = parsed.statements.filter((statement) => {
    if (
      ts.isClassDeclaration(statement) ||
      ts.isFunctionDeclaration(statement)
    ) {
      return names.has(statement.name?.text);
    }
    if (!ts.isVariableStatement(statement)) return false;
    return statement.declarationList.declarations.some((declaration) =>
      names.has(declaration.name.getText(parsed))
    );
  });
  const found = new Set();
  for (const statement of selected) {
    if (statement.name?.text) found.add(statement.name.text);
    if (ts.isVariableStatement(statement)) {
      for (const declaration of statement.declarationList.declarations) {
        if (names.has(declaration.name.getText(parsed))) {
          found.add(declaration.name.getText(parsed));
        }
      }
    }
  }
  assert.deepEqual([...found].sort(), [...names].sort(), relative);
  return selected.map((statement) => statement.getText(parsed)).join("\n");
}

class SupporterAuthorizationError extends Error {}
class SupporterRateLimitError extends Error {
  constructor(retryAfterSeconds) {
    super("Supporter provider action rate limited");
    this.retryAfterSeconds = retryAfterSeconds;
  }
}

// execute the actual controller router with inert authenticated service effects
async function controllerRows() {
  const source = readFileSync(
    path.join(ROOT, "server/controllers/api/supporter.ts"),
    "utf8"
  );
  let active;
  let calls;
  const module = { exports: {} };
  const registrations = [];
  const router = {
    get(pathValue, handler) {
      registrations.push(["GET", pathValue, handler]);
    },
    post(pathValue, handler) {
      registrations.push(["POST", pathValue, handler]);
    },
    put(pathValue, handler) {
      registrations.push(["PUT", pathValue, handler]);
    },
    use(handler) {
      registrations.push(["USE", "*", handler]);
    },
  };
  const transpiled = ts.transpileModule(source, {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const load = (specifier) => {
    if (specifier === "express") return { Router: () => router };
    if (specifier === "shared/lib/objects") {
      return {
        isObject: (value) => value !== null && typeof value === "object",
      };
    }
    assert.equal(specifier, "~/lib/supporter");
    return {
      SupporterAuthorizationError,
      SupporterRateLimitError,
      createSupporterManagementLink: async (subject, ip) => {
        calls.push([subject, ip]);
        if (active === "rate") throw new SupporterRateLimitError(45);
        if (active === "error") throw new Error("private provider detail");
        return "https://billing.example.invalid/manage";
      },
      getSupporterStatus: assert.fail,
      reconcileSupporterSubject: assert.fail,
      setSupporterAdsEnabled: assert.fail,
    };
  };
  compileFunction(transpiled.outputText, [
    "exports",
    "require",
    "module",
    "__filename",
    "__dirname",
  ])(module.exports, load, module, "supporter.ts", ROOT);
  assert.equal(module.exports.supporterRouter, router);
  const management = registrations.find(
    ([method, pathValue]) => method === "POST" && pathValue === "/management"
  )?.[2];
  const headers = registrations.find(([method]) => method === "USE")?.[2];
  assert.equal(typeof management, "function");
  assert.equal(typeof headers, "function");
  const rows = [];
  for (const scenario of ["success", "rate", "error"]) {
    active = scenario;
    calls = [];
    const response = {
      body: null,
      headers: {},
      locals: { user: { iat: 100, sub: SUBJECT }, wsfStatus: WSF },
      statusCode: 200,
      send(value) {
        this.body = value;
        return this;
      },
      set(name, value) {
        if (typeof name === "object") Object.assign(this.headers, name);
        else this.headers[name] = value;
        return this;
      },
      status(value) {
        this.statusCode = value;
        return this;
      },
      type(value) {
        this.headers["Content-Type"] = value;
        return this;
      },
    };
    const requestValue = { body: { subject: "auth0|attacker" }, ip: undefined };
    let continued = false;
    headers(requestValue, response, () => {
      continued = true;
    });
    assert.equal(continued, true);
    await management(requestValue, response, (error) => {
      assert.equal(error?.message, "private provider detail");
      response.status(500).send({ error: "internal_error" });
    });
    rows.push(
      [
        "route",
        scenario,
        response.statusCode,
        response.headers["Cache-Control"],
        response.headers["X-Robots-Tag"],
        response.headers["Retry-After"] ?? "-",
        JSON.stringify(response.body),
        JSON.stringify(calls),
      ].join("\t")
    );
  }
  return rows;
}

// execute the actual fixed-window functions against transactional in-memory rows
async function admissionRows() {
  let committed = new Map();
  const trace = [];
  const db = {
    async query(sql, { replacements, transaction }) {
      assert.match(sql, /ON CONFLICT/u);
      assert.match(sql, /RETURNING "count"/u);
      const key = [
        replacements.action,
        replacements.principalKind,
        replacements.principalKey,
        replacements.windowStart.toISOString(),
      ].join("|");
      const count = transaction.rows.get(key) ?? 0;
      trace.push(
        `query:${replacements.principalKind}:${replacements.limit}:${count}`
      );
      if (count >= replacements.limit) return [[], { rowCount: 0 }];
      transaction.rows.set(key, count + 1);
      return [[], { rowCount: 1 }];
    },
    async transaction(run) {
      const transaction = { rows: new Map(committed) };
      trace.push("begin");
      try {
        await run(transaction);
        committed = transaction.rows;
        trace.push("commit");
      } catch (error) {
        trace.push("rollback");
        throw error;
      }
    },
  };
  const selected = select(
    "server/lib/supporter.ts",
    new Set([
      "MANAGEMENT_ACCOUNT_LIMIT",
      "MANAGEMENT_ACTION",
      "MANAGEMENT_IP_LIMIT",
      "MANAGEMENT_WINDOW_MS",
      "admitActionPrincipal",
      "admitManagementAction",
      "getIpPrincipal",
    ])
  );
  const api = execute(
    `${selected}\nreturn { admitManagementAction, getIpPrincipal };`,
    {
      SupporterRateLimitError,
      createHmac,
      db,
      process: {
        env: { SUPPORTER_ACTION_HMAC_SECRET: "synthetic-test-secret" },
      },
    },
    "supporter-admission-selected.ts"
  );
  const now = new Date("2026-11-24T22:30:15.250Z");
  for (let index = 0; index < 4; index += 1) {
    await api.admitManagementAction("customer-1", "203.0.113.4", now);
  }
  let retry = 0;
  try {
    await api.admitManagementAction("customer-1", "203.0.113.4", now);
  } catch (error) {
    assert.ok(error instanceof SupporterRateLimitError);
    retry = error.retryAfterSeconds;
  }
  return [
    [
      "admission",
      retry,
      api.getIpPrincipal("203.0.113.4"),
      committed.size,
      trace.join(","),
    ].join("\t"),
  ];
}

// execute the actual customer-authority-subscription ordering with inert repositories
async function serviceRows() {
  const selected = select(
    "server/lib/supporter.ts",
    new Set(["createSupporterManagementLink"])
  );
  const rows = [];
  for (const scenario of [
    "missing-customer",
    "empty-authority",
    "selected",
    "expired",
  ]) {
    const trace = [];
    class FixtureDate extends Date {
      constructor(value) {
        super(value === undefined ? "2026-11-24T22:30:00.000Z" : value);
      }
    }
    const subscriptions =
      scenario === "expired"
        ? [
            {
              currentPeriodEndsAt: new FixtureDate("2026-11-24T22:30:00.000Z"),
              providerSubscriptionId: "equal-is-expired",
            },
          ]
        : [
            {
              currentPeriodEndsAt: null,
              providerSubscriptionId: "subscription-null-end",
            },
            {
              currentPeriodEndsAt: new FixtureDate("2027-01-01T00:00:00Z"),
              providerSubscriptionId: "subscription-later",
            },
          ];
    const api = execute(
      `${selected}\nreturn { createSupporterManagementLink };`,
      {
        Date: FixtureDate,
        Op: { or: "or" },
        SupporterCustomer: {
          async findOne({ where }) {
            trace.push(`customer:${where.subject}`);
            return scenario === "missing-customer"
              ? null
              : { id: "customer-1" };
          },
        },
        SupporterSubscription: {
          async findAll(input) {
            trace.push(`subscriptions:${JSON.stringify(input.order)}`);
            assert.equal(input.where.customerId, "customer-1");
            assert.equal(input.where.store, "rc_billing");
            return subscriptions;
          },
        },
        admitManagementAction: async (customerId, ip) => {
          trace.push(`admit:${customerId}:${ip}`);
        },
        createRevenueCatManagementUrl: async (subscriptionId) => {
          trace.push(`provider:${subscriptionId}`);
          return "https://billing.example.invalid/manage";
        },
        getRuntimeAuthority: async (subject) => {
          trace.push(`authority:${subject}`);
          return {
            scopes:
              scenario === "empty-authority"
                ? []
                : [
                    {
                      environment: "production",
                      providerProjectKey: "project",
                    },
                  ],
          };
        },
      },
      "supporter-management-service-selected.ts"
    );
    let value = "error";
    try {
      value = await api.createSupporterManagementLink(SUBJECT, "203.0.113.9");
    } catch (error) {
      assert.match(error.message, /Supporter|manageable/u);
    }
    rows.push(["service", scenario, value, trace.join(",")].join("\t"));
  }
  return rows;
}

// execute the actual RevenueCat management request and URL selector
async function revenueRows() {
  const selected = select(
    "server/lib/revenueCat.ts",
    new Set([
      "REVENUECAT_API_ORIGIN",
      "REVENUECAT_REQUEST_TIMEOUT_MS",
      "createRevenueCatManagementUrl",
      "getRequiredEnvironmentValue",
      "parseUrl",
      "revenueCatRequest",
    ])
  );
  const rows = [];
  for (const [scenario, payload] of [
    ["url", { url: "https://billing.example.invalid/one" }],
    ["fallback", { management_url: "https://billing.example.invalid/two" }],
    ["unsafe", { url: "http://billing.example.invalid/three" }],
  ]) {
    const trace = [];
    const api = execute(
      `${selected}\nreturn { createRevenueCatManagementUrl };`,
      {
        AbortSignal: {
          timeout(value) {
            trace.push(`timeout:${value}`);
            return { value };
          },
        },
        fetch: async (url, init) => {
          trace.push(`fetch:${url}`);
          trace.push(`accept:${init.headers.Accept}`);
          trace.push(`authorization:${init.headers.Authorization}`);
          return { json: async () => payload, ok: true, status: 200 };
        },
        process: {
          env: {
            REVENUECAT_PROJECT_ID: "project / one",
            REVENUECAT_V2_SECRET_API_KEY: "synthetic-secret",
          },
        },
      },
      "revenuecat-management-selected.ts"
    );
    let value = "error";
    try {
      value = await api.createRevenueCatManagementUrl("subscription / one");
    } catch (error) {
      assert.equal(error.message, "RevenueCat management URL was unavailable");
    }
    rows.push(["provider", scenario, value, trace.join(",")].join("\t"));
  }
  return rows;
}

// execute exact ECMAScript trim behavior used by switches and provider configuration
function trimRows() {
  const supporter = select("server/lib/supporter.ts", new Set(["isEnabled"]));
  const revenue = select(
    "server/lib/revenueCat.ts",
    new Set(["getRequiredEnvironmentValue"])
  );
  const rows = [];
  for (const [name, raw] of [
    ["nel", "\u0085true\u0085"],
    ["bom", "\uFEFFtrue\uFEFF"],
  ]) {
    const switchApi = execute(
      `${supporter}\nreturn { isEnabled };`,
      { process: { env: { FLAG: raw } } },
      "supporter-switch-selected.ts"
    );
    const configApi = execute(
      `${revenue}\nreturn { getRequiredEnvironmentValue };`,
      { process: { env: { VALUE: raw.replaceAll("true", "project") } } },
      "revenuecat-config-selected.ts"
    );
    rows.push(
      [
        "trim",
        name,
        switchApi.isEnabled("FLAG"),
        JSON.stringify(configApi.getRequiredEnvironmentValue("VALUE")),
      ].join("\t")
    );
  }
  return rows;
}

// execute the actual shared API error owner for provider status failures
function apiErrorRows() {
  const filename = path.join(ROOT, "server/lib/httpApiPolicy.ts");
  const transpiled = ts.transpileModule(readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
  });
  const module = { exports: {} };
  const load = (specifier) => {
    if (specifier === "./wsf/api") return { getWsfStatus: () => WSF };
    if (specifier === "cors")
      return () => assert.fail("cors not used by error oracle");
    if (specifier === "express-rate-limit") {
      return {
        rateLimit: () => assert.fail("limiter not used by error oracle"),
      };
    }
    assert.equal(specifier, "shared/lib/sailingRecommendationResponse");
    return {
      unavailableRecommendation: () =>
        assert.fail("recommendation not used by error oracle"),
    };
  };
  compileFunction(
    transpiled.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  const errorRows = [400, 401, 413, 415, 404, 503].map((status) => {
    const response = {
      body: null,
      headers: {},
      statusCode: 200,
      send(value) {
        this.body = value;
        return this;
      },
      set(name, value) {
        if (typeof name === "object") Object.assign(this.headers, name);
        else this.headers[name] = value;
        return this;
      },
      status(value) {
        this.statusCode = value;
        return this;
      },
      type(value) {
        this.headers["Content-Type"] = value;
        return this;
      },
    };
    module.exports.apiErrorHandler(
      { status },
      {
        baseUrl: "/api",
        method: "POST",
        originalUrl: "/api/supporter/management",
        path: "/supporter/management",
      },
      response,
      assert.fail
    );
    return [
      "api-error",
      status,
      response.statusCode,
      response.body.body.error,
      response.headers["Cache-Control"],
      response.headers["X-Robots-Tag"],
    ].join("\t");
  });
  const wrapped = {
    body: null,
    headers: { "X-Robots-Tag": "noindex, noarchive, nofollow" },
    statusCode: 200,
    json(value) {
      this.body = value;
      return this;
    },
    send(value) {
      this.body = value;
      return this;
    },
    set(name, value) {
      if (typeof name === "object") Object.assign(this.headers, name);
      else this.headers[name] = value;
      return this;
    },
    status(value) {
      this.statusCode = value;
      return this;
    },
    type(value) {
      this.headers["Content-Type"] = value;
      return this;
    },
  };
  module.exports.wrapApiResponse(
    { method: "POST", originalUrl: "/api/supporter/management" },
    wrapped,
    () => {}
  );
  wrapped.status(429).send({ error: "rate_limited" });
  const envelope = JSON.parse(wrapped.body);
  errorRows.push(
    [
      "wrapped-rate",
      wrapped.statusCode,
      envelope.body.error,
      wrapped.headers["Cache-Control"],
      wrapped.headers["X-Robots-Tag"],
    ].join("\t")
  );
  return errorRows;
}

async function main() {
  const lines = [
    ...(await controllerRows()),
    ...(await admissionRows()),
    ...(await serviceRows()),
    ...(await revenueRows()),
    ...trimRows(),
    ...apiErrorRows(),
  ];
  process.stdout.write(`${lines.join("\n")}\n`);
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
