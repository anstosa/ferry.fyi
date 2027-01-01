import { useCallback, useEffect, useRef, useState } from "react";
import type { CurrentWeatherAdvisories } from "shared/contracts/weatherAdvisories";

import { getRouteWeatherAdvisories } from "./api";

export type WeatherAdvisoriesState =
  "checking" | "unavailable" | CurrentWeatherAdvisories;

const REFRESH_INTERVAL_MS = 60_000;

// invalidate held evidence at its first display boundary
const currentUntil = (feed: CurrentWeatherAdvisories): number =>
  feed.advisories.reduce(
    // cap individual cards even if the response allows longer pair freshness
    (until, advisory) => Math.min(until, Date.parse(advisory.displayUntil)),
    Date.parse(feed.freshUntil)
  );

// keep weather reads scoped to the mounted route
export const useRouteWeatherAdvisories = (
  departingId: string | undefined,
  arrivingId: string | undefined
): { weather: WeatherAdvisoriesState; refreshWeather: () => void } => {
  const requestKey = `${departingId ?? ""}:${arrivingId ?? ""}`;
  const [result, setResult] = useState<{
    requestKey: string;
    feed: WeatherAdvisoriesState;
  }>();
  const refreshRef = useRef<(() => void) | undefined>(undefined);

  // refresh on mount, visible intervals and wake
  useEffect(() => {
    // wait for both route endpoints
    if (!departingId || !arrivingId || departingId === arrivingId) {
      return;
    }
    let active = true;
    let inFlight = false;
    let deadline: number | undefined;
    let expiryTimer: number | undefined;

    // own one visible request for this route at a time
    const refresh = (): void => {
      // reject callbacks left over from cleanup
      if (!active) {
        return;
      }
      // clear the old qualification before any retry starts
      if (deadline !== undefined && Date.now() >= deadline) {
        deadline = undefined;
        window.clearTimeout(expiryTimer);
        setResult({ requestKey, feed: "checking" });
      }
      // coalesce refresh signals and avoid background polling
      if (inFlight || window.document.hidden) {
        return;
      }
      inFlight = true;
      getRouteWeatherAdvisories(departingId, arrivingId)
        // settle the route-specific weather result
        .then((feed) => {
          // ignore a replaced route's result
          if (!active) {
            return;
          }
          window.clearTimeout(expiryTimer);
          deadline = feed.status === "current" ? currentUntil(feed) : undefined;
          const remaining = (deadline ?? 0) - Date.now();
          // reject evidence already expired in transit
          if (feed.status === "unavailable" || remaining <= 0) {
            deadline = undefined;
            setResult({ requestKey, feed: "unavailable" });
            return;
          }
          setResult({ requestKey, feed });
          expiryTimer = window.setTimeout(refresh, remaining);
        })
        // keep weather failure independent of the service list
        .catch(() => {
          // report failure only for the active route
          if (active) {
            window.clearTimeout(expiryTimer);
            deadline = undefined;
            setResult({ requestKey, feed: "unavailable" });
          }
        })
        // release the route's refresh slot
        .finally(() => {
          inFlight = false;
        });
    };

    setResult({ requestKey, feed: "checking" });
    refreshRef.current = refresh;
    refresh();
    const interval = window.setInterval(refresh, REFRESH_INTERVAL_MS);
    window.addEventListener("focus", refresh);
    window.document.addEventListener("visibilitychange", refresh);
    // retire timers and invalidate pending results
    return () => {
      active = false;
      refreshRef.current = undefined;
      window.clearTimeout(expiryTimer);
      window.clearInterval(interval);
      window.removeEventListener("focus", refresh);
      window.document.removeEventListener("visibilitychange", refresh);
    };
  }, [requestKey, departingId, arrivingId]);

  // let the page gesture refresh weather independently
  const refreshWeather = useCallback(() => refreshRef.current?.(), []);
  let weather: WeatherAdvisoriesState = "checking";
  // keep only this route's still-qualified result visible
  if (
    result?.requestKey === requestKey &&
    (typeof result.feed === "string" || Date.now() < currentUntil(result.feed))
  ) {
    weather = result.feed;
  }
  return { weather, refreshWeather };
};
