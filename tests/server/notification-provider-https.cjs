"use strict";

const assert = require("node:assert/strict");
const { fork } = require("node:child_process");
const { generateKeyPairSync, verify } = require("node:crypto");
const { once } = require("node:events");
const { readFileSync } = require("node:fs");
const { createServer: createProxy } = require("node:http");
const { createServer: createProvider } = require("node:https");
const { connect } = require("node:net");
const { join, resolve } = require("node:path");

const root = resolve(__dirname, "../..");
const project = "notification-fixture";
const email = "fixture@notification-fixture.iam.gserviceaccount.com";
const accessToken = "loopback-oauth-access";
const oauth = "oauth2.googleapis.com";
const fcm = "fcm.googleapis.com";
const sender = "auth0|https-fixture";
const expectedMessages = [
  "accepted", "retry", "retry", "paused", "rotate", "verified-rotate", "proof-new-target",
  "checked-rotated", "hung", "malformed",
  "unregistered", "redirect", "oversized", "rollback", "proof-retry", "fair-phase", "proof-retry",
  "proof-retry", "proof-retry", "proof-retry", "runner-legacy", "runner-phase", "runner-legacy",
  "runner-successor", "runner-stop", "tls-fresh-ttl", "tls-stop-mixed", "tls-follow-mixed"
];
const gatedSends = new Set(["tls-fresh-ttl", "tls-stop-mixed", "tls-follow-mixed"]);

// listen only on an ephemeral loopback port
async function listen(server) {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return server.address().port;
}

// read only a bounded provider request
async function readBody(request) {
  let body = "";
  request.setEncoding("utf8");
  // cap assertion and message bytes
  for await (const chunk of request) {
    body += chunk;
    assert.ok(body.length <= 8192);
  }
  return body;
}

// send a small json fixture response
function respond(response, code, body, close = false) {
  response.writeHead(code, {
    "Content-Type": "application/json",
    ...(close ? { Connection: "close" } : {})
  });
  response.end(JSON.stringify(body));
}

// verify the actual service account assertion against the fixture public key
function validateOAuth(request, body, publicKey) {
  assert.equal(request.url, "/token");
  assert.match(request.headers["content-type"], /^application\/x-www-form-urlencoded\b/u);
  const form = new URLSearchParams(body);
  assert.deepEqual([...form.keys()].sort(), ["assertion", "grant_type"]);
  assert.equal(form.get("grant_type"), "urn:ietf:params:oauth:grant-type:jwt-bearer");
  const segments = form.get("assertion").split(".");
  assert.equal(segments.length, 3);
  const [header, claims, signature] = segments;
  assert.deepEqual(JSON.parse(Buffer.from(header, "base64url")), { alg: "RS256", typ: "JWT" });
  const { iat, ...fields } = JSON.parse(Buffer.from(claims, "base64url"));
  assert.ok(Number.isInteger(iat) && Math.abs(Date.now() / 1000 - iat) < 10);
  assert.deepEqual(fields, {
    iss: email,
    aud: `https://${oauth}/token`,
    scope: "https://www.googleapis.com/auth/firebase.messaging",
    exp: iat + 600
  });
  assert.ok(verify(
    "RSA-SHA256", Buffer.from(`${header}.${claims}`), publicKey,
    Buffer.from(signature, "base64url")
  ));
}

