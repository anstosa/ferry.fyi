import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, expect } from "@playwright/test";

const root = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const directory = path.join(root, "dist/e2e/useful-visits");
const origin = new URL(
  process.env.USEFUL_FIXTURE_URL ?? "http://127.0.0.1:55769"
).origin;
const manifest = JSON.parse(
  await fs.readFile(path.join(directory, ".vite/manifest.json"), "utf8")
);
const allowed = new Map([
  ["/", "index.html"],
  ["/index.html", "index.html"],
]);
// allow only assets generated in this exact fixture build
for (const entry of Object.values(manifest)) {
  allowed.set(`/${entry.file}`, entry.file);
  // include manifest-bound styles and static dependencies
  for (const asset of [...(entry.css ?? []), ...(entry.assets ?? [])])
    allowed.set(`/${asset}`, asset);
}
// classify by exact origin, method, path and configured script id
const classify = (method, rawUrl) => {
  const url = new URL(rawUrl);
  // local assets never permit api or analytics forwarding
  if (method === "GET" && url.origin === origin && allowed.has(url.pathname))
    return "asset";
  // allow only the two exact configured google script resources
  if (
    method === "GET" &&
    url.protocol === "https:" &&
    url.host === "www.googletagmanager.com" &&
    ((url.pathname === "/gtm.js" && url.search === "?id=GTM-USEFUL-FIXTURE") ||
      (url.pathname === "/gtag/js" && url.search === "?id=G-USEFUL-FIXTURE"))
  )
    return "inert-script";
  return "blocked";
};
const browser = await chromium.launch({ headless: true });
const context = await browser.newContext({ serviceWorkers: "block" });
const ledger = [];
const consoleMessages = [];
// never forward any request to a real server or provider
await context.route("**/*", async (route) => {
  const request = route.request();
  const classification = classify(request.method(), request.url());
  ledger.push({
    method: request.method(),
    url: request.url(),
    body: request.postData(),
    classification,
    disposition: classification === "blocked" ? "abort" : "fulfill",
  });
  // fulfill only build-manifest assets from disk
  if (classification === "asset") {
    const file = allowed.get(new URL(request.url()).pathname);
    await route.fulfill({
      body: await fs.readFile(path.join(directory, file)),
      contentType: file.endsWith(".html")
        ? "text/html"
        : file.endsWith(".css")
          ? "text/css"
          : "application/javascript",
    });
    return;
  }
  // inert provider scripts leave real app-owned gtag commands inspectable
  if (classification === "inert-script") {
    await route.fulfill({
      body: "/* isolated provider: no collection */",
      contentType: "application/javascript",
    });
    return;
  }
  await route.abort("blockedbyclient");
});
// retain the browser's real observer while recording only public geometry
await context.addInitScript(() => {
  const NativeObserver = window.IntersectionObserver;
  window.fixtureIntersections = [];
  // preserve native thresholds and callbacks for each exposure regression
  window.IntersectionObserver = class extends NativeObserver {
    // record actual intersection transitions without synthesizing visibility
    constructor(callback, options) {
      super((entries, observer) => {
        // retain only coarse geometry, never nodes or content identity
        for (const entry of entries)
          window.fixtureIntersections.push({
            intersecting: entry.isIntersecting,
            ratio: entry.intersectionRatio,
          });
        callback(entries, observer);
      }, options);
    }
  };
});
const page = await context.newPage();
// capture any renderer errors without printing private inputs
page.on("console", (message) => consoleMessages.push(message.text()));
page.on("pageerror", (error) => consoleMessages.push(error.message));
const clockTime = new Date("2026-10-07T12:00:00Z");
await page.clock.install({ time: clockTime });
await page.clock.pauseAt(clockTime);
// inspect normalized gtag arguments, not a fixture copy of event payloads
const commands = () =>
  page.evaluate(() =>
    (window.dataLayer ?? []).map((entry) =>
      "length" in entry ? Array.from(entry) : entry
    )
  );
