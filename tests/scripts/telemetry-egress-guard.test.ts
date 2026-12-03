import type { BrowserContext, Request, Route } from "@playwright/test";
import { describe, expect, it, vi } from "vitest";

import {
  installTelemetryEgressGuard,
  isTelemetryRequestUrl,
} from "../e2e/telemetry-guard";

describe("browser telemetry egress guard", () => {
  // cover each provider host family
  it.each([
    "https://www.google-analytics.com/g/collect",
    "https://region1.google-analytics.com/g/collect",
    "https://www.googletagmanager.com/gtm.js",
    "https://o123.ingest.us.sentry.io/api/123/envelope/",
  ])("recognizes %s", (url) => {
    expect(isTelemetryRequestUrl(url)).toBe(true);
  });

  // cover a redacted custom Sentry DSN origin
  it("recognizes the configured Sentry host", () => {
    expect(
      isTelemetryRequestUrl(
        "https://errors.example.net/api/envelope/",
        "errors.example.net"
      )
    ).toBe(true);
  });

  // preserve first-party fixture traffic
  it("allows non-telemetry hosts", () => {
    expect(isTelemetryRequestUrl("https://ferry.fyi/api/schedule/7/3")).toBe(
      false
    );
  });

  // exercise blocking and observation without any real network traffic
  it("aborts telemetry, records redacted attempts and disposes both hooks", async () => {
    const on =
      vi.fn<(event: string, listener: (request: Request) => void) => void>();
    const off = vi.fn();
    const route =
      vi.fn<
        (
          pattern: string,
          handler: (route: Route) => Promise<void>
        ) => Promise<void>
      >();
    const unroute = vi.fn();
    const context = { on, off, route, unroute } as unknown as BrowserContext;
    const guard = await installTelemetryEgressGuard(context);
    const listener = on.mock.calls[0]![1];
    const handler = route.mock.calls[0]![1];
    // construct request fixtures with a query that must not survive redaction
    const request = (url: string) =>
      ({ url: () => url, method: () => "POST" }) as Request;
    const telemetry = request(
      "https://www.google-analytics.com/g/collect?fixture=private"
    );
    const abort = vi.fn();
    const continueRequest = vi.fn();
    await handler({
      request: () => telemetry,
      abort,
      continue: continueRequest,
    } as unknown as Route);
    expect(abort).toHaveBeenCalledWith("blockedbyclient");
    expect(continueRequest).not.toHaveBeenCalled();
    listener(
      request("https://o123.ingest.sentry.io/api/envelope/?fixture=private")
    );
    expect([...guard.violations]).toEqual([
      "POST www.google-analytics.com",
      "POST o123.ingest.sentry.io",
    ]);

    const allowed = request("https://ferry.fyi/api/schedule/7/3");
    await handler({
      request: () => allowed,
      abort,
      continue: continueRequest,
    } as unknown as Route);
    listener(allowed);
    expect(continueRequest).toHaveBeenCalledTimes(1);
    expect(abort).toHaveBeenCalledTimes(1);
    expect(guard.violations.size).toBe(2);

    await guard.dispose();
    expect(unroute).toHaveBeenCalledWith("**/*", handler);
    expect(off).toHaveBeenCalledWith("request", listener);
  });
});
