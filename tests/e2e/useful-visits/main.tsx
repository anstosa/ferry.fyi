import React, { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";

import {
  deferAnalytics,
  trackUsefulEvent,
  useRecordAiReferralLanding,
  useRecordPageViews,
} from "../../../client/lib/analytics";
import { AppRenderProvider } from "../../../client/lib/renderContext";
import { PublicSsrSeedProvider } from "../../../client/lib/ssrSeed";
import { useUsefulContent } from "../../../client/lib/usefulVisits";
import {
  PUBLIC_SSR_SNAPSHOT_VERSION,
  type PublicSsrSnapshot,
} from "../../../shared/contracts/ssr";

// capture fixture modes before sanitizing fixture navigation
const fixtureOptions = new URLSearchParams(window.location.search);
const boundary = fixtureOptions.has("boundary");
const referralMode = fixtureOptions.get("referral");

window.history.replaceState(
  null,
  "",
  "/about?private=UV_PRIVATE_ORIGIN_7f83#tripAddress=UV_PRIVATE_ORIGIN_7f83"
);
document.title = "UV_PRIVATE_TITLE_04be";

const snapshot = {
  canonicalHost: "ferry.fyi",
  canonicalPath: "/about",
  hostProfile: "ferry.fyi",
  indexability: "indexable",
  metadata: {
    canonicalPath: "/about",
    description: "Public about document",
    robots: "index,follow",
    title: "About - Ferry FYI",
  },
  normalizedUrl: { path: "/about", query: {} },
  renderedAt: "2026-10-07T12:00:00.000Z",
  routeId: "about",
  routeParams: {},
  sources: {
    editorial: {
      observedAt: "2026-10-07T12:00:00.000Z",
      outcome: "value",
      sourceUpdatedAt: null,
      value: {
        contentRevision: "useful-visits-fixture",
        release: { publishedAt: null, version: "fixture" },
      },
    },
  },
  version: PUBLIC_SSR_SNAPSHOT_VERSION,
} as PublicSsrSnapshot;
const fixtureSnapshot =
  referralMode === "missing"
    ? undefined
    : ({
        ...snapshot,
        indexability:
          referralMode === "noindex" ? "noindex" : snapshot.indexability,
        normalizedUrl:
          referralMode === "dated"
            ? { path: "/about", query: { date: "2026-10-08" } }
            : snapshot.normalizedUrl,
      } as PublicSsrSnapshot);

// mount a meaningful real node around the production exposure hook
const Content = () => {
  const ref = useUsefulContent("schedule", "schedule:3-7-2026-10-07", true);
  const style: React.CSSProperties = { padding: 40, background: "#e9f3f6" };
  // start exactly at the viewport edge for the native observer regression
  if (boundary) {
    style.position = "absolute";
    style.top = "100vh";
    style.height = 100;
  }
  return (
    <section ref={ref} style={style}>
      Usable ferry schedule
    </section>
  );
};
// expose only synthetic actions and safe analytics commands
const Fixture = () => {
  const [mounted, setMounted] = useState(true);
  useRecordAiReferralLanding();
  useRecordPageViews();
  // preserve production deferred initialization behavior under strict-mode replay
  useEffect(() => deferAnalytics(), []);
  // qualify only a fulfilled modeled action
  const share = async (success: boolean): Promise<void> => {
    try {
      await (success
        ? Promise.resolve()
        : Promise.reject(new Error("canceled")));
      trackUsefulEvent("share_completed", {
        surface: "schedule",
        method: "clipboard",
      });
    } catch {
      // rejected modeled actions remain silent
    }
  };
  return (
    <main>
      <h1>Useful visits test fixture</h1>
      <button id="toggle" onClick={() => setMounted((value) => !value)}>
        Toggle content
      </button>
      <button id="resolved" onClick={() => void share(true)}>
        Resolved share
      </button>
      <button id="rejected" onClick={() => void share(false)}>
        Rejected share
      </button>
      {mounted && <Content />}
    </main>
  );
};
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <AppRenderProvider
      value={{
        clock: () => Date.now(),
        hasInjectedRequest: true,
        platform: referralMode === "native" ? "android" : "web",
        requestUrl:
          "https://ferry.fyi/about?private=UV_PRIVATE_ORIGIN_7f83#tripAddress=UV_PRIVATE_ORIGIN_7f83",
        runtime: "browser",
        seoBaseUrl: "https://ferry.fyi",
        seoHost:
          referralMode === "alternate" ? "howmanyboats.today" : "ferry.fyi",
        seoPathname: referralMode === "noncanonical" ? "/other" : "/about",
      }}
    >
      <PublicSsrSeedProvider snapshot={fixtureSnapshot}>
        <BrowserRouter>
          <Fixture />
        </BrowserRouter>
      </PublicSsrSeedProvider>
    </AppRenderProvider>
  </StrictMode>
);
