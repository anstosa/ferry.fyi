"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHmac } = require("node:crypto");
const { readFileSync } = require("node:fs");
const net = require("node:net");
const process = require("node:process");
const { clearTimeout, setTimeout } = require("node:timers");
const oauth = require("express-oauth2-jwt-bearer");
const { version } = require("express-oauth2-jwt-bearer/package.json");

// prohibit all real sockets in the canonical-policy replay
function rejectSocket() {
  assert.fail("OAuth fixture must not create a network connection");
}
net.Server.prototype.listen = rejectSocket;
net.Socket.prototype.connect = rejectSocket;
assert.equal(version, "1.11.0");

// construct synthetic verifier inputs, never use application credentials
const key = "isolated fixture only; not an application credential";
const issuer = "https://fixture.invalid/";
const audience = "fixture-audience";
const verify = oauth.auth({
  issuer,
  audience,
  secret: key,
  tokenSigningAlg: "HS256",
});

// signed fixtures let the installed package complete token selection and claims processing
function signed(claims) {
  const header = Buffer.from('{"alg":"HS256"}').toString("base64url");
  const body = Buffer.from(
    JSON.stringify({
      iss: issuer,
      aud: audience,
      sub: "fixture-subject",
      exp: 4_102_444_800,
      ...claims,
    })
  ).toString("base64url");
  const bytes = `${header}.${body}`;
  return `${bytes}.${createHmac("sha256", key).update(bytes).digest("base64url")}`;
}

const tokens = {
  T: signed({}),
  B: signed({ cnf: { jkt: "fixture-thumbprint" } }),
  C: signed({ cnf: "not-an-object" }),
  O: signed({ cnf: {} }),
  J: signed({ cnf: { jkt: 123 } }),
  E: signed({ cnf: { jkt: "" } }),
  X: "not-a-jwt",
};
const basicChallenge =
  'Bearer realm="api", DPoP algs="RS256 RS384 RS512 PS256 PS384 PS512 ES256 ES256K ES384 ES512 EdDSA"';

// decode only deliberately synthetic transport forms
function value(input) {
  if (input === "-") return undefined;
  if (input === "EMPTY") return "";
  return input.replaceAll("~TAB~", "\t").replaceAll("~SP~", " ");
}

// expand only the final placeholder and preserve the original header spacing
function headerValue(input) {
  const source = value(input);
  // both undefined and empty headers need to reach the actual middleware as supplied
  if (!source) return source;
  const marker = source.at(-1);
  return Object.hasOwn(tokens, marker)
    ? source.slice(0, -1) + tokens[marker]
    : source;
}

// run the installed Express OAuth middleware without a server or app launcher
async function observe(request) {
  return await new Promise((resolve) => verify(request, {}, resolve));
}

// verify raw error statuses and challenge ordering before Ferry's API error policy
function classify(error, header) {
  const challenge = error.headers["WWW-Authenticate"];
  assert.ok(challenge.startsWith('Bearer realm="api"'));
  assert.notEqual(challenge.indexOf("DPoP"), -1);
  assert.equal(challenge.includes(tokens.T), false);
  assert.equal(challenge.includes(tokens.B), false);
  switch (error.code || "") {
    case "": {
      assert.equal(challenge, basicChallenge);
      assert.ok([400, 401].includes(error.status));
      return error.status === 401 ? "missing" : "request";
    }
    case "invalid_request": {
      assert.equal(error.status, 400);
      const multi =
        error.message === "More than one method used for authentication";
      const hasScheme = /^Bearer |^DPoP /i.test(header || "");
      assert.equal(challenge.includes('error="invalid_request"'), hasScheme);
      if (multi) return "multi";
      if (error.message.startsWith("DPoP proof requires the DPoP"))
        return "proof-requires-dpop";
      assert.equal(error.message, "Invalid HTTP method received in request");
      return "method";
    }
    case "invalid_token": {
      assert.equal(error.status, 401);
      assert.ok(challenge.includes('error="invalid_token"'));
      const dpop = /^DPoP /i.test(header || "");
      assert.equal(challenge.includes('DPoP error="invalid_token"'), dpop);
      const reasons = [
        ["DPoP-bound token requires", "bound-bearer"],
        [
          "JWT Access Token has no jkt confirmation claim",
          "missing-thumbprint",
        ],
        ['Invalid "cnf" confirmation claim structure', "invalid-confirmation"],
        ['Malformed "jkt" confirmation claim', "malformed-thumbprint"],
        ['Invalid "jkt" confirmation claim', "empty-thumbprint"],
      ];
      // anything else is a JWT cryptographic/compact-serialization rejection in this matrix
      return (
        reasons.find(([prefix]) => error.message.startsWith(prefix))?.[1] ??
        "bad-token"
      );
    }
    case "invalid_dpop_proof":
      assert.equal(error.status, 400);
      assert.ok(challenge.includes('DPoP error="invalid_dpop_proof"'));
      return error.message === "Multiple DPoP proofs are not allowed"
        ? "multiple-proofs"
        : "invalid-native-proof";
    default:
      assert.fail(`unexpected fixture error ${error.code}`);
  }
}

// replay the same cases as Rust using actual package status and signed fixtures
async function check() {
  const rows = readFileSync(
    "rust/src/http/oauth_token_policy_cases.tsv",
    "utf8"
  )
    .trimEnd()
    .split("\n");
  for (const row of rows) {
    const [label, method, incoming, query, body, form, proof, expected] =
      row.split("\t");
    const authorization = headerValue(incoming);
    const headers = {};
    // distinguish a missing header from a present empty header
    if (authorization !== undefined) headers.authorization = authorization;
    if (proof !== "-") headers.dpop = value(proof);
    const request = {
      headers,
      method: value(method),
      protocol: "https",
      url: "/api/user",
      get: (name) => (name === "Host" ? "fixture.invalid" : undefined),
      is: (type) => type === "urlencoded" && form === "yes",
      query: { access_token: tokens[query] ?? value(query) },
      body: { access_token: tokens[body] ?? value(body) },
    };
    const error = await observe(request);
    // the real package has verified the exact synthetic credential on success
    if (!error) {
      assert.equal(request.auth.token, tokens.T, label);
      const location =
        query === "T"
          ? "query"
          : form === "yes" && body === "T"
            ? "form"
            : "header";
      assert.equal(`ok-${location}`, expected, label);
    } else {
      assert.equal(request.auth, undefined, label);
      assert.equal(classify(error, authorization), expected, label);
    }
  }
  process.stdout.write(
    `OAuth token policy matched ${rows.length} installed Node cases\n`
  );
}

// never count a process with an unresolved fixture callback as success
const watcher = setTimeout(() => {
  throw new Error("OAuth replay timed out");
}, 2_000);
check()
  .finally(() => clearTimeout(watcher))
  .catch((error) => {
    process.stderr.write(`${error.stack}\n`);
    process.exitCode = 1;
  });