// validate the fixed authority, privacy and cross-platform message lifetime
function validateMessage(request, body, scenario) {
  assert.equal(request.url, `/v1/projects/${project}/messages:send`);
  assert.equal(request.headers.authorization, `Bearer ${accessToken}`);
  assert.equal(request.headers["content-type"], "application/json");
  assert.ok(!body.includes(sender));
  const { message } = JSON.parse(body);
  const rotated = scenario === "checked-rotated" || scenario === "proof-new-target";
  assert.equal(message.token, rotated ? "fixture-rotate-new" : `fixture-${scenario}`);
  const durable = gatedSends.has(scenario) || ["rotate", "verified-rotate", "checked-rotated", "hung", "rollback", "fair-phase", "runner-phase"].includes(scenario);
  const proof = ["proof-retry", "proof-new-target"].includes(scenario);
  const expectedData = durable ? {
    type: "sailing-lifecycle",
    phase: "prepare-disembark",
    crossingKey: `fixture-crossing-${rotated ? "verified-rotate" : scenario}`,
    title: "Prepare to disembark",
    body: "Your ferry is approaching its destination. Follow crew instructions.",
    url: "/"
  } : proof ? {
    attemptId: message.data.attemptId,
    body: "Ferry FYI is verifying that this device can receive notifications.",
    nonce: message.data.nonce,
    title: "Set up Ferry FYI notifications",
    type: "notification-registration-proof",
    url: "/"
  } : { title: "Fixture title", body: "Fixture body", url: "/" };
  // verify exact proof credential shapes without emitting them
  if (proof) {
    assert.match(expectedData.attemptId, /^[0-9a-f-]{36}$/u);
    assert.match(expectedData.nonce, /^[A-Za-z0-9_-]{43}$/u);
  }
  assert.deepEqual(message.data, expectedData);
  assert.deepEqual(message.notification, { body: expectedData.body, title: expectedData.title });
  const ttl = Number(message.webpush.headers.TTL);
  const apnsRemaining = Number(message.apns.headers["apns-expiration"]) - Date.now() / 1000;
  assert.ok(Number.isInteger(ttl) && ttl > 0 && ttl <= (proof ? 120 : 45));
  assert.ok(Math.abs(apnsRemaining - ttl) <= 2);
  assert.deepEqual(message.android, { priority: "high", ttl: `${ttl}s` });
  assert.equal(message.webpush.fcm_options?.link, proof ? undefined : "https://notification-fixture.invalid/");
  return { data: message.data, ttl, apnsExpiry: Number(message.apns.headers["apns-expiration"]) };
}

