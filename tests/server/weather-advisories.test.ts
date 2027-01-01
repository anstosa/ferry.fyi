import express from "express";
import request from "supertest";
import { afterEach, describe, expect, it, vi } from "vitest";

// isolate the compatibility route from live ferry state
vi.mock("~/lib/wsf/api", () => ({
  getWsfStatus: () => ({ offline: false }),
}));

import { weatherAdvisoriesRouter } from "../../server/controllers/api/weatherAdvisories";
import {
  apiErrorHandler,
  createApiCorsMiddleware,
  wrapApiResponse,
} from "../../server/lib/httpApiPolicy";
import { httpCachePolicy } from "../../server/lib/httpCachePolicy";

// exercise real routing and ordinary envelope policy
const makeApp = (): express.Express => {
  const app = express();
  app.use(httpCachePolicy);
  app.use("/api", createApiCorsMiddleware());
  app.use("/api", wrapApiResponse);
  app.use("/api/weather-advisories", weatherAdvisoriesRouter);
  app.use("/api", apiErrorHandler);
  return app;
};

// restore transport spies between requests
afterEach(() => vi.restoreAllMocks());

// preserve a provider-free legacy operation declaration
describe("legacy NWS weather advisory route", () => {
  // report unavailable without borrowing ferry state or contacting NWS
  it("returns typed unavailable in a no-store envelope for a valid pair", async () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    const response = await request(makeApp()).get(
      "/api/weather-advisories/3/7"
    );
    expect(response.status).toBe(200);
    expect(response.headers["cache-control"]).toBe("no-store");
    expect(response.body).toEqual({
      body: {
        source: "nws",
        departingId: "3",
        arrivingId: "7",
        status: "unavailable",
        reason: "source-unavailable",
        lastCheckedAt: null,
      },
      wsfStatus: { offline: false },
    });
    expect(fetch).not.toHaveBeenCalled();
  });

  // reject unrelated and self pairs before any provider work
  it("rejects unknown unrelated and repeated terminal pairs", async () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    const app = makeApp();
    // apply the same resource error to every rejected canonical pair
    for (const arrivingId of ["999", "14", "3"]) {
      const response = await request(app).get(
        `/api/weather-advisories/3/${arrivingId}`
      );
      expect(response.status).toBe(404);
      expect(response.body).toMatchObject({
        body: { error: "resource_not_found" },
        wsfStatus: { offline: false },
      });
      expect(response.headers["cache-control"]).toBe("no-store");
      expect(response.headers["x-robots-tag"]).toBe("noindex, noarchive");
    }
    const head = await request(app).head("/api/weather-advisories/3/999");
    expect(head.status).toBe(404);
    expect(head.text).toBeUndefined();
    expect(head.headers["cache-control"]).toBe("no-store");
    expect(head.headers["x-robots-tag"]).toBe("noindex, noarchive");
    expect(fetch).not.toHaveBeenCalled();
  });

  // publish the request error for a terminal id that cannot be decoded
  it("rejects malformed path encoding with the ordinary request error", async () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    const response = await request(makeApp()).get(
      "/api/weather-advisories/%E0%A4%A/7"
    );
    expect(response.status).toBe(400);
    expect(response.body).toMatchObject({
      body: { error: "invalid_request" },
      wsfStatus: { offline: false },
    });
    expect(response.headers["cache-control"]).toBe("no-store");
    expect(response.headers["x-robots-tag"]).toBe("noindex, noarchive");
    expect(fetch).not.toHaveBeenCalled();
  });

  // preserve ordinary head semantics without provider activity
  it("serves head without an advisory body or provider work", async () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    const response = await request(makeApp()).head(
      "/api/weather-advisories/7/3"
    );
    expect(response.status).toBe(200);
    expect(response.text).toBeUndefined();
    expect(response.headers["cache-control"]).toBe("no-store");
    expect(fetch).not.toHaveBeenCalled();
  });

  // admit public preflights without invoking the compatibility handler
  it("allows anonymous weather preflight without provider work", async () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    const response = await request(makeApp())
      .options("/api/weather-advisories/3/7")
      .set("Origin", "https://reader.example")
      .set("Access-Control-Request-Method", "GET");
    expect(response.status).toBe(204);
    expect(response.headers["access-control-allow-origin"]).toBe("*");
    expect(response.headers["cache-control"]).toBe("no-store");
    expect(fetch).not.toHaveBeenCalled();
  });
});
