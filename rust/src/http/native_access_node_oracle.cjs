"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const process = require("node:process");
const express = require("express");
const { loadSource } = require("./native_ingress_gate_node_oracle.cjs");

const MOUNT = "/api/leaderboards/native";
const TOKEN = "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";
const DIGEST = "a123456789abcdef".repeat(4);
const contracts = loadSource("shared/contracts/leaderboards.ts", {});

// observe only fixture ports; production dependencies must remain inert
function unexpected() {
  assert.fail("native access fixture unexpectedly reached a production dependency");
}

// pass only the exact fields used to verify a credential at this boundary
function fixtureAuthentication(routeClass, scope) {
  if (routeClass === "outage") throw new Error("synthetic unavailable");
  if (routeClass === "revoked") {
    return { authenticated: false, outcome: "enrollment_revoked", serverPolicyGeneration: 7 };
  }
  if (routeClass === "expired-invalid-generation") {
    return { authenticated: false, outcome: "enrollment_expired", serverPolicyGeneration: Infinity };
  }
  return {
    authenticated: true,
    context: {
      enrollmentId: "synthetic-enrollment",
      enrollmentLimiterDigest: routeClass === "bad-digest" ? "bad" : DIGEST,
      platform: "ios",
      scopes: routeClass === "bad-scope" ? [] : [scope],
      serverPolicyGeneration: routeClass === "bad-generation" ? Number.MAX_SAFE_INTEGER + 1 : 7,
      subject: routeClass === "bad-subject" ? "" : "synthetic-subject",
    },
  };
}

// exercise the exact revoke response and native error handler with inert rejected or malformed results
function fixtureRevoke(scenario, authentication) {
  const response = {
    revoked: true,
    schemaVersion: contracts.AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    serverPolicyGeneration: authentication.serverPolicyGeneration,
  };
  switch (scenario) {
    case "revoke-committed": response.serverPolicyGeneration++; break;
    case "revoke-bad-schema": response.schemaVersion++; break;
    case "revoke-false": response.revoked = false; break;
    case "revoke-extra": response.extra = true; break;
    case "revoke-missing": delete response.serverPolicyGeneration; break;
    case "revoke-null": response.serverPolicyGeneration = null; break;
    case "revoke-unsafe": response.serverPolicyGeneration = Number.MAX_SAFE_INTEGER + 1; break;
    case "revoke-negative-zero": response.serverPolicyGeneration = -0; break;
    case "revoke-unavailable": throw new Error("opaque synthetic failure");
    case "revoke-malformed": throw Object.assign(new Error("opaque synthetic failure"), { status: 400 });
    case "revoke-too-large": throw Object.assign(new Error("opaque synthetic failure"), { status: 413 });
    default: break;
  }
  return response;
}

