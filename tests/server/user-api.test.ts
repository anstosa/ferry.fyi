import express, { NextFunction, Request, Response } from "express";
import request from "supertest";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  assignOptionalAuthUser,
  requireAuth,
} from "../../server/controllers/api/auth";
import {
  sanitizeUserUpdate,
  userRouter,
} from "../../server/controllers/api/user";

const walletDatabase = vi.hoisted(() => ({
  query: vi.fn(),
  transaction: vi.fn(),
  fixtureTransaction: { id: "wallet-transaction" },
}));
vi.mock("~/lib/db", () => ({ db: walletDatabase }));

const userSettings = vi.hoisted(() => ({
  findOrCreate: vi.fn(),
}));
const ticketCache = vi.hoisted(() => ({
  deleteUnsavedUserTickets: vi.fn(),
}));
const revocation = vi.hoisted(() => ({
  isApplicationTokenRevoked: vi.fn(),
  lockSubjectAuthorization: vi.fn(),
}));
const accountDeletion = vi.hoisted(() => ({
  deleteFerryUserAccount: vi.fn(),
}));
const supporter = vi.hoisted(() => ({
  getSupporterSummaryForSubject: vi.fn(),
}));

vi.mock("~/models/UserSettings", () => ({
  UserSettings: userSettings,
}));
vi.mock("~/lib/wsf/userTicketCache", () => ticketCache);
vi.mock("~/lib/admin/sessionRevocation", () => revocation);
vi.mock("~/lib/accountDeletion", () => accountDeletion);
vi.mock("~/lib/supporter", () => supporter);
vi.mock("~/services/notifications/followRules", () => ({
  updateNotificationFollowRuleRevisions: vi.fn(),
}));

vi.mock("~/lib/wsf/api", () => ({
  getWsfStatus: () => {
    return { offline: false };
  },
}));

vi.mock("express-oauth2-jwt-bearer", () => ({
  auth:
    () =>
    (
      expressRequest: Request & { auth?: { payload: { sub?: string } } },
      response: Response,
      next: NextFunction
    ): void => {
      const authorization = expressRequest.get("authorization");
      // valid token fixture
      if (authorization === "Bearer valid") {
        expressRequest.auth = { payload: { sub: "auth0|123" } };
        next();
        return;
      }
      // missing subject fixture
      if (authorization === "Bearer no-sub") {
        expressRequest.auth = { payload: {} };
        next();
        return;
      }
      response.status(401).send({ error: "Unauthorized" });
    },
}));

// user settings fixture
const makeSettings = (appMetadata = {}, favoriteRouteIds: string[] = []) => {
  const settings = {
    appMetadata,
    changed: vi.fn(),
    favoriteRouteIds,
    subject: "auth0|123",
    // update settings fixture
    update: vi.fn(
      (data: {
        appMetadata: Record<string, unknown>;
        favoriteRouteIds?: string[];
      }) => {
        settings.appMetadata = data.appMetadata;
        settings.favoriteRouteIds =
          data.favoriteRouteIds ?? settings.favoriteRouteIds;
        return Promise.resolve(settings);
      }
    ),
  };
  return settings;
};

// create test app
const createApp = (): express.Express => {
  const app = express();
  app.use(express.json());
  app.use("/api/user", requireAuth, userRouter);
  return app;
};

// protected user api

