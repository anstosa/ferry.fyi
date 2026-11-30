import express from "express";
import request from "supertest";
import { beforeEach, describe, expect, it, vi } from "vitest";

const supporter = vi.hoisted(() => ({
  createSupporterManagementLink: vi.fn(),
  getSupporterStatus: vi.fn(),
  reconcileSupporterSubject: vi.fn(),
  setSupporterAdsEnabled: vi.fn(),
  SupporterAuthorizationError: class extends Error {},
  SupporterRateLimitError: class extends Error {},
}));

vi.mock("~/lib/supporter", () => supporter);

import { supporterRouter } from "../../server/controllers/api/supporter";

// create one authenticated supporter route harness
const createApp = (): express.Express => {
  const app = express();
  app.use(express.json());
  app.use((_request, response, next) => {
    response.locals.user = { iat: 1_777_777_777, sub: "auth0|supporter" };
    next();
  });
  app.use("/supporter", supporterRouter);
  return app;
};

describe("supporter route", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    supporter.setSupporterAdsEnabled.mockResolvedValue({
      active: true,
      adsEnabled: true,
    });
  });

  // bind status to the authenticated token and stop on stale credentials
  it("returns private supporter status and rejects a stale authenticated token", async () => {
    const status = { active: true, adsEnabled: false };
    supporter.getSupporterStatus
      .mockResolvedValueOnce(status)
      .mockRejectedValueOnce(new supporter.SupporterAuthorizationError());
    const http = request(createApp());
    await http
      .get("/supporter")
      .expect(200, status)
      .expect("Cache-Control", "no-store")
      .expect("X-Robots-Tag", "noindex, noarchive, nofollow");
    await http.get("/supporter").expect(401, { error: "unauthorized" });
    expect(supporter.getSupporterStatus.mock.calls).toEqual(
      Array(2).fill(["auth0|supporter", 1_777_777_777])
    );
  });

  // distinguish unconfirmed provider work from the cached account state
  it("distinguishes completed, pending, and unavailable supporter verification", async () => {
    const status = { active: false, adsEnabled: false };
    supporter.reconcileSupporterSubject
      .mockResolvedValueOnce(status)
      .mockRejectedValue(new Error("private provider detail"));
    supporter.getSupporterStatus
      .mockResolvedValueOnce(status)
      .mockRejectedValueOnce(new Error("private cache detail"));
    const http = request(createApp());
    await http
      .post("/supporter/reconcile")
      .expect(200, { status, verification: "complete" });
    await http
      .post("/supporter/reconcile")
      .expect(202, { status, verification: "pending" });
    await http
      .post("/supporter/reconcile")
      .expect(503, { error: "verification_unavailable" });
    expect(supporter.reconcileSupporterSubject.mock.calls).toEqual(
      Array(3).fill(["auth0|supporter", 1_777_777_777])
    );
    expect(supporter.getSupporterStatus.mock.calls).toEqual(
      Array(2).fill(["auth0|supporter", 1_777_777_777])
    );
  });

  // preserve the one-time destination and durable rate-limit response
  it("binds management links to the authenticated subject and exposes Retry-After", async () => {
    const url = "https://fixture.example.invalid/manage";
    const limit = Object.assign(new supporter.SupporterRateLimitError(), {
      retryAfterSeconds: 45,
    });
    supporter.createSupporterManagementLink
      .mockResolvedValueOnce(url)
      .mockRejectedValueOnce(limit);
    const http = request(createApp());
    await http
      .post("/supporter/management")
      .send({ subject: "auth0|other" })
      .expect(200, { expiresAt: null, oneTime: true, url })
      .expect("Cache-Control", "no-store");
    await http
      .post("/supporter/management")
      .expect(429, { error: "rate_limited" })
      .expect("Retry-After", "45");
    expect(supporter.createSupporterManagementLink.mock.calls).toEqual(
      Array(2).fill(["auth0|supporter", expect.any(String)])
    );
  });

  // persist one valid supporter ad preference
  it("updates the authenticated account's ad preference", async () => {
    const response = await request(createApp())
      .put("/supporter/preferences")
      .send({ adsEnabled: true })
      .expect(200);

    expect(response.headers["cache-control"]).toBe("no-store");
    expect(supporter.setSupporterAdsEnabled).toHaveBeenCalledWith(
      "auth0|supporter",
      1_777_777_777,
      true
    );
    expect(response.body).toEqual({ active: true, adsEnabled: true });
  });

  // reject ambiguous preference payloads
  it("rejects a non-boolean ad preference", async () => {
    await request(createApp())
      .put("/supporter/preferences")
      .send({ adsEnabled: "yes" })
      .expect(400, { error: "invalid_request" });

    expect(supporter.setSupporterAdsEnabled).not.toHaveBeenCalled();
  });
});