// start a local provider and tunnel network requests without resolving external hosts
async function run(folder) {
  const { privateKey, publicKey } = generateKeyPairSync("rsa", {
    modulusLength: 2048,
    privateKeyEncoding: { type: "pkcs8", format: "pem" },
    publicKeyEncoding: { type: "spki", format: "pem" }
  });
  const sockets = new Set();
  const hosts = new Set();
  let denied = 0;
  let oauthRequests = 0;
  let messages = 0;
  let fcmInFlight = 0;
  let proofAttempts = 0;
  let legacyAttempts = 0;
  let hungMs;
  let providerFailure;
  let child;
  let hold;
  let gated;
  const handshakes = new Set();

  // record live sockets so teardown can release pending tunnels
  function track(socket) {
    sockets.add(socket);
    socket.once("close", () => sockets.delete(socket));
    socket.on("error", () => socket.destroy());
  }

  const provider = createProvider({
    key: readFileSync(join(folder, "server.key")),
    cert: readFileSync(join(folder, "server.crt"))
  });
  provider.on("connection", track);
  const providerPort = await listen(provider);

  // accept only the exact provider authorities over CONNECT
  const proxy = createProxy((_request, response) => respond(response, 405, {}));
  proxy.on("connection", track);
  proxy.on("connect", (request, client, head) => {
    const authority = request.url;
    // never route unknown connect destinations
    if (authority !== `${oauth}:443` && authority !== `${fcm}:443`) {
      denied += 1;
      client.end("HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
      return;
    }
    hosts.add(authority);
    const scenario = authority === `${fcm}:443` ? hold : undefined;
    // consume only the explicitly armed provider handshake
    if (scenario) {
      hold = undefined;
    }
    const upstream = connect(providerPort, "127.0.0.1");
    track(upstream);
    upstream.once("connect", () => {
      client.write("HTTP/1.1 200 Connection Established\r\n\r\n");
      // forward tls bytes only after the fixture commits its race
      const pipe = (initial) => {
        // an expired pre-wire request may already have closed both sockets
        if (client.destroyed || upstream.destroyed) {
          return;
        }
        upstream.write(initial);
        client.pipe(upstream).pipe(client);
      };
      // ordinary requests use the loopback provider directly
      if (!scenario) {
        pipe(head);
        return;
      }
      // wait for an actual client hello behind the successful connect
      const holdHello = (initial) => {
        client.pause();
        // never release a different protocol through the held connection
        if (!initial.length || initial[0] !== 0x16) {
          providerFailure = "fixture did not receive a TLS handshake";
          client.destroy();
          return;
        }
        handshakes.add(scenario.name);
        gated = { ...scenario, messages, release: () => pipe(initial) };
        child.send({ step: "tls-held", name: scenario.name });
      };
      // connect head can already contain the start of the next protocol
      if (head.length) {
        holdHello(head);
      } else {
        client.once("data", holdHello);
        client.resume();
      }
    });
    upstream.once("close", () => client.destroy());
    client.once("close", () => upstream.destroy());
  });
  const proxyPort = await listen(proxy);
  const proxyUrl = `http://127.0.0.1:${proxyPort}`;

  // return a scenario-specific result from the synthetic provider
  provider.on("request", async (request, response) => {
    const receivedAt = performance.now();
    // keep failure output free of assertions, credentials and payload bytes
    try {
      assert.equal(request.method, "POST");
      assert.equal(request.socket.servername, request.headers.host);
      const body = await readBody(request);
      // validate and count every oauth exchange
      if (request.headers.host === oauth) {
        validateOAuth(request, body, publicKey);
        oauthRequests += 1;
        respond(response, 200, { access_token: accessToken, expires_in: 3600 });
        return;
      }
      assert.equal(request.headers.host, fcm);
      assert.equal(fcmInFlight, 0, "physical FCM attempts must remain serialized");
      fcmInFlight += 1;
      response.once("close", () => { fcmInFlight -= 1; });
      const scenario = expectedMessages[messages];
      const { data, ttl, apnsExpiry } = validateMessage(request, body, scenario);
      messages += 1;
      // recompute the eligible phase deadline from the origin that survived
      if (gatedSends.has(scenario)) {
        assert.equal(gated?.name, scenario);
        assert.equal(apnsExpiry, Math.floor(gated.deadline / 1000));
        assert.ok(ttl <= Math.floor((gated.deadline - Date.now()) / 1000) + 1);
      }
      // return the real nonce only through the isolated device's receipt channel
      if (scenario === "proof-new-target") {
        child.send({ attemptId: data.attemptId, nonce: data.nonce });
      }
      // let the owner close admission while an HTTPS request remains active
      if (scenario === "runner-stop") {
        const reply = once(child, "message");
        child.send("runner-stop-in-flight");
        const [acknowledgment] = await reply;
        assert.equal(acknowledgment, "runner-stopped-admission");
        // leave the tls race segment with no pooled provider socket
        respond(response, 429, {}, true);
        return;
      }
      // let the actual runner expand a new phase during the legacy destination's first request
      if (scenario === "runner-legacy" && ++legacyAttempts === 1) {
        const reply = once(child, "message");
        child.send("runner-legacy-in-flight");
        const [acknowledgment] = await reply;
        assert.equal(acknowledgment, "runner-phase-staged");
        respond(response, 503, {});
        return;
      }
      // make a different phase ready before the first proof rejection is released
      if (scenario === "proof-retry") {
        proofAttempts += 1;
        // hold the first proof response until the child confirms phase enqueue
        if (proofAttempts === 1) {
          const reply = once(child, "message");
          child.send("proof-in-flight");
          const [acknowledgment] = await reply;
          assert.equal(acknowledgment, "phase-queued");
        }
        respond(response, 429, {});
        return;
      }
      // pause in sql while the first definitive rejection is still in flight
      if (scenario === "paused") {
        const reply = once(child, "message");
        child.send("pause");
        const [acknowledgment] = await reply;
        assert.equal(acknowledgment, "paused");
        respond(response, 503, {});
        return;
      }
      // hold the response and watch the real abort close its connection
      if (scenario === "hung") {
        response.once("close", () => { hungMs = performance.now() - receivedAt; });
        return;
      }
      // model an explicit malformed message or token-specific provider error
      if (scenario === "malformed" || scenario === "unregistered") {
        const malformed = scenario === "malformed";
        respond(response, malformed ? 400 : 404, {
          error: {
            details: [{
              "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
              errorCode: malformed ? "INVALID_ARGUMENT" : "UNREGISTERED"
            }]
          }
        });
        return;
      }
      // a provider redirect must never hand the bearer to another authority
      if (scenario === "redirect") {
        response.writeHead(302, { Location: "https://notification-denied.invalid/redirect" });
        response.end();
        return;
      }
      // a response over the rejection evidence budget has no usable receipt
      if (scenario === "oversized") {
        respond(response, 404, { fixture: "x".repeat(9000) });
        return;
      }
      // make only the first account retry and the old target attempt fail
      if (messages === 2 || scenario === "rotate" || scenario === "verified-rotate") {
        respond(response, 503, {});
        return;
      }
      respond(response, 200, { name: `projects/${project}/messages/fixture` }, gatedSends.has(scenario));
    } catch {
      providerFailure = `provider request validation failed at FCM attempt ${messages + 1}`;
      response.destroy();
    }
  });

  // admit only a dedicated child with synthetic configuration and startup trust
  try {
    const identity = { project_id: project, client_email: email, private_key: privateKey };
    child = fork(join(root, "scripts/register-esbuild.js"), [
      join(__dirname, "notification-provider-https-child.cjs")
    ], {
      cwd: join(root, "server"),
      execArgv: [],
      signal: AbortSignal.timeout(32_000),
      env: {
        LC_ALL: "C",
        NODE_ENV: "test",
        NODE_USE_ENV_PROXY: "1",
        NODE_EXTRA_CA_CERTS: join(folder, "ca.crt"),
        HTTP_PROXY: proxyUrl,
        HTTPS_PROXY: proxyUrl,
        NO_PROXY: "",
        NOTIFICATION_API_FIXTURE_URL: process.env.NOTIFICATION_API_FIXTURE_URL,
        AUTH0_SERVER_SECRET: "notification-https-test-only",
        BASE_URL: "https://notification-fixture.invalid",
        FIREBASE_PROJECT_ID: project,
        FIREBASE_SERVICE_ACCOUNT: Buffer.from(JSON.stringify(identity)).toString("base64")
      }
    });
    // coordinate only the dedicated tls race segment over the child channel
    child.on("message", (event) => {
      try {
        // each named case arms exactly one fresh provider connection
        if (event?.step === "tls-arm") {
          assert.ok(!hold && !gated && !handshakes.has(event.name));
          hold = { name: event.name, deadline: event.deadline };
          child.send({ step: "tls-armed", name: event.name });
        } else if (event?.step === "tls-release") {
          assert.equal(gated?.name, event.name);
          gated.release();
        } else if (event?.step === "tls-settled") {
          assert.equal(gated?.name, event.name);
          assert.equal(messages - gated.messages, gatedSends.has(event.name) ? 1 : 0);
          gated = undefined;
          child.send({ step: "tls-counted", name: event.name });
        }
      } catch {
        providerFailure = "fixture TLS gate or provider count mismatch";
        child.kill();
      }
    });
    const [exitCode] = await once(child, "exit");
    assert.ok(!providerFailure, providerFailure);
    assert.equal(exitCode, 0, "notification sender child checks");
    assert.equal(denied, 1, "the negative control must reach the proxy deny rule");
    assert.deepEqual([...hosts].sort(), [`${fcm}:443`, `${oauth}:443`]);
    assert.equal(oauthRequests, 5, "exact count of validated signed oauth exchanges");
    assert.equal(messages, expectedMessages.length, "exact ordered provider attempts");
    assert.equal(proofAttempts, 5, "the single receipt covers every definite proof rejection");
    assert.equal(handshakes.size, 16, "every race crossed a fresh TLS handshake");
    assert.equal(fcmInFlight, 0);
    assert.ok(hungMs >= 4500 && hungMs <= 5250, "real abort closes the hung request in about 5 seconds");
    console.log(`TypeScript HTTPS: ${oauthRequests} signed OAuth requests, ${messages} FCM attempts, ${denied} denied CONNECT, hung TLS closed after ${Math.round(hungMs)}ms`);
  } finally {
    // bound cleanup of the isolated child and sockets
    if (child && child.exitCode === null && child.signalCode === null) {
      child.kill();
    }
    // destroy only sockets owned by this fixture
    for (const socket of sockets) {
      socket.destroy();
    }
    proxy.close();
    provider.close();
  }
}

// print only static failure context
run(process.argv[2]).catch((error) => {
  console.error("TypeScript HTTPS fixture failed:", error.code === "ERR_ASSERTION" ? error.message.split("\n")[0] : "fixture setup");
  process.exitCode = 1;
});