describe("user API", () => {
  beforeEach(() => {
    userSettings.findOrCreate.mockReset();
    walletDatabase.query.mockReset().mockResolvedValue([[], {}]);
    // emulate transaction-local command execution
    walletDatabase.transaction
      .mockReset()
      .mockImplementation((write) => write(walletDatabase.fixtureTransaction));
    ticketCache.deleteUnsavedUserTickets
      .mockReset()
      .mockResolvedValue(undefined);
    revocation.isApplicationTokenRevoked.mockReset().mockResolvedValue(false);
    revocation.lockSubjectAuthorization
      .mockReset()
      .mockResolvedValue(undefined);
    accountDeletion.deleteFerryUserAccount
      .mockReset()
      .mockResolvedValue({ status: "complete" });
    supporter.getSupporterSummaryForSubject.mockReset().mockResolvedValue({
      active: false,
      activeUntil: null,
      lifecycleState: "none",
      resolved: true,
      revision: "v1:0:1",
    });
  });

  // missing token case
  it("rejects requests without a token", async () => {
    const app = createApp();

    await request(app).get("/api/user").expect(401);
  });

  // missing subject case
  it("rejects tokens without a subject", async () => {
    const app = createApp();

    const response = await request(app)
      .get("/api/user")
      .set("Authorization", "Bearer no-sub")
      .expect(401);

    expect(response.body).toEqual({ error: "unauthorized" });
  });

  // current user case
  it("returns the current DB-backed app metadata", async () => {
    const settings = makeSettings({ tickets: ["abc"] }, ["3", "9"]);
    userSettings.findOrCreate.mockResolvedValueOnce([settings, false]);
    const app = createApp();

    const response = await request(app)
      .get("/api/user")
      .set("Authorization", "Bearer valid")
      .expect(200);

    expect(userSettings.findOrCreate).toHaveBeenCalledWith({
      defaults: {
        appMetadata: {},
        favoriteRouteIds: [],
        subject: "auth0|123",
      },
      where: { subject: "auth0|123" },
      transaction: walletDatabase.fixtureTransaction,
    });
    expect(response.body).toEqual({
      app_metadata: { tickets: ["abc"] },
      favoriteRouteIds: ["3", "9"],
      supporter: {
        active: false,
        activeUntil: null,
        lifecycleState: "none",
        resolved: true,
        revision: "v1:0:1",
      },
      user_id: "auth0|123",
    });
  }, 15_000);

  // stored alert conversion case
  it("converts old saved alerts on read", async () => {
    const settings = makeSettings({
      alertSubscriptions: { "5:14": ["delays"] },
      subscribedTerminals: ["14"],
      tickets: ["abc"],
    });
    userSettings.findOrCreate.mockResolvedValueOnce([settings, false]);
    const app = createApp();

    const response = await request(app)
      .get("/api/user")
      .set("Authorization", "Bearer valid")
      .expect(200);

    expect(settings.update).toHaveBeenCalledWith(
      {
        appMetadata: {
          alertRules: [
            {
              channels: ["delays"],
              daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
              endTime: "24:00",
              id: "route-alert:14:5",
              routeKey: "14:5",
              startTime: "00:00",
              terminalIds: ["5", "14"],
            },
            {
              channels: [
                "delays",
                "cancellations",
                "sailing-updates",
                "wait-times",
                "service-alerts",
              ],
              daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
              endTime: "24:00",
              id: "terminal-alert:14:14:5",
              routeKey: "14:5",
              startTime: "00:00",
              terminalIds: ["14"],
            },
          ],
          tickets: ["abc"],
        },
      },
      { transaction: walletDatabase.fixtureTransaction }
    );
    expect(response.body).toEqual({
      app_metadata: settings.update.mock.calls[0][0].appMetadata,
      favoriteRouteIds: [],
      supporter: {
        active: false,
        activeUntil: null,
        lifecycleState: "none",
        resolved: true,
        revision: "v1:0:1",
      },
      user_id: "auth0|123",
    });
  });

  // update allow-list case
  it("updates only allowed app metadata fields in the DB", async () => {
    const settings = makeSettings({ subscribedTerminals: ["14"] });
    userSettings.findOrCreate.mockResolvedValueOnce([settings, false]);
    const app = createApp();

    const response = await request(app)
      .post("/api/user")
      .set("Authorization", "Bearer valid")
      .send({
        app_metadata: {
          alertRules: [
            {
              channels: ["delays", "bad-channel"],
              date: "2026-07-06",
              daysOfWeek: [5, 1],
              endTime: "07:30",
              id: "morning",
              routeKey: "14:5",
              startTime: "06:00",
              terminalIds: ["14", "bad"],
            },
            { bad: true },
          ],
          alertSubscriptions: {
            "5:14": ["delays", "cancellations", "bad-channel"],
            bad: "not-array",
          },
          blocked: true,
          favoriteRouteIds: ["ignored"],
          fcmToken: "token",
          tickets: ["abc"],
        },
        blocked: true,
        email: "attacker@example.com",
        favoriteRouteIds: ["9", "3", "9"],
        user_metadata: { isAuthenticated: false },
      })
      .expect(200);

    expect(settings.update).toHaveBeenCalledWith(
      {
        appMetadata: {
          alertRules: [
            {
              channels: ["delays"],
              date: "2026-07-06",
              daysOfWeek: [1, 5],
              endTime: "07:30",
              id: "morning",
              routeKey: "14:5",
              startTime: "06:00",
              terminalIds: ["14"],
            },
            {
              channels: ["delays", "cancellations"],
              daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
              endTime: "24:00",
              id: "route-alert:14:5",
              routeKey: "14:5",
              startTime: "00:00",
              terminalIds: ["5", "14"],
            },
          ],
          tickets: ["abc"],
        },
        favoriteRouteIds: ["3", "9"],
      },
      {
        fields: ["appMetadata", "favoriteRouteIds"],
        transaction: walletDatabase.fixtureTransaction,
      }
    );
    expect(response.body).toEqual({
      app_metadata: {
        alertRules: [
          {
            channels: ["delays"],
            date: "2026-07-06",
            daysOfWeek: [1, 5],
            endTime: "07:30",
            id: "morning",
            routeKey: "14:5",
            startTime: "06:00",
            terminalIds: ["14"],
          },
          {
            channels: ["delays", "cancellations"],
            daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
            endTime: "24:00",
            id: "route-alert:14:5",
            routeKey: "14:5",
            startTime: "00:00",
            terminalIds: ["5", "14"],
          },
        ],
        tickets: ["abc"],
      },
      favoriteRouteIds: ["3", "9"],
      supporter: {
        active: false,
        activeUntil: null,
        lifecycleState: "none",
        resolved: true,
        revision: "v1:0:1",
      },
      user_id: "auth0|123",
    });
    expect(ticketCache.deleteUnsavedUserTickets).toHaveBeenCalledWith(
      "auth0|123",
      ["abc"],
      walletDatabase.fixtureTransaction
    );
  });

  // enforce the wallet command owner
  it("uses the token subject for one idempotent ticket command", async () => {
    await request(createApp())
      .post("/api/user/tickets")
      .set("Authorization", "Bearer valid")
      .send({ action: "add", code: "fixture-code", operationId: "fixture:1" })
      .expect(204);
    expect(walletDatabase.query).toHaveBeenCalledWith(
      expect.stringContaining("ferry_mutate_ticket_wallet"),
      expect.objectContaining({
        replacements: {
          action: "add",
          code: "fixture-code",
          operationId: "manual:fixture:1",
          removeLookupId: null,
          subject: "auth0|123",
        },
      })
    );
  });

  // recheck authorization after middleware and before SQL
  it("does not recreate a wallet when account deletion wins", async () => {
    revocation.isApplicationTokenRevoked
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true);
    await request(createApp())
      .post("/api/user/tickets")
      .set("Authorization", "Bearer valid")
      .send({ action: "add", code: "fixture", operationId: "fixture:deleted" })
      .expect(401, { error: "unauthorized" });
    expect(revocation.lockSubjectAuthorization).toHaveBeenCalledWith(
      "auth0|123",
      walletDatabase.fixtureTransaction
    );
    expect(walletDatabase.query).not.toHaveBeenCalled();
    expect(userSettings.findOrCreate).not.toHaveBeenCalled();
  });

  // prevent implicit read-side creation after revocation
  it("does not recreate settings when deletion wins a user read", async () => {
    revocation.isApplicationTokenRevoked
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true);
    await request(createApp())
      .get("/api/user")
      .set("Authorization", "Bearer valid")
      .expect(401, { error: "unauthorized" });
    expect(userSettings.findOrCreate).not.toHaveBeenCalled();
  });

  // reject private actions and ownership injection
  it("rejects imports and client-supplied subjects", async () => {
    await request(createApp())
      .post("/api/user/tickets")
      .set("Authorization", "Bearer valid")
      .send({ action: "import", code: "fixture", operationId: "fixture:2" })
      .expect(400);
    await request(createApp())
      .post("/api/user/tickets")
      .set("Authorization", "Bearer valid")
      .send({
        action: "add",
        code: "fixture",
        operationId: "fixture:3",
        subject: "other",
      })
      .expect(400);
    expect(walletDatabase.query).not.toHaveBeenCalled();
  });

  // return the actionable stale-wallet response
  it("maps protected legacy replacements to a conflict without cache deletion", async () => {
    const settings = makeSettings({ tickets: ["imported"] });
    settings.update.mockRejectedValueOnce({ original: { code: "PT409" } });
    userSettings.findOrCreate.mockResolvedValueOnce([settings, false]);
    await request(createApp())
      .post("/api/user")
      .set("Authorization", "Bearer valid")
      .send({ app_metadata: { tickets: [] } })
      .expect(409, { error: "ticket_wallet_changed" });
    expect(ticketCache.deleteUnsavedUserTickets).not.toHaveBeenCalled();
  });

  it("permanently deletes only the authenticated account after confirmation", async () => {
    const app = createApp();

    const response = await request(app)
      .delete("/api/user")
      .set("Authorization", "Bearer valid")
      .send({ confirmation: "DELETE" })
      .expect(200);

    expect(response.body).toEqual({ status: "complete" });
    expect(response.headers["cache-control"]).toBe("no-store");
    expect(accountDeletion.deleteFerryUserAccount).toHaveBeenCalledWith(
      "auth0|123",
      false
    );
  });

  it("requires exact destructive confirmation before deleting an account", async () => {
    const app = createApp();

    await request(app)
      .delete("/api/user")
      .set("Authorization", "Bearer valid")
      .send({ confirmation: "delete" })
      .expect(400, { error: "confirmation_required" });

    expect(accountDeletion.deleteFerryUserAccount).not.toHaveBeenCalled();
  });
});

