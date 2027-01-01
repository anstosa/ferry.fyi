import fs from "node:fs";
import type { IncomingHttpHeaders } from "node:http";
import https from "node:https";
import path from "node:path";

import type { Page } from "@playwright/test";
import { JSDOM } from "jsdom";

import { getCanonicalRouteBasePath } from "../../shared/lib/ssrRouteMatch";
import { expect, test } from "./telemetry-test";

const privateCanary = "private-canary-must-never-cross";
const fixtureCertificate = fs.readFileSync(
  path.resolve(process.cwd(), "tests/e2e/certs/ferry-fyi.crt")
);

const fixture = async (
  path: string,
  body?: Record<string, unknown>,
  port = 4177
): Promise<{ json(): unknown }> => {
  const responseBody = await new Promise<string>((resolve, reject) => {
    const request = https.request(
      {
        headers: {
          "Content-Type": "application/json",
          Host: "ferry.fyi",
        },
        hostname: "127.0.0.1",
        ca: fixtureCertificate,
        method: body ? "POST" : "GET",
        path,
        port,
      },
      (response) => {
        const chunks: Buffer[] = [];
        response.on("data", (chunk: Buffer) => chunks.push(chunk));
        response.on("end", () =>
          resolve(Buffer.concat(chunks).toString("utf8"))
        );
      }
    );
    request.on("error", reject);
    request.end(body ? JSON.stringify(body) : undefined);
  });
  return {
    json() {
      return JSON.parse(responseBody) as unknown;
    },
  };
};

type FixtureState = {
  fills: number;
  requests: number;
  telemetry: unknown[];
};

const fixtureState = async (port = 4177): Promise<FixtureState> => {
  const response = await fixture("/__fixture__/state", undefined, port);
  return (await response.json()) as FixtureState;
};

const raw = async (
  path: string,
  options: {
    authenticated?: boolean;
    headers?: Record<string, string>;
    host?: "ferry.fyi" | "howmanyboats.today";
    port?: 4177 | 4178 | 4179;
    redirect?: RequestRedirect;
  } = {}
): Promise<{
  body: string;
  response: {
    headers: { get(name: string): string | null };
    status: number;
  };
}> => {
  const authenticated = options.authenticated !== false;
  const result = await new Promise<{
    body: string;
    headers: IncomingHttpHeaders;
    status: number;
  }>((resolve, reject) => {
    const request = https.request(
      {
        headers: {
          ...(authenticated
            ? {
                Authorization: `Bearer ${privateCanary}`,
                Cookie: `session=${privateCanary}`,
                "User-Agent": privateCanary,
              }
            : {}),
          Host: options.host ?? "ferry.fyi",
          ...options.headers,
        },
        hostname: "127.0.0.1",
        ca: fixtureCertificate,
        method: "GET",
        path,
        port: options.port ?? 4177,
        // fixture certificate identity
        servername: "ferry.fyi",
      },
      (response) => {
        const chunks: Buffer[] = [];
        response.on("data", (chunk: Buffer) => chunks.push(chunk));
        response.on("end", () =>
          resolve({
            body: Buffer.concat(chunks).toString("utf8"),
            headers: response.headers,
            status: response.statusCode ?? 0,
          })
        );
      }
    );
    request.on("error", reject);
    request.end();
  });
  if (
    options.redirect !== "manual" &&
    result.status >= 300 &&
    result.status < 400 &&
    typeof result.headers.location === "string"
  ) {
    return raw(result.headers.location, options);
  }
  return {
    body: result.body,
    response: {
      headers: {
        get(name) {
          const value = result.headers[name.toLowerCase()];
          return Array.isArray(value) ? value.join(", ") : (value ?? null);
        },
      },
      status: result.status,
    },
  };
};

const expectDocumentHeaders = (response: {
  headers: { get(name: string): string | null };
}) => {
  expect(response.headers.get("cache-control")).toBe("no-store");
  expect(response.headers.get("cdn-cache-control")).toBe("no-store");
  expect(response.headers.get("surrogate-control")).toBe("no-store");
  expect(response.headers.get("vary")).toContain("Host");
};

// check metadata placement and image alternatives before JavaScript runs
const expectDescriptionAndImageAlt = (html: string): void => {
  const dom = new JSDOM(html);
  const { document } = dom.window;
  const descriptions = document.head.querySelectorAll(
    'meta[name="description"]'
  );
  expect(descriptions).toHaveLength(1);
  expect(descriptions[0]?.getAttribute("content")?.trim()).toBeTruthy();
  expect(
    document.body.querySelectorAll('meta[name="description"]')
  ).toHaveLength(0);
  expect(document.querySelectorAll("img:not([alt])")).toHaveLength(0);
  dom.window.close();
};

// retain exactly one description and image alternatives after browser updates
const expectHydratedDescriptionAndImageAlt = async (
  page: Page
): Promise<void> => {
  const description = page.locator('head meta[name="description"]');
  await expect(description).toHaveCount(1);
  await expect(description).toHaveAttribute("content", /\S/);
  await expect(page.locator('body meta[name="description"]')).toHaveCount(0);
  await expect(page.locator("img:not([alt])")).toHaveCount(0);
};

const installRootSentinel = async (page: Page) => {
  await page.addInitScript(() => {
    const observer = new MutationObserver(() => {
      const root = document.querySelector("#root");
      const meaningful = root?.querySelector("a");
      if (root && meaningful) {
        const fixtureWindow = window as Window & {
          __fixtureInitialMeaningful?: Element;
          __fixtureInitialRoot?: Element;
        };
        fixtureWindow.__fixtureInitialRoot = root;
        fixtureWindow.__fixtureInitialMeaningful = meaningful;
        (meaningful as HTMLElement).focus();
        observer.disconnect();
      }
    });
    observer.observe(document, { childList: true, subtree: true });
  });
};

test.beforeEach(async () => {
  await fixture("/__fixture__/reset", {});
});

test("keeps initial SSR content visible without an entrance animation", async ({
  page,
}) => {
  const clientStartup = page.waitForRequest(
    /\/assets\/entry-client\.[^/]+\.js$/,
    { timeout: 3_000 }
  );
  const response = await page.goto("https://ferry.fyi:4177/", {
    waitUntil: "domcontentloaded",
  });
  expect(response?.status()).toBe(200);
  await clientStartup;
  const main = page.locator("#root main").first();
  await expect(main).toContainText("Ferry FYI");
  await expect(
    page.getByRole("navigation", { name: "Ferry terminals" })
  ).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Bainbridge Island" })
  ).toBeVisible();

  const initialStyle = await main.evaluate((element) => {
    const entranceAnimation = element
      .getAnimations()
      .find(
        (animation) =>
          animation instanceof CSSAnimation &&
          animation.animationName === "app-content-enter"
      );
    const style = getComputedStyle(element);
    return {
      display: style.display,
      hasEntranceAnimation: Boolean(entranceAnimation),
      opacity: style.opacity,
      transform: style.transform,
      visibility: style.visibility,
    };
  });

  expect(initialStyle).toMatchObject({
    display: "block",
    hasEntranceAnimation: false,
    opacity: "1",
    transform: "none",
    visibility: "visible",
  });
});

test("replays an early in-root button click exactly once after startup", async ({
  page,
}) => {
  // derive Vite's namespace projection rather than hardcoding a minified export
  const manifest = JSON.parse(
    fs.readFileSync(
      path.resolve(process.cwd(), "dist/client/.vite/manifest.json"),
      "utf8"
    )
  ) as { "index.html": { file: string } };
  const bootstrap = fs.readFileSync(
    path.resolve(process.cwd(), "dist/client", manifest["index.html"].file),
    "utf8"
  );
  const namespaceExport = bootstrap.match(
    /import\(["']\.\/entry-client\.[^"']+["']\)\.then\(\s*([\w$]+)\s*=>\s*\1\.([\w$]+)\s*\)/
  )?.[2];
  const fixtureModule = [
    "export const clientReady = new Promise((resolve) => { window.__resolveFixtureClientReady = resolve; });",
    // preserve both direct imports and the generated namespace facade
    namespaceExport ? `export const ${namespaceExport} = { clientReady };` : "",
  ].join("\n");
  await page.route(/\/assets\/entry-client\.[^/]+\.js$/, async (route) => {
    await route.fulfill({
      body: fixtureModule,
      contentType: "text/javascript",
    });
  });
  await page.goto("https://ferry.fyi:4177/", {
    waitUntil: "load",
  });
  // keep startup blocked until both early interaction events are captured
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          typeof (
            window as Window & { __resolveFixtureClientReady?: () => void }
          ).__resolveFixtureClientReady
      )
    )
    .toBe("function");
  await page.evaluate(() => {
    const button = document.createElement("button");
    button.id = "early-action-probe";
    button.textContent = "Early action";
    button.addEventListener("click", () => {
      const browserWindow = window as Window & { earlyActionCount?: number };
      browserWindow.earlyActionCount =
        (browserWindow.earlyActionCount ?? 0) + 1;
    });
    document.querySelector("#root")?.append(button);
  });

  const probe = page.locator("#early-action-probe");
  await probe.dispatchEvent("pointerdown");
  await probe.dispatchEvent("click");
  // prove the click is queued rather than handled before startup
  expect(
    await page.evaluate(
      () =>
        (window as Window & { earlyActionCount?: number }).earlyActionCount ?? 0
    )
  ).toBe(0);
  // release the fixture only after the early click is queued
  await page.evaluate(() => {
    (
      window as Window & { __resolveFixtureClientReady: () => void }
    ).__resolveFixtureClientReady();
  });
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (window as Window & { earlyActionCount?: number }).earlyActionCount ??
          0
      )
    )
    .toBe(1);
  await page.waitForTimeout(250);
  expect(
    await page.evaluate(
      () =>
        (window as Window & { earlyActionCount?: number }).earlyActionCount ?? 0
    )
  ).toBe(1);
});

// check startup and metadata across public and private routed surfaces
for (const [label, path] of [
  ["home", "/"],
  ["today", "/today"],
  ["tickets", "/tickets"],
  ["account", "/account"],
  ["admin", "/admin"],
  ["leaderboards", "/leaderboards"],
  ["leaderboard settings", "/leaderboards/settings"],
  ["terminal leaderboard", "/leaderboards/terminals/7"],
  ["vessel leaderboard", "/leaderboards/vessels/fixture-vessel"],
  ["about", "/about"],
  ["data sources", "/data-sources"],
  ["privacy", "/privacy"],
  ["forecasting", "/forecasting"],
  ["support", "/support"],
  ["legacy feedback redirect", "/feedback"],
  ["schedule", "/seattle/bainbridge"],
  ["cameras", "/seattle/bainbridge/cameras"],
  ["terminal details", "/seattle/bainbridge/terminal"],
  ["fares", "/seattle/bainbridge/fare"],
  ["map", "/seattle/bainbridge/map"],
  ["alerts", "/seattle/bainbridge/alerts"],
  ["alert subscription", "/seattle/bainbridge/subscribe"],
] as const) {
  test(`loads ${label} without duplicate initial API requests`, async ({
    context,
    page,
  }) => {
    await context.addInitScript(() => {
      navigator.serviceWorker
        ?.getRegistrations()
        .then((registrations) =>
          registrations.forEach((registration) => registration.unregister())
        );
    });
    const apiRequests: string[] = [];
    page.on("request", (request) => {
      const url = new URL(request.url());
      if (url.pathname.startsWith("/api/")) {
        apiRequests.push(`${request.method()} ${url.pathname}${url.search}`);
      }
    });

    const response = await page.goto(`https://ferry.fyi:4177${path}`, {
      waitUntil: "domcontentloaded",
    });
    expect(response?.status(), `${label} document`).toBe(200);
    expectDescriptionAndImageAlt(await response!.text());
    const root = page.locator("#root");
    await expect(root, `${label} root`).toHaveCount(1);
    // consume the snapshot only when this document provides one
    if (
      (await root.getAttribute("data-ferry-fyi-render-mode")) === "snapshot"
    ) {
      await expect(root, `${label} hydration`).toHaveAttribute(
        "data-ferry-fyi-snapshot-consumed",
        "true"
      );
    }
    await page.waitForLoadState("networkidle");
    const hydratedUrl = new URL(page.url());
    // inspect first-party documents rather than the fixture login error page
    if (hydratedUrl.hostname === "ferry.fyi") {
      await expectHydratedDescriptionAndImageAlt(page);
    } else {
      // only login-gated views may leave for the unavailable fixture Auth0 host
      expect(["/account", "/seattle/bainbridge/subscribe"]).toContain(path);
      expect(hydratedUrl.protocol).toBe("chrome-error:");
    }

    const counts = new Map<string, number>();
    apiRequests.forEach((request) =>
      counts.set(request, (counts.get(request) ?? 0) + 1)
    );
    const duplicates = [...counts.entries()].filter(([, count]) => count > 1);
    expect(duplicates, `${label} duplicate requests`).toEqual([]);
  });
}

