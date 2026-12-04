// @vitest-environment jsdom

import { act, createElement, StrictMode } from "react";
import { createRoot, type Root } from "react-dom/client";
import type { PublicSsrSnapshot } from "shared/contracts/ssr";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

globalThis.IS_REACT_ACT_ENVIRONMENT = true;

const ga = vi.hoisted(() => ({
  event: vi.fn(),
  initialize: vi.fn(),
  send: vi.fn(),
}));

vi.mock("react-ga4", () => ({ default: ga }));

type LandingOptions = {
  context?: Record<string, unknown>;
  snapshot?: PublicSsrSnapshot | null;
};

// install a synthetic initial referrer without navigation
const setReferrer = (value: string): void => {
  Object.defineProperty(document, "referrer", {
    configurable: true,
    value,
  });
};

// create the minimum already-validated snapshot used by the hook
const createSnapshot = (
  overrides: Record<string, unknown> = {}
): PublicSsrSnapshot =>
  ({
    canonicalHost: "ferry.fyi",
    canonicalPath: "/",
    hostProfile: "ferry.fyi",
    indexability: "indexable",
    metadata: {},
    normalizedUrl: { path: "/", query: {} },
    renderedAt: "2026-12-04T00:00:00.000Z",
    routeId: "home",
    routeParams: {},
    sources: {},
    version: 1,
    ...overrides,
  }) as unknown as PublicSsrSnapshot;

// mount the real hook inside its two authoritative contexts
const mountLanding = async (
  options: LandingOptions = {},
  strict = false
): Promise<{ cleanup: () => void; root: Root }> => {
  const analytics = await import("../../client/lib/analytics");
  const { AppRenderProvider } = await import("../../client/lib/renderContext");
  const { PublicSsrSeedProvider } = await import("../../client/lib/ssrSeed");
  const context = {
    clock: () => 0,
    hasInjectedRequest: true,
    platform: "web",
    requestUrl: "https://ferry.fyi/",
    runtime: "browser",
    seoBaseUrl: "https://ferry.fyi",
    seoHost: "ferry.fyi",
    seoPathname: "/",
    ...options.context,
  } as const;
  // invoke only the referral hook under test
  const Recorder = (): null => {
    analytics.useRecordAiReferralLanding();
    return null;
  };
  const content = createElement(
    AppRenderProvider,
    { value: context },
    createElement(
      PublicSsrSeedProvider,
      {
        snapshot:
          options.snapshot === null
            ? undefined
            : (options.snapshot ?? createSnapshot()),
      },
      createElement(Recorder)
    )
  );
  const cleanup = analytics.deferAnalytics();
  const container = document.createElement("div");
  const root = createRoot(container);
  await act(() => {
    root.render(strict ? createElement(StrictMode, {}, content) : content);
  });
  return { cleanup, root };
};

// activate and drain the deferred provider queue
const activate = async (): Promise<void> => {
  window.dispatchEvent(new Event("pointerdown"));
  await vi.waitFor(() => expect(ga.initialize).toHaveBeenCalledOnce());
  await vi.waitFor(() => expect(ga.event).toHaveBeenCalled());
};

// release a mounted root without leaking effects
const unmount = async (root: Root, cleanup: () => void): Promise<void> => {
  await act(() => root.unmount());
  cleanup();
};