describe("optional API authentication", () => {
  // reset revocation behavior
  beforeEach(() => {
    revocation.isApplicationTokenRevoked.mockReset().mockResolvedValue(false);
    revocation.lockSubjectAuthorization
      .mockReset()
      .mockResolvedValue(undefined);
  });

  // create optional auth harness
  const createOptionalApp = (): express.Express => {
    const app = express();
    app.use(assignOptionalAuthUser);
    app.get("/", (_request, response) =>
      response.send({ subject: response.locals.user?.sub ?? null })
    );
    return app;
  };

  it("continues anonymously when no bearer token is supplied", async () => {
    await request(createOptionalApp()).get("/").expect(200, { subject: null });
  });

  it("assigns the validated subject when a bearer token is supplied", async () => {
    await request(createOptionalApp())
      .get("/")
      .set("Authorization", "Bearer valid")
      .expect(200, { subject: "auth0|123" });
  });

  // invalid bearer rejection
  it("rejects an invalid bearer token", async () => {
    await request(createOptionalApp())
      .get("/")
      .set("Authorization", "Bearer invalid")
      .expect(401, { error: "Unauthorized" });
  });

  // missing subject fallback
  it("continues anonymously when a validated token has no subject", async () => {
    await request(createOptionalApp())
      .get("/")
      .set("Authorization", "Bearer no-sub")
      .expect(200, { subject: null });
  });

  // revoked bearer rejection
  it("rejects a revoked optional bearer token", async () => {
    revocation.isApplicationTokenRevoked.mockResolvedValueOnce(true);

    await request(createOptionalApp())
      .get("/")
      .set("Authorization", "Bearer valid")
      .expect(401, { error: "unauthorized" });
  });

  // revocation error propagation
  it("propagates revocation lookup errors", async () => {
    revocation.isApplicationTokenRevoked.mockRejectedValueOnce(
      new Error("revocation unavailable")
    );

    await request(createOptionalApp())
      .get("/")
      .set("Authorization", "Bearer valid")
      .expect(500);
  });
});