for (const [label, url] of [
  ["static About", "https://ferry.fyi:4177/about"],
  ["host-profile Today", "https://howmanyboats.today:4177/"],
] as const) {
  test(`hydrates the built ${label} tree without replacing meaningful nodes`, async ({
    page,
  }) => {
    await installRootSentinel(page);
    const { promise: browserPhaseGate, resolve: releaseBrowserPhase } =
      Promise.withResolvers<void>();
    await page.route("**/assets/browserApp.*.js", async (route) => {
      await browserPhaseGate;
      await route.continue();
    });
    const hydrationDiagnostics: string[] = [];
    const pageErrors: string[] = [];
    const requestedScripts: string[] = [];
    page.on("pageerror", (error) => pageErrors.push(error.message));
    page.on("request", (request) => {
      if (request.resourceType() === "script") {
        requestedScripts.push(request.url());
      }
    });
    page.on("console", (message) => {
      const text = message.text();
      if (
        /client render diagnostic|hydration|react-recoverable-error|did not match|server rendered/i.test(
          text
        )
      ) {
        hydrationDiagnostics.push(text);
      }
    });

    const response = await page.goto(url, { waitUntil: "domcontentloaded" });
    expect(response?.status()).toBe(200);
    await expect(page.locator("#root")).toHaveAttribute(
      "data-ferry-fyi-snapshot-consumed",
      "true"
    );
    expect(pageErrors).toEqual([]);
    expect(hydrationDiagnostics).toEqual([]);
    expect(
      await page.evaluate(() => {
        const fixtureWindow = window as Window & {
          __fixtureInitialMeaningful?: Element;
          __fixtureInitialRoot?: Element;
        };
        return {
          meaningful:
            fixtureWindow.__fixtureInitialMeaningful ===
            document.querySelector("#root a"),
          root:
            fixtureWindow.__fixtureInitialRoot ===
            document.querySelector("#root"),
        };
      })
    ).toEqual({ meaningful: true, root: true });

    releaseBrowserPhase();
    await page.waitForLoadState("networkidle");
    if (label === "host-profile Today") {
      await expect(
        page.getByRole("heading", {
          name: "How Many Boats Are There Today?",
        })
      ).toBeVisible();
      await expect(page).toHaveTitle("How Many Boats? - Ferry FYI");
      await expect(page.locator('link[rel="canonical"]')).toHaveAttribute(
        "href",
        "https://howmanyboats.today"
      );
      await expect(page.locator('meta[property="og:url"]')).toHaveAttribute(
        "content",
        "https://howmanyboats.today"
      );
      expect(pageErrors).toEqual([]);
      expect(hydrationDiagnostics).toEqual([]);
      expect(
        requestedScripts.some((url) => /\/assets\/Home\.[^.]+\.js$/.test(url))
      ).toBe(false);
    }
  });
}

// keep terminal metadata available before and after the browser handoff
test("retains one terminal canonical through hydration", async ({ page }) => {
  // compare the same fixture host before and after hydration
  const terminal = await raw("/seattle/terminal", {
    authenticated: false,
    headers: { Host: "ferry.fyi:4177" },
  });
  expect(terminal.response.status).toBe(200);
  const head = terminal.body.split("</head>")[0];
  expect(head.match(/rel="canonical"/g)).toHaveLength(1);
  expect(head).toContain('href="https://ferry.fyi:4177/seattle/terminal"');

  await page.goto("/seattle/terminal", { waitUntil: "networkidle" });
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  await expect(page.locator('head link[rel="canonical"]')).toHaveCount(1);
  await expect(page.locator('head link[rel="canonical"]')).toHaveAttribute(
    "href",
    "https://ferry.fyi:4177/seattle/terminal"
  );
  await expect(page.locator('head meta[name="robots"]')).toHaveAttribute(
    "content",
    "index,follow"
  );
});

// verify healthy startup on the paths implicated by Sentry render diagnostics
for (const path of [
  "/",
  "/edmonds",
  "/kingston",
  "/townsend",
  "/seattle/bainbridge",
]) {
  // retain the route content and metadata through the live browser transition
  test(`@webmaster-remediation hydrates startup diagnostic route ${path}`, async ({
    page,
  }) => {
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("console", (message) => {
      // only collect render diagnostics, not unrelated browser messages
      if (
        /client render diagnostic|react-recoverable-error|hydration|did not match/i.test(
          message.text()
        )
      ) {
        errors.push(message.text());
      }
    });

    const response = await page.goto(path, { waitUntil: "networkidle" });
    expect(response?.status()).toBe(200);
    await expect(page.locator("#root")).toHaveAttribute(
      "data-ferry-fyi-snapshot-consumed",
      "true"
    );
    await expect(page.locator("main")).toBeVisible();
    await expectHydratedDescriptionAndImageAlt(page);
    expect(errors).toEqual([]);
  });
}

// retain the exact public contracts for URLs reported stale by Google
for (const { canonicalPath, description, path, title, visibleText } of [
  {
    canonicalPath: "/clinton/cameras",
    description:
      "View Clinton ferry terminal cameras before trips to Mukilteo. Images may show vehicle lines; check freshness because they do not measure wait times.",
    path: "/clinton/cameras",
    title: "Clinton to Mukilteo Ferry Traffic Cameras - Ferry FYI",
    visibleText: "Clinton ferry terminal cameras",
  },
  {
    canonicalPath: "/friday/anacortes/map",
    description:
      "Explore vessel locations, terminal geography, and route context for the San Juan to Anacortes Washington State Ferries crossing before your trip.",
    path: "/friday/anacortes/map",
    title: "San Juan to Anacortes Ferry Map & Vessel Locations - Ferry FYI",
    visibleText: "Terminal coordinates: San Juan",
  },
  {
    canonicalPath: "/edmonds/subscribe",
    description:
      "Learn about and configure Ferry FYI sailing, capacity, and service-alert notifications for the Edmonds to Kingston Washington State Ferries route.",
    path: "/edmonds/subscribe",
    title: "Edmonds to Kingston Ferry Alerts & Notifications - Ferry FYI",
    visibleText: "Alert subscriptions are personal",
  },
  {
    canonicalPath: "/edmonds/fare",
    description:
      "Browse official Washington State Ferries fare options and build a trip estimate for the Edmonds to Kingston route, travel date, and rider mix.",
    path: "/edmonds/fare",
    title: "Edmonds to Kingston Ferry Fares - Ferry FYI",
    visibleText: "Edmonds to Kingston ferry fares",
  },
] as const) {
  test(`@webmaster-remediation serves indexable raw metadata and useful content at ${path}`, async () => {
    const initial = await raw(path, { authenticated: false });
    expect(initial.response.status).toBe(200);
    const dom = new JSDOM(initial.body);
    const { document } = dom.window;

    expect(document.head.querySelectorAll("title")).toHaveLength(1);
    expect(document.title).toBe(title);
    expect(
      document.head.querySelectorAll('link[rel="canonical"]')
    ).toHaveLength(1);
    expect(
      document.querySelector('link[rel="canonical"]')?.getAttribute("href")
    ).toBe(`https://ferry.fyi${canonicalPath}`);
    expect(document.head.querySelectorAll('meta[name="robots"]')).toHaveLength(
      1
    );
    expect(
      document.querySelector('meta[name="robots"]')?.getAttribute("content")
    ).toBe("index,follow");
    expect(
      document.head.querySelectorAll('meta[name="description"]')
    ).toHaveLength(1);
    expect(
      document
        .querySelector('meta[name="description"]')
        ?.getAttribute("content")
    ).toBe(description);
    expect(document.querySelector("main")?.textContent).toContain(visibleText);
    dom.window.close();
  });
}

// practical answers and source limits remain stable across the browser handoff
test("keeps terminal travel answers visible before and after hydration", async ({
  page,
}) => {
  const initial = await raw("/seattle/terminal", {
    authenticated: false,
    headers: { Host: "ferry.fyi:4177" },
  });
  const document = JSDOM.fragment(initial.body);
  expect(document.querySelector("h1")?.textContent).toBe(
    "Seattle Ferry Terminal"
  );
  expect(document.querySelector("#terminal-parking")?.textContent).toContain(
    "Fixture parking & connections"
  );
  expect(
    document.querySelector("#terminal-accessibility")?.textContent
  ).toContain("Accessible boarding assistance");
  expect(document.querySelector("#terminal-arrival")?.textContent).toContain(
    "One sailing wait"
  );
  expect(
    document.querySelector("#terminal-arrival")?.textContent
  ).not.toContain("<p>");
  expect(
    document.querySelector(
      'a[href="https://www.google.com/maps/search/47.6,-122.3"]'
    )
  ).not.toBeNull();
  expect(document.querySelector('a[href*="%3C"]')).toBeNull();
  expect(
    document.querySelector('a[aria-label="Get directions"]')?.textContent
  ).toBe("");
  expect(
    document
      .querySelector("address")
      ?.nextElementSibling?.getAttribute("aria-label")
  ).toBe("Get directions");
  expect(document.textContent).not.toContain("WSF terminal page");

  await page.goto("/seattle/terminal", { waitUntil: "networkidle" });
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(
    "Seattle Ferry Terminal"
  );
  await expect(page.locator("#terminal-parking")).toContainText(
    "Fixture parking & connections"
  );
  await expect(page.locator("#terminal-accessibility")).toContainText(
    "Accessible boarding assistance"
  );
  await expect(page.locator("#terminal-arrival")).toContainText(
    "not a measured live queue wait"
  );
  await expect(page.locator("#terminal-arrival")).not.toContainText("<p>");
  await expect(page.locator("#terminal-routes")).toHaveCount(0);
  const directions = page.getByRole("link", {
    name: "Get directions",
    exact: true,
  });
  await expect(directions).toHaveCount(1);
  await expect(directions.locator('svg[aria-hidden="true"]')).toHaveCount(1);
  await expect(directions).toHaveText("");
  await expect(
    page.getByRole("link", { name: "WSF terminal page", exact: true })
  ).toHaveCount(0);
  const terminalLinks = page.getByRole("navigation", {
    name: "Terminal planning links",
  });
  await expect(terminalLinks.getByRole("link")).toHaveText([
    "Schedule & wait",
    "What boat will I make?",
    "Ferry line cameras",
    "Route Map",
    "How much does it cost?",
    "Tickets",
    "WSF Alerts",
  ]);
  // canonical topology stays authoritative when fixture mates are incomplete
  await expect(
    terminalLinks.locator('a[href="/seattle/bainbridge"]')
  ).toHaveText("Schedule & wait");
  await expect(
    terminalLinks.locator('a[href="/seattle/bainbridge/fare"]')
  ).toHaveText("How much does it cost?");
  await expect(page.locator('head meta[name="description"]')).toHaveAttribute(
    "content",
    /Seattle ferry terminal directions, parking/
  );
  await expect(page).toHaveTitle(
    "Seattle Ferry Terminal: Parking & Directions - Ferry FYI"
  );
  const security = page
    .locator("details")
    .filter({ has: page.locator("summary", { hasText: /^Security$/ }) });
  await security.locator("summary").focus();
  await page.keyboard.press("Enter");
  await expect(security).toHaveAttribute("open", "");
  await expect(security).toContainText("Fixture terminal security guidance");
});

