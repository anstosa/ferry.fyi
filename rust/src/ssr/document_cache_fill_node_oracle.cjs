// exercise the actual document runtime cache loop through inert typed effects
const assert = require("node:assert/strict");
const process = require("node:process");
const { createInterface } = require("node:readline");
const { URL } = require("node:url");

const { SsrDocumentCache } = require("../../../server/ssr/documentCache.ts");
const {
  createSsrDocumentRuntime,
} = require("../../../server/ssr/documentRuntime.ts");
const {
  PublicSsrIntegrityFailure,
} = require("../../../server/ssr/publicSnapshot.ts");
const {
  PUBLIC_SSR_SNAPSHOT_VERSION,
} = require("../../../shared/contracts/ssr.ts");
const {
  getPublicSsrAdPlacementBinding,
} = require("../../../shared/lib/ssrAdPlacement.ts");
const {
  createStaticPublicSsrTerminalResolver,
  matchPublicSsrRoute,
} = require("../../../shared/lib/ssrRouteMatch.ts");

const terminalResolver = createStaticPublicSsrTerminalResolver();
const template = '<html><head></head><body><div id="root"></div></body></html>';

// require one canonical public match from the checked-in manifest
function match(pathname) {
  const matched = matchPublicSsrRoute(
    new URL(`https://ferry.fyi${pathname}`),
    terminalResolver
  );
  assert.ok(matched);
  return matched;
}

// construct one immutable public creative
function creative(label) {
  return {
    advertiserName: `Advertiser ${label}`,
    body: `Body ${label}`,
    campaignId: label,
    headline: `Headline ${label}`,
    placementKey: "home",
    targetUrl: `https://example.com/${label}`,
  };
}

// construct the shared validated snapshot envelope
function snapshotBase(routeId, canonicalPath, sources) {
  return {
    canonicalHost: "ferry.fyi",
    canonicalPath,
    hostProfile: "ferry.fyi",
    indexability: "indexable",
    metadata: {
      canonicalPath,
      description: `Fixture ${routeId}`,
      robots: "index,follow",
      title: `Fixture ${routeId}`,
    },
    normalizedUrl: { path: canonicalPath, query: {} },
    renderedAt: "2026-07-28T12:00:00.000Z",
    routeId,
    routeParams: {},
    sources,
    version: PUBLIC_SSR_SNAPSHOT_VERSION,
  };
}

// construct one valid static snapshot
function aboutSnapshot() {
  return snapshotBase("about", "/about", {
    editorial: {
      observedAt: "2026-07-28T12:00:00.000Z",
      outcome: "value",
      sourceUpdatedAt: null,
      value: {
        contentRevision: "fixture",
        release: { publishedAt: null, version: "fixture" },
      },
    },
  });
}

// construct one valid dynamic no-ad snapshot
function todaySnapshot(transient = false) {
  const unavailable = {
    observedAt: "2026-07-28T12:00:00.000Z",
    outcome: "authoritatively-unavailable",
    reason: "source-unavailable",
    sourceUpdatedAt: null,
  };
  const snapshot = snapshotBase("today", "/today", {
    nextSchedule: unavailable,
    notices: unavailable,
    route: unavailable,
    schedule: unavailable,
    wsf: unavailable,
  });
  // mark only the schedule source as transiently unavailable
  if (transient) {
    snapshot.sources.schedule = {
      observedAt: "2026-07-28T12:00:00.000Z",
      outcome: "transiently-unavailable",
      reason: "warming",
      sourceUpdatedAt: null,
    };
  }
  return snapshot;
}

// construct one valid dynamic home snapshot from selected ad state
function homeSnapshot(serving) {
  return snapshotBase("home", "/", {
    ad: {
      observedAt: "2026-07-28T12:00:00.000Z",
      outcome: "value",
      sourceUpdatedAt: null,
      value: {
        creative: serving.creative,
        placementKey: serving.placementKey,
      },
    },
    features: {
      observedAt: "2026-07-28T12:00:00.000Z",
      outcome: "value",
      sourceUpdatedAt: null,
      value: { leaderboardsEnabled: true },
    },
    notices: {
      observedAt: "2026-07-28T12:00:00.000Z",
      outcome: "empty",
      sourceUpdatedAt: null,
      value: {
        announcements: [],
        maintenance: { enabled: false, message: "" },
      },
    },
    terminals: {
      observedAt: "2026-07-28T12:00:00.000Z",
      outcome: "empty",
      sourceUpdatedAt: null,
      value: [],
    },
  });
}

// translate the runtime telemetry event into compact safe fields
function observation(response, event) {
  const value = (field) => (field === undefined ? "-" : String(field));
  return [
    response.status,
    value(event.cacheOutcome),
    value(event.errorClass),
    value(event.adResolutionCount),
    value(event.adRetryCount),
    value(event.adValidationOutcome),
    value(event.refreshWindowId),
    value(event.refreshWindowClass),
    value(event.renderCount),
    value(event.snapshotLoadCount),
  ].join(":");
}

