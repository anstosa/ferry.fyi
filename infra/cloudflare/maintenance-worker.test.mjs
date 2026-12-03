import assert from "node:assert/strict";
import test from "node:test";
import worker from "./maintenance-worker.mjs";

// guard writes and reads identically without fetching the origin
test("returns an uncached maintenance response for reads and writes", async (context) => {
  // fail even if a future relay attempt handles its own error
  const outbound = context.mock.method(globalThis, "fetch", () => {
    throw new Error("the maintenance response must not contact the origin");
  });
  // cover reads, writes, and cross-origin preflight during cutover
  for (const method of ["GET", "POST", "OPTIONS"]) {
    const headers =
      method === "OPTIONS"
        ? {
            Origin: "https://client.invalid",
            "Access-Control-Request-Method": "POST",
          }
        : undefined;
    const response = await worker.fetch(
      new Request(
        "https://maintenance-fixture.invalid/api/fixture?secret=not-repeated",
        {
          headers,
          method,
        }
      )
    );
    assert.equal(response.status, 503);
    assert.equal(response.headers.get("Cache-Control"), "no-store");
    assert.equal(response.headers.get("CDN-Cache-Control"), "no-store");
    assert.equal(response.headers.get("Retry-After"), "300");
    assert.equal(response.headers.get("X-Robots-Tag"), "noindex");
    assert.equal(response.headers.get("Access-Control-Allow-Origin"), null);
    assert.equal(response.headers.get("Access-Control-Allow-Methods"), null);
    assert.equal(
      response.headers.get("Content-Security-Policy"),
      "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
    );
    const body = await response.text();
    assert.match(body, /Ferry FYI is temporarily unavailable/u);
    assert.doesNotMatch(body, /not-repeated/u);
  }
  assert.equal(outbound.mock.callCount(), 0);
});

// preserve http head semantics for synthetic health probes
test("HEAD returns the same maintenance status without a body", async () => {
  const response = await worker.fetch(
    new Request("https://maintenance-fixture.invalid/readyz", {
      method: "HEAD",
    })
  );
  assert.equal(response.status, 503);
  assert.equal(response.headers.get("Cache-Control"), "no-store");
  assert.equal(await response.text(), "");
});
