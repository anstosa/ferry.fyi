"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const net = require("node:net");
const process = require("node:process");
const { clearTimeout, setTimeout } = require("node:timers");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

// reject network access rather than consulting a real identity provider
function noNetwork() {
  assert.fail("owner authorization oracle may not open a socket");
}
net.Socket.prototype.connect = noNetwork;
net.Server.prototype.listen = noNetwork;

// transpile the current controller with only explicit fake imports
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
  // fail closed on an unexpected runtime dependency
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

const SUBJECT = "auth0|owner";
let fixture;
let nowMs = 1_000;
const originalNow = Date.now;
Date.now = () => nowMs;

const authorization = loadTypeScript(
  "server/controllers/api/admin/authorization.ts",
  {
    "~/lib/auth0Admin": {
      // consume the next bounded Management API fixture result
      async getAuth0UserEmail(subject) {
        assert.equal(subject, SUBJECT);
        fixture.trace.push("email");
        const result = fixture.emails.shift();
        assert.notEqual(result, undefined, "unexpected email lookup");
        // preserve a fake provider rejection
        if (result instanceof Error) throw result;
        return result;
      },
      // consume the next bounded user-info fixture result
      async getAuth0UserInfo(accessToken) {
        assert.equal(accessToken, "validated-owner-token");
        fixture.trace.push("userinfo");
        const result = fixture.userInfo.shift();
        assert.notEqual(result, undefined, "unexpected user-info lookup");
        // preserve a fake provider rejection
        if (result instanceof Error) throw result;
        return result;
      },
    },
  }
);

// build a fake user-info result without credentials or provider calls
function identityResult(value) {
  const identity = (email, subject = SUBJECT) => ({
    ...(email === undefined ? {} : { email }),
    subject,
  });
  switch (value) {
    case "owner":
      return identity("anstosa@gmail.com");
    case "owner-uppercase":
      return identity("ANSTOSA@gmail.com");
    case "subject-mismatch":
      return identity("anstosa@gmail.com", "auth0|someone-else");
    case "other":
      return identity("other@example.com");
    case "absent":
      return identity(undefined);
    case "error":
      return new Error("userinfo unavailable");
    case "unused":
      return undefined;
    default:
      assert.fail(`unknown identity fixture ${value}`);
  }
}

// build a fake Management API result
function emailResult(value) {
  switch (value) {
    case "owner":
      return "anstosa@gmail.com";
    case "owner-uppercase":
      return "ANSTOSA@gmail.com";
    case "other":
      return "other@example.com";
    case "absent":
      return null;
    case "error":
      return new Error("email unavailable");
    case "unused":
      return undefined;
    default:
      assert.fail(`unknown email fixture ${value}`);
  }
}

// invoke the real middleware with a previously validated Auth0 user
async function invoke(options = {}) {
  const subject = options.subject ?? SUBJECT;
  const token = Object.hasOwn(options, "token")
    ? options.token
    : "validated-owner-token";
  return new Promise((resolve, reject) => {
    const request = {
      auth: {
        payload: { sub: subject },
        ...(token === undefined ? {} : { token }),
      },
    };
    const response = {
      status(status) {
        return {
          send(body) {
            resolve({ body, status });
          },
        };
      },
    };
    authorization.requireOwnerAdmin(request, response, (error) => {
      // surface unexpected middleware errors to the oracle
      if (error) reject(error);
      else resolve({ status: "continue" });
    });
  });
}

// normalize an observed middleware result for shared fixture comparison
function resultKey(result) {
  return result.status === "continue" ? "continue" : String(result.status);
}