test("serves page-specific React source from built artifacts", async () => {
  const cases = [
    ["/about", "About Ferry FYI"],
    ["/tickets", "Ferry tickets, ready to scan"],
    ["/seattle", "Seattle to Bainbridge ferry wait times & schedule"],
    ["/seattle/cameras", "Seattle holding area"],
    ["/seattle/fare", "Adult passenger"],
    ["/seattle/map", "Fixture Ferry"],
    ["/seattle/alerts", "Fixture service alert"],
    ["/seattle/subscribe", "Alert subscriptions are personal"],
    ["/seattle/terminal", "Waiting room"],
    ["/leaderboards/terminals/7", "Fixture rider"],
  ] as const;

  for (const [path, visibleText] of cases) {
    const { body, response } = await raw(path);
    expect(response.status, path).toBe(200);
    expectDescriptionAndImageAlt(body);
    expectDocumentHeaders(response);
    // compare visible text rather than react's inline text-boundary comments
    const document = new JSDOM(body);
    expect(
      document.window.document.querySelector("main")?.textContent,
      path
    ).toContain(visibleText);
    document.window.close();
    expect(body, path).toContain('data-ferry-fyi-render-mode="snapshot"');
    expect(body, path).toContain('id="ferry-fyi-public-ssr-snapshot"');
    expect(body, path).not.toContain('data-seo-seed="true" id="seo-content"');
    expect(body, path).not.toContain(privateCanary);
  }

  const dated = await raw("/seattle?date=2026-08-01");
  expectDescriptionAndImageAlt(dated.body);
  expect(dated.body).toContain('"robots":"noindex,follow"');
  const today = await raw("/", { host: "howmanyboats.today" });
  expect(today.response.status).toBe(200);
  expectDescriptionAndImageAlt(today.body);
  expect(today.body).toContain("howmanyboats.today");
  expect(today.body).toContain("How Many Boats Are There Today?");
  expect(today.body).not.toContain("Loading ferry routes and terminals");
  expect(today.body).toContain('data-ferry-fyi-render-mode="snapshot"');
  const ferryToday = await raw("/today");
  expect(ferryToday.response.status).toBe(200);
  expectDescriptionAndImageAlt(ferryToday.body);
  expect(ferryToday.body).toContain("How Many Boats Are There Today?");
  for (const sourceKey of [
    "route",
    "schedule",
    "nextSchedule",
    "wsf",
    "notices",
  ]) {
    expect(today.body).toContain(`data-public-ssr-source="${sourceKey}"`);
    expect(ferryToday.body).toContain(`data-public-ssr-source="${sourceKey}"`);
  }
  expect(today.body).toContain("Page generated");
  expect(ferryToday.body).toContain("Page generated");
  expect(today.body).not.toContain(privateCanary);
  expect(ferryToday.body).not.toContain(privateCanary);

  const alternateTodayAlias = await raw("/today?utm=canary", {
    host: "howmanyboats.today",
    redirect: "manual",
  });
  expect(alternateTodayAlias.response.status).toBe(301);
  expect(alternateTodayAlias.response.headers.get("location")).toBe("/");
  expect(alternateTodayAlias.body).not.toContain(
    'data-ferry-fyi-render-mode="snapshot"'
  );

  const alternateNonRoot = await raw("/about?utm=canary", {
    host: "howmanyboats.today",
    redirect: "manual",
  });
  expect(alternateNonRoot.response.status).toBe(301);
  expect(alternateNonRoot.response.headers.get("location")).toBe(
    "https://ferry.fyi/about"
  );
  expect(alternateNonRoot.body).not.toContain(
    'data-ferry-fyi-render-mode="snapshot"'
  );
});

// preserve camera search-intent content before and after hydration
test("keeps camera SEO content stable through built-artifact hydration", async ({
  page,
}) => {
  // align the browser clock with the initial camera fixture
  await page.clock.install({ time: new Date("2026-07-29T09:59:59.000Z") });
  const browserErrors: string[] = [];
  // capture runtime errors rather than relying on screenshots alone
  page.on("pageerror", (error) => browserErrors.push(error.message));
  const response = await page.goto("https://ferry.fyi:4177/seattle/cameras", {
    waitUntil: "domcontentloaded",
  });
  expect(response?.status()).toBe(200);
  const initial = new JSDOM(await response!.text());
  const { document } = initial.window;
  const initialPlanning = document.querySelector(
    'nav[aria-label="Camera planning links"]'
  );

  expect(document.title).toBe(
    "Seattle to Bainbridge Ferry Traffic Cameras - Ferry FYI"
  );
  expect(
    document.querySelector('meta[name="description"]')?.getAttribute("content")
  ).toBe(
    "View Seattle ferry terminal cameras before trips to Bainbridge. Images may show vehicle lines; check freshness because they do not measure wait times."
  );
  expect(document.querySelector("main h1")?.textContent).toBe(
    "Seattle ferry terminal cameras"
  );
  expect(document.querySelector("main")?.textContent).toContain(
    "View traffic camera images at the Seattle ferry terminal before departing for Bainbridge. Check visible vehicle lines before you travel."
  );
  expect(document.querySelector("main img")?.getAttribute("alt")).toBe(
    "Traffic camera at Seattle ferry terminal: Seattle holding area"
  );
  expect(
    initialPlanning?.querySelector('a[href="/seattle/bainbridge"]')?.textContent
  ).toBe("Schedule & wait");
  expect(
    initialPlanning?.querySelector('a[href="/seattle/terminal"]')?.textContent
  ).toBe("Terminal info");
  expect(
    document.querySelector('a[href="/bainbridge/cameras"]')?.textContent
  ).toBe("View Bainbridge ferry terminal cameras");
  expect(
    initialPlanning?.querySelector('a[href="/seattle/bainbridge/alerts"]')
      ?.textContent
  ).toBe("WSF Alerts");
  expect(document.querySelector("main")?.textContent).toContain(
    "Image updated 2 mins ago"
  );
  expect(document.querySelector("main")?.textContent).toContain(
    "Static holding capacity: 20 cars."
  );
  expect(document.querySelector("main")?.textContent).toContain(
    "Camera position: 5 car spaces from boarding."
  );
  initial.window.close();

  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  // wait for the interactive camera view rather than only the hydrated snapshot
  await expect(
    page.getByRole("button", { name: "Reload Cameras" })
  ).toBeVisible();
  await expect(page).toHaveTitle(
    "Seattle to Bainbridge Ferry Traffic Cameras - Ferry FYI"
  );
  await expect(page.locator('head meta[name="description"]')).toHaveAttribute(
    "content",
    "View Seattle ferry terminal cameras before trips to Bainbridge. Images may show vehicle lines; check freshness because they do not measure wait times."
  );
  await expect(
    page.getByRole("link", { name: "View Bainbridge ferry terminal cameras" })
  ).toHaveAttribute("href", "/bainbridge/cameras");
  await expect(
    page.getByRole("heading", {
      level: 1,
      name: "Seattle ferry terminal cameras",
    })
  ).toBeVisible();
  await expect(
    page.getByAltText(
      "Traffic camera at Seattle ferry terminal: Seattle holding area"
    )
  ).toBeVisible();
  const planning = page.getByRole("navigation", {
    name: "Camera planning links",
  });
  await expect(
    planning.getByRole("link", { name: "Schedule & wait" })
  ).toHaveAttribute("href", "/seattle/bainbridge");
  await expect(
    planning.getByRole("link", { name: "Terminal info" })
  ).toHaveAttribute("href", "/seattle/terminal");
  await expect(
    planning.getByRole("link", { name: "WSF Alerts" })
  ).toHaveAttribute("href", "/seattle/bainbridge/alerts");
  // share schedule planning and ticket buttons while omitting the current tab
  await expect(planning.locator("a")).toHaveText([
    "Schedule & wait",
    "What boat will I make?",
    "Terminal info",
    "Route Map",
    "How much does it cost?",
    "Tickets",
    "WSF Alerts",
  ]);
  await expect(page.locator("main")).not.toContainText(
    "Snapshots are not live video or measured wait times."
  );
  // verify compact layouts and color schemes against the actual hydrated page
  for (const layout of [
    { width: 1440, height: 900, colorScheme: "light" as const },
    { width: 390, height: 844, colorScheme: "light" as const },
    { width: 390, height: 844, colorScheme: "dark" as const },
  ]) {
    await page.setViewportSize({ width: layout.width, height: layout.height });
    await page.emulateMedia({ colorScheme: layout.colorScheme });
    await expect(page.locator("main h1")).toHaveCount(1);
    await expect(planning).toBeVisible();
    // ensure the white camera footer stays readable after the theme changes
    await expect(page.locator("html")).toHaveClass(
      layout.colorScheme === "dark" ? /\bdark\b/ : /^(?!.*\bdark\b).*$/
    );
    const freshness = page.getByText(/^Image updated /).first();
    await expect(freshness).toBeVisible();
    await expect(freshness).toHaveCSS("color", "rgb(14, 30, 42)");
    await expect(freshness.locator("..")).toHaveCSS(
      "background-color",
      "rgb(255, 255, 255)"
    );
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth)
    ).toBeLessThanOrEqual(layout.width);
    await page.screenshot({
      path: `/tmp/cameras-seo-${layout.width}-${layout.colorScheme}.png`,
      fullPage: true,
    });
  }
  // the same frame keeps aging until polling discovers a newer image
  const imageAge = page.getByText(/^Image updated /).first();
  await expect(imageAge).toHaveText("Image updated 2 mins ago");
  await page.clock.fastForward(60_000);
  await expect(imageAge).toHaveText("Image updated 3 mins ago");
  await fixture("/__fixture__/control", {
    clock: "2026-07-29T10:00:59.000Z",
    refreshVersion: 2,
  });
  await page.clock.runFor(10_001);
  await expect(imageAge).toHaveText("Image updated 2 mins ago");
  expect(browserErrors).toEqual([]);
});

// verify both camera directions named by the webmaster evidence
for (const { arrival, departure, oppositePath, path } of [
  {
    arrival: "Mukilteo",
    departure: "Clinton",
    oppositePath: "/mukilteo/cameras",
    path: "/clinton/cameras",
  },
  {
    arrival: "Clinton",
    departure: "Mukilteo",
    oppositePath: "/clinton/cameras",
    path: "/mukilteo/cameras",
  },
] as const) {
  test(`@webmaster-remediation keeps ${departure} camera scope stable through hydration`, async ({
    page,
  }) => {
    // align camera freshness with the deterministic source timestamp
    await page.clock.install({ time: new Date("2026-07-29T09:59:59.000Z") });
    const browserErrors: string[] = [];
    // capture runtime failures on the exact evidence route
    page.on("pageerror", (error) => browserErrors.push(error.message));
    const response = await page.goto(`https://ferry.fyi:4177${path}`, {
      waitUntil: "domcontentloaded",
    });
    expect(response?.status()).toBe(200);
    const initial = new JSDOM(await response!.text());
    const { document } = initial.window;
    const heading = `${departure} ferry terminal cameras`;
    const oppositeLabel = `View ${arrival} ferry terminal cameras`;

    expect(document.title).toBe(
      `${departure} to ${arrival} Ferry Traffic Cameras - Ferry FYI`
    );
    expect(document.querySelector("main h1")?.textContent).toBe(heading);
    expect(document.querySelector("main")?.textContent).toContain(
      `at the ${departure} ferry terminal before departing for ${arrival}`
    );
    expect(document.querySelector("main img")?.getAttribute("alt")).toBe(
      `Traffic camera at ${departure} ferry terminal: ${departure} holding area`
    );
    expect(
      document.querySelector(`a[href="${oppositePath}"]`)?.textContent
    ).toBe(oppositeLabel);
    initial.window.close();

    await expect(page.locator("#root")).toHaveAttribute(
      "data-ferry-fyi-snapshot-consumed",
      "true"
    );
    await expect(
      page.getByRole("button", { name: "Reload Cameras" })
    ).toBeVisible();
    await expect(
      page.getByRole("heading", { level: 1, name: heading })
    ).toBeVisible();
    await expect(
      page.getByAltText(
        `Traffic camera at ${departure} ferry terminal: ${departure} holding area`
      )
    ).toBeVisible();
    await expect(
      page.getByRole("link", { name: oppositeLabel })
    ).toHaveAttribute("href", oppositePath);
    expect(browserErrors).toEqual([]);
  });
}

// recover indexed numeric links before rendering a canonical public document
test("redirects legacy terminal ids without carrying private query state", async () => {
  const legacy = await raw("/3/alerts?utm_source=bing&token=canary", {
    redirect: "manual",
  });
  expect(legacy.response.status).toBe(301);
  expect(legacy.response.headers.get("location")).toBe("/bainbridge/alerts");
  expect(legacy.body).not.toContain("canary");
  expect(legacy.body).not.toContain('id="ferry-fyi-public-ssr-snapshot"');
  const canonical = await raw("/bainbridge/alerts");
  expect(canonical.response.status).toBe(200);
  expectDocumentHeaders(canonical.response);
  expect(canonical.body).toContain(
    'href="https://ferry.fyi/bainbridge/alerts"'
  );
  expect(canonical.body).not.toContain(privateCanary);
});

// verify web manual fallback and published privacy
test("@automatic-checkins keeps web manual-only and publishes the native privacy contract", async ({
  page,
}) => {
  // preserve the privacy-safe public snapshot for deterministic browser assertions
  await page.route(/\/assets\/entry-client\.[^/]+\.js$/, (route) =>
    route.abort()
  );
  const leaderboard = await page.goto(
    "https://ferry.fyi:4177/leaderboards/terminals/7",
    { waitUntil: "domcontentloaded" }
  );
  expect(leaderboard?.status()).toBe(200);
  await expect(page.getByRole("heading", { name: "Seattle" })).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Automatic leaderboard check-ins" })
  ).toHaveCount(0);
});