// run the real nested router against the supplied synthetic access outcome
function makeApplication(scenario, trace) {
  const { createAutomaticLeaderboardNativeRouter } = loadSource(
    "server/controllers/api/leaderboardAutomaticNative.ts",
    {
      express: {
        Router: express.Router,
        // start at access after supplying an already valid candidate object
        json() {
          return (request, _response, next) => {
            request.body = { fixture: "valid-candidate" };
            next();
          };
        },
      },
      sequelize: {},
      "shared/contracts/leaderboards": contracts,
      "shared/lib/leaderboardAutomaticContracts": {
        // check that the router reaches semantic admission before its access stages
        parseAutomaticCheckinCandidateV1(value) {
          assert.deepEqual(value, { fixture: "valid-candidate" });
          assert.deepEqual(trace, []);
          return value;
        },
        parseAutomaticCheckinResponseV1: (value) => value,
        parseAutomaticNativeConfigV1: (value) => value,
        parseAutomaticNativePolicyStatusV1: (value) => value,
      },
      "~/lib/db": { db: { query: unexpected } },
      "~/lib/httpApiPolicy": {
        // exactly trace which installed limiter would be called and with which key class
        createAutomaticNativeRateLimitMiddleware({ routeClass, keyGenerator, handler }) {
          return (request, response, next) => {
            trace.push(routeClass);
            // all enrollment phases require the verified digest already in router custody
            if (routeClass.startsWith("enrollment-")) {
              assert.equal(keyGenerator(request), DIGEST);
            } else {
              assert.equal(keyGenerator, undefined);
            }
            // use the real route-local rate-denial handler
            if (routeClass === scenario) handler(request, response, next);
            else next();
          };
        },
      },
      "~/services/leaderboardAutomaticCandidateReceipts": {
        createLeaderboardAutomaticCandidateHandler: unexpected,
      },
      "~/services/leaderboardAutomaticEnrollment": {},
      "~/services/leaderboardAutomaticNativeConfig": {},
      "~/services/leaderboardAutomaticTerminalProof": {
        createLeaderboardAutomaticTerminalProofEvaluator: () => unexpected,
      },
    }
  );
  // inspect only the authorized application context
  function handled({ authentication }) {
    trace.push("handler");
    return { fixture: "handled", credited: false, serverPolicyGeneration: authentication.serverPolicyGeneration };
  }
  const app = express();
  app.disable("x-powered-by");
  app.use(MOUNT, createAutomaticLeaderboardNativeRouter({
    enforceHttps: true,
    enforceOrigin: true,
    trustedOrigin: "https://ferry.fyi",
    // bind the exact requested scope, with no account or database access
    authenticate: async ({ requiredScope, token }) => {
      assert.equal(token, TOKEN);
      trace.push(`auth:${requiredScope}`);
      return fixtureAuthentication(scenario, requiredScope);
    },
    getConfig: handled,
    getStatus: handled,
    handleCandidate: handled,
    // the router still validates the actual complete revoke response
    revoke: ({ authentication }) => {
      trace.push("handler");
      return fixtureRevoke(scenario, authentication);
    },
  }));
  return app;
}

// run one request through the real router without a listener or socket I/O
async function observe(line) {
  const [label, endpoint, credential, scenario] = line.split("\t");
  const [method, suffix] = {
    config: ["GET", "/config"],
    status: ["GET", "/status"],
    revoke: ["DELETE", "/enrollment"],
    candidate: ["POST", "/candidates"],
  }[endpoint];
  const headers = { host: "ferry.fyi", "content-type": "application/json", "content-length": "2" };
  // distinguish absent from malformed opaque bearer syntax
  if (credential !== "missing") {
    headers.authorization = {
      valid: `Bearer ${TOKEN}`,
      lower: `bearer ${TOKEN}`,
      padding: `Bearer ${TOKEN}=`,
      short: `Bearer ${TOKEN.slice(1)}`,
    }[credential];
  }
  const trace = [];
  const app = makeApplication(scenario, trace);
  const request = Object.assign(Object.create(express.request), {
    method, url: MOUNT + suffix, headers, socket: { encrypted: true },
  });
  const output = new Map();
  const terminal = await new Promise((resolve, reject) => {
    const response = Object.assign(Object.create(express.response), {
      statusCode: 200,
      req: request,
      // retain the real Express writes without opening a transport
      setHeader(key, value) { output.set(key.toLowerCase(), value); },
      getHeader(key) { return output.get(key.toLowerCase()); },
      json(body) {
        assert.equal(output.get("cache-control"), "no-store");
        assert.equal(output.get("x-robots-tag"), "noindex, noarchive");
        const challenge = output.get("www-authenticate") ?? "-";
        const generation = body.serverPolicyGeneration ?? "-";
        const wire = body.fixture === "handled" || body.revoked === true ? "handled" :
          body.outcome ? `candidate:${body.outcome}` : `native:${body.error}`;
        resolve(`${this.statusCode}:${wire}:${generation}:${challenge}`);
        return this;
      },
    });
    request.res = response;
    app.handle(request, response, (error) => reject(error ?? new Error("native fixture fell through")));
  });
  return `${label}\t${terminal}\t${trace.join(",")}\n`;
}

// emit the access outcomes in the same fixture order used by Rust
async function main() {
  const cases = readFileSync("rust/src/http/native_access_cases.tsv", "utf8").trimEnd().split("\n");
  // each request gets an independent router and inert state
  for (const line of cases) process.stdout.write(await observe(line));
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