// compare exact retry, fallback, mismatch, and error behavior
async function checkCases() {
  const rows = readFileSync("rust/src/http/application_owner_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // isolate the module-level cache before every behavior case
  for (const row of rows) {
    const [label, token, userInfo, email, expected, trace] = row.split("\t");
    authorization.clearOwnerAdminVerificationCache();
    fixture = {
      emails: [emailResult(email)].filter((value) => value !== undefined),
      trace: [],
      userInfo: userInfo
        .split(",")
        .map(identityResult)
        .filter((value) => value !== undefined),
    };
    const actual = await invoke({
      token: token === "token" ? "validated-owner-token" : undefined,
    });
    assert.equal(resultKey(actual), expected, label);
    assert.equal(fixture.trace.join(","), trace, label);
    // check the exact public denial body
    if (expected === "403") {
      assert.deepEqual(actual.body, { error: "Administrator access required" });
    }
    // check the exact public unavailable body
    if (expected === "503") {
      assert.deepEqual(actual.body, {
        error: "Administrator identity verification unavailable",
      });
    }
  }
  process.stdout.write(
    `Owner authorization matched ${rows.length} Node cases\n`
  );
}

// prove positive TTL and fail-closed non-owner cache behavior
async function checkCache() {
  authorization.clearOwnerAdminVerificationCache();
  nowMs = 1_000;
  fixture = {
    emails: [new Error("email unavailable")],
    trace: [],
    userInfo: [
      identityResult("owner"),
      new Error("userinfo unavailable"),
      new Error("userinfo unavailable"),
    ],
  };
  assert.equal(resultKey(await invoke()), "continue");
  nowMs = 300_999;
  assert.equal(resultKey(await invoke()), "continue");
  assert.deepEqual(fixture.trace, ["userinfo"]);
  nowMs = 301_000;
  assert.equal(resultKey(await invoke()), "503");
  assert.deepEqual(fixture.trace, [
    "userinfo",
    "userinfo",
    "userinfo",
    "email",
  ]);

  authorization.clearOwnerAdminVerificationCache();
  fixture = {
    emails: [],
    trace: [],
    userInfo: [identityResult("other"), identityResult("other")],
  };
  assert.equal(resultKey(await invoke()), "403");
  assert.equal(resultKey(await invoke()), "403");
  assert.deepEqual(fixture.trace, ["userinfo", "userinfo"]);
  process.stdout.write("Owner authorization cache boundaries matched Node\n");
}

// prove same-subject lookups share only the active provider promise
async function checkSingleFlight() {
  authorization.clearOwnerAdminVerificationCache();
  let resolveIdentity;
  fixture = {
    emails: [],
    trace: [],
    userInfo: [
      new Promise((resolve) => {
        resolveIdentity = resolve;
      }),
    ],
  };
  const first = invoke();
  const second = invoke();
  await Promise.resolve();
  assert.deepEqual(fixture.trace, ["userinfo"]);
  resolveIdentity(identityResult("owner"));
  assert.deepEqual((await Promise.all([first, second])).map(resultKey), [
    "continue",
    "continue",
  ]);

  authorization.clearOwnerAdminVerificationCache();
  let resolveFirstSubject;
  let resolveSecondSubject;
  fixture = {
    emails: [],
    trace: [],
    userInfo: [
      new Promise((resolve) => {
        resolveFirstSubject = resolve;
      }),
      new Promise((resolve) => {
        resolveSecondSubject = resolve;
      }),
    ],
  };
  const firstSubject = invoke({ subject: "auth0|one" });
  const secondSubject = invoke({ subject: "auth0|two" });
  await Promise.resolve();
  assert.deepEqual(fixture.trace, ["userinfo", "userinfo"]);
  resolveFirstSubject({ email: "anstosa@gmail.com", subject: "auth0|one" });
  resolveSecondSubject({ email: "anstosa@gmail.com", subject: "auth0|two" });
  assert.deepEqual(
    (await Promise.all([firstSubject, secondSubject])).map(resultKey),
    ["continue", "continue"]
  );

  authorization.clearOwnerAdminVerificationCache();
  let rejectIdentity;
  const pending = new Promise((_resolve, reject) => {
    rejectIdentity = reject;
  });
  fixture = {
    emails: [new Error("management unavailable")],
    trace: [],
    userInfo: [pending, pending],
  };
  const failedFirst = invoke();
  const failedSecond = invoke();
  await Promise.resolve();
  rejectIdentity(new Error("userinfo unavailable"));
  assert.deepEqual(
    (await Promise.all([failedFirst, failedSecond])).map(resultKey),
    ["503", "503"]
  );
  fixture.userInfo.push(identityResult("owner"));
  assert.equal(resultKey(await invoke()), "continue");
  assert.deepEqual(fixture.trace, [
    "userinfo",
    "userinfo",
    "email",
    "userinfo",
  ]);
  process.stdout.write("Owner authorization single-flight matched Node\n");
}

// fail if an expected middleware completion never arrives
const watchdog = setTimeout(() => {
  throw new Error("owner authorization fixture did not resolve");
}, 2_000);
checkCases()
  .then(checkCache)
  .then(checkSingleFlight)
  .finally(() => {
    Date.now = originalNow;
    clearTimeout(watchdog);
  })
  .catch((error) => {
    process.stderr.write(`${error.stack}\n`);
    process.exitCode = 1;
  });
