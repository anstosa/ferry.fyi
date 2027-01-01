// @vitest-environment jsdom
/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";

import { RouteAlertsList } from "../../client/components/RouteAlertsList";
import { PublicSsrSeedProvider } from "../../client/lib/ssrSeed";
import { useRouteNotices } from "../../client/lib/useRouteNotices";
import {
  PUBLIC_SSR_SNAPSHOT_VERSION,
  type PublicSsrSnapshot
} from "../../shared/contracts/ssr";

const transport = vi.hoisted(() => ({
  request: vi.fn(),
  native: vi.fn(() => false)
}));
vi.mock("@capacitor/core", () => ({
  Capacitor: { isNativePlatform: transport.native },
  CapacitorHttp: { request: transport.request }
}));
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
const noticeGuidanceUrl = "https://ferry.fyi/support";

// build an anonymous alerts document with the public owner's exact payload shape
const seed = (
  path = "/clinton/alerts",
  title = "Published ferry notice"
): PublicSsrSnapshot => ({
  version: PUBLIC_SSR_SNAPSHOT_VERSION,
  canonicalHost: "ferry.fyi",
  hostProfile: "ferry.fyi",
  canonicalPath: path,
  normalizedUrl: { path, query: {} },
  metadata: {
    canonicalPath: path,
    title: "Alerts",
    description: "Alerts",
    robots: "index,follow"
  },
  indexability: "indexable",
  renderedAt: "2026-12-31T20:00:00.000Z",
  routeId: "terminal-alerts",
  routeParams: { terminalSlug: path.split("/")[1] },
  sources: {
    route: {
      observedAt: "2026-12-31T20:00:00.000Z",
      outcome: "authoritatively-unavailable",
      sourceUpdatedAt: null,
      reason: "source-unavailable"
    },
    bulletins: {
      observedAt: "2026-12-31T20:00:00.000Z",
      outcome: "empty",
      sourceUpdatedAt: null,
      value: []
    },
    notices: {
      observedAt: "2026-12-31T20:00:00.000Z",
      outcome: "value",
      sourceUpdatedAt: null,
      value: {
        announcements: [
          {
            id: "public-notice",
            title,
            body: `* Published public guidance [${noticeGuidanceUrl}]`
          }
        ],
        maintenance: { enabled: true, message: "Planned app maintenance" }
      }
    }
  }
});

// never execute downloaded document scripts
const response = (snapshot: PublicSsrSnapshot) => ({
  status: 200,
  url: new URL(
    snapshot.canonicalPath,
    transport.native() ? process.env.BASE_URL : window.location.origin
  ).href,
  data: `<script>window.untrustedExecuted=true</script><script id="ferry-fyi-public-ssr-snapshot" type="application/json">${JSON.stringify(snapshot)}</script>`
});

// exercise the same hook and shared alert list used by the live view
const Alerts = ({ path }: { path: string }) => (
  <RouteAlertsList notices={useRouteNotices(path)} />
);

let root: Root | undefined;
let container: HTMLDivElement;

// release active requests and isolate platform state
afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  vi.useRealTimers();
  vi.unstubAllEnvs();
  transport.request.mockReset();
  transport.native.mockReturnValue(false);
});

// render one entry without a document seed unless a hydration source is supplied
const render = async (
  path = "/clinton/alerts",
  snapshot?: PublicSsrSnapshot
) => {
  // keep navigation on the same mounted tree
  if (!root) {
    container = document.createElement("div");
    root = createRoot(container);
  }
  await act(async () => {
    root?.render(
      <PublicSsrSeedProvider snapshot={snapshot}>
        <Alerts path={path} />
      </PublicSsrSeedProvider>
    );
    await Promise.resolve();
  });
};

