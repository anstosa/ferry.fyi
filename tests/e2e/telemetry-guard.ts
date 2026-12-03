import type { BrowserContext, Request, Route } from "@playwright/test";

const blockedTelemetryHosts = [
  "google-analytics.com",
  "googletagmanager.com",
  "sentry.io",
] as const;

const configuredSentryHost = process.env.TELEMETRY_GUARD_SENTRY_HOST;

/** identify telemetry without retaining request details */
export const isTelemetryRequestUrl = (
  value: string,
  sentryHost = configuredSentryHost
): boolean => {
  const hostname = new URL(value).hostname.toLowerCase();
  return (
    hostname === sentryHost ||
    blockedTelemetryHosts.some(
      // match the base host and every provider subdomain
      (blockedHost) =>
        hostname === blockedHost || hostname.endsWith(`.${blockedHost}`)
    )
  );
};

export type TelemetryEgressGuard = {
  dispose(): Promise<void>;
  violations: Set<string>;
};

/** block telemetry and observe route-bypass attempts */
export const installTelemetryEgressGuard = async (
  context: BrowserContext
): Promise<TelemetryEgressGuard> => {
  const violations = new Set<string>();
  // record service-worker and route-bypass requests
  const recordRequest = (request: Request): void => {
    // keep only redacted request evidence
    if (isTelemetryRequestUrl(request.url())) {
      violations.add(
        `${request.method()} ${new URL(request.url()).hostname.toLowerCase()}`
      );
    }
  };
  // block telemetry before it leaves the browser context
  const blockRequest = async (route: Route): Promise<void> => {
    const request = route.request();
    // block and retain only method plus hostname
    if (isTelemetryRequestUrl(request.url())) {
      violations.add(
        `${request.method()} ${new URL(request.url()).hostname.toLowerCase()}`
      );
      await route.abort("blockedbyclient");
      return;
    }
    await route.continue();
  };
  context.on("request", recordRequest);
  await context.route("**/*", blockRequest);
  return {
    // remove both hooks before checking final evidence
    async dispose(): Promise<void> {
      await context.unroute("**/*", blockRequest);
      context.off("request", recordRequest);
    },
    violations,
  };
};