const productCommands = async () =>
  (await commands()).filter(
    (entry) =>
      Array.isArray(entry) && entry[0] === "event" && entry[1] !== "page_view"
  );
// inspect app-owned named commands in any isolated document
const productCommandsFor = (targetPage) =>
  targetPage.evaluate(() =>
    (window.dataLayer ?? [])
      .filter(
        (entry) =>
          "length" in entry && entry[0] === "event" && entry[1] !== "page_view"
      )
      .map((entry) => Array.from(entry))
  );
// await native positive visibility with runner-side polling independent of the paused clock
const waitForPositiveIntersection = async (page, after = 0) => {
  await expect
    .poll(() =>
      page.evaluate(
        (after) =>
          window.fixtureIntersections
            .slice(after)
            .some((entry) => entry.intersecting && entry.ratio > 0),
        after
      )
    )
    .toBe(true);
};
// prove one initial source classification without forwarding provider traffic
const verifyReferralLanding = async ({
  expectedProvider,
  mode = "eligible",
  referrer,
}) => {
  const targetPage = await context.newPage();
  const messages = [];
  const requestStart = ledger.length;
  const landingUrl = `${origin}/?referral=${mode}`;
  const originalCookies = await context.cookies(origin);
  // snapshot storage before any application code evaluates the referral
  await targetPage.addInitScript(() => {
    window.fixtureReferralInitialStorage = {
      local: { ...localStorage },
      session: { ...sessionStorage },
    };
  });
  // retain renderer failures from this isolated document
  targetPage.on("console", (message) => messages.push(message.text()));
  targetPage.on("pageerror", (error) => messages.push(error.message));
  await targetPage.goto(landingUrl, { referer: referrer });
  await targetPage.locator("section").waitFor();
  const observedReferrer = await targetPage.evaluate(() => document.referrer);
  const observedLocation = await targetPage.evaluate(
    () => window.location.href
  );
  assert(
    observedReferrer.includes(new URL(referrer).hostname),
    "the browser fixture must expose the supplied linking host"
  );
  assert(
    observedReferrer.includes("AI_REFERRER_SENTINEL"),
    "the browser fixture must expose sensitive source details to the classifier"
  );
  assert(
    observedLocation.includes("UV_PRIVATE_ORIGIN_7f83"),
    "the eligible canonical landing must retain its ignored private destination input"
  );
  assert.deepEqual(await productCommandsFor(targetPage), []);
  assert.equal(
    ledger
      .slice(requestStart)
      .filter((entry) => entry.classification === "inert-script").length,
    0,
    "referral observation must not activate analytics providers"
  );
  await targetPage.evaluate(() =>
    window.dispatchEvent(new Event("pointerdown"))
  );
  // wait until deferred analytics has initialized and drained its queue
  await targetPage.waitForFunction(() =>
    (window.dataLayer ?? []).some(
      (entry) => "length" in entry && entry[0] === "config"
    )
  );
  // a supported source must emit its single bounded landing event
  if (expectedProvider) {
    await targetPage.waitForFunction(() =>
      (window.dataLayer ?? []).some(
        (entry) =>
          "length" in entry &&
          entry[0] === "event" &&
          entry[1] === "ai_referral_landing"
      )
    );
  }
  await targetPage.waitForTimeout(20);
  assert(
    ledger
      .slice(requestStart)
      .some((entry) => entry.classification === "inert-script"),
    "normal engagement must retain the existing deferred provider activation"
  );
  const initialEvents = await productCommandsFor(targetPage);
  assert.equal(initialEvents.length, expectedProvider ? 1 : 0);
  // verify the complete application-owned payload, not only its event name
  if (expectedProvider) {
    assert.deepEqual(initialEvents[0], [
      "event",
      "ai_referral_landing",
      {
        ai_provider: expectedProvider,
        page_location: "https://ferry.fyi/",
        page_referrer: "",
        page_title: "Ferry FYI",
        send_to: "G-USEFUL-FIXTURE",
      },
    ]);
  }
  const beforeNavigation = initialEvents.length;
  await targetPage.evaluate(() =>
    window.history.pushState(null, "", "/about?spa=private#later")
  );
  await targetPage.locator("#toggle").click();
  await targetPage.locator("#toggle").click();
  await targetPage.waitForTimeout(20);
  assert.equal((await productCommandsFor(targetPage)).length, beforeNavigation);
  const data = await targetPage.evaluate(() =>
    (window.dataLayer ?? []).map((entry) =>
      "length" in entry ? Array.from(entry) : entry
    )
  );
  assert.equal(
    data.filter(
      (entry) => !Array.isArray(entry) && entry.event === "ferry_fyi_event"
    ).length,
    0
  );
  // compare storage before evaluation and after ordinary activation and navigation
  const storage = await targetPage.evaluate(() => ({
    initial: window.fixtureReferralInitialStorage,
    final: { local: { ...localStorage }, session: { ...sessionStorage } },
  }));
  const finalCookies = await context.cookies(origin);
  assert.deepEqual(storage.final, storage.initial);
  assert.deepEqual(finalCookies, originalCookies);
  // exclude only the controlled initial navigation from outgoing request evidence
  const requests = ledger.slice(requestStart);
  assert.equal(requests[0]?.url, landingUrl);
  const subsequentRequests = requests.slice(1);
  assert(
    subsequentRequests.every((entry) => entry.classification !== "blocked"),
    "referral must not attempt any unexpected collection or other network request"
  );
  const privateEvidence = JSON.stringify([
    data,
    messages,
    storage,
    finalCookies,
    subsequentRequests,
  ]);
  assert(!privateEvidence.includes("AI_REFERRER_SENTINEL"));
  assert(!privateEvidence.includes("UV_PRIVATE_ORIGIN_7f83"));
  assert.deepEqual(messages, []);
  await targetPage.close();
};
try {
  await page.goto(`${origin}/`);
  await page.locator("section").waitFor();
  // wait for actual intersection observation before advancing the exposure clock
  await waitForPositiveIntersection(page);
  await page.clock.runFor(4999);
  assert.equal((await productCommands()).length, 0);
  await page.clock.runFor(1);
  await page.waitForFunction(() =>
    (window.dataLayer ?? []).some(
      (entry) =>
        "length" in entry && entry[0] === "event" && entry[1] === "useful_visit"
    )
  );
  assert.deepEqual(
    (await productCommands()).map((entry) => entry[1]),
    ["useful_content_view", "useful_visit"]
  );
  // unchanged visible content stays latched despite additional time
  await page.clock.runFor(10000);
  assert.equal((await productCommands()).length, 2);
  const entriesBeforeRemount = await page.evaluate(
    () => window.fixtureIntersections.length
  );
  await page.locator("#toggle").click();
  await page.locator("section").waitFor({ state: "detached" });
  await page.locator("#toggle").click();
  await page.locator("section").waitFor();
  await waitForPositiveIntersection(page, entriesBeforeRemount);
  await page.clock.runFor(5000);
  assert.deepEqual(
    (await productCommands()).map((entry) => entry[1]),
    [
      "useful_content_view",
      "useful_visit",
      "useful_content_view",
      "useful_visit",
    ]
  );
  await page.locator("#rejected").click();
  assert.equal((await productCommands()).length, 4);
  await page.locator("#resolved").click();
  await page.waitForFunction(() =>
    (window.dataLayer ?? []).some(
      (entry) =>
        "length" in entry &&
        entry[0] === "event" &&
        entry[1] === "share_completed"
    )
  );
  const events = await productCommands();
  assert.deepEqual(
    events.slice(-2).map((entry) => entry[1]),
    ["share_completed", "useful_visit"]
  );
  // every app-owned named product call has exact safe route context
  for (const [, name, params] of events) {
    assert.equal(params.page_location, `${origin}/about`);
    assert.equal(params.page_referrer, "");
    assert.equal(params.page_title, "Ferry FYI");
    assert.equal(params.send_to, "G-USEFUL-FIXTURE");
    // verify the actual fixed values, not merely their permitted keys
    if (name === "useful_content_view" || name === "share_completed")
      assert.equal(params.surface, "schedule");
    if (name === "share_completed") assert.equal(params.method, "clipboard");
    const extras =
      name === "useful_content_view"
        ? ["surface"]
        : name === "share_completed"
          ? ["surface", "method"]
          : [];
    assert.deepEqual(
      Object.keys(params).sort(),
      [
        "page_location",
        "page_referrer",
        "page_title",
        "send_to",
        ...extras,
      ].sort()
    );
  }
  const data = await commands();
  assert.equal(
    data.filter(
      (entry) => !Array.isArray(entry) && entry.event === "ferry_fyi_event"
    ).length,
    0
  );
  assert.equal(
    data.filter(
      (entry) =>
        Array.isArray(entry) &&
        entry[0] === "config" &&
        entry[2].send_page_view === false
    ).length,
    1
  );
  assert.equal(
    data.filter(
      (entry) =>
        Array.isArray(entry) && entry[0] === "event" && entry[1] === "page_view"
    ).length,
    1
  );
  const config = data.find(
    (entry) => Array.isArray(entry) && entry[0] === "config"
  );
  assert.equal(config[1], "G-USEFUL-FIXTURE");
  assert.equal(config[2].page_location, `${origin}/about`);
  assert.equal(config[2].page_referrer, "");
  assert.equal(config[2].page_title, "Ferry FYI");
  assert.equal(config[2].send_to, "G-USEFUL-FIXTURE");
  const pageview = data.find(
    (entry) =>
      Array.isArray(entry) && entry[0] === "event" && entry[1] === "page_view"
  );
  assert.deepEqual(pageview[2], {
    page_path: "/about",
    page_location: `${origin}/about`,
    page_referrer: "",
    page_title: "Ferry FYI",
    send_to: "G-USEFUL-FIXTURE",
  });
  assert.deepEqual(consoleMessages, []);
  // production-mode explicit pageviews are separate from suppressed config pageviews
  const storage = await page.evaluate(() => ({
    local: { ...localStorage },
    session: { ...sessionStorage },
  }));
  assert(
    !JSON.stringify([data, ledger, consoleMessages, storage]).includes("UV_")
  );
  // wrong host, method and path must fail closed in both classifier and live routing
  const probes = [
    ["POST", `${origin}/index.html`],
    ["GET", `${origin}/api/unexpected`],
    ["GET", `${origin}/g/collect`],
    ["GET", "https://www.googletagmanager.com/unexpected?id=G-USEFUL-FIXTURE"],
    ["POST", "https://www.googletagmanager.com/gtag/js?id=G-USEFUL-FIXTURE"],
    ["GET", "https://example.invalid/gtag/js?id=G-USEFUL-FIXTURE"],
  ];
  // send synthetic probes only after recording privacy evidence
  for (const [method, url] of probes) {
    assert.equal(classify(method, url), "blocked");
    await page.evaluate(
      async ({ method, url }) => {
        try {
          await fetch(url, { method });
        } catch {
          /* expected rejection */
        }
      },
      { method, url }
    );
    assert(
      ledger.some(
        (entry) =>
          entry.method === method &&
          entry.url === url &&
          entry.classification === "blocked"
      )
    );
  }
  const edgePage = await context.newPage();
  await edgePage.clock.install({ time: clockTime });
  await edgePage.clock.pauseAt(clockTime);
  await edgePage.goto(`${origin}/?boundary`);
  await edgePage.locator("section").waitFor();
  // poll from the runner so the paused exposure clock cannot stall synchronization
  await expect
    .poll(() =>
      edgePage.evaluate(() =>
        window.fixtureIntersections.some(
          (entry) => entry.intersecting && entry.ratio === 0
        )
      )
    )
    .toBe(true);
  const edgeInitial = await edgePage.evaluate(
    () => window.fixtureIntersections
  );
  assert(edgeInitial.some((entry) => entry.intersecting && entry.ratio === 0));
  // inspect only app-owned named product commands from this separate document
  const edgeProducts = () =>
    edgePage.evaluate(() =>
      (window.dataLayer ?? [])
        .filter(
          (entry) =>
            "length" in entry &&
            entry[0] === "event" &&
            entry[1] !== "page_view"
        )
        .map((entry) => entry[1])
    );
  await edgePage.clock.runFor(5000);
  assert.deepEqual(await edgeProducts(), []);
  await edgePage.evaluate(() => window.scrollTo(0, 100));
  // wait for actual positive native visibility rather than elapsed wall time
  await waitForPositiveIntersection(edgePage);
  const edgeAfterScroll = await edgePage.evaluate(
    () => window.fixtureIntersections
  );
  assert(
    edgeAfterScroll.some((entry) => entry.intersecting && entry.ratio > 0),
    "a zero-area entry must notify when actual visible area becomes positive"
  );
  await edgePage.clock.runFor(4999);
  assert.deepEqual(await edgeProducts(), []);
  await edgePage.clock.runFor(1);
  await edgePage.waitForFunction(() =>
    (window.dataLayer ?? []).some(
      (entry) =>
        "length" in entry && entry[0] === "event" && entry[1] === "useful_visit"
    )
  );
  assert.deepEqual(await edgeProducts(), [
    "useful_content_view",
    "useful_visit",
  ]);
  const edgeData = await edgePage.evaluate(() =>
    (window.dataLayer ?? []).map((entry) =>
      "length" in entry ? Array.from(entry) : entry
    )
  );
  assert(!JSON.stringify(edgeData).includes("UV_"));
  await edgePage.close();
  await verifyReferralLanding({
    expectedProvider: "chatgpt",
    referrer:
      "https://chatgpt.com/share/AI_REFERRER_SENTINEL?private=AI_REFERRER_SENTINEL#hidden",
  });
  await verifyReferralLanding({
    expectedProvider: "perplexity",
    referrer:
      "https://research.perplexity.ai/AI_REFERRER_SENTINEL?private=AI_REFERRER_SENTINEL",
  });
  await verifyReferralLanding({
    referrer:
      "https://chatgpt.com.example.invalid/AI_REFERRER_SENTINEL?private=AI_REFERRER_SENTINEL",
  });
  // every invalid initial document must consume its attribution decision
  for (const mode of [
    "missing",
    "noindex",
    "dated",
    "native",
    "alternate",
    "noncanonical",
  ]) {
    await verifyReferralLanding({
      mode,
      referrer:
        "https://chatgpt.com/AI_REFERRER_SENTINEL?private=AI_REFERRER_SENTINEL",
    });
  }
  assert(
    ledger.every(
      (entry) =>
        entry.disposition === "fulfill" || entry.disposition === "abort"
    )
  );
  assert(
    !JSON.stringify([await commands(), ledger, consoleMessages]).includes("UV_")
  );
  await page.screenshot({ path: path.join(directory, "verified.png") });
  console.log(
    JSON.stringify({
      result: "passed",
      productEvents: events.map((entry) => entry[1]),
      viewportEdgeTransition: "passed",
      requests: ledger.length,
      externalForwarded: ledger.filter(
        (entry) => entry.disposition === "continue"
      ).length,
      screenshot: "dist/e2e/useful-visits/verified.png",
    })
  );
} finally {
  await context.close();
  await browser.close();
}
