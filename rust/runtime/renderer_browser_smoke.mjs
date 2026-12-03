import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import https from "node:https";

import { chromium } from "@playwright/test";

const port = Number(process.argv[2]);
assert.ok(Number.isInteger(port) && port > 0 && port <= 65535);
const ca = readFileSync(process.argv[3]);
const home = process.argv[4] === "--home";
const leaderboard = process.argv[4] === "--leaderboard";

// transfer one first-party request to the owned loopback fixture
const locally = (url, accept, method) =>
  new Promise((resolve, reject) => {
    const request = https.request(
      {
        hostname: "127.0.0.1",
        port,
        ca,
        path: url.pathname + url.search,
        method,
        headers: {
          Host: "ferry.fyi",
          Accept: accept ?? "*/*",
          "Accept-Encoding": "identity",
        },
      },
      // bound response data before handing it to the browser
      (response) => {
        const chunks = [];
        let length = 0;
        response.on("data", (chunk) => {
          length += chunk.length;
          // stop on output larger than the biggest expected public asset
          if (length > 8 * 1024 * 1024) {
            request.destroy(
              new Error("browser fixture response exceeded limit")
            );
          } else {
            chunks.push(chunk);
          }
        });
        response.on("error", reject);
        response.on("end", () => {
          const headers = Object.fromEntries(
            Object.entries(response.headers).filter(
              ([key, value]) =>
                !["connection", "transfer-encoding"].includes(key) &&
                typeof value === "string"
            )
          );
          resolve({
            status: response.statusCode,
            headers,
            body: Buffer.concat(chunks),
          });
        });
      }
    );
    request.on("error", reject);
    request.setTimeout(5000, () =>
      request.destroy(new Error("browser fixture timeout"))
    );
    request.end();
  });

const browser = await chromium.launch({
  args: ["--disable-background-networking"],
});
try {
  const context = await browser.newContext({ serviceWorkers: "block" });
  const failures = [];
  const browserErrors = [];
  // abort analytics, third-party fonts and all nonfixture navigation
  await context.route("**/*", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (
      url.origin !== "https://ferry.fyi" ||
      !["GET", "HEAD"].includes(request.method())
    ) {
      await route.abort();
      return;
    }
    try {
      const headers = await request.allHeaders();
      await route.fulfill(await locally(url, headers.accept, request.method()));
    } catch (error) {
      failures.push(error);
      await route.abort();
    }
  });
  const page = await context.newPage();
  page.on("pageerror", (error) => failures.push(error));
  // browser resource aborts are expected; React hydration diagnostics are not
  page.on("console", (message) => {
    if (message.type() === "error") {
      browserErrors.push(message.text().slice(0, 400));
    }
    if (
      /hydrat|minified react error|ferry fyi crashed/iu.test(message.text())
    ) {
      failures.push(message.text());
    }
  });
  // navigate only to the selected public fixture route
  const pathname = home
    ? "/"
    : leaderboard
      ? "/leaderboards/terminals/5"
      : "/about";
  const response = await page.goto("https://ferry.fyi" + pathname, {
    waitUntil: "domcontentloaded",
    timeout: 10000,
  });
  assert.equal(response.status(), 200);
  const document = await response.text();
  assert.match(document, /ferry-fyi-public-ssr-snapshot/u);
  // verify that the real home response includes public content but no drafts
  if (home) {
    assert.match(document, /fixture maintenance/u);
    assert.match(document, /Anacortes/u);
    assert.doesNotMatch(document, /private body/u);
  }
  // the ranked document must carry the projected public name, never the subject
  if (leaderboard) {
    assert.match(document, /Alpha Rider/u);
    assert.doesNotMatch(document, /auth0\|alpha/u);
  }
  await page
    .locator(
      '#root[data-ferry-fyi-render-mode="snapshot"][data-ferry-fyi-snapshot-consumed="true"]'
    )
    .waitFor({ timeout: 10000 });
  // allow the deferred browser application to commit, not just the first shell
  await page.waitForLoadState("networkidle", { timeout: 10000 });
  assert.equal(await page.locator("#ferry-fyi-public-ssr-snapshot").count(), 0);
  // verify the page's own primary heading rather than requiring the brand as every H1
  const headingName = home
    ? "Washington State Ferries schedules"
    : leaderboard
      ? "Clinton leaderboard"
      : "Ferry FYI";
  const heading = page.getByRole("heading", {
    level: 1,
    name: headingName,
    exact: true,
  });
  try {
    await heading.waitFor({ state: "visible", timeout: 4000 });
  } catch (error) {
    // retain only this synthetic fixture's short DOM summary
    throw new Error(
      `SSR heading did not settle: ${JSON.stringify({
        headings: await page.locator("h1").allTextContents(),
        content: (await page.locator("#root").innerText()).slice(0, 320),
        errors: [...failures.map(String), ...browserErrors],
      })}`,
      { cause: error }
    );
  }
  assert.equal(await heading.count(), 1);
  assert.equal(await heading.isVisible(), true);
  assert.equal(await page.getByText("Ferry FYI crashed").count(), 0);
  // the legacy deferred home uses the live directory rather than the SSR notices panel
  if (home) {
    // the revised intent-first H1 must not remove the visible service name
    assert.ok(
      await page.getByText("Ferry FYI", { exact: true }).first().isVisible()
    );
    const directory = page.getByRole("navigation", { name: "Ferry terminals" });
    // destination names now intentionally match the main departure picker's label
    await directory
      .getByRole("link", { name: "Anacortes", exact: true })
      .and(directory.locator('a[href="/anacortes"]'))
      .waitFor({ state: "visible" });
    // preserve the departure picker and its separate canonical destination links
    await directory
      .getByRole("list", { name: "Schedules from Anacortes" })
      .getByRole("link", { name: "Orcas", exact: true })
      .waitFor({ state: "visible" });
    await page
      .getByRole("link", { name: "Leaderboards", exact: true })
      .first()
      .waitFor({ state: "visible" });
  } else if (leaderboard) {
    await page
      .getByText("Alpha Rider", { exact: true })
      .waitFor({ state: "visible" });
    assert.match(await page.locator("#root").innerText(), /Anonymous/u);
  } else {
    assert.match(
      await page.locator("#root").innerText(),
      /A ferry schedule and tracker for the greater Seattle area/u
    );
  }
  assert.deepEqual(failures, []);
} finally {
  await browser.close();
}
console.log(
  `Chromium SSR smoke: actual local ${home ? "Home" : leaderboard ? "leaderboard" : "About"} HTML and snapshot hydration passed`
);
