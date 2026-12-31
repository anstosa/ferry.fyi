import express, { type RequestHandler } from "express";
import request from "supertest";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { requireAuth } from "../../server/controllers/api/auth";
import { userRouter } from "../../server/controllers/api/user";
import { parseAccountEmailVerificationCommand } from "../../server/lib/accountEmailVerificationCommand";
import { wrapApiResponse } from "../../server/lib/httpApiPolicy";

const session = vi.hoisted(() => ({ revoked: vi.fn(), withFence: vi.fn() }));

vi.mock("~/lib/accountDeletion", () => ({}));
vi.mock("~/lib/supporter", () => ({}));
vi.mock("~/models/UserSettings", () => ({}));
vi.mock("~/lib/wsf/userTicketCache", () => ({}));
vi.mock("~/lib/wsf/api", () => ({ getWsfStatus: () => ({ offline: false }) }));
vi.mock("~/lib/admin/sessionRevocation", () => ({
  isApplicationTokenRevoked: session.revoked,
}));
vi.mock("~/lib/ticketWallet", () => ({
  withTicketWalletSettingsWrite: session.withFence,
  ticketWalletErrorStatus: (error: { code?: string }) =>
    error.code === "PT401" ? 401 : null,
}));
vi.mock("express-oauth2-jwt-bearer", () => ({
  // authenticate only a synthetic subject named by the test token
  auth: (): RequestHandler => (req, res, next) => {
    const user = req.get("authorization")?.match(/^Bearer fixture-([a-z]+)$/u);
    // require a signed-in account at the router mount
    if (!user) {
      res.sendStatus(401);
      return;
    }
    Object.assign(req, {
      auth: { payload: { sub: `auth0|${user[1]}`, iat: 42 } },
    });
    next();
  },
}));

const PATH = "/api/user/email-verification";
const fetchAuth0 = vi.fn<typeof fetch>();

// exercise the authenticated account router and the production envelope adapter
const app = () => {
  const fixture = express();
  fixture.use(PATH, parseAccountEmailVerificationCommand);
  fixture.use(express.json());
  fixture.use("/api/user", wrapApiResponse, requireAuth, userRouter);
  return fixture;
};

// expose only the fixed provider resources used by the current subject
const provider = (account: string, verified: boolean, profileStatus = 200) => {
  fetchAuth0.mockImplementation(async (resource, options) => {
    const url = new URL(String(resource));
    expect(url.origin).toBe("https://fixture-auth0.invalid");
    expect(options).toMatchObject({
      redirect: "error",
      signal: expect.any(AbortSignal),
    });
    // supply the synthetic server token without opening any provider connection
    if (url.pathname === "/oauth/token") {
      return Response.json({
        access_token: "fixture-management",
        expires_in: 300,
      });
    }
    // allow only the fixed verification job endpoint for writes
    if (url.pathname === "/api/v2/jobs/verification-email") {
      return Response.json({}, { status: 201 });
    }
    expect(url.pathname).toBe(`/api/v2/users/auth0%7C${account}`);
    expect(url.searchParams.get("fields")).toBe("user_id,email,email_verified");
    return Response.json(
      {
        user_id: `auth0|${account}`,
        email: "rider@example.test",
        email_verified: verified,
      },
      { status: profileStatus }
    );
  });
};

// inspect the actual HTTPS adapter calls made by the feature
const sends = () =>
  fetchAuth0.mock.calls.filter(([target]) =>
    String(target).endsWith("/api/v2/jobs/verification-email")
  );