// verify the published privacy contract independently
test("@automatic-checkins publishes the native privacy contract", async ({
  page,
}) => {
  // preserve the privacy-safe public snapshot for deterministic browser assertions
  await page.route(/\/assets\/entry-client\.[^/]+\.js$/, (route) =>
    route.abort()
  );
  const privacy = await page.goto("https://ferry.fyi:4177/privacy", {
    waitUntil: "domcontentloaded",
  });
  expect(privacy?.status()).toBe(200);
  await expect(
    page.getByRole("heading", { name: "Privacy Policy" })
  ).toBeVisible();
  // require the complete policy in initial HTML rather than a lazy chunk
  await expect(page.locator("main")).toContainText(
    "Optional automatic check-ins"
  );
  await expect(page.locator("main")).toContainText(
    "becomes ineligible exactly 12 hours"
  );
  await expect(page.locator("main")).toContainText(
    "Manual check-in remains available."
  );
  await expect(page.locator("main")).not.toContainText(privateCanary);
});

test("hydrates without replacing the root and refreshes anonymous data", async ({
  page,
}) => {
  const initial = await raw("/");
  expect(initial.body).toContain(">Seattle<");
  await fixture("/__fixture__/control", { refreshVersion: 2 });
  await installRootSentinel(page);
  const { promise: browserPhaseGate, resolve: releaseBrowserPhase } =
    Promise.withResolvers<void>();
  await page.route("**/assets/browserApp.*.js", async (route) => {
    await browserPhaseGate;
    await route.continue();
  });
  const hydrationDiagnostics: string[] = [];
  const pageErrors: string[] = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  page.on("console", (message) => {
    const text = message.text();
    if (
      /hydration|react-recoverable-error|did not match|server rendered/i.test(
        text
      )
    ) {
      hydrationDiagnostics.push(text);
    }
  });

  const response = await page.goto("/", { waitUntil: "domcontentloaded" });
  expect(response?.status()).toBe(200);
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  await page.waitForTimeout(500);
  expect(pageErrors).toEqual([]);
  expect(
    await page.evaluate(() => {
      const fixtureWindow = window as Window & {
        __fixtureInitialMeaningful?: Element;
      };
      return (
        fixtureWindow.__fixtureInitialMeaningful ===
          document.querySelector("#root a") &&
        document.activeElement === fixtureWindow.__fixtureInitialMeaningful
      );
    })
  ).toBe(true);
  releaseBrowserPhase();
  await page.waitForLoadState("networkidle");
  expect(pageErrors).toEqual([]);
  await expect(
    page.getByText("Seattle refreshed", { exact: true }).first()
  ).toBeVisible();
  expect(
    await page.evaluate(
      () =>
        (window as Window & { __fixtureInitialRoot?: Element })
          .__fixtureInitialRoot === document.querySelector("#root")
    )
  ).toBe(true);
  expect(hydrationDiagnostics).toEqual([]);
});

test("retains rendered schedule when post-hydration refresh is blocked", async ({
  page,
}) => {
  // keep the browser and seeded schedule on the same overnight service day
  await page.clock.setFixedTime("2026-07-29T09:59:59.000Z");
  await page.route("**/api/**", (route) => route.abort("failed"));
  await page.goto("/seattle", { waitUntil: "domcontentloaded" });
  await expect(
    page.getByRole("heading", {
      name: "Seattle to Bainbridge ferry wait times & schedule",
    })
  ).toBeVisible();
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  await expect(page.getByText(/\d+:\d+ [AP]M/).first()).toBeVisible();
  await expect(
    page.getByText("No WSF wait report available", { exact: true })
  ).toBeVisible();
  await expect(
    page.getByText("Wait time not forecast", { exact: true })
  ).toHaveCount(0);
});

// verify compact history in both source html and the hydrated production app
for (const javaScriptEnabled of [false, true]) {
  test(`keeps compact past sailings above now with JavaScript ${javaScriptEnabled}`, async ({
    browser,
  }) => {
    const now = "2026-07-29T19:00:00.000Z";
    await fixture("/__fixture__/control", {
      adEnabled: true,
      clock: now,
      pastSailings: true,
    });
    const context = await browser.newContext({
      ignoreHTTPSErrors: true,
      javaScriptEnabled,
      serviceWorkers: "block",
      viewport: { height: 844, width: 390 },
    });
    const page = await context.newPage();
    const diagnostics: string[] = [];
    // record unexpected runtime failures or hydration mismatches
    page.on("pageerror", (error) => diagnostics.push(error.message));
    page.on("console", (message) => {
      // ignore expected failed fixture refreshes
      if (/hydration|did not match|react-recoverable/i.test(message.text())) {
        diagnostics.push(message.text());
      }
    });
    try {
      // retain the compatible seed without relying on external providers
      if (javaScriptEnabled) {
        await page.clock.setFixedTime(now);
        await page.addInitScript(() =>
          localStorage.setItem("noLocation", "true")
        );
        await page.route("**/api/schedule/**", (route) =>
          route.abort("failed")
        );
        // keep the fixture creative visible without creating a real campaign or exposure
        await page.route("**/api/ads/exposures", (route) =>
          route.fulfill({
            contentType: "application/json",
            json: {
              creative: {
                advertiserName: "Fixture Coffee",
                body: "Coffee by the dock.",
                campaignId: "5ed338e9-acbb-4cca-9380-1a923bfca5c8",
                headline: "Fixture creative",
                placementKey: route.request().postDataJSON().placementKey,
                targetUrl: "https://example.com/coffee",
              },
              expiresAt: null,
              token: null,
            },
          })
        );
      }
      await page.goto("https://ferry.fyi:4177/seattle/bainbridge", {
        waitUntil: "networkidle",
      });
      // wait until browser takeover finishes before measuring interactive rows
      if (javaScriptEnabled) {
        await expect(page.locator("#root")).toHaveAttribute(
          "data-ferry-fyi-snapshot-consumed",
          "true"
        );
        await expect(
          page.locator('[data-recent-sailings] section[role="button"]')
        ).toHaveCount(4);
      }
      const waitCard = page.locator(
        '[aria-labelledby="schedule-wait-heading"]'
      );
      const sailingCard = page.locator(
        '[aria-labelledby="schedule-next-heading"]'
      );
      // preserve the concise header in source html and browser takeover
      await expect(page.locator("main")).not.toContainText("Pacific time");
      await expect(sailingCard.locator("h2")).toHaveText("Next sailing");
      await expect(sailingCard).not.toContainText("Source:");
      await expect(sailingCard).not.toContainText("Fixture Ferry");
      await expect(page.locator("main")).not.toContainText(
        "Sailings for this service date"
      );
      await expect(page.locator("#departures > h2")).toHaveCount(0);
      const waitBox = await waitCard.boundingBox();
      const sailingBox = await sailingCard.boundingBox();
      expect(waitBox).not.toBeNull();
      expect(sailingBox).not.toBeNull();
      expect(waitBox!.y).toBe(sailingBox!.y);
      expect(waitBox!.x + waitBox!.width).toBeLessThan(sailingBox!.x);
      const links = page.getByRole("navigation", { name: "Route quick links" });
      await expect(links.locator('a svg[aria-hidden="true"]')).toHaveCount(8);
      await expect(page.locator("main")).not.toContainText(
        "Plan your crossing"
      );
      await expect(page.locator("main")).not.toContainText("How to read");
      await expect(links.locator("a")).toHaveText([
        "What boat will I make?",
        "Ferry line cameras",
        "Terminal info",
        "Schedule from Bainbridge",
        "Route Map",
        "How much does it cost?",
        "Tickets",
        "WSF Alerts",
      ]);
      // the reverse schedule shares the same wrapping row as the other tools
      await expect(links.locator('a[href="/bainbridge"]')).toHaveText(
        "Schedule from Bainbridge"
      );
      await expect(page.locator("main")).not.toContainText(
        "boarding guarantee"
      );
      const history = page.locator("div[data-past-sailings]");
      const older = history.locator("details[data-older-sailings]");
      const summary = older.locator(":scope > summary");
      await expect(summary.locator("span:visible")).toHaveText(
        "Open 2 previous sailings"
      );
      expect(await older.getAttribute("open")).toBeNull();
      const recent = history.locator("ul[data-recent-sailings]");
      const rows = javaScriptEnabled
        ? recent.locator('section[role="button"]')
        : recent.locator("li > details > summary");
      await expect(rows).toHaveCount(4);
      // preserve unpadded clock text and observed facts in the visible headers
      expect(await rows.locator("time").allTextContents()).toEqual([
        "9:30 AM",
        "10:00 AM",
        "10:30 AM",
        "11:00 AM",
      ]);
      await expect(rows.first()).toContainText("7 min late");
      await expect(rows.locator("svg")).toHaveCount(0);
      const delay = rows
        .first()
        .locator('[title="Confirmed departure timing"]');
      await expect(delay).toHaveClass(/text-late-light/);
      await expect(
        rows.nth(1).locator('[title="Confirmed departure timing"]')
      ).toHaveCount(0);
      const delayBox = await delay.boundingBox();
      const compactTimeBox = await rows.first().locator("time").boundingBox();
      const compactRowBox = await rows.first().boundingBox();
      expect(delayBox!.x).toBeLessThan(compactTimeBox!.x);
      expect(
        Math.abs(
          compactTimeBox!.x +
            compactTimeBox!.width -
            (compactRowBox!.x + compactRowBox!.width - 12)
        )
      ).toBeLessThan(1);
      await expect(rows.first()).not.toContainText("Fixture Ferry");
      await expect(rows.locator("[data-confirmed-capacity-fill]")).toHaveCount(
        4
      );
      // compare semantic widths rather than renderer-specific style serialization
      const fillWidths = await rows
        .locator("[data-confirmed-capacity-fill]")
        .evaluateAll((fills) =>
          fills.map((fill) => (fill as HTMLElement).style.width)
        );
      expect(fillWidths).toEqual(["50%", "100%", "50%", "50%"]);
      // keep hour digits right aligned without zero padding
      const clockEdges = await rows
        .locator("time > span:first-child")
        .evaluateAll((clocks) =>
          clocks.map((clock) => clock.getBoundingClientRect().right)
        );
      expect(new Set(clockEdges).size).toBe(1);
      const ad = page.locator('[aria-label^="Advertisement from"]').first();
      await expect(ad).toBeVisible();
      const adBox = await ad.boundingBox();
      const historyBox = await history.boundingBox();
      const nowBox = await page
        .locator('[aria-label="Current time"]')
        .boundingBox();
      expect((await rows.first().boundingBox())?.height).toBe(28);
      expect(adBox!.y + adBox!.height).toBeLessThanOrEqual(historyBox!.y);
      expect(historyBox!.y + historyBox!.height).toBeLessThanOrEqual(nowBox!.y);
      await summary.focus();
      await page.keyboard.press("Enter");
      await expect(older).toHaveAttribute("open", "");
      await expect(summary.locator("span:visible")).toHaveText(
        "Hide previous sailings"
      );
      const olderRows = javaScriptEnabled
        ? older.locator('section[role="button"]')
        : older.locator("li > details > summary");
      await expect(olderRows).toHaveCount(2);
      // exercise native keyboard activation independently of the expected refresh-error toast
      await rows.first().focus();
      await page.keyboard.press("Enter");
      // full historical details stay accessible behind the compact header
      if (javaScriptEnabled) {
        await expect(
          history.getByRole("tab", { name: "Vessel", exact: true })
        ).toBeVisible();
      } else {
        await expect(
          recent.locator("[data-public-sailing]").first()
        ).toBeVisible();
        await expect(history).toContainText("Confidence: high");
      }
      expect(diagnostics).toEqual([]);
    } finally {
      await context.close();
    }
  });
}

