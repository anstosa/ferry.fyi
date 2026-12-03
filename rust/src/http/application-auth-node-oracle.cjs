"use strict";

const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const { readFileSync } = require("node:fs");
const net = require("node:net");
const process = require("node:process");
const { clearTimeout, setTimeout } = require("node:timers");
const { compileFunction } = require("node:vm");
const ts = require("typescript");
const oauth = require("express-oauth2-jwt-bearer");

// these real source closures must stay entirely inside the process
function noNetwork() {
  assert.fail("application auth oracle may not open a socket");
}
net.Socket.prototype.connect = noNetwork;
net.Server.prototype.listen = noNetwork;

// bind only the approved fixture adapters, including dynamic imports
function loadTypeScript(filename, imports) {
  const source = readFileSync(filename, "utf8");
  const compiled = ts.transpileModule(source, {
    fileName: filename,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  });
  const exports = {};
  // reject unexpected side effects rather than loading the real dependency
  function load(specifier) {
    assert.ok(
      Object.hasOwn(imports, specifier),
      `unexpected import ${specifier}`
    );
    return imports[specifier];
  }
  compileFunction(compiled.outputText, ["require", "exports"], { filename })(
    load,
    exports
  );
  return exports;
}

const REQUIRED = "required";
const OPTIONAL = "optional";
const SUBJECT = "auth0|fixture";
let fixture;

const application = loadTypeScript("server/controllers/api/auth.ts", {
  "~/lib/auth0Config": {
    getAuth0IssuerUrls: () => ["https://fixture.invalid/"],
  },
  "~/lib/admin/sessionRevocation": {
    // record the watermark invocation only for a verified string subject
    async isApplicationTokenRevoked(subject, iat) {
      assert.equal(subject, fixture.subject);
      fixture.trace.push(`revoke:${iat}`);
      assert.notEqual(fixture.outcome, "revoke-error", "revocation");
      return fixture.outcome === "revoked";
    },
  },
  "express-oauth2-jwt-bearer": {
    // capture construction and inject an explicit outcome per validation mode
    auth(options) {
      assert.deepEqual(options.mcd.issuers, ["https://fixture.invalid/"]);
      assert.equal(options.audience, "fixture-audience");
      return (request, _response, next) => {
        fixture.trace.push("validate");
        assert.equal(
          options.authRequired === false ? OPTIONAL : REQUIRED,
          fixture.mode
        );
        assert.equal(
          request.query?.access_token,
          fixture.location === "query" ? "query-token" : undefined
        );
        assert.equal(
          request.body?.access_token,
          fixture.location === "body" ? "body-token" : undefined
        );
        assert.equal(
          request.get("dpop"),
          fixture.location === "dpop" ? "proof" : undefined
        );
        // a required verifier failure is delivered to the shared error handler
        if (fixture.outcome === "jwt") {
          next(new Error("jwt"));
          return;
        }
        request.auth = { payload: { sub: fixture.subject, iat: fixture.iat } };
        next();
      };
    },
  },
});