describe("account email verification", () => {
  beforeEach(() => {
    vi.stubEnv("NODE_ENV", "production");
    vi.stubEnv("BASE_URL", "https://ferry.fyi");
    vi.stubEnv(
      "AUTH0_SERVER_AUDIENCE",
      "https://fixture-auth0.invalid/api/v2/"
    );
    vi.stubEnv("AUTH0_SERVER_ID", "fixture-client");
    vi.stubEnv("AUTH0_SERVER_SECRET", "fixture-secret");
    vi.stubGlobal("fetch", fetchAuth0.mockReset());
    session.revoked.mockReset().mockResolvedValue(false);
    session.withFence
      .mockReset()
      .mockImplementation(
        (_subject, _issuedAt, _legacy, send: () => Promise<unknown>) => send()
      );
  });

  afterEach(() => {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
  });

  // parsing failures must leave the account cooldown and provider untouched
  it("requires a nonempty bounded command before reserving a resend", async () => {
    const fixture = app();
    const bearer = "Bearer fixture-command";
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .set("Content-Type", "application/json")
      .set("Content-Length", "0")
      .expect(400);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .set("Content-Type", "application/json")
      .set("Transfer-Encoding", "chunked")
      .send("")
      .expect(400);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .set("Content-Type", "application/json")
      .send("{")
      .expect(400);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .set("Content-Type", "application/json")
      .send(" ".repeat(255) + "{}")
      .expect(413);
    expect(fetchAuth0).not.toHaveBeenCalled();
    expect(session.withFence).not.toHaveBeenCalled();
    provider("command", false);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .send({})
      .expect(200);
    expect(sends()).toHaveLength(1);
  });

  it("reads fresh private verification status for the authenticated account", async () => {
    const fixture = app();
    await request(fixture).get(PATH).expect(401);
    await request(fixture)
      .get(`${PATH}?subject=other`)
      .set("Authorization", "Bearer fixture-read")
      .expect(400);
    await request(fixture)
      .get(PATH)
      .set("Authorization", "Bearer fixture-read")
      .send({ subject: "other" })
      .expect(400);
    expect(fetchAuth0).not.toHaveBeenCalled();
    provider("read", false);
    await request(fixture)
      .get(PATH)
      .set("Authorization", "Bearer fixture-read")
      .expect("cache-control", "no-store")
      .expect(200, {
        body: { email: "rider@example.test", verified: false },
        wsfStatus: { offline: false },
      });
    provider("read", true);
    await request(fixture)
      .get(PATH)
      .set("Authorization", "Bearer fixture-read")
      .expect(200, {
        body: { email: "rider@example.test", verified: true },
        wsfStatus: { offline: false },
      });
    provider("read", false, 503);
    await request(fixture)
      .get(PATH)
      .set("Authorization", "Bearer fixture-read")
      .expect(503, {
        body: { error: "email_verification_unavailable" },
        wsfStatus: { offline: false },
      });
  });

  it("sends only to the current account and throttles repeated requests", async () => {
    const fixture = app();
    const bearer = "Bearer fixture-send";
    await request(fixture).post(PATH).send({}).expect(401);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .send({ user_id: "other" })
      .expect(400);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .send([])
      .expect(400);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .set("Origin", "https://outside.example.test")
      .send({})
      .expect(403);
    expect(fetchAuth0).not.toHaveBeenCalled();
    provider("send", false);
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .send({})
      .expect("cache-control", "no-store")
      .expect(200, {
        body: { status: "sent" },
        wsfStatus: { offline: false },
      });
    expect(session.withFence).toHaveBeenCalledWith(
      "auth0|send",
      42,
      false,
      expect.any(Function)
    );
    expect(sends()).toHaveLength(1);
    expect(sends()[0]?.[1]).toMatchObject({
      body: JSON.stringify({ user_id: "auth0|send" }),
      method: "POST",
    });
    await request(fixture)
      .post(PATH)
      .set("Authorization", bearer)
      .send({})
      .expect(429);
    expect(sends()).toHaveLength(1);
  });

  it("avoids sending for verified accounts, revoked sessions, and development", async () => {
    const fixture = app();
    provider("verified", true);
    await request(fixture)
      .post(PATH)
      .set("Authorization", "Bearer fixture-verified")
      .send({})
      .expect(200, {
        body: { status: "already-verified" },
        wsfStatus: { offline: false },
      });
    session.withFence.mockRejectedValueOnce(
      Object.assign(new Error("revoked"), { code: "PT401" })
    );
    await request(fixture)
      .post(PATH)
      .set("Authorization", "Bearer fixture-revoked")
      .send({})
      .expect(401);
    vi.stubEnv("BASE_URL", "https://dev.ferry.fyi");
    await request(fixture)
      .post(PATH)
      .set("Authorization", "Bearer fixture-development")
      .send({})
      .expect(503);
    provider("development", false);
    await request(fixture)
      .get(PATH)
      .set("Authorization", "Bearer fixture-development")
      .expect(200);
    expect(sends()).toHaveLength(0);
  });
});