// keep the wait-first initial document and live route on the same pacific ferry day
for (const [instant, serviceDate, dateLabel] of [
  ["2026-07-29T09:59:00.000Z", "2026-07-28", "July 28, 2026"],
  ["2026-07-29T10:00:00.000Z", "2026-07-29", "July 29, 2026"],
] as const) {
  // compare initial html with the rendered browser at either side of 03:00
  test(`keeps wait-first service date through hydration at ${instant}`, async ({
    page,
  }) => {
    await fixture("/__fixture__/control", { clock: instant });
    await page.clock.setFixedTime(instant);
    const initial = await raw("/seattle/bainbridge");
    const initialDocument = new JSDOM(initial.body);
    expect(
      initialDocument.window.document.querySelector("h1")?.textContent
    ).toBe("Seattle to Bainbridge ferry wait times & schedule");
    expect(
      initialDocument.window.document.querySelector(
        '[aria-labelledby="schedule-wait-heading"]'
      )?.textContent
    ).toContain("No WSF wait report available");
    expect(
      initialDocument.window.document.querySelector(
        `time[datetime="${serviceDate}"]`
      )
    ).not.toBeNull();
    initialDocument.window.close();
    const scheduleRequests: string[] = [];
    // record the service date used by the browser's existing schedule refresh
    page.on("request", (request) => {
      const { pathname } = new URL(request.url());
      // collect only this route's schedule reads
      if (pathname.startsWith("/api/schedule/7/3/")) {
        scheduleRequests.push(pathname);
      }
    });
    await page.goto("/seattle/bainbridge", { waitUntil: "networkidle" });
    await expect(page.locator("#root")).toHaveAttribute(
      "data-ferry-fyi-snapshot-consumed",
      "true"
    );
    await expect(page.locator("h1")).toHaveText(
      "Seattle to Bainbridge ferry wait times & schedule"
    );
    await expect(page.locator(`time[datetime="${serviceDate}"]`)).toHaveText(
      dateLabel
    );
    await expect(
      page.getByText("No WSF wait report available", { exact: true })
    ).toBeVisible();
    await expect(
      page.getByText("Wait time not forecast", { exact: true })
    ).toHaveCount(0);
    await expect(
      page
        .getByRole("navigation", { name: "Route quick links" })
        .getByRole("link", { name: "What boat will I make?", exact: true })
    ).toBeVisible();
    expect(scheduleRequests).toEqual([`/api/schedule/7/3/${serviceDate}`]);
    expect(new URL(page.url()).searchParams.has("date")).toBe(false);
  });
}

const waitLabelClock = "2026-07-29T19:00:00.000Z";
const waitReportTime = "2026-07-29T18:30:00.000Z";
const mixedWaitTitle = "Mukilteo overhead passenger loading unavailable";
const boardingInstruction = "Use the north ramp for accessible boarding.";
const rampWaitInstructions =
  "Wait for the attendant’s signal before using the north ramp. " +
  "Please wait for vehicles to clear the north ramp before boarding.";
const mixedWaitSentence =
  "A 60 Minute Wait is reported at Mukilteo for vehicle traffic.";
const rawWaitText =
  /Terminal Status|for Drivers|fixture tollbooth|Vehicle wait (?:of several minutes|report)|for vehicle traffic/i;

// check the chosen report and preserve the full service notice on alerts
// prettier-ignore
for (const [
  departingId,
  arrivingId,
  reportName,
  variant,
  scenario,
  otherDeparture
] of [
  ["14", "5", "Mukilteo", "one-hour", "attribute one hour to Mukilteo only"],
  ["14", "5", "Mukilteo", "half-hour", "show age for a fractional-hour report"],
  [
    "14",
    "5",
    "Mukilteo",
    "mixed",
    "preserve the passenger loading advisory in both directions"
  ],
  [
    "3",
    "7",
    "Bainbridge Island",
    "description",
    "attribute a Bainbridge Island description"
  ],
  ["8", "12", "Edmonds", "one-hour", "attribute one hour to Edmonds only"],
  [
    "17",
    "11",
    "Port Townsend",
    "one-hour",
    "attribute one hour to Port Townsend only"
  ],
  [
    "16",
    "21",
    "Pt. Defiance",
    "one-hour",
    "recognize the dotted Point Defiance name"
  ],
  [
    "10",
    "1",
    "Friday Harbor",
    "one-hour",
    "recognize Friday Harbor on the San Juan route"
  ],
  [
    "9",
    "20",
    "Fauntleroy",
    "one-hour",
    "isolate Fauntleroy on the Southworth and Vashon routes",
    "22"
  ]
] as const) {
  // compare scoped initial html with the live route after hydration
  test(`schedule terminal wait labels ${scenario}`, async ({ page }) => {
    const hasRampWaitInstruction = departingId === "14" && variant === "one-hour";
    await fixture("/__fixture__/control", {
      clock: waitLabelClock,
      maintenanceEnabled: true,
      scheduleWait: { departingId, arrivingId, reportName, variant }
    });
    await page.clock.setFixedTime(waitLabelClock);
    const diagnostics: string[] = [];
    page.on("pageerror", (error) => diagnostics.push(error.message));
    // capture hydration diagnostics alongside page errors
    page.on("console", (message) => {
      // include recoverable hydration errors that do not reach pageerror
      if (
        /hydration|did not match|react-recoverable|server rendered/i.test(
          message.text()
        )
      ) {
        diagnostics.push(message.text());
      }
    });

    const waitLabel =
      variant === "half-hour" ? "90 Minute Wait" : "One Hour Wait";
    const directions = [
      ...(otherDeparture ? [[otherDeparture, departingId] as const] : []),
      [arrivingId, departingId],
      [departingId, arrivingId]
    ] as const;
    // check both directions and any adjacent departure that sees the report
    for (const [departure, arrival] of directions) {
      const path = getCanonicalRouteBasePath(departure, arrival);
      expect(path).not.toBeNull();
      const expectedLabel =
        departure === departingId ? waitLabel : "No WSF wait report available";
      const browserPhaseGate = Promise.withResolvers<void>();
      // hydrate the public schedule before allowing the live route to replace it
      if (hasRampWaitInstruction) {
        await page.route(
          /\/assets\/browserApp\.[\w-]+\.js$/,
          async (route) => {
            await browserPhaseGate.promise;
            await route.continue();
          },
          { times: 1 }
        );
      }
      const response = await page.goto(path!, {
        waitUntil: hasRampWaitInstruction ? "domcontentloaded" : "networkidle"
      });
      expect(response?.status()).toBe(200);
      const markup = JSDOM.fragment(await response!.text());
      const initialCard = markup.querySelector(
        '[aria-labelledby="schedule-wait-heading"]'
      );
      expect(initialCard?.querySelector("p")?.textContent).toBe(expectedLabel);
      expect(initialCard?.textContent).not.toMatch(rawWaitText);
      expect(initialCard?.textContent).not.toContain(mixedWaitTitle);
      expect(initialCard?.textContent).not.toContain(boardingInstruction);
      const initialCardTimes = initialCard?.querySelectorAll("time");

      const notices = markup.querySelector(
        'aside[aria-label="Service notices"]'
      );
      expect(notices?.textContent).toContain("Fixture maintenance notice");
      expect(notices?.textContent).toContain("Fixture public update 1");
      // the adjacent terminal sees the report through its mate only
      if (departure !== otherDeparture) {
        expect(notices?.textContent).toContain(
          "Follow the marked pedestrian walkway."
        );
        expect(notices?.textContent).not.toContain(
          `Expect a 20 Minute Wait for the accessibility shuttle at ${reportName} Terminal.`
        );
      }
      expect(notices?.textContent).not.toMatch(rawWaitText);
      expect(notices?.textContent).not.toContain(waitLabel);
      // retain the mixed report's service text and source metadata
      if (variant === "mixed") {
        const heading = [...(notices?.querySelectorAll("h2") ?? [])].find(
          (element) => element.textContent === mixedWaitTitle
        );
        const notice = heading?.closest("section");
        expect(notice?.querySelector("p")?.textContent).toBe(
          boardingInstruction
        );
        expect(notice?.textContent).toContain("info");
        expect(notice?.querySelector("time")?.getAttribute("datetime")).toBe(
          waitReportTime
        );
      }
      // retain the instructions and source metadata beneath a queue-only heading
      if (hasRampWaitInstruction) {
        const heading = [...(notices?.querySelectorAll("h2") ?? [])].find(
          (element) => element.textContent === "WSF service notice"
        );
        const notice = heading?.closest("section");
        expect(notice?.querySelector("p")?.textContent).toBe(rampWaitInstructions);
        expect(notice?.textContent).toContain("high");
        expect(notice?.querySelector("time")?.getAttribute("datetime")).toBe(
          waitReportTime
        );
      }

      await expect(page.locator("#root")).toHaveAttribute(
        "data-ferry-fyi-snapshot-consumed",
        "true"
      );
      // verify the projected notice survives snapshot hydration
      if (hasRampWaitInstruction) {
        try {
          const notice = page
            .getByRole("complementary", { name: "Service notices" })
            .locator("section")
            .filter({
              has: page.getByRole("heading", {
                name: "WSF service notice",
                exact: true
              })
            });
          await expect(
            notice.getByText(rampWaitInstructions, { exact: true })
          ).toBeVisible();
          await expect(notice).toContainText("high");
          await expect(notice.locator("time")).toHaveAttribute(
            "datetime",
            waitReportTime
          );
        } finally {
          browserPhaseGate.resolve();
        }
      }
      const card = page.getByRole("region", {
        name: "Vehicle wait",
        exact: true
      });
      await expect(
        card.getByText(expectedLabel, { exact: true })
      ).toBeVisible();
      await expect(card).not.toContainText(rawWaitText);
      await expect(card).not.toContainText(mixedWaitTitle);
      await expect(card).not.toContainText(boardingInstruction);
      const cardTime = card.locator("time");
      // verify the positive card carries the original source instant
      if (departure === departingId) {
        expect(initialCardTimes).toHaveLength(1);
        expect(
          Date.parse(initialCardTimes?.[0]?.getAttribute("datetime") ?? "")
        ).toBe(Date.parse(waitReportTime));
        await expect(cardTime).toBeVisible();
        const displayedReportTime = await cardTime.getAttribute("datetime");
        expect(Date.parse(displayedReportTime ?? "")).toBe(
          Date.parse(waitReportTime)
        );
      } else {
        expect(initialCard?.textContent).not.toContain(waitLabel);
        expect(initialCardTimes).toHaveLength(0);
        await expect(card.getByText(waitLabel, { exact: true })).toHaveCount(0);
        await expect(cardTime).toHaveCount(0);
      }

      const alerts = page.getByRole("link", { name: "Alerts and bulletins" });
      await expect(alerts).toHaveText(
        departure === otherDeparture ? "" : "30 mins ago"
      );
      await expect(alerts).toHaveAttribute("href", `${path}/alerts`);
    }

    // verify the non-schedule badge and the original mixed alert after navigation
    if (
      departingId === "14" &&
      (variant === "one-hour" || variant === "mixed")
    ) {
      const alerts = page.getByRole("link", { name: "Alerts and bulletins" });
      await alerts.click();
      await expect(page).toHaveURL(/\/mukilteo\/alerts$/);
      // the same one-hour source still supplies the compact alerts badge
      if (variant === "one-hour") {
        await expect(alerts).toHaveText("1hr wait");
        await expect(page.getByText(
          `A vehicle wait of several minutes is reported at Mukilteo near the fixture tollbooth. ${rampWaitInstructions}`,
          { exact: true }
        )).toBeVisible();
      } else {
        const heading = page.getByRole("heading", {
          name: mixedWaitTitle,
          exact: true
        });
        await expect(heading).toBeVisible();
        const report = page.getByRole("listitem").filter({
          has: heading
        });
        await expect(
          report.getByText(`${boardingInstruction} ${mixedWaitSentence}`, {
            exact: true
          })
        ).toBeVisible();
      }
    }

    expect(diagnostics).toEqual([]);
  });
}

// exercise the real calendar callback contract during an open-page service-day rollover
test("advances an undated wait-first schedule at 03:00 Pacific", async ({
  page,
}) => {
  const before = "2026-07-29T09:59:55.000Z";
  const after = "2026-07-29T10:00:00.000Z";
  await fixture("/__fixture__/control", { clock: before });
  await page.clock.setFixedTime(before);
  await page.goto("/seattle/bainbridge", { waitUntil: "networkidle" });
  await expect(page.locator('time[datetime="2026-07-28"]')).toHaveText(
    "July 28, 2026"
  );
  await fixture("/__fixture__/control", { clock: after });
  await page.clock.setFixedTime(after);
  // allow the existing ten-second live clock tick to request the new service date
  await expect(page.locator('time[datetime="2026-07-29"]')).toHaveText(
    "July 29, 2026",
    { timeout: 15_000 }
  );
  await expect(
    page.getByText("No WSF wait report available", { exact: true })
  ).toBeVisible();
  await expect(
    page.getByText("Wait time not forecast", { exact: true })
  ).toHaveCount(0);
  await expect(page.locator('[aria-label="Set Date"]')).toContainText("29");
  expect(new URL(page.url()).searchParams.has("date")).toBe(false);
});

