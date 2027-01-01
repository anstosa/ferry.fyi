/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import { useEffect, useState } from "react";
import type { PublicSsrNotices, PublicSsrSnapshot } from "shared/contracts/ssr";

import {
  getPublicSsrSource,
  getPublicSsrSourceOutcome,
  readPublicSsrSeed,
  usePublicSsrSnapshot
} from "~/lib/ssrSeed";

const consumedNoticeSeeds = new WeakSet<PublicSsrSnapshot>();

// an authoritative empty observation clears previously published notices
const getNotices = (
  snapshot: PublicSsrSnapshot | undefined
): PublicSsrNotices | undefined => {
  const source = getPublicSsrSourceOutcome(snapshot, "notices");
  return source?.outcome === "empty"
    ? source.value
    : getPublicSsrSource(snapshot, "notices");
};

// refresh anonymous notices through their existing public document owner
export const useRouteNotices = (path: string): PublicSsrNotices | undefined => {
  const snapshot = usePublicSsrSnapshot();
  const seed =
    snapshot?.canonicalPath === path ? getNotices(snapshot) : undefined;
  // consumed document data cannot become a later render fallback
  const eligibleSeed =
    snapshot !== undefined && !consumedNoticeSeeds.has(snapshot)
      ? seed
      : undefined;
  const [result, setResult] = useState<{
    path: string;
    notices: PublicSsrNotices | undefined;
  }>(() => ({ path, notices: eligibleSeed }));

  // use a hydration seed once and refresh on subsequent alerts navigation
  useEffect(() => {
    const seededEntry =
      seed !== undefined &&
      snapshot !== undefined &&
      !consumedNoticeSeeds.has(snapshot);
    // the document handoff remains consumed when the alerts tab remounts
    if (seededEntry) {
      consumedNoticeSeeds.add(snapshot);
    }
    // admit only public alerts documents and preserve initial hydration
    if (seededEntry || !/^\/[a-z-]+(?:\/[a-z-]+)?\/alerts$/.test(path)) {
      return;
    }
    let current = true;
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 8_000);
    // load the bridge after commit without publishing document wsf status
    const load = async (): Promise<void> => {
      const { Capacitor, CapacitorHttp } = await import("@capacitor/core");
      // route changes and deadlines also cancel delayed bridge dispatch
      if (!current || controller.signal.aborted) {
        return;
      }
      const native = Capacitor.isNativePlatform();
      const expectedUrl = new URL(
        path,
        native ? process.env.BASE_URL : window.location.origin
      );
      const response = await CapacitorHttp.request({
        connectTimeout: 8_000,
        disableRedirects: true,
        headers: {
          Accept: "text/html",
          "Cache-Control": "no-cache, no-store",
          Pragma: "no-cache"
        },
        method: "GET",
        readTimeout: 8_000,
        responseType: "text",
        url: native ? expectedUrl.href : path,
        webFetchExtra: {
          cache: "no-store",
          credentials: "omit",
          redirect: "error",
          signal: controller.signal
        }
      });
      // reject errors and late responses before reading the anonymous handoff
      if (
        !current ||
        controller.signal.aborted ||
        response.status !== 200 ||
        response.url !== expectedUrl.href ||
        typeof response.data !== "string"
      ) {
        return;
      }
      const document = new DOMParser().parseFromString(
        response.data,
        "text/html"
      );
      const refreshed = readPublicSsrSeed(document);
      // redirects and other routes cannot populate this alerts entry
      if (refreshed?.canonicalPath !== path) {
        return;
      }
      const notices = getNotices(refreshed);
      // retain an observation when the public owner is unavailable
      if (notices !== undefined) {
        setResult({ path, notices });
      }
    };
    load()
      .catch(() => undefined)
      .finally(() => clearTimeout(timer));
    // ignore abort-resistant native results after navigation or unmount
    return () => {
      current = false;
      clearTimeout(timer);
      controller.abort();
    };
  }, [path, seed, snapshot]);

  return result.path === path ? result.notices : eligibleSeed;
};
