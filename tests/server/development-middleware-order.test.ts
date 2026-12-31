import { type RequestHandler } from "express";
import request from "supertest";
import { describe, expect, it, vi } from "vitest";

vi.hoisted(() => {
  process.env.DATABASE_URL ??=
    "postgres://test:testing@localhost:5432/ferryfyi";
});

vi.mock("~/lib/admin/operations", () => ({
  runAdminOperation: vi.fn(),
}));
vi.mock("~/lib/db", async () => {
  const { Sequelize } = await import("sequelize");
  return {
    db: new Sequelize("postgres://test:testing@localhost:5432/ferryfyi", {
      logging: false,
    }),
    dbInit: Promise.resolve(),
  };
});

vi.mock("~/controllers/api", () => ({
  apiRouter: (_request: unknown, _response: unknown, next: () => void) =>
    next(),
  // bypass isolated native routing
  automaticLeaderboardNativeRouter: (
    _request: unknown,
    _response: unknown,
    next: () => void
  ) => next(),
}));

import { createApp } from "~/server";

const replyOn =
  (path: string, body: string): RequestHandler =>
  (request, response, next) =>
    request.path === path ? response.send(body) : next();

describe("development middleware composition", () => {
  // exercise the bounded parser through the actual application mount
  it("rejects empty and oversized account commands before the api handler", async () => {
    const admitted = vi.fn<RequestHandler>((_request, response) => {
      response.send({ accepted: true });
    });
    const app = createApp({ apiHandler: admitted });
    // parser errors must retain the private envelope without opening account effects
    for (const [body, status, error] of [
      ["", 400, "invalid_request"],
      ["{", 400, "invalid_request"],
      [" ".repeat(255) + "{}", 413, "payload_too_large"],
    ] as const) {
      const result = await request(app)
        .post("/api/user/email-verification")
        .set("Content-Type", "application/json")
        .send(body)
        .expect("Cache-Control", "no-store")
        .expect(status);
      expect(result.body).toMatchObject({
        body: { error },
        wsfStatus: { offline: expect.any(Boolean) },
      });
      expect(admitted).not.toHaveBeenCalled();
    }
    await request(app)
      .post("/api/user/email-verification")
      .send({})
      .expect(200, { accepted: true });
    expect(admitted).toHaveBeenCalledTimes(1);
  });

  it("trusts forwarded client addresses only from the local sidecar", () => {
    const app = createApp();
    const trustProxy = app.get("trust proxy fn") as (
      address: string
    ) => boolean;

    expect(trustProxy("127.0.0.1")).toBe(true);
    expect(trustProxy("::1")).toBe(true);
    expect(trustProxy("10.0.0.1")).toBe(false);
  });

  it("keeps API, policy, Vite, and static handling in that order", async () => {
    const app = createApp({
      apiHandler: replyOn("/ping", "api"),
      publicMiddleware: replyOn("/robots.txt", "policy"),
      staticHandler: (_request, response) => response.send("static"),
      webMiddleware: replyOn("/entry-client.tsx", "vite"),
    });

    await expect(request(app).get("/api/ping")).resolves.toMatchObject({
      status: 200,
      text: "api",
    });
    await expect(request(app).get("/robots.txt")).resolves.toMatchObject({
      status: 200,
      text: "policy",
    });
    await expect(request(app).get("/entry-client.tsx")).resolves.toMatchObject({
      status: 200,
      text: "vite",
    });
    await expect(request(app).get("/about")).resolves.toMatchObject({
      status: 200,
      text: "static",
    });
  });
});