// update sanitizer

describe("sanitizeUserUpdate", () => {
  // top-level allow-list case
  it("drops privileged top-level Auth0 fields", () => {
    expect(
      sanitizeUserUpdate({
        app_metadata: {
          alertRules: [
            {
              channels: ["service-alerts"],
              daysOfWeek: [1, 2, 3, 4, 5],
              endTime: "17:00",
              id: "afternoon",
              routeKey: "bre:sea",
              startTime: "15:30",
              terminalIds: ["sea"],
            },
          ],
          alertSubscriptions: { "sea:bre": ["service-alerts"] },
          subscribedTerminals: ["sea"],
        },
        blocked: true,
        email: "attacker@example.com",
        favoriteRouteIds: ["9", "3", "9"],
        user_metadata: { isAuthenticated: false },
      })
    ).toEqual({
      app_metadata: {
        alertRules: [
          {
            channels: ["service-alerts"],
            daysOfWeek: [1, 2, 3, 4, 5],
            endTime: "17:00",
            id: "afternoon",
            routeKey: "bre:sea",
            startTime: "15:30",
            terminalIds: ["sea"],
          },
          {
            channels: ["service-alerts"],
            daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
            endTime: "24:00",
            id: "route-alert:bre:sea",
            routeKey: "bre:sea",
            startTime: "00:00",
            terminalIds: ["sea", "bre"],
          },
          {
            channels: [
              "delays",
              "cancellations",
              "sailing-updates",
              "wait-times",
              "service-alerts",
            ],
            daysOfWeek: [1, 2, 3, 4, 5, 6, 7],
            endTime: "24:00",
            id: "terminal-alert:sea:sea",
            routeKey: "sea",
            startTime: "00:00",
            terminalIds: ["sea"],
          },
        ],
      },
      favoriteRouteIds: ["3", "9"],
    });
  });
});