// drive the checked-in callback middleware using deterministic local values
async function checkMiddleware() {
  const rows = readFileSync("rust/src/http/application_auth_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // preserve original effect order as well as the route outcome
  for (const row of rows) {
    const [
      label,
      mode,
      header,
      location,
      subject,
      iat,
      outcome,
      expected,
      trace,
    ] = row.split("\t");
    fixture = {
      mode,
      location,
      subject: { present: SUBJECT, empty: "", absent: undefined }[subject],
      iat: iat === "-" ? undefined : Number(iat),
      outcome,
      trace: [],
    };
    const middleware =
      mode === REQUIRED
        ? application.requireAuth
        : application.assignOptionalAuthUser;
    const authorization = {
      absent: undefined,
      empty: "",
      header: "Bearer fake",
    }[header];
    const actual = await new Promise((resolve) => {
      const request = {
        get: (name) =>
          name === "authorization"
            ? authorization
            : location === "dpop"
              ? "proof"
              : undefined,
        query: location === "query" ? { access_token: "query-token" } : {},
        body: location === "body" ? { access_token: "body-token" } : {},
      };
      const response = {
        locals: {},
        // capture the exact local unauthorized body without running Express
        status(status) {
          assert.equal(status, 401, label);
          return {
            // the middleware owns this unwrapped error body
            send(body) {
              assert.deepEqual(body, { error: "unauthorized" }, label);
              resolve("unauthorized");
            },
          };
        },
      };
      // observe middleware completion only after it publishes response locals
      middleware(request, response, (error) => {
        if (error) {
          resolve(`error:${error.message}`);
        } else if (Object.hasOwn(response.locals, "user")) {
          assert.equal(response.locals.user.sub, fixture.subject);
          resolve(`user:${response.locals.user.iat}`);
        } else {
          resolve("anonymous");
        }
      });
    });
    assert.equal(actual, expected, label);
    assert.equal(fixture.trace.join(","), trace === "-" ? "" : trace, label);
  }
  process.stdout.write(`Application auth matched ${rows.length} Node cases\n`);
}

// prove the installed optional library distinguishes no auth from an actual error
async function checkRealOptionalVerifier() {
  const validate = oauth.auth({
    issuer: "https://fixture.invalid/",
    audience: "fixture-audience",
    tokenSigningAlg: "HS256",
    secret: "local-fixture-key-that-is-not-an-application-credential",
    authRequired: false,
  });
  const authorization = "Bearer not-a-jwt";
  const request = {
    protocol: "https",
    url: "/api/ads",
    method: "GET",
    query: {},
    body: {},
    headers: { authorization },
    get: (name) => (name === "Host" ? "fixture.invalid" : undefined),
    is: () => false,
  };
  await new Promise((resolve, reject) =>
    validate(request, {}, (error) => {
      if (error) reject(error);
      else resolve();
    })
  );
  assert.equal(request.auth, undefined);
}

// invoke the real read/mutation-lock closures with fake database rows only
async function checkWatermarks() {
  const op = Symbol("less or equal");
  const transaction = { LOCK: { UPDATE: "UPDATE" } };
  const key = "fixture revocation key";
  const digest = crypto.createHmac("sha256", key).update(SUBJECT).digest();
  let trace = [];
  let expiry = 10_001;
  let fail = null;
  let expectedWrite;
  const revocations = loadTypeScript("server/lib/admin/sessionRevocation.ts", {
    crypto,
    sequelize: { Op: { lte: op } },
    "~/models/AdminSessionRevocation": {
      AdminSessionRevocation: {
        // observe existing lazy expiry cleanup without touching a database
        async destroy({ where }) {
          trace.push("cleanup");
          assert.equal(where.expiresAt[op].getTime(), 10_000);
          assert.notEqual(fail, "cleanup", "cleanup");
        },
        // observe only digest-based lookups and the transaction lock choice
        async findByPk(subjectHash, options) {
          assert.equal(subjectHash, digest.toString("hex"));
          if (options.lock) {
            assert.equal(options.transaction, transaction);
            assert.equal(options.lock, transaction.LOCK.UPDATE);
          }
          trace.push(options.lock ? "lock-read" : "read");
          assert.notEqual(fail, "read", "read");
          return { expiresAt: new Date(expiry), revokedAfter: new Date(5_000) };
        },
        // keep all upserts inside the synthetic store and check caller ownership
        async upsert(values, options) {
          trace.push("upsert");
          assert.equal(values.subjectHash, digest.toString("hex"));
          assert.equal(values.revokedAfter.getTime(), 10_000);
          assert.equal(values.expiresAt.getTime(), expectedWrite.expires);
          assert.equal(options?.transaction, expectedWrite.tx);
          assert.notEqual(fail, "write", "write");
        },
      },
    },
    "~/lib/db": {
      db: {
        // observe both signed integer keys and the original transaction identity
        async query(sql, options) {
          assert.equal(
            sql,
            "SELECT pg_advisory_xact_lock(:firstKey, :secondKey)"
          );
          assert.equal(options.transaction, transaction);
          assert.deepEqual(options.replacements, {
            firstKey: digest.readInt32BE(0),
            secondKey: digest.readInt32BE(4),
          });
          trace.push("advisory");
        },
      },
    },
  });
  const rows = [
    [true, null, 10001, undefined, false, 5, true, ["cleanup", "read"]],
    [true, null, 10001, undefined, false, 5.001, false, ["cleanup", "read"]],
    [true, null, 10000, transaction, true, 0, false, ["lock-read"]],
    [true, null, 10001, transaction, true, 0, true, ["lock-read"]],
    [true, null, 10001, transaction, false, 1, true, ["read"]],
    [false, null, 10001, undefined, false, 0, false, []],
    [true, "cleanup", 10001, undefined, false, 2, null, ["cleanup"]],
    [true, "read", 10001, transaction, false, 2, null, ["read"]],
  ];
  // exercise expiry and error boundaries independently of the Rust port
  for (const [
    configured,
    error,
    expires,
    tx,
    lock,
    iat,
    expected,
    steps,
  ] of rows) {
    if (configured) process.env.AUTH0_SERVER_SECRET = key;
    else delete process.env.AUTH0_SERVER_SECRET;
    trace = [];
    expiry = expires;
    fail = error;
    const result = revocations.isApplicationTokenRevoked(
      SUBJECT,
      iat,
      new Date(10_000),
      tx,
      lock
    );
    if (error) await assert.rejects(result, new RegExp(error));
    else assert.equal(await result, expected);
    assert.deepEqual(trace, steps);
  }
  trace = [];
  await revocations.lockSubjectAuthorization(SUBJECT, transaction);
  assert.deepEqual(trace, ["advisory"]);
  const writes = [
    [true, undefined, 86_410_000, undefined, null],
    [true, "0x10", 26_000, transaction, null],
    [true, "1.5", 86_410_000, transaction, null],
    [false, "25", undefined, undefined, "not configured"],
    [true, "5", 15_000, undefined, "write"],
  ];
  // use the canonical default/normalization and inspect the committed projection
  for (const [configured, lifetime, expires, tx, error] of writes) {
    if (configured) process.env.AUTH0_SERVER_SECRET = key;
    else delete process.env.AUTH0_SERVER_SECRET;
    if (lifetime === undefined)
      delete process.env.APPLICATION_TOKEN_MAX_AGE_SECONDS;
    else process.env.APPLICATION_TOKEN_MAX_AGE_SECONDS = lifetime;
    expectedWrite = { expires, tx };
    fail = error;
    trace = [];
    const result = revocations.revokeApplicationTokens(
      SUBJECT,
      new Date(10_000),
      tx
    );
    if (error) await assert.rejects(result, new RegExp(error));
    else {
      assert.deepEqual(await result, {
        expiresAt: new Date(expires).toISOString(),
        status: "complete",
      });
    }
    assert.deepEqual(trace, configured ? ["upsert"] : []);
  }
  process.stdout.write(
    `Application revocation matched ${rows.length} read and ${writes.length} write Node cases plus advisory keys\n`
  );
}

// fail if an expected middleware completion never arrives
const watchdog = setTimeout(() => {
  throw new Error("application auth fixture did not resolve");
}, 2_000);
checkMiddleware()
  .then(checkRealOptionalVerifier)
  .then(checkWatermarks)
  .finally(() => clearTimeout(watchdog))
  .catch((error) => {
    process.stderr.write(`${error.stack}\n`);
    process.exitCode = 1;
  });