test("retains alerts snapshot freshness when post-hydration refresh is blocked", async ({
  page,
}) => {
  await page.route("**/api/**", (route) => route.abort("failed"));
  await page.goto("/seattle/alerts", { waitUntil: "domcontentloaded" });
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  const marker = page.locator('[data-live-freshness="bulletins"]');
  await expect(marker).toBeVisible();
  const timestamp = await marker.getAttribute("data-source-updated-at");
  expect(timestamp).toMatch(/^\d+$/);
  await page.waitForTimeout(500);
  await expect(marker).toHaveAttribute("data-source-updated-at", timestamp!);
});

// validate fixed Pacific origin reuse independent of ad placement
test("rolls the cache at 03:00 Pacific and does not commit a crossing fill", async () => {
  const cachePath = "/seattle/alerts";
  const before = await raw(cachePath);
  expect(before.body).toContain("Seattle");
  await fixture("/__fixture__/control", { refreshVersion: 2 });
  const sameDay = await raw(cachePath);
  expect(sameDay.body).toBe(before.body);

  await fixture("/__fixture__/control", {
    clock: "2026-07-29T10:00:00.000Z",
  });
  const nextDay = await raw(cachePath);
  expect(nextDay.body).toContain("Seattle refreshed");
  expect(nextDay.body).not.toBe(before.body);

  await fixture("/__fixture__/reset", {});
  await fixture("/__fixture__/control", {
    advanceAfterLoadTo: "2026-07-29T10:00:00.000Z",
  });
  const crossingFill = await raw(cachePath);
  expect(crossingFill.response.status).toBe(200);
  await fixture("/__fixture__/control", {
    advanceAfterLoadTo: null,
    refreshVersion: 2,
  });
  const retry = await raw(cachePath);
  expect(retry.body).toContain("Seattle refreshed");
  expect(retry.body).not.toBe(crossingFill.body);
});

// retain a safe description through the disabled-document browser handoff
test("serves the documents-disabled fallback with noindex intermediary headers", async ({
  page,
}) => {
  await fixture("/__fixture__/reset", {}, 4178);
  const disabled = await raw("/about", { port: 4178 });
  expect(disabled.response.status).toBe(200);
  expectDescriptionAndImageAlt(disabled.body);
  expect(disabled.body).toContain('data-ferry-fyi-render-mode="disabled"');
  expect(disabled.body).not.toContain("ferry-fyi-public-ssr-snapshot");
  expect(disabled.response.headers.get("x-robots-tag")).toBe(
    "noindex, noarchive"
  );
  expectDocumentHeaders(disabled.response);
  await page.goto("https://ferry.fyi:4178/about", { waitUntil: "networkidle" });
  await expectHydratedDescriptionAndImageAlt(page);
});

test("changes cache-disabled output after the fixture clock advances", async () => {
  await fixture("/__fixture__/reset", {}, 4179);
  const uncachedOne = await raw("/about", { port: 4179 });
  await fixture(
    "/__fixture__/control",
    { clock: "2026-07-29T10:00:00.000Z" },
    4179
  );
  const uncachedTwo = await raw("/about", { port: 4179 });
  expect(uncachedOne.response.status).toBe(200);
  expect(uncachedTwo.response.status).toBe(200);
  expect(uncachedTwo.body).not.toBe(uncachedOne.body);
});

// preserve hard errors while making the shared recovery links usable
test("serves a hydratable 404 document with intermediary headers", async ({
  page,
}) => {
  await fixture("/__fixture__/reset", {});
  const notFound = await raw("/not-a-ferry-page");
  expect(notFound.response.status).toBe(404);
  expectDescriptionAndImageAlt(notFound.body);
  expect(notFound.body).toContain("Page not found");
  expect(notFound.body).toContain('data-ferry-fyi-render-mode="snapshot"');
  expect(notFound.body).toContain('id="ferry-fyi-public-ssr-snapshot"');
  expectDocumentHeaders(notFound.response);
  const response = await page.goto("/not-a-ferry-page", {
    waitUntil: "networkidle",
  });
  expect(response?.status()).toBe(404);
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  await expect(
    page.getByRole("heading", { name: "Page not found" })
  ).toBeVisible();
  await expect(page.locator('head meta[name="robots"]')).toHaveAttribute(
    "content",
    "noindex,follow"
  );
  await expectHydratedDescriptionAndImageAlt(page);
  await page.getByRole("link", { name: "Find a ferry schedule" }).click();
  await expect(page).toHaveURL(/\/$/);
  await expect(
    page.getByRole("heading", {
      name: "Washington State Ferries schedules",
      exact: true,
    })
  ).toBeVisible();
});

test("serves machine discovery and isolates unknown API paths", async () => {
  for (const [path, type] of [
    ["/robots.txt", "text/plain"],
    ["/sitemap.xml", "text/xml"],
    ["/llms.txt", "text/plain"],
    ["/openapi.json", "application/json"],
    ["/.well-known/security.txt", "text/plain"],
  ]) {
    const document = await raw(path, { authenticated: false });
    expect(document.response.status).toBe(200);
    expect(document.response.headers.get("content-type")).toContain(type);
    expect(document.response.headers.get("cache-control")).toContain(
      "public, max-age=300"
    );
  }

  const unknownApi = await raw("/api/not-a-real-operation", {
    authenticated: false,
  });
  expect(unknownApi.response.status).toBe(404);
  expect(unknownApi.response.headers.get("content-type")).toContain(
    "application/json"
  );
  expect(unknownApi.response.headers.get("cache-control")).toBe("no-store");
  expect(JSON.parse(unknownApi.body)).toMatchObject({
    body: { error: "api_not_found" },
  });
});

test("retries a render failure without caching the failed response", async () => {
  await fixture("/__fixture__/reset", {});
  await fixture("/__fixture__/control", { failRenders: 1 });
  const failed = await raw("/about");
  expect(failed.response.status).toBe(503);
  expectDescriptionAndImageAlt(failed.body);
  expect(failed.response.headers.get("retry-after")).toBe("30");
  expect(failed.response.headers.get("x-robots-tag")).toBe(
    "noindex, noarchive"
  );
  expect(failed.body).toContain('data-ferry-fyi-render-mode="failure"');
  expect(failed.body).not.toContain("ferry-fyi-public-ssr-snapshot");
  expectDocumentHeaders(failed.response);
  const recovered = await raw("/about");
  expect(recovered.response.status).toBe(200);
  expect(recovered.body).toContain("About Ferry FYI");
  const cached = await raw("/about");
  expect(cached.body).toBe(recovered.body);
});

test("private and callback documents disclose no request or account state", async () => {
  for (const path of [
    "/account",
    "/admin",
    `/callback?code=${privateCanary}&state=${privateCanary}`,
  ]) {
    const { body, response } = await raw(path);
    expect(response.status).toBe(200);
    expectDescriptionAndImageAlt(body);
    expect(response.headers.get("x-robots-tag")).toBe("noindex, noarchive");
    expectDocumentHeaders(response);
    expect(body).not.toContain(privateCanary);
    expect(body).not.toContain("ferry-fyi-public-ssr-snapshot");
    expect(body).toMatch(/data-ferry-fyi-render-mode="(?:private|callback)"/);
  }
});

// verify credential independence on a route eligible for document reuse
test("shares public document bytes and cache identity with credential-bearing requests", async () => {
  const cachePath = "/seattle/alerts";
  const anonymous = await raw(cachePath, { authenticated: false });
  expect(anonymous.response.status).toBe(200);
  await fixture("/__fixture__/control", { refreshVersion: 2 });
  const credentialed = await raw(cachePath);
  expect(credentialed.response.status).toBe(200);
  expect(credentialed.body).toBe(anonymous.body);
  expect(credentialed.body).not.toContain(privateCanary);
  const state = await fixtureState();
  const telemetry = JSON.stringify(state.telemetry);
  expect(telemetry).not.toContain(privateCanary);
  expect(telemetry).not.toMatch(
    /authorization|cookie|user-agent|announcement|accessToken|userId/i
  );
});

test("uses client navigation across static, dynamic, and private routes without remounting", async ({
  page,
}) => {
  const pageErrors: string[] = [];
  const documentRequestUrls: string[] = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  page.on("request", (request) => {
    if (request.resourceType() === "document") {
      documentRequestUrls.push(request.url());
    }
  });
  await page.goto("/about", { waitUntil: "networkidle" });
  expect(pageErrors).toEqual([]);
  expect(documentRequestUrls).toEqual(["https://ferry.fyi:4177/about"]);
  const rootIdentity = await page.locator("#root").evaluate((root) => {
    (window as Window & { __navigationRoot?: Element }).__navigationRoot = root;
    return true;
  });
  expect(rootIdentity).toBe(true);

  const scheduleLink = page.getByRole("link", { name: "Schedule" }).first();
  await scheduleLink.focus();
  await expect(scheduleLink).toBeFocused();
  expect(
    await scheduleLink.evaluate((link) =>
      link.dispatchEvent(
        new MouseEvent("click", {
          bubbles: true,
          button: 0,
          cancelable: true,
        })
      )
    )
  ).toBe(false);
  await expect(page).toHaveURL("/");
  expect(documentRequestUrls).toEqual(["https://ferry.fyi:4177/about"]);
  await page.evaluate(() => {
    history.pushState({}, "", "/account");
    window.dispatchEvent(new PopStateEvent("popstate"));
  });
  await expect(page).toHaveURL("/account");
  expect(
    await page.evaluate(
      () =>
        (window as Window & { __navigationRoot?: Element }).__navigationRoot ===
        document.querySelector("#root")
    )
  ).toBe(true);
  expect(documentRequestUrls).toEqual(["https://ferry.fyi:4177/about"]);
});

test("boots callback documents with create-mode recovery and no private seed", async ({
  page,
}) => {
  const response = await page.goto(`/callback?state=${privateCanary}`, {
    waitUntil: "networkidle",
  });
  expect(response?.status()).toBe(200);
  expect(await response?.text()).not.toContain(privateCanary);
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-render-mode",
    "callback"
  );
  await expect(page.locator("#root")).not.toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  expect(
    await page.locator("#root").evaluate((root) => root.hasChildNodes())
  ).toBe(true);
  expect(await page.locator("#ferry-fyi-public-ssr-snapshot").count()).toBe(0);
});

test("keeps static assets cacheable independently of document policy", async () => {
  const document = await raw("/about");
  const assetPath = document.body.match(
    /(?:src|href)="(\/assets\/[^"]+\.(?:js|css))"/
  )?.[1];
  expect(assetPath).toBeTruthy();
  const asset = await raw(assetPath!);
  expect(asset.response.status).toBe(200);
  expect(asset.response.headers.get("cache-control")).not.toContain("no-store");

  const index = await raw("/index.html", { redirect: "manual" });
  expect(index.response.status).toBe(301);
  expect(index.response.headers.get("location")).toBe("/");
  expectDocumentHeaders(index.response);
  const offline = await raw("/offline.html");
  expect(offline.response.status).toBe(200);
  expectDescriptionAndImageAlt(offline.body);
  expectDocumentHeaders(offline.response);
});