describe("privacy-safe AI referral attribution", () => {
  // isolate module-owned document latch and queue
  beforeEach(() => {
    vi.resetModules();
    vi.clearAllMocks();
    vi.stubEnv("GOOGLE_ANALYTICS", "G-AI-REFERRAL-TEST");
    vi.stubEnv("GTM_CONTAINER_ID", "");
    window.history.replaceState(null, "", "/");
    delete window.dataLayer;
    setReferrer("");
  });

  // restore browser and environment state
  afterEach(() => {
    vi.unstubAllEnvs();
    delete window.dataLayer;
    setReferrer("");
  });

  it.each([
    ["https://chatgpt.com/", "chatgpt"],
    ["https://deep.chatgpt.com/private?q=secret#fragment", "chatgpt"],
    ["https://PERPLEXITY.ai/", "perplexity"],
    ["https://www.perplexity.ai/private?q=secret#fragment", "perplexity"],
  ])("reduces %s to the fixed %s category", async (referrer, provider) => {
    setReferrer(referrer);
    const mounted = await mountLanding({}, true);
    expect(ga.initialize).not.toHaveBeenCalled();
    expect(ga.event).not.toHaveBeenCalled();
    await activate();
    expect(ga.event).toHaveBeenCalledTimes(1);
    expect(ga.event).toHaveBeenCalledWith("ai_referral_landing", {
      ai_provider: provider,
      page_location: "https://ferry.fyi/",
      page_referrer: "",
      page_title: "Ferry FYI",
      send_to: "G-AI-REFERRAL-TEST",
    });
    expect(
      window.dataLayer?.some(
        (entry) => "event" in entry && entry.event === "ferry_fyi_event"
      )
    ).toBe(false);
    const transmitted = JSON.stringify([window.dataLayer, ga.event.mock.calls]);
    expect(transmitted).not.toContain("secret");
    expect(transmitted).not.toContain("private");
    expect(transmitted).not.toContain(referrer);
    await unmount(mounted.root, mounted.cleanup);
  });

  it.each([
    "",
    "not a url",
    "http://chatgpt.com/",
    "https://user@chatgpt.com/",
    "https://chatgpt.com:444/",
    "https://chatgpt.com.example.com/",
    "https://notchatgpt.com/",
    "https://google.com/",
    "https://copilot.microsoft.com/",
  ])("rejects unsupported referrer %s", async (referrer) => {
    setReferrer(referrer);
    const mounted = await mountLanding();
    window.dispatchEvent(new Event("pointerdown"));
    await vi.waitFor(() => expect(ga.initialize).toHaveBeenCalledOnce());
    expect(ga.event).not.toHaveBeenCalled();
    await unmount(mounted.root, mounted.cleanup);
  });

  it.each([
    ["missing snapshot", null, {}],
    ["native runtime", createSnapshot(), { platform: "android" }],
    ["server runtime", createSnapshot(), { runtime: "server" }],
    ["alternate host", createSnapshot(), { seoHost: "howmanyboats.today" }],
    [
      "credential-bearing landing",
      createSnapshot(),
      { requestUrl: "https://user@ferry.fyi/" },
    ],
    [
      "noncanonical path",
      createSnapshot(),
      { requestUrl: "https://ferry.fyi/about", seoPathname: "/about" },
    ],
    [
      "dated noindex snapshot",
      createSnapshot({
        indexability: "noindex",
        normalizedUrl: { path: "/", query: { date: "2026-12-04" } },
      }),
      { requestUrl: "https://ferry.fyi/?date=2026-12-04" },
    ],
  ])("fails closed for %s", async (_label, snapshot, context) => {
    setReferrer("https://chatgpt.com/private?secret=value");
    const mounted = await mountLanding({ snapshot, context });
    window.dispatchEvent(new Event("pointerdown"));
    await vi.waitFor(() => expect(ga.initialize).toHaveBeenCalledOnce());
    expect(ga.event).not.toHaveBeenCalled();
    await unmount(mounted.root, mounted.cleanup);
  });

  it("ignores a public landing query without transmitting it", async () => {
    setReferrer("https://chatgpt.com/private?source=secret#fragment");
    const mounted = await mountLanding({
      context: {
        requestUrl: "https://ferry.fyi/?utm_source=private-secret",
      },
    });
    await activate();
    expect(ga.event).toHaveBeenCalledWith("ai_referral_landing", {
      ai_provider: "chatgpt",
      page_location: "https://ferry.fyi/",
      page_referrer: "",
      page_title: "Ferry FYI",
      send_to: "G-AI-REFERRAL-TEST",
    });
    expect(JSON.stringify(ga.event.mock.calls)).not.toContain("private-secret");
    await unmount(mounted.root, mounted.cleanup);
  });

  it("consumes an ineligible first decision across later remounts", async () => {
    setReferrer("https://chatgpt.com/private?secret=value");
    const rejected = await mountLanding({
      context: { platform: "android" },
    });
    await unmount(rejected.root, rejected.cleanup);
    const accepted = await mountLanding();
    const analytics = await import("../../client/lib/analytics");
    analytics.trackUsefulEvent("pwa_install_completed");
    await vi.waitFor(() => expect(ga.initialize).toHaveBeenCalledOnce());
    expect(ga.event.mock.calls.map(([name]) => name)).toEqual([
      "pwa_install_completed",
      "useful_visit",
    ]);
    await unmount(accepted.root, accepted.cleanup);
  });
});
