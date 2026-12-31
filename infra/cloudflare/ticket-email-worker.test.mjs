import assert from "node:assert/strict";
import { test } from "node:test";

import worker from "./ticket-email-worker.mjs";

const url = "https://dev.ferry.fyi/api/integrations/ticket-email";
const env = {
  TICKET_EMAIL_INGRESS_URL: url,
  TICKET_EMAIL_INGRESS_SECRET: "test-only-ticket-secret-0000000000000",
};
const raw = new TextEncoder().encode(
  "From: person@example.test\r\n\r\nSynthetic receipt"
);

// create a synthetic email event without provider access
function message(overrides = {}) {
  const rejected = [];
  return {
    to: "tickets@ferry.fyi",
    from: "smtp-envelope@example.test",
    rawSize: raw.byteLength,
    raw: new Blob([raw]).stream(),
    rejected,
    setReject(reason) {
      rejected.push(reason);
    },
    ...overrides,
  };
}

// check that the backend must explicitly commit before acknowledgment
test("passes unmodified bytes and genuine envelope metadata", async (t) => {
  t.mock.method(globalThis, "fetch", async (actualUrl, request) => {
    assert.equal(actualUrl, url);
    assert.equal(request.redirect, "manual");
    assert.equal(request.method, "POST");
    assert.equal(request.headers["content-type"], "message/rfc822");
    assert.equal(
      request.headers["x-ferry-ticket-email-from"],
      "smtp-envelope@example.test"
    );
    assert.equal(
      request.headers["x-ferry-ticket-email-to"],
      "tickets@ferry.fyi"
    );
    assert.equal(request.headers["x-ferry-ticket-email-version"], "1");
    assert.equal(
      request.headers["x-ferry-ticket-email-secret"],
      env.TICKET_EMAIL_INGRESS_SECRET
    );
    const buffer = await new Response(request.body).arrayBuffer();
    assert.deepEqual(new Uint8Array(buffer), raw);
    return new Response(null, { status: 202 });
  });
  const event = message();
  await worker.email(event, env);
  assert.deepEqual(event.rejected, []);
});

// reject invalid addresses and sizes before contacting the backend
test("rejects unsupported recipients and canonical size violations", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch");
  const outside = message({ to: "other@ferry.fyi" });
  const oversized = message({ rawSize: 21 * 1024 * 1024 });
  const empty = message({ rawSize: 0 });
  await worker.email(outside, env);
  await worker.email(oversized, env);
  await worker.email(empty, env);
  assert.equal(outside.rejected.length, 1);
  assert.match(oversized.rejected[0], /20 MiB or less/);
  assert.ok(!empty.rejected[0].includes("20 MiB"));
  assert.equal(fetch.mock.callCount(), 0);
});

// distinguish permanent input failures from operational failures
test("permanent errors reject privately while transient errors retry", async (t) => {
  let status = 422;
  t.mock.method(
    globalThis,
    "fetch",
    async () => new Response("private", { status })
  );
  const rejected = message();
  await worker.email(rejected, env);
  assert.match(
    rejected.rejected[0],
    /original Wave2Go email with its PDF attachments/
  );
  assert.match(rejected.rejected[0], /https:\/\/ferry\.fyi\/tickets/);
  assert.ok(!rejected.rejected[0].includes("private"));
  // preserve the specific size guidance for a backend payload rejection
  status = 413;
  const oversized = message();
  await worker.email(oversized, env);
  assert.match(oversized.rejected[0], /20 MiB or less/);
  // do not permanently reject authorization, capacity or unfollowed redirect failures
  for (const retryStatus of [200, 302, 307, 401, 403, 404, 429, 500, 503]) {
    status = retryStatus;
    const retry = message();
    await assert.rejects(worker.email(retry, env), /temporarily unavailable/);
    assert.deepEqual(retry.rejected, []);
  }
});

// test a truncated stream and an invalid operator binding
test("does not lose mail to a transient read or relay misconfiguration", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch", async (_, request) => {
    await new Response(request.body).arrayBuffer();
    return new Response(null, { status: 202 });
  });
  await assert.rejects(
    worker.email(message({ rawSize: raw.byteLength + 1 }), env),
    /temporarily unavailable/
  );
  await assert.rejects(
    worker.email(message(), {
      ...env,
      TICKET_EMAIL_INGRESS_URL:
        "https://invalid.test/api/integrations/ticket-email",
    }),
    /temporarily unavailable/
  );
  assert.equal(fetch.mock.callCount(), 1);
});