test("installed production worker reaches SSR online and only the offline shell on failure", async ({
  context,
  page,
}) => {
  const workerSource = await raw("/service-worker.js");
  expect(workerSource.response.status).toBe(200);
  expect(workerSource.body).toContain("offline.html");
  expect(workerSource.body).not.toMatch(/url:["']index\.html["']/);

  await page.goto("/about", { waitUntil: "load" });
  expect(
    await page.evaluate(() => ({
      href: location.href,
      isSecureContext,
      serviceWorker: "serviceWorker" in navigator,
    }))
  ).toEqual({
    href: "https://ferry.fyi:4177/about",
    isSecureContext: true,
    serviceWorker: true,
  });
  const registrationScope = await page.evaluate(async () => {
    const registration = await navigator.serviceWorker.ready;
    return registration.scope;
  });
  expect(registrationScope).toBe("https://ferry.fyi:4177/");
  await page.reload({ waitUntil: "networkidle" });
  expect(
    await page.evaluate(() => Boolean(navigator.serviceWorker.controller))
  ).toBe(true);

  const beforeOnlineNavigation = await fixtureState();
  const scheduleResponse = await page.goto("/seattle", {
    waitUntil: "networkidle",
  });
  const beforeRollover = await scheduleResponse?.text();
  // inspect the directional heading across react's inline text boundaries
  const beforeDocument = new JSDOM(beforeRollover);
  expect(beforeDocument.window.document.querySelector("h1")?.textContent).toBe(
    "Seattle to Bainbridge ferry wait times & schedule"
  );
  beforeDocument.window.close();
  const afterOnlineNavigation = await fixtureState();
  expect(afterOnlineNavigation.requests).toBeGreaterThan(
    beforeOnlineNavigation.requests
  );
  expect(afterOnlineNavigation.fills).toBeGreaterThan(
    beforeOnlineNavigation.fills
  );
  await expect(
    page.getByText("Seattle", { exact: true }).first()
  ).toBeVisible();
  await fixture("/__fixture__/control", {
    clock: "2026-07-29T10:00:00.000Z",
    refreshVersion: 2,
  });
  const rolloverResponse = await page.goto("/seattle", {
    waitUntil: "networkidle",
  });
  const afterRollover = await rolloverResponse?.text();
  // keep the refreshed heading assertion on the actual rendered page
  const afterDocument = new JSDOM(afterRollover);
  expect(afterDocument.window.document.querySelector("h1")?.textContent).toBe(
    "Seattle refreshed to Bainbridge ferry wait times & schedule"
  );
  afterDocument.window.close();
  expect(afterRollover).not.toBe(beforeRollover);
  const afterRolloverState = await fixtureState();
  expect(afterRolloverState.requests).toBeGreaterThan(
    afterOnlineNavigation.requests
  );
  expect(afterRolloverState.fills).toBeGreaterThan(afterOnlineNavigation.fills);
  await expect
    .poll(() =>
      page.evaluate(async () => {
        for (const cache of await caches.keys()) {
          const opened = await caches.open(cache);
          if (
            (await opened.keys()).some(
              ({ url }) => new URL(url).pathname === "/offline.html"
            )
          ) {
            return true;
          }
        }
        return false;
      })
    )
    .toBe(true);
  const cachedRequests = await page.evaluate(async () => {
    const results: { cache: string; url: string }[] = [];
    for (const cache of await caches.keys()) {
      const opened = await caches.open(cache);
      for (const request of await opened.keys()) {
        results.push({ cache, url: request.url });
      }
    }
    return results;
  });
  expect(
    cachedRequests.some(({ url }) => new URL(url).pathname === "/offline.html")
  ).toBe(true);
  expect(
    cachedRequests.some(({ url }) => new URL(url).pathname === "/seattle")
  ).toBe(false);
  expect(
    cachedRequests
      .filter(({ cache }) => cache.includes("api"))
      .every(({ url }) => new URL(url).pathname.startsWith("/api/"))
  ).toBe(true);

  await context.setOffline(true);
  await page.goto("/seattle", { waitUntil: "domcontentloaded" });
  await expect(
    page.getByRole("heading", { name: "You’re offline" })
  ).toBeVisible();
  expect(
    await page.locator("#offline-root").getAttribute("data-document-mode")
  ).toBe("csr-offline");
  expect(await page.locator("#root").count()).toBe(0);
  expect(await page.locator("#ferry-fyi-public-ssr-snapshot").count()).toBe(0);
});

// prove full meaningful documents with scripts disabled
for (const [path, title, required] of [
  ["/about", "Ferry FYI", ["Open-Meteo", "forecasts"]],
  [
    "/data-sources",
    "Data sources and API guide",
    [
      "Data sources and freshness",
      "Citing Ferry FYI data",
      "Corrections and limits",
      "/api/fares/catalog",
    ],
  ],
  [
    "/forecasting",
    "Forecasting",
    ["How delay forecasts work", "Why confidence changes", "Booth lines"],
  ],
  [
    "/privacy",
    "Privacy Policy",
    ["Optional automatic check-ins", "advertising", "Google"],
  ],
  ["/terms", "Terms of Service", ["Google", "Supporter", "Liability"]],
  ["/support", "Support", ["Supporter", "Email Support"]],
  ["/install", "Install", ["iPhone and iPad", "Android", "Web app"]],
  [
    "/supporter",
    "Support an independent ferry app",
    ["Supporter benefits", "Billing and account access", "renew automatically"],
  ],
  [
    "/tickets",
    "Tickets",
    ["Ferry tickets, ready to scan", "No saved tickets yet", "Buy Tickets"],
  ],
] as const) {
  test(`full static initial HTML without JavaScript: ${path}`, async ({
    browser,
  }) => {
    const context = await browser.newContext({
      javaScriptEnabled: false,
      ignoreHTTPSErrors: true,
    });
    const page = await context.newPage();
    try {
      const result = await page.goto(`https://ferry.fyi:4177${path}`);
      expect(result?.status()).toBe(200);
      await expect(page.locator("h1")).toHaveCount(1);
      await expect(page.locator("h1")).toHaveText(title);
      for (const text of required) {
        await expect(page.locator("main")).toContainText(text, {
          ignoreCase: true,
        });
      }
      const headings = await page
        .locator("main h1, main h2, main h3, main h4")
        .evaluateAll((nodes) =>
          nodes.map((node) => Number(node.tagName.slice(1)))
        );
      expect(headings[0]).toBe(1);
      headings.forEach((level, index) =>
        expect(level - (headings[index - 1] ?? 0)).toBeLessThanOrEqual(1)
      );
      expect(await page.locator("img:not([alt])").count()).toBe(0);
    } finally {
      await context.close();
    }
  });

  // retain meaningful copy and one page heading after compatible hydration
  test(`full static content after hydration: ${path}`, async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(`https://ferry.fyi:4177${path}`, {
      waitUntil: "networkidle",
    });
    await expect(page.locator("#root")).toHaveAttribute(
      "data-ferry-fyi-snapshot-consumed",
      "true"
    );
    await expect(page.locator("h1")).toHaveCount(1);
    await expect(page.locator("h1")).toHaveText(title);
    // compare the same public fact oracle after browser enhancement
    for (const text of required) {
      await expect(page.locator("main")).toContainText(text, {
        ignoreCase: true,
      });
    }
    await expectHydratedDescriptionAndImageAlt(page);
    expect(errors).toEqual([]);
  });
}

// keep focused manual entry free of purchase distractions
test("hides ticket purchase links during manual entry and restores them on cancel", async ({
  page,
}) => {
  await page.goto("/tickets", { waitUntil: "networkidle" });
  const reservation = page.getByRole("link", { name: "Make a reservation" });
  const buyTickets = page.getByRole("link", { name: "Buy Tickets" });
  await expect(reservation).toBeVisible();
  await expect(buyTickets).toBeVisible();

  await page.getByRole("button", { name: "Manual Type code" }).click();
  await expect(
    page.getByRole("textbox", { name: "Ticket number" })
  ).toBeVisible();
  await expect(reservation).toHaveCount(0);
  await expect(buyTickets).toHaveCount(0);

  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(
    page.getByRole("textbox", { name: "Ticket number" })
  ).toHaveCount(0);
  await expect(reservation).toBeVisible();
  await expect(buyTickets).toBeVisible();
});

// native disclosure contains every fare before any client request
test("opens the full fare table without JavaScript", async ({ browser }) => {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    ignoreHTTPSErrors: true,
    viewport: { width: 390, height: 844 },
  });
  const page = await context.newPage();
  try {
    await page.goto("https://ferry.fyi:4177/seattle/fare");
    // common fares are readable before any browser calculator runs
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(
      "Seattle to Bainbridge ferry fares"
    );
    await expect(page.locator("main")).not.toContainText("USD");
    await expect(page.locator("main")).not.toContainText("One way leaves");
    await expect(page.locator("main")).not.toContainText("Source fetched");
    await expect(page.locator("main")).not.toContainText(
      "Official WSDOT quote"
    );
    await expect(
      page.locator('[data-public-ssr-freshness="fares"]')
    ).toHaveCount(0);
    await expect(
      page.locator('[aria-labelledby="fare-passenger-heading"]')
    ).toContainText("One way$9.85");
    await expect(
      page.locator('[aria-labelledby="fare-passenger-heading"]')
    ).toContainText("Round trip$9.85");
    await expect(
      page.locator('[aria-labelledby="fare-vehicle-heading"]')
    ).toContainText("One way$22.25");
    await expect(
      page.locator('[aria-labelledby="fare-vehicle-heading"]')
    ).toContainText("Round trip$44.50");
    await page
      .getByRole("link", { name: "Calculate a custom fare", exact: true })
      .click();
    await expect(page).toHaveURL(/#custom-fare-calculator$/);
    await expect(page.locator("#custom-fare-calculator")).toBeInViewport();
    const details = page.locator("details[data-public-fare-catalog]");
    await expect(details).not.toHaveAttribute("open", "");
    await expect(details.locator("tbody tr")).toHaveCount(2);
    await expect(details.locator("table")).not.toBeVisible();
    await expect(
      page.locator('[aria-label="Fare estimator"] + details')
    ).toHaveCount(1);
    await details.locator("summary").focus();
    await page.keyboard.press("Enter");
    await expect(details.locator("table")).toBeVisible();
    await expect(details).toContainText("$22.25");
    await expect(details.getByRole("columnheader")).toHaveText([
      "Fare",
      "Price",
    ]);
    await expect(details.locator("summary svg")).toHaveCSS(
      "transform",
      "matrix(-1, 0, 0, -1, 0, 0)"
    );
    // keep the complete two-column table inside the mobile container
    const fitsContainer = await details
      .locator("table")
      .evaluate(
        (table) =>
          table.getBoundingClientRect().width <=
          (table.parentElement?.getBoundingClientRect().width ?? 0) + 1
      );
    expect(fitsContainer).toBe(true);
    await page.keyboard.press("Enter");
    await expect(details.locator("table")).not.toBeVisible();
    await expect(details.locator("summary svg")).toHaveCSS("transform", "none");
    // reverse collection differs for passengers without making the return free
    await page.goto("https://ferry.fyi:4177/bainbridge/fare");
    await expect(
      page.locator('[aria-labelledby="fare-passenger-heading"]')
    ).toContainText("One wayFree");
    await expect(
      page.locator('[aria-labelledby="fare-passenger-heading"]')
    ).toContainText("Round trip$9.85");
  } finally {
    await context.close();
  }
});

// isolate fixture API interception from service-worker routing
test.describe("custom fare artifacts", () => {
  test.use({ serviceWorkers: "block" });
  // the built client uses the source trip mode and preserves both custom amounts
  test("compares custom fares using official round-trip mode after hydration", async ({
    page,
  }) => {
    const now = "2026-07-29T12:00:00.000Z";
    await fixture("/__fixture__/control", { clock: now });
    await page.clock.setFixedTime(now);
    const freshness = {
      fetchedAt: Math.floor(new Date(now).getTime() / 1000),
      policyVersion: "fixture",
      sourceCacheFlushDate: null,
      validFrom: "2026-01-01",
      validThrough: "2026-12-31",
    };
    const quoteRequests: Record<string, unknown>[] = [];
    // provide supported line-item labels without calling live fare providers
    await page.route("**/api/fares/catalog**", (route) =>
      route.fulfill({
        json: {
          body: {
            state: "current",
            catalog: {
              kind: "catalog",
              collectionDescription: null,
              freshness,
              request: {
                departingTerminalId: "7",
                arrivingTerminalId: "3",
                tripDate: "2026-07-29",
                roundTrip: true,
              },
              fares: [
                {
                  id: 1,
                  label: "Adult (age 19 - 64)",
                  amount: 9.85,
                  category: "Passenger",
                  directionIndependent: false,
                },
                {
                  id: 2,
                  label: "Vehicle Under 22' (standard veh) & Driver",
                  amount: 44.5,
                  category: "Vehicle",
                  directionIndependent: false,
                },
              ],
            },
          },
          wsfStatus: { offline: false },
        },
      })
    );
    // echo each selected custom request and explicit source totals
    await page.route("**/api/fares/quote", (route) => {
      const request = route.request().postDataJSON() as Record<string, unknown>;
      quoteRequests.push(request);
      return route.fulfill({
        json: {
          body: {
            state: "current",
            quote: {
              kind: "quote",
              request,
              freshness,
              totals: [
                {
                  amount: 22.25,
                  type: "depart",
                  briefDescription: "Depart",
                  description: "Departure",
                },
                {
                  amount: 44.5,
                  type: "total",
                  briefDescription: "Total",
                  description: "Round trip",
                },
              ],
            },
          },
          wsfStatus: { offline: false },
        },
      });
    });
    await page.goto("/seattle/fare", { waitUntil: "networkidle" });
    expect(quoteRequests).toEqual([]);
    await page
      .getByRole("link", { name: "Calculate a custom fare", exact: true })
      .click();
    await page.getByRole("button", { name: "Vehicle", exact: true }).click();
    await page.getByRole("button", { name: "No", exact: true }).click();
    await page.getByRole("button", { name: "Standard", exact: true }).click();
    const estimate = page.getByRole("region", {
      name: "Fare estimate",
      exact: true,
    });
    await expect(estimate).toContainText("One way$22.25");
    await expect(estimate).toContainText("Round trip$44.50");
    expect(quoteRequests).toHaveLength(1);
    expect(quoteRequests[0].roundTrip).toBe(true);
    await expect(
      page.getByRole("textbox", { name: "Adults count" })
    ).toHaveValue("0");
    await expect(
      estimate.getByRole("button", { name: "Share", exact: true })
    ).toBeVisible();
  });
});

