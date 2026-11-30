"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { readFileSync } = require("node:fs");
const net = require("node:net");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { ipKeyGenerator, rateLimit } = require("express-rate-limit");
const ts = require("typescript");

// the installed limiter only sees fake requests, clocks, and a timer registration
function noNetwork() {
  assert.fail("rate limit oracle uses no listeners or socket connections");
}

net.Server.prototype.listen = noNetwork;
net.Socket.prototype.connect = noNetwork;

// load only static policy literals and the exact current middleware constructors
function loadPolicy(fakeRateLimit, environment) {
  const source = ts.createSourceFile(
    "httpApiPolicy.ts",
    readFileSync("/fixture/httpApiPolicy.ts", "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
  const names = [
    "API_RATE_LIMITS",
    "AUTOMATIC_NATIVE_RATE_LIMITS",
    "asPositiveInteger",
    "normalizeApiPathname",
    "pathnameFor",
    "classifyApiRequest",
    "createLimiter",
    "createApiRateLimitMiddleware",
    "createAutomaticNativeRateLimitMiddleware",
  ];
  const decls = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const bindings = names.map((name) => {
    const matches = decls.filter((decl) => decl.name.getText() === name);
    assert.equal(matches.length, 1);
    assert.ok(matches[0].initializer);
    return `const ${name} = ${matches[0].initializer.getText()};`;
  });
  const { outputText } = ts.transpileModule(
    [
      ...bindings,
      "return { API_RATE_LIMITS, AUTOMATIC_NATIVE_RATE_LIMITS, createApiRateLimitMiddleware, createAutomaticNativeRateLimitMiddleware };",
    ].join("\n"),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
    }
  );
  return compileFunction(outputText, ["rateLimit", "process"])(fakeRateLimit, {
    env: environment,
  });
}

// preserve explicit js and non-js whitespace while keeping the tsv plain
function fixtureValue(value) {
  const replacements = {
    "-": undefined,
    EMPTY: "",
    BOM: "\uFEFF25\u00A0",
    NEL: "\u008525",
  };
  return Object.hasOwn(replacements, value) ? replacements[value] : value;
}

// exercise the actual selector and option fields without starting policy timers
function makeFixturePolicies() {
  const environment = Object.create(null);
  let observed;
  // capture which limiter the source dispatcher invoked for this route
  function fakeRateLimit(options) {
    return (_request, _response, next) => {
      assert.equal(observed, undefined);
      observed = options;
      next();
    };
  }
  const reference = loadPolicy(fakeRateLimit, environment);
  const ordinaryRequests = {
    "paid-provider": ["POST", "/api/sailing-recommendations"],
    "ad-measurement": ["POST", "/api/ads/event"],
    "anonymous-read": ["GET", "/api/schedule"],
    "sensitive-lookup": ["DELETE", "/api/user"],
    "upstream-refresh": ["POST", "/api/vessels/refresh"],
    ota: ["POST", "/api/ota/manifest"],
    authenticated: ["GET", "/api/user"],
    "automatic-native": ["POST", "/api/leaderboards/native/candidates"],
  };

  // use just the synthetic config entry for this route and compare public options
  return (scope, value) => {
    const ordinary = Object.hasOwn(ordinaryRequests, scope);
    const policy = ordinary
      ? reference.API_RATE_LIMITS[scope]
      : reference.AUTOMATIC_NATIVE_RATE_LIMITS[scope];
    // choose only the environment key owned by the current route
    if (policy) {
      environment[policy.limitEnv] = fixtureValue(value);
    }
    observed = undefined;
    let continued = false;
    // capture successful dispatch when the selected fake middleware delegates
    const next = () => {
      continued = true;
    };
    // the real ordinary middleware decides which classes have their own instance
    if (ordinary) {
      const [method, path] = ordinaryRequests[scope];
      reference.createApiRateLimitMiddleware()(
        { method, originalUrl: path, path },
        {},
        next
      );
    } else {
      assert.ok(policy);
      reference.createAutomaticNativeRateLimitMiddleware({ routeClass: scope })(
        {},
        {},
        next
      );
    }
    assert.ok(continued);
    // classes whose limiter is owned elsewhere never call the ordinary limiter
    if (!observed) {
      assert.equal(policy, undefined);
      return ["unlimited"];
    }
    return [
      observed.identifier,
      policy.limitEnv,
      observed.limit,
      observed.windowMs,
      observed.legacyHeaders,
      observed.standardHeaders,
    ];
  };
}

// run the real installed memory store and header generation without timer or I/O
async function main() {
  const config = makeFixturePolicies();
  const saved = {
    now: Date.now,
    set: globalThis.setInterval,
    clear: globalThis.clearInterval,
  };
  let clock = 0;
  let rotate;
  let unrefd = false;
  Date.now = () => clock;
  globalThis.setInterval = (callback, wait) => {
    assert.equal(wait, 60_000);
    assert.equal(rotate, undefined);
    rotate = callback;
    return {
      // record that the existing store does not hold startup open
      unref() {
        unrefd = true;
      },
    };
  };
  globalThis.clearInterval = () => {
    rotate = undefined;
  };
  try {
    const limiter = rateLimit({
      handler(_request, response) {
        response.blocked = true;
      },
      identifier: "anonymous-read",
      legacyHeaders: false,
      limit: 2,
      standardHeaders: "draft-8",
      validate: false,
      windowMs: 60_000,
    });
    assert.ok(unrefd);
    const lines = readFileSync("/fixture/rate_limit_cases.tsv", "utf8")
      .trimEnd()
      .split("\n");
    // drive the installed limiter with trusted test addresses and a fixed clock
    for (const line of lines) {
      const [kind, id, a, b, c] = line.split("\t");
      let fields;
      // metadata, key grouping and store over-time behavior use the same matrix
      if (kind === "policy") {
        fields = config(a, b);
      } else if (kind === "ip") {
        assert.ok(net.isIP(a));
        fields = [ipKeyGenerator(a)];
      } else if (kind === "rotate") {
        clock = Number(a);
        rotate();
        fields = ["rotate"];
      } else {
        assert.equal(kind, "hit");
        clock = Number(a);
        const request = { ip: b };
        const headers = new Map();
        const response = {
          blocked: false,
          // preserve lower-case lookup while matching the real append API
          append(name, value) {
            assert.ok(!headers.has(name));
            headers.set(name, value);
          },
          // Retry-After is set only after the selected quota is exceeded
          setHeader(name, value) {
            assert.equal(name, "Retry-After");
            headers.set(name, value);
          },
        };
        let continued = false;
        await limiter(request, response, (error) => {
          assert.equal(error, undefined);
          continued = true;
        });
        assert.notEqual(response.blocked, continued);
        const { key, used, resetTime } = request.rateLimit;
        const digest = createHash("sha256")
          .update(key)
          .digest("hex")
          .slice(0, 12);
        assert.equal(digest, { IPV4: "2a1f28f203f6", IPV6: "c906517966d4" }[c]);
        fields = [
          key,
          used,
          resetTime.getTime(),
          headers.get("RateLimit"),
          headers.get("RateLimit-Policy"),
          headers.get("Retry-After") ?? "-",
        ];
      }
      process.stdout.write(`${[id, ...fields].join("\t")}\n`);
    }
  } finally {
    Date.now = saved.now;
    globalThis.setInterval = saved.set;
    globalThis.clearInterval = saved.clear;
  }
}

// exit unsuccessfully if the fixture observes any unexpected effects
main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