// execute one named exact-runtime scenario with inert effects
async function runScenario(name) {
  const isHome = name.startsWith("home-");
  const pathname = isHome
    ? "/"
    : name.startsWith("static-") || name.startsWith("fill-")
      ? "/about"
      : "/today";
  const matched = match(pathname);
  const adPlacementBinding = isHome
    ? getPublicSsrAdPlacementBinding(matched)
    : undefined;
  assert.equal(isHome, Boolean(adPlacementBinding));
  const cache = new SsrDocumentCache();
  const telemetry = [];
  let now = new Date("2026-07-28T12:00:00.000Z");
  let adReads = 0;
  let loads = 0;
  let renders = 0;
  let transientLoads = name === "today-uncacheable" ? 1 : 0;
  let crossOnLoad = name === "today-cross-window";
  let errorAt =
    name === "home-pre-error" ? 1 : name === "home-final-error" ? 2 : 0;
  let cacheEnabled = name !== "home-cache-disabled";
  let loadFailure = name.startsWith("fill-") ? name.slice(5) : undefined;
  const resolveAdServingState = isHome
    ? async (placementKey) => {
        adReads += 1;
        // inject the selected serving outage without private details in output
        if (adReads === errorAt) {
          throw new Error("private fixture failure");
        }
        const label = name === "home-churn" && adReads % 2 === 0 ? "b" : "a";
        return {
          creative: creative(label),
          fingerprint: name === "home-invalid-state" ? "bad" : label.repeat(64),
          placementKey,
        };
      }
    : undefined;
  const load = async (input) => {
    loads += 1;
    // preserve the runtime's loader and integrity classifications
    if (loadFailure === "loader") throw new Error("loader fixture");
    if (loadFailure === "integrity") {
      throw new PublicSsrIntegrityFailure("integrity fixture");
    }
    // cross the content boundary only after the fixed attempt clock
    if (crossOnLoad) {
      now = new Date("2026-07-28T22:01:00.000Z");
      crossOnLoad = false;
    }
    if (isHome) {
      assert.ok(input.adServingBinding);
      return {
        classification: "snapshot",
        match: matched,
        snapshot: homeSnapshot(input.adServingBinding),
      };
    }
    if (pathname === "/today") {
      const transient = transientLoads > 0;
      transientLoads -= Number(transient);
      return {
        classification: "snapshot",
        match: matched,
        snapshot: todaySnapshot(transient),
      };
    }
    return {
      classification: "snapshot",
      match: matched,
      snapshot: aboutSnapshot(),
    };
  };
  const run = createSsrDocumentRuntime({
    cache,
    clock: () => now,
    config: { cacheEnabled, enabled: true },
    contentRevision: () => "fixture",
    load,
    release: () => ({ publishedAt: null, version: "fixture" }),
    renderer: {
      artifactVersion: 1,
      async renderPublicSsrDocument(input) {
        renders += 1;
        // reject only the explicit renderer scenario
        if (loadFailure === "render") throw new Error("render fixture");
        return { html: `document:${input.snapshot.routeId}`, mode: "snapshot" };
      },
    },
    resolve: async () => ({
      ...(adPlacementBinding ? { adPlacementBinding } : {}),
      classification: "eligible",
      match: matched,
    }),
    ...(resolveAdServingState ? { resolveAdServingState } : {}),
    servingClock: () => now,
    telemetry: (event) => telemetry.push(event),
    template,
  });
  const requestCount = [
    "static-miss-hit",
    "home-miss-hit",
    "home-warm-then-error",
  ].includes(name)
    ? 2
    : ["today-cross-window", "today-uncacheable"].includes(name)
      ? 3
      : 1;
  const responses = [];
  // preserve sequential request and cache effects within each scenario
  for (let index = 0; index < requestCount; index += 1) {
    // fail the first post-warm serving read without changing the cache
    if (name === "home-warm-then-error" && index === 1) errorAt = 3;
    responses.push(await run(`https://ferry.fyi${pathname}`));
  }
  const documentEvents = telemetry.filter(
    (event) => event.event === "ssr_document"
  );
  assert.equal(documentEvents.length, responses.length);
  return [
    name,
    responses
      .map((response, index) => observation(response, documentEvents[index]))
      .join(";"),
    cache.sizes.dynamic,
    cache.sizes.static,
    adReads,
    loads,
    renders,
  ].join("\t");
}

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });

// preserve scenario order across asynchronous runtime calls
async function main() {
  // await each isolated scenario before constructing the next cache
  for await (const line of lines) {
    process.stdout.write(`${await runScenario(line)}\n`);
  }
}

// surface unexpected fixture failures to the differential checker
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