// keep seeded fare rows through hydration and failed live refresh
test("keeps selected fare dates and prices isolated in SSR and hydration", async ({
  page,
}) => {
  const now = "2026-07-29T12:00:00.000Z";
  await fixture("/__fixture__/control", { clock: now });
  await page.clock.setFixedTime(now);
  const current = await raw("/seattle/fare");
  const dated = await raw("/seattle/fare?date=2026-08-01");
  const currentAgain = await raw("/seattle/fare");
  const currentDocument = JSDOM.fragment(current.body);
  const datedDocument = JSDOM.fragment(dated.body);
  expect(
    currentDocument.querySelector('[aria-labelledby="fare-vehicle-heading"]')
      ?.textContent
  ).toContain("Round trip$44.50");
  expect(
    datedDocument.querySelector('[aria-labelledby="fare-vehicle-heading"]')
      ?.textContent
  ).toContain("Round trip$48.00");
  expect(
    datedDocument.querySelector("#fare-rates-heading")?.parentElement
      ?.textContent
  ).toContain("August 1, 2026");
  expect(
    datedDocument.querySelector('meta[name="robots"]')?.getAttribute("content")
  ).toBe("noindex,follow");
  expect(
    datedDocument.querySelector('link[rel="canonical"]')?.getAttribute("href")
  ).toBe("https://ferry.fyi/seattle/fare");
  expect(currentAgain.body).toBe(current.body);
  const diagnostics: string[] = [];
  // source refresh failure must retain the correct dated snapshot
  page.on("pageerror", (error) => diagnostics.push(error.message));
  page.on("console", (message) => {
    // capture hydration mismatches without expected fixture fetch errors
    if (/hydration|did not match|react-recoverable/i.test(message.text())) {
      diagnostics.push(message.text());
    }
  });
  await page.route("**/api/fares/catalog**", (route) => route.abort("failed"));
  await page.goto("/seattle/fare?date=2026-08-01", {
    waitUntil: "networkidle",
  });
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  await expect(
    page.locator('[aria-labelledby="fare-vehicle-heading"]')
  ).toContainText("Round trip$48.00");
  await expect(
    page.locator(
      '[aria-labelledby="fare-rates-heading"] time[datetime="2026-08-01"]'
    )
  ).toContainText("August 1, 2026");
  await expect(
    page.getByText("How are you traveling?", { exact: true })
  ).toBeVisible();
  expect(diagnostics).toEqual([]);
});

// keep seeded fare rows through hydration and failed live refresh
test("retains one full fare table through hydrated browser refresh failure", async ({
  page,
}) => {
  // align the selected date with the seeded service day after 03:00
  const now = "2026-07-29T12:00:00.000Z";
  await fixture("/__fixture__/control", { clock: now });
  await page.clock.setFixedTime(now);
  const diagnostics: string[] = [];
  page.on("pageerror", (error) => diagnostics.push(error.message));
  page.on("console", (message) => {
    if (/hydration|did not match|react-recoverable/i.test(message.text())) {
      diagnostics.push(message.text());
    }
  });
  await page.route("**/api/fares/catalog**", (route) => route.abort("failed"));
  await page.goto("/seattle/fare", { waitUntil: "networkidle" });
  await expect(page.locator("#root")).toHaveAttribute(
    "data-ferry-fyi-snapshot-consumed",
    "true"
  );
  await expect(
    page.getByText("How are you traveling?", { exact: true })
  ).toBeVisible();
  // default summaries survive compatible hydration and a failed catalog refresh
  await expect(
    page.locator('[aria-labelledby="fare-vehicle-heading"]')
  ).toContainText("One way$22.25");
  await expect(
    page.locator('[aria-labelledby="fare-vehicle-heading"]')
  ).toContainText("Round trip$44.50");
  await expect(page.getByRole("heading", { level: 1 })).toHaveCount(1);
  await expect(page.locator("details[data-public-fare-catalog]")).toHaveCount(
    1
  );
  await expect(page.locator("details tbody tr")).toHaveCount(2);
  await expect(
    page.locator('[aria-label="Fare estimator"] + details')
  ).toHaveCount(1);
  await page.locator("details summary").click();
  await expect(page.locator("details table")).toBeVisible();
  expect(diagnostics).toEqual([]);
});

// verify dynamic facts are readable without client SDKs
const routePlanningLandmarks: Partial<Record<string, string>> = {
  "/seattle": "Route quick links",
  "/seattle/terminal": "Terminal planning links",
  "/seattle/alerts": "Alert planning links",
};

for (const [path, facts] of [
  ["/", ["Terminal locations", "Seattle", "1 Ferry Dock"]],
  [
    "/today",
    [
      "Clinton to Mukilteo",
      "Current service date",
      "Next service date",
      "Fixture Ferry",
    ],
  ],
  ["/leaderboards", ["All time", "Seattle", "Fixture Ferry"]],
  ["/leaderboards/terminals/7", ["Fixture rider", "42", "Supporter badge"]],
  [
    "/seattle",
    [
      "Vehicle wait",
      "Next service date",
      "Arrival",
      "76 vehicle spaces reported",
      "Confidence: high",
      "Fixture afternoon demand",
      "20°C",
      "1.5 m",
    ],
  ],
  [
    "/seattle/cameras",
    [
      "Seattle ferry terminal cameras",
      "View traffic camera images at the Seattle ferry terminal before departing for Bainbridge",
      "Seattle holding area",
      "Camera: active",
      "Static holding capacity: 20 cars",
      "Camera position: 5 car spaces from boarding",
    ],
  ],
  [
    "/seattle/terminal",
    [
      "Fixture parking & connections",
      "Accessible boarding assistance",
      "One sailing wait",
      "35 minutes",
      "Facilities",
    ],
  ],
  [
    "/seattle/map",
    [
      "Terminal coordinates",
      "Fixture Ferry",
      "In service: yes",
      "Heading: 90°",
      "Speed: 12 knots",
    ],
  ],
  [
    "/seattle/alerts",
    ["Fixture service alert", "Fixture terminal notice", "info"],
  ],
  [
    "/seattle/subscribe",
    ["Alert subscriptions are personal", "Sign in", "notification permissions"],
  ],
] as const) {
  test(`full dynamic initial HTML without JavaScript: ${path}`, async ({
    browser,
  }) => {
    const context = await browser.newContext({
      javaScriptEnabled: false,
      ignoreHTTPSErrors: true,
    });
    const page = await context.newPage();
    try {
      await page.goto(`https://ferry.fyi:4177${path}`);
      for (const fact of facts) {
        await expect(page.locator("main")).toContainText(fact);
      }
      await expect(page.locator("main time").first()).toBeVisible();
      expect(await page.locator("img:not([alt])").count()).toBe(0);
      if (path.startsWith("/seattle")) {
        await expect(
          page.getByRole("navigation", {
            name: routePlanningLandmarks[path] ?? "Route navigation",
          })
        ).toBeVisible();
      }
      // terminal disclosures and jump links remain usable without javascript
      if (path === "/seattle/terminal") {
        await page.locator('a[href="#terminal-accessibility"]').click();
        await expect(
          page.getByRole("heading", {
            name: "Accessibility & boarding assistance",
          })
        ).toBeInViewport();
        const security = page
          .locator("details")
          .filter({ has: page.locator("summary", { hasText: /^Security$/ }) });
        await security.locator("summary").click();
        await expect(security).toHaveAttribute("open", "");
        await expect(security.locator("p")).toBeVisible();
      }
    } finally {
      await context.close();
    }
  });
}

// persist ad-bearing documents and invalidate changed effective creatives
test("caches public ads and invalidates their relevant document variants", async () => {
  const first = await raw("/seattle/fare");
  expect(first.body).toContain("Fixture dockside coffee");
  await fixture("/__fixture__/control", { refreshVersion: 2 });
  const hit = await raw("/seattle/fare");
  expect(hit.body).toBe(first.body);
  expect((await fixtureState()).fills).toBe(1);
  await fixture("/__fixture__/control", { adHeadline: "New fixture creative" });
  const changed = await raw("/seattle/fare");
  expect(changed.body).toContain("New fixture creative");
  expect(changed.body).not.toContain("Fixture dockside coffee");
  expect(changed.body).toContain("Seattle refreshed");
  await fixture("/__fixture__/control", { adEnabled: false });
  const disabled = await raw("/seattle/fare");
  expect(disabled.body).not.toContain("New fixture creative");
  expect(disabled.body).not.toContain('data-ad-click-target="true"');
  await fixture("/__fixture__/control", { adEnabled: true });
  const enabled = await raw("/seattle/fare");
  expect(enabled.body).toContain("New fixture creative");
  expect((await fixtureState()).fills).toBe(4);
});

// keep morning snapshots until the fixed afternoon boundary
test("refreshes at 15:00 Pacific rather than a rolling twelve-hour TTL", async () => {
  await fixture("/__fixture__/control", { clock: "2026-07-29T10:00:00.000Z" });
  const morning = await raw("/seattle/alerts");
  await fixture("/__fixture__/control", {
    clock: "2026-07-29T21:59:59.999Z",
    refreshVersion: 2,
  });
  expect((await raw("/seattle/alerts")).body).toBe(morning.body);
  await fixture("/__fixture__/control", { clock: "2026-07-29T22:00:00.000Z" });
  const afternoon = await raw("/seattle/alerts");
  expect(afternoon.body).not.toBe(morning.body);
  expect(afternoon.body).toContain("Seattle refreshed");
});

// compare the same route alerts before javascript and after full hydration
for (const [alertFixture, expectedTitle, expectedLevel] of [
  ["mate-only", "Bainbridge terminal closed", "High impact"],
  ["duplicate", "Bainbridge terminal closed", "High impact"],
  ["html-only", "Adjusted schedule", "High impact"],
  ["one-boat", "boat service today", "Advisory"]
] as const) {
  // exercise public source selection rather than injecting markup into the page
  test(`route alert feed parity ${alertFixture}`, async ({ browser, page }) => {
    await fixture("/__fixture__/control", {
      alertFixture,
      adEnabled: false,
      clock: "2026-07-29T19:00:00.000Z"
    });
    const noScripts = await browser.newContext({
      ignoreHTTPSErrors: true,
      javaScriptEnabled: false
    });
    const initial = await noScripts.newPage();
    try {
      await initial.goto("https://ferry.fyi:4177/seattle/bainbridge/alerts");
      const initialRows = initial
        .getByRole("list", { name: "Route alerts" })
        .getByRole("listitem")
        .filter({
          has: initial.getByText("WSF", { exact: true })
        });
      await expect(initialRows).toHaveCount(1);
      await expect(
        initialRows.getByRole("heading", { name: expectedTitle, exact: true })
      ).toBeVisible();
      await expect(initialRows).toContainText(expectedLevel);
      await expect(
        initial.getByText("No active alerts are listed in this snapshot.", {
          exact: true
        })
      ).toHaveCount(0);
      // compare the real browser app against its server-rendered row
      await page.goto("/seattle/bainbridge/alerts");
      await expect(page.locator("#root")).toHaveAttribute(
        "data-ferry-fyi-snapshot-consumed",
        "true"
      );
      const hydratedRows = page
        .getByRole("list", { name: "Route alerts" })
        .getByRole("listitem")
        .filter({
          has: page.getByText("WSF", { exact: true })
        });
      await expect(hydratedRows).toHaveCount(1);
      await expect(
        hydratedRows.getByRole("heading", { name: expectedTitle, exact: true })
      ).toBeVisible();
      await expect(hydratedRows).toContainText(expectedLevel);
      await expect(
        page.getByRole("link", { name: "Alerts and bulletins", exact: true })
      ).toHaveAttribute("title", expectedLevel);
      // confirm both paths recover human-readable text from the same legacy body
      if (alertFixture === "html-only") {
        await expect(initialRows).toContainText(
          "The 4:10 p.m. sailing is canceled."
        );
        await expect(hydratedRows).toContainText(
          "The 4:10 p.m. sailing is canceled."
        );
      }
    } finally {
      await noScripts.close();
    }
  });
}