describe("published notices on live Alerts", () => {
  // client-only browser and native entries share the public content owner
  it.each([false, true])(
    "loads source-labelled public notices with native=%s",
    async (native) => {
      transport.native.mockReturnValue(native);
      vi.stubEnv("BASE_URL", "https://ferry.fyi");
      transport.request.mockResolvedValue(response(seed()));
      await render();
      expect(container.textContent).toContain("Published ferry notice");
      expect(container.textContent).toContain("Planned app maintenance");
      expect(container.querySelectorAll("article")).toHaveLength(2);
      expect(container.textContent).toContain("Ferry FYI");
      expect(container.textContent).toContain("All terminals");
      const guidance = container.querySelector("article ul > li");
      expect(guidance?.textContent).toBe(
        `Published public guidance ${noticeGuidanceUrl}`
      );
      expect(guidance?.querySelector("a")?.getAttribute("href")).toBe(
        noticeGuidanceUrl
      );
      expect(transport.request).toHaveBeenCalledWith(
        expect.objectContaining({
          url: native ? "https://ferry.fyi/clinton/alerts" : "/clinton/alerts",
          responseType: "text",
          webFetchExtra: expect.objectContaining({
            cache: "no-store",
            credentials: "omit"
          })
        })
      );
      expect(
        (window as unknown as Record<string, unknown>).untrustedExecuted
      ).toBeUndefined();
    }
  );

  // hydration retains published content and each later entry refreshes it
  it("keeps the first seed and refreshes across alerts navigation", async () => {
    const documentSeed = seed();
    await render("/clinton/alerts", documentSeed);
    expect(transport.request).not.toHaveBeenCalled();
    expect(container.textContent).toContain("Published ferry notice");
    transport.request.mockResolvedValue(
      response(seed("/mukilteo/alerts", "Updated public notice"))
    );
    await render("/mukilteo/alerts", documentSeed);
    expect(container.textContent).toContain("Updated public notice");
    transport.request.mockResolvedValue(
      response(seed("/clinton/alerts", "Newer public notice"))
    );
    await render("/clinton/alerts", documentSeed);
    expect(container.textContent).toContain("Newer public notice");
    expect(transport.request).toHaveBeenCalledTimes(2);
  });

  // malformed private fields and route redirects cannot cross the public boundary
  it.each(["private", "redirect", "response-url"])(
    "rejects a %s document",
    async (kind) => {
      const snapshot = seed(
        kind === "redirect" ? "/mukilteo/alerts" : "/clinton/alerts"
      );
      // private announcement fields are excluded by the public snapshot validator
      if (kind === "private") {
        Object.assign(snapshot.sources.notices, {
          value: {
            announcements: [
              {
                id: "draft",
                title: "Draft notice",
                body: "Private",
                published: false
              }
            ],
            maintenance: { enabled: false, message: "" }
          }
        });
      }
      transport.request.mockResolvedValue({
        ...response(snapshot),
        ...(kind === "response-url"
          ? { url: "https://unrelated.example/clinton/alerts" }
          : {})
      });
      await render();
      expect(container.querySelectorAll("article")).toHaveLength(0);
    }
  );

  // the document handoff stays consumed after the alerts tab unmounts
  it("clears withdrawn notices when returning to the seeded alerts tab", async () => {
    const documentSeed = seed();
    await render("/clinton/alerts", documentSeed);
    expect(container.textContent).toContain("Published ferry notice");
    act(() => root?.unmount());
    root = undefined;
    const empty = seed();
    empty.sources.notices = {
      observedAt: empty.renderedAt,
      sourceUpdatedAt: null,
      outcome: "empty",
      value: { announcements: [], maintenance: { enabled: false, message: "" } }
    };
    transport.request.mockResolvedValue(response(empty));
    await render("/clinton/alerts", documentSeed);
    expect(transport.request).toHaveBeenCalledOnce();
    expect(container.querySelectorAll("article")).toHaveLength(0);
    act(() => root?.unmount());
    root = undefined;
    let release!: (value: ReturnType<typeof response>) => void;
    transport.request.mockReturnValueOnce(
      new Promise((resolve) => {
        release = resolve;
      })
    );
    await render("/clinton/alerts", documentSeed);
    expect(container.querySelectorAll("article")).toHaveLength(0);
    await act(async () => {
      release({ ...response(empty), status: 503 });
      await Promise.resolve();
    });
    expect(container.querySelectorAll("article")).toHaveLength(0);
  });

  // consumed document data is also ineligible for a mounted cross-path fallback
  it("does not replay the seed while a return navigation fails", async () => {
    const documentSeed = seed();
    await render("/clinton/alerts", documentSeed);
    const empty = seed("/mukilteo/alerts");
    empty.sources.notices = {
      observedAt: empty.renderedAt,
      sourceUpdatedAt: null,
      outcome: "empty",
      value: { announcements: [], maintenance: { enabled: false, message: "" } }
    };
    transport.request.mockResolvedValueOnce(response(empty));
    await render("/mukilteo/alerts", documentSeed);
    expect(container.querySelectorAll("article")).toHaveLength(0);
    let release!: (value: ReturnType<typeof response>) => void;
    transport.request.mockReturnValueOnce(
      new Promise((resolve) => {
        release = resolve;
      })
    );
    await render("/clinton/alerts", documentSeed);
    expect(container.querySelectorAll("article")).toHaveLength(0);
    await act(async () => {
      release({ ...response(seed()), status: 503 });
      await Promise.resolve();
    });
    expect(container.querySelectorAll("article")).toHaveLength(0);
  });

  // a mounted route accepts an authoritative empty projection after navigation
  it("clears the current published notices on an empty refresh", async () => {
    transport.request.mockResolvedValue(response(seed()));
    await render();
    expect(container.textContent).toContain("Published ferry notice");
    await render("/mukilteo/alerts");
    const empty = seed();
    empty.sources.notices = {
      observedAt: empty.renderedAt,
      sourceUpdatedAt: null,
      outcome: "empty",
      value: { announcements: [], maintenance: { enabled: false, message: "" } }
    };
    transport.request.mockResolvedValue(response(empty));
    await render();
    expect(container.querySelectorAll("article")).toHaveLength(0);
  });

  // abort-resistant native responses cannot outlive their route or deadline
  it("ignores late results after navigation and timeout", async () => {
    vi.useFakeTimers();
    let release!: (value: ReturnType<typeof response>) => void;
    transport.request.mockReturnValueOnce(
      new Promise((resolve) => {
        release = resolve;
      })
    );
    await render();
    const signal = transport.request.mock.calls[0][0].webFetchExtra
      .signal as AbortSignal;
    await act(() => vi.advanceTimersByTimeAsync(8_000));
    expect(signal.aborted).toBe(true);
    await act(async () => {
      release(response(seed()));
      await Promise.resolve();
    });
    expect(container.querySelectorAll("article")).toHaveLength(0);
    transport.request.mockResolvedValue(
      response(seed("/mukilteo/alerts", "Current entry"))
    );
    await render("/mukilteo/alerts");
    expect(container.textContent).toContain("Current entry");
  });
});
