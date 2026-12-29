import { randomBytes, randomUUID } from "node:crypto";
import { createRequire } from "node:module";

import express, {
  type NextFunction,
  type Request,
  type Response
} from "express";
import { DateTime } from "luxon";
import { QueryTypes, type Sequelize } from "sequelize";
import { createOneTimeSailingAlertRule } from "shared/lib/alertSubscriptions";
import supertest from "supertest";
import {
  afterAll,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi
} from "vitest";

import {
  NOTIFICATION_CAPABILITY_HEADER,
  NOTIFICATION_MAX_BODY_BYTES,
  NOTIFICATION_PATHS
} from "../../shared/contracts/notifications";
import { validateNotificationFixtureUrl } from "./notification-fixture-database";

const fixtureUrl = process.env.NOTIFICATION_API_FIXTURE_URL;
const require = createRequire(import.meta.url);
const migration = require("../../server/migrations/20261228000100-create-notification-devices-and-trips.js");
const fenceMigration = require("../../server/migrations/20261228000300-fence-notification-admission.js");
const quarantineMigration = require("../../server/migrations/20261228000400-quarantine-rejected-notification-targets.js");
const provider = vi.hoisted(() => ({
  sendNotificationRegistrationProof: vi.fn()
}));

vi.mock("~/lib/push", async (importOriginal) => ({
  ...(await importOriginal<typeof import("~/lib/push")>()),
  ...provider
}));
const physical = vi.hoisted(() => ({
  fetch: vi.fn<typeof globalThis.fetch>(),
  paused: vi.fn()
}));
vi.mock("../../server/lib/firebaseTransport", async () => {
  const { openFixtureFirebaseRequest } =
    await import("./notification-firebase-transport-fixture");
  return {
    openFirebaseRequest: (endpoint: URL, authorization: string) =>
      openFixtureFirebaseRequest(physical.fetch, endpoint, authorization)
  };
});
vi.mock("~/services/notifications/providerAuthorization", () => ({
  getNotificationAuthorization: vi.fn().mockResolvedValue("synthetic-access")
}));
vi.mock("~/lib/admin/notificationPolicy", () => ({
  getNotificationPolicy: physical.paused
}));
vi.mock("~/lib/admin/notificationStatus", () => ({
  notificationQueued: vi.fn().mockResolvedValue(undefined),
  notificationDequeued: vi.fn().mockResolvedValue(undefined),
  notificationFinished: vi.fn().mockResolvedValue(undefined)
}));
vi.mock("~/lib/auth0Admin", () => ({
  getAuth0UserEmail: vi.fn().mockResolvedValue("rider@notification.fixture"),
  revokeAuth0UserCredentials: vi.fn().mockResolvedValue({ status: "complete" })
}));

// substitute only the external jwt verification step
vi.mock("express-oauth2-jwt-bearer", () => ({
  auth: () => (request: Request, response: Response, next: NextFunction) => {
    const match = /^Bearer (alice|bob):(\d+)$/u.exec(
      request.get("Authorization") ?? ""
    );
    // simulate an invalid or missing auth0 token
    if (!match) {
      response.status(401).send({ error: "unauthorized" });
      return;
    }
    Object.assign(request, {
      auth: { payload: { iat: Number(match[2]), sub: `auth0|${match[1]}` } }
    });
    next();
  }
}));

// generate a unique synthetic device capability or setup nonce
const capability = () => randomBytes(32).toString("base64url");

// issue a fixture authentication time newer than the current watermark
const auth = (subject: "alice" | "bob" = "alice") =>
  `Bearer ${subject}:${Math.floor(Date.now() / 1000) + 1}`;

// run this suite only against an explicitly marked disposable database
describe.skipIf(!fixtureUrl)("notification device API on PostgreSQL", () => {
  let db: Sequelize | undefined;
  let models: typeof import("../../server/models/Notifications");
  let installations: typeof import("../../server/services/notifications/installations");
  let app: express.Express;

  // build the prior schema then run the exact notification migration
  beforeAll(async () => {
    vi.stubEnv("DATABASE_URL", await validateNotificationFixtureUrl(fixtureUrl!));
    vi.stubEnv("AUTH0_DOMAIN", "auth.fixture.example");
    vi.stubEnv("AUTH0_CLIENT_AUDIENCE", "notification-fixture");
    vi.stubEnv("AUTH0_SERVER_SECRET", "notification-fixture-only-secret");
    vi.stubEnv("FIREBASE_PROJECT_ID", "notification-fixture");
    const database = await import("../../server/lib/db");
    db = database.db;
    await database.dbInit;
    const { UserSettings } = await import("../../server/models/UserSettings");
    const { AdminSessionRevocation } =
      await import("../../server/models/AdminSessionRevocation");
    const { ProviderActionWindow } =
      await import("../../server/models/ProviderActionWindow");
    const { NotificationControl } =
      await import("../../server/models/NotificationControl");
    const { LeaderboardCheckin } = await import("~/models/LeaderboardCheckin");
    const { LeaderboardProfile } = await import("~/models/LeaderboardProfile");
    const { LeaderboardTerminalPresence } =
      await import("~/models/LeaderboardTerminalPresence");
    await UserSettings.sync();
    await AdminSessionRevocation.sync();
    await ProviderActionWindow.sync();
    await NotificationControl.sync();
    await LeaderboardCheckin.sync();
    await LeaderboardProfile.sync();
    await LeaderboardTerminalPresence.sync();
    await db.query(
      `ALTER TABLE "ProviderActionWindows" ADD CONSTRAINT provider_action_count CHECK ("count" BETWEEN 0 AND 20)`
    );
    await migration.up(db.getQueryInterface());
    await fenceMigration.up(db.getQueryInterface());
    await quarantineMigration.up(db.getQueryInterface());
    models = await import("../../server/models/Notifications");
    installations =
      await import("../../server/services/notifications/installations");
    const { notificationsRouter } =
      await import("../../server/controllers/api/notifications");
    const { apiErrorHandler, denyUntrustedNotificationOrigin } =
      await import("../../server/lib/httpApiPolicy");
    app = express();
    app.use(
      "/api/notifications",
      express.json({ limit: NOTIFICATION_MAX_BODY_BYTES }),
      denyUntrustedNotificationOrigin,
      notificationsRouter
    );
    app.use(apiErrorHandler);
  });

  // preserve only this suite's provider and database resources
  afterAll(async () => {
    await db?.close();
    vi.unstubAllEnvs();
  });

  // isolate test subjects and rate windows between cases
  beforeEach(async () => {
    const { resetSailingLifecycleNotificationState } =
      await import("~/lib/sailingLifecycleNotifications");
    resetSailingLifecycleNotificationState();
    await db!.query(
      `TRUNCATE "UserSettings", "NotificationTripSourceEvidence", "NotificationDuePhases", "NotificationInstallations", "NotificationRegistrationChallenges", "ProviderActionWindows", "AdminSessionRevocations", "NotificationControls" CASCADE`
    );
    physical.fetch
      .mockReset()
      .mockImplementation(async () => new Response(null, { status: 200 }));
    physical.paused.mockReset().mockResolvedValue({ paused: false });
    provider.sendNotificationRegistrationProof
      .mockReset()
      .mockResolvedValue({ providerSubmission: "accepted" });
  });

  // create one challenge and acknowledge its delivered nonce
  const register = async (token: string, deviceCapability = capability()) => {
    const attemptId = randomUUID();
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send({ attemptId, platform: "web", target: token })
      .expect(202);
    const { nonce } =
      provider.sendNotificationRegistrationProof.mock.calls.at(-1)![0];
    const confirmed = await supertest(app)
      .post(NOTIFICATION_PATHS.confirm)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send({ attemptId, nonce })
      .expect(200);
    return { attemptId, deviceCapability, ready: confirmed.body };
  };

  // verify the handshake when the receiving device wins the response race
  it("confirms a delivered nonce once and returns ready if receipt beats the start response", async () => {
    const deviceCapability = capability();
    const attemptId = randomUUID();
    await supertest(app)
      .get(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .expect("Cache-Control", "no-store")
      .expect(200, { status: "unregistered" });
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send({
        attemptId,
        platform: "android",
        target: "synthetic",
        title: "unsolicited"
      })
      .expect(400);
    expect(provider.sendNotificationRegistrationProof).not.toHaveBeenCalled();

    provider.sendNotificationRegistrationProof.mockImplementationOnce(
      async ({ nonce, target }) => {
        const row =
          await models.NotificationRegistrationChallenge.findByPk(attemptId);
        expect(row?.nonceDigest).toBe(installations.notificationDigest(nonce));
        expect(row?.nonceDigest).not.toBe(nonce);
        expect(target).toBe("synthetic");
        // require both the initiating installation and the delivered nonce
        await supertest(app)
          .post(NOTIFICATION_PATHS.confirm)
          .set(NOTIFICATION_CAPABILITY_HEADER, capability())
          .send({ attemptId, nonce })
          .expect(404);
        await supertest(app)
          .post(NOTIFICATION_PATHS.confirm)
          .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
          .send({ attemptId, nonce: capability() })
          .expect(404);
        const confirmations = await Promise.all(
          [0, 1].map(() =>
            supertest(app)
              .post(NOTIFICATION_PATHS.confirm)
              .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
              .send({ attemptId, nonce })
          )
        );
        expect(confirmations.map(({ status }) => status).sort()).toEqual([
          200, 404
        ]);
        return { providerSubmission: "not-submitted", reason: "unavailable" };
      }
    );
    const started = await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send({ attemptId, platform: "android", target: "synthetic" })
      .expect(200);
    expect(started.body).toEqual({
      accountBound: false,
      bindingRevision: 1,
      expiresAtMs: expect.any(Number),
      installationId: expect.any(String),
      status: "ready",
      tokenRevision: 1
    });
    expect(await models.NotificationInstallation.count()).toBe(1);
  });

  // verify cooldown, rate windows and origin enforcement at the actual endpoint
  it("limits new proofs and never resubmits the same challenge", async () => {
    const deviceCapability = capability();
    const input = {
      attemptId: randomUUID(),
      platform: "web",
      target: "synthetic-first"
    };
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set("Origin", "https://untrusted.example")
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send(input)
      .expect(403);
    expect(provider.sendNotificationRegistrationProof).not.toHaveBeenCalled();

    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send(input)
      .expect(202, { attemptId: input.attemptId, status: "pending" });
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send(input)
      .expect(202);
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, capability())
      .send({ ...input, attemptId: randomUUID() })
      .expect(429);
    expect(provider.sendNotificationRegistrationProof).toHaveBeenCalledTimes(1);

    // spend the remaining address quota with distinct targets
    for (let index = 0; index < 5; index += 1) {
      await supertest(app)
        .post(NOTIFICATION_PATHS.registrationChallenge)
        .set(NOTIFICATION_CAPABILITY_HEADER, capability())
        .send({
          ...input,
          attemptId: randomUUID(),
          target: `synthetic-permit-${index}`
        })
        .expect(index < 4 ? 202 : 429);
    }
    expect(provider.sendNotificationRegistrationProof).toHaveBeenCalledTimes(5);
  });

  // verify an unknown transport result leaves only pending readiness
  it("retains a usable pending challenge when provider acceptance is unknown", async () => {
    const deviceCapability = capability();
    const attemptId = randomUUID();
    provider.sendNotificationRegistrationProof.mockResolvedValueOnce({
      providerSubmission: "unknown",
      reason: "unavailable"
    });
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send({ attemptId, platform: "web", target: "synthetic-unknown" })
      .expect(202);
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send({ attemptId, platform: "web", target: "synthetic-unknown" })
      .expect(202);
    expect(provider.sendNotificationRegistrationProof).toHaveBeenCalledOnce();
    await supertest(app)
      .get(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .expect(200, { status: "unregistered" });
    const { nonce } =
      provider.sendNotificationRegistrationProof.mock.calls[0][0];
    await supertest(app)
      .post(NOTIFICATION_PATHS.confirm)
      .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
      .send({ attemptId, nonce })
      .expect(200);
  });

  // retain the cooldown while allowing a new proof once it expires
  it.each(["paused", "unavailable"] as const)(
    "reports definitive %s proof failure on replay and retries after cooldown",
    async (reason) => {
      const deviceCapability = capability();
      const candidate = {
        attemptId: randomUUID(),
        platform: "web",
        target: "unsent-proof"
      };
      // post the exact candidate against the same device capability
      const start = (attemptId: string) =>
        supertest(app)
          .post(NOTIFICATION_PATHS.registrationChallenge)
          .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
          .send({ ...candidate, attemptId });
      provider.sendNotificationRegistrationProof.mockResolvedValueOnce({
        providerSubmission: "not-submitted",
        reason
      });
      const first = await start(candidate.attemptId).expect(503);
      const challenge = await models.NotificationRegistrationChallenge.findByPk(
        candidate.attemptId
      );
      expect(first.body).toEqual({
        error: reason,
        proofDisposition: "not-submitted",
        retryAtMs: challenge?.expiresAt.getTime()
      });
      expect(challenge?.failure).toBe(reason);
      await start(candidate.attemptId).expect(503, first.body);
      await start(randomUUID()).expect(429);
      const { nonce } =
        provider.sendNotificationRegistrationProof.mock.calls[0][0];
      await supertest(app)
        .post(NOTIFICATION_PATHS.confirm)
        .set(NOTIFICATION_CAPABILITY_HEADER, deviceCapability)
        .send({ attemptId: candidate.attemptId, nonce })
        .expect(404);
      expect(provider.sendNotificationRegistrationProof).toHaveBeenCalledOnce();
      const now = Date.now();
      await models.NotificationRegistrationChallenge.update(
        {
          createdAt: new Date(now - 130_000),
          expiresAt: new Date(now - 10_000)
        },
        { where: { id: candidate.attemptId } }
      );
      await start(randomUUID()).expect(202);
      expect(provider.sendNotificationRegistrationProof).toHaveBeenCalledTimes(
        2
      );
      const [permits] = await db!.query<{ total: number }>(
        `SELECT sum(count)::int AS total FROM "ProviderActionWindows" WHERE "principalKind" = 'account'`,
        { type: QueryTypes.SELECT }
      );
      expect(permits.total).toBe(2);
    }
  );

  // reject old generation mutations even when every revision repeats
  it("fences stale requests and proof replay after same-capability replacement", async () => {
    const old = await register("recreated-target");
    const oldChallenge =
      await models.NotificationRegistrationChallenge.findByPk(old.attemptId);
    const now = Date.now();
    await models.NotificationRegistrationChallenge.update(
      {
        createdAt: new Date(now - 130_000),
        consumedAt: new Date(now - 20_000),
        expiresAt: new Date(now - 10_000)
      },
      { where: { id: old.attemptId } }
    );
    await models.NotificationInstallation.update(
      {
        lastSeenAt: new Date(now - 20_000),
        expiresAt: new Date(now - 10_000)
      },
      { where: { id: old.ready.installationId } }
    );

    const current = await register("recreated-target", old.deviceCapability);
    expect(current.ready).toMatchObject({
      tokenRevision: 1,
      bindingRevision: 1
    });
    expect(current.ready.installationId).not.toBe(old.ready.installationId);
    const api = supertest(app);
    const expectedInstallationId = old.ready.installationId;
    const token = { expectedInstallationId, expectedTokenRevision: 1 };
    const binding = { expectedInstallationId, expectedBindingRevision: 1 };
    const expected = { error: "conflict" };
    await api
      .put(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .send({ ...token, target: "recreated-target" })
      .expect(409, expected);
    await api
      .delete(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .send(token)
      .expect(409, expected);
    await api
      .put(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .set("Authorization", auth())
      .send(binding)
      .expect(409, expected);
    await api
      .delete(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .send(binding)
      .expect(409, expected);
    await api
      .put(NOTIFICATION_PATHS.currentTrip)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .send({
        expectedInstallationId,
        departedAt: 1,
        departureTerminalId: "14",
        arrivalTerminalId: "5",
        vesselId: "7"
      })
      .expect(409, expected);

    // age the replacement cooldown to exercise rotation generation validation
    await models.NotificationRegistrationChallenge.update(
      {
        createdAt: new Date(now - 130_000),
        consumedAt: new Date(now - 20_000),
        expiresAt: new Date(now - 10_000)
      },
      { where: { id: current.attemptId } }
    );
    await api
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .send({
        ...token,
        attemptId: randomUUID(),
        platform: "web",
        target: "stale-rotation-destination"
      })
      .expect(409, expected);
    expect(provider.sendNotificationRegistrationProof).toHaveBeenCalledTimes(2);

    // restore an unexpired confirmed receipt for the old generation
    await models.NotificationRegistrationChallenge.create({
      ...oldChallenge!.get({ plain: true }),
      createdAt: new Date(now - 10_000),
      consumedAt: new Date(now - 1000),
      expiresAt: new Date(now + 30_000)
    });
    await api
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .send({
        attemptId: old.attemptId,
        platform: "web",
        target: "recreated-target"
      })
      .expect(409, expected);
    await api
      .get(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, old.deviceCapability)
      .expect(200, current.ready);
  });

  // commit a fence even if the old account attachment has not arrived yet
  it("fences a delayed first bind without detaching a newer account", async () => {
    const device = await register("pending-alice-bind");
    const api = supertest(app);
    const old = {
      expectedInstallationId: device.ready.installationId,
      expectedBindingRevision: 1
    };
    await api
      .delete(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send(old)
      .expect(204);
    await api
      .delete(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send(old)
      .expect(204);
    await api
      .put(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .set("Authorization", auth())
      .send(old)
      .expect(409);
    await api
      .put(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .set("Authorization", auth("bob"))
      .send({ ...old, expectedBindingRevision: 2 })
      .expect(200);
    await api
      .delete(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send(old)
      .expect(409);
    expect(
      await models.NotificationInstallation.findByPk(
        device.ready.installationId
      )
    ).toMatchObject({ bindingRevision: 3, subject: "auth0|bob" });
  });

  // rotate only a proved destination and guard stale revocation
  it("rejects an unproved refresh target and rotates the existing installation once", async () => {
    const device = await register("synthetic-original-token");
    const originalAttemptId =
      provider.sendNotificationRegistrationProof.mock.calls[0][0].attemptId;
    const now = Date.now();
    await models.NotificationRegistrationChallenge.update(
      {
        consumedAt: new Date(now - 120_000),
        createdAt: new Date(now - 180_000),
        expiresAt: new Date(now - 60_000)
      },
      { where: { id: originalAttemptId } }
    );

    const target = "synthetic-replacement-token";
    await supertest(app)
      .put(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send({
        expectedInstallationId: device.ready.installationId,
        expectedTokenRevision: 1,
        target
      })
      .expect(409);
    const attemptId = randomUUID();
    await supertest(app)
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send({
        attemptId,
        expectedInstallationId: device.ready.installationId,
        expectedTokenRevision: 1,
        platform: "web",
        target
      })
      .expect(202);
    const { nonce } =
      provider.sendNotificationRegistrationProof.mock.calls[1][0];
    const rotated = await supertest(app)
      .post(NOTIFICATION_PATHS.confirm)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send({ attemptId, nonce })
      .expect(200);
    expect(rotated.body).toMatchObject({
      installationId: device.ready.installationId,
      tokenRevision: 2
    });
    expect(rotated.body).not.toHaveProperty("target");
    await supertest(app)
      .delete(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send({
        expectedInstallationId: device.ready.installationId,
        expectedTokenRevision: 1
      })
      .expect(409);
    expect(
      (
        await models.NotificationInstallation.findByPk(
          device.ready.installationId
        )
      )?.target
    ).toBe(target);
  });

  // prove the binding revision and authorization watermark guard detach and rebind
  it("detaches aged account registrations, rejects stale binds and preserves other accounts", async () => {
    const first = await register("synthetic-alice");
    const second = await register("synthetic-bob");
    await supertest(app)
      .put(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, first.deviceCapability)
      .send({
        expectedInstallationId: first.ready.installationId,
        expectedBindingRevision: 1
      })
      .expect(401);
    await supertest(app)
      .put(NOTIFICATION_PATHS.account)
      .set("Authorization", auth())
      .set(NOTIFICATION_CAPABILITY_HEADER, first.deviceCapability)
      .send({
        expectedInstallationId: first.ready.installationId,
        expectedBindingRevision: 1
      })
      .expect(200)
      .expect(({ body }) =>
        expect(body).toMatchObject({ accountBound: true, bindingRevision: 2 })
      );
    await supertest(app)
      .put(NOTIFICATION_PATHS.account)
      .set("Authorization", auth("bob"))
      .set(NOTIFICATION_CAPABILITY_HEADER, second.deviceCapability)
      .send({
        expectedInstallationId: second.ready.installationId,
        expectedBindingRevision: 1
      })
      .expect(200);
    await supertest(app)
      .put(NOTIFICATION_PATHS.account)
      .set("Authorization", auth("bob"))
      .set(NOTIFICATION_CAPABILITY_HEADER, first.deviceCapability)
      .send({
        expectedInstallationId: first.ready.installationId,
        expectedBindingRevision: 2
      })
      .expect(409);

    const oldSeen = new Date(Date.now() - 2 * 24 * 60 * 60 * 1000);
    await models.NotificationInstallation.update(
      {
        lastSeenAt: oldSeen,
        expiresAt: new Date(oldSeen.getTime() + 20 * 24 * 60 * 60 * 1000)
      },
      { where: { id: first.ready.installationId } }
    );
    const { forceSignOutFerryUser } =
      await import("../../server/lib/admin/users");
    await forceSignOutFerryUser("auth0|alice");
    const detached = await models.NotificationInstallation.findByPk(
      first.ready.installationId
    );
    expect(detached?.subject).toBeNull();
    expect(detached?.bindingRevision).toBe(3);
    expect(detached?.expiresAt).toEqual(
      new Date(oldSeen.getTime() + 24 * 60 * 60 * 1000)
    );
    expect(
      (
        await models.NotificationInstallation.findByPk(
          second.ready.installationId
        )
      )?.subject
    ).toBe("auth0|bob");
    await expect(
      installations.bindNotificationInstallation(
        installations.notificationDigest(first.deviceCapability),
        {
          expectedInstallationId: first.ready.installationId,
          expectedBindingRevision: 3
        },
        "auth0|alice",
        1
      )
    ).rejects.toMatchObject({ error: "unauthorized" });

    // reject stale detach and report success only after the correct revision commits
    await supertest(app)
      .delete(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, second.deviceCapability)
      .send({
        expectedInstallationId: second.ready.installationId,
        expectedBindingRevision: 1
      })
      .expect(409);
    await supertest(app)
      .delete(NOTIFICATION_PATHS.account)
      .set(NOTIFICATION_CAPABILITY_HEADER, second.deviceCapability)
      .send({
        expectedInstallationId: second.ready.installationId,
        expectedBindingRevision: 2
      })
      .expect(204);
    expect(
      (
        await models.NotificationInstallation.findByPk(
          second.ready.installationId
        )
      )?.subject
    ).toBeNull();
  });

  // verify trip enrolment depends on live public evidence and the local capability
  it("enrolls one anonymous device from a fresh crossing and stops only its exact trip", async () => {
    const first = await register("synthetic-detector");
    const second = await register("synthetic-other-device");
    const { Schedule } = await import("../../server/models/Schedule");
    const { Vessel } = await import("../../server/models/Vessel");
    const { toWsfDate } = await import("../../server/lib/wsf/date");
    const nowMs = Date.now();
    const departedAt = Math.floor(nowMs / 1000) - 90;
    const scheduledDepartureTime = departedAt - 30;
    const vesselId = "7";
    const departureTerminalId = "2";
    const arrivalTerminalId = "3";
    const currentVessel = new Vessel({
      arrivingTerminalId: Number(arrivalTerminalId),
      departedTime: departedAt,
      departingTerminalId: Number(departureTerminalId),
      id: vesselId,
      inService: true,
      isAtDock: false,
      scheduledDepartureTime,
      statusDepartedAtSeconds: departedAt,
      statusInService: true,
      statusSourceObservedAtMs: nowMs - 200_000,
      statusUpdatedAt: nowMs - 1000
    });
    const serviceDate = toWsfDate(scheduledDepartureTime);
    const slot = {
      mateId: arrivalTerminalId,
      time: scheduledDepartureTime,
      vessel: currentVessel
    };
    const schedule = new Schedule({
      date: serviceDate,
      key: Schedule.generateKey(
        departureTerminalId,
        arrivalTerminalId,
        serviceDate
      ),
      mateId: arrivalTerminalId,
      slots: [slot],
      terminalId: departureTerminalId
    });
    currentVessel.save();
    schedule.save();
    const hint = {
      expectedInstallationId: first.ready.installationId,
      arrivalTerminalId,
      departedAt,
      departureTerminalId,
      vesselId
    };
    // expose the one enrollment request used in this scenario
    const enroll = (input: Record<string, unknown>) =>
      supertest(app)
        .put(NOTIFICATION_PATHS.currentTrip)
        .set(NOTIFICATION_CAPABILITY_HEADER, first.deviceCapability)
        .send(input);
    await enroll(hint).expect(409, { error: "trip_unavailable" });
    currentVessel.update({
      statusDepartedAtSeconds: departedAt + 0.25,
      statusSourceObservedAtMs: nowMs - 3000
    });
    await enroll({ ...hint, latitude: 47 }).expect(400);
    schedule.update({ slots: [slot, slot] });
    await enroll(hint).expect(409, { error: "trip_unavailable" });
    schedule.update({ slots: [slot] });
    const accepted = await enroll(hint).expect(200);
    currentVessel.update({ statusDepartedAtSeconds: departedAt * 1000 + 250 });
    await enroll(hint).expect(200, accepted.body);
    expect(accepted.body).toEqual({
      expiresAtMs: departedAt * 1000 + 4 * 60 * 60 * 1000,
      status: "active",
      tripId: expect.any(String)
    });
    const stored = await models.NotificationCurrentTrip.findByPk(
      accepted.body.tripId
    );
    expect(stored?.installationId).toBe(first.ready.installationId);
    expect(stored?.crossingKey).toBe(
      `${serviceDate}:${departureTerminalId}:${arrivalTerminalId}:${scheduledDepartureTime}`
    );
    expect(await models.NotificationCurrentTrip.count()).toBe(1);

    // quarantine prevents renewal while preserving capability to stop the enrolled trip
    await models.NotificationInstallation.update(
      { targetRejectedAt: new Date() },
      { where: { id: first.ready.installationId } }
    );
    await enroll(hint).expect(404, { error: "not_found" });
    const unready = await supertest(app)
      .get(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, first.deviceCapability)
      .expect(200);
    expect(unready.body).toMatchObject({
      installationId: first.ready.installationId,
      status: "target-rejected",
      tokenRevision: 1
    });
    await supertest(app)
      .delete(NOTIFICATION_PATHS.currentTrip)
      .set(NOTIFICATION_CAPABILITY_HEADER, second.deviceCapability)
      .send({ tripId: accepted.body.tripId })
      .expect(204);
    expect(await models.NotificationCurrentTrip.count()).toBe(1);
    await supertest(app)
      .delete(NOTIFICATION_PATHS.currentTrip)
      .set(NOTIFICATION_CAPABILITY_HEADER, first.deviceCapability)
      .send({ tripId: accepted.body.tripId })
      .expect(204);
    expect(await models.NotificationCurrentTrip.count()).toBe(0);
  });

  // create a previously verified fixture device without opening a provider connection
  const verifiedDevice = async (
    target: string,
    subject: string | null = null
  ) => {
    const now = new Date();
    return models.NotificationInstallation.create({
      id: randomUUID(),
      capabilityDigest: installations.notificationDigest(capability()),
      platform: "web",
      providerProject: "notification-fixture",
      targetKind: "fcm-token",
      target,
      subject,
      lastSeenAt: now,
      expiresAt: new Date(now.getTime() + 60_000)
    });
  };

  // owner support projects current device readiness without revealing destinations
  it("reports only ready account installations in the configured project", async () => {
    const { forceSignOutFerryUser, lookupFerryUserSupportProfile } =
      await import("~/lib/admin/users");
    const subject = "auth0|support-ready";
    await createFollower(subject, new Date());
    // read only the selected account's boolean through the production support service
    const support = () => lookupFerryUserSupportProfile({ subject });
    expect((await support())?.settings?.hasPushToken).toBe(false);
    const expired = await verifiedDevice("fixture-expired-device", subject);
    const otherProject = await verifiedDevice("fixture-other-project", subject);
    const rejected = await verifiedDevice("fixture-rejected-device", subject);
    await expired.update({
      lastSeenAt: new Date(Date.now() - 60_000),
      expiresAt: new Date(Date.now() - 30_000)
    });
    await otherProject.update({ providerProject: "other-fixture" });
    await rejected.update({ targetRejectedAt: new Date() });
    expect((await support())?.settings?.hasPushToken).toBe(false);
    const ready = await verifiedDevice("fixture-ready-private-destination", subject);
    const profile = await support();
    expect(profile?.settings?.hasPushToken).toBe(true);
    expect(JSON.stringify(profile)).not.toContain("fixture-ready-private-destination");
    // force sign-out advances the binding before the owner reads readiness again
    await forceSignOutFerryUser(subject);
    expect(await ready.reload()).toMatchObject({
      subject: null,
      bindingRevision: 2
    });
    expect((await support())?.settings?.hasPushToken).toBe(false);
  });

  // prepare a dated crossing with a stable original deadline
  const publicPhase = async (
    phase: "prepare-disembark" | "arrived",
    now = Date.now()
  ) => {
    const scheduled = Math.floor((now - 240_000) / 60_000) * 60_000;
    const { toWsfDate } = await import("~/lib/wsf/date");
    const serviceDate = toWsfDate(scheduled / 1000);
    return {
      crossingKey: `${serviceDate}:14:5:${scheduled / 1000}`,
      phase,
      serviceDate,
      scheduledDepartureAt: new Date(scheduled),
      departedAt: new Date(scheduled),
      departureTerminalId: "14",
      arrivalTerminalId: "5",
      vesselId: "7",
      automaticEligible: true,
      explicitEligible: true,
      observedAt: new Date(now - 1000),
      sourceObservedAt: new Date(now - 2000),
      estimatedArrivalAt: new Date(now + 60_000),
      expiresAt: new Date(now + 120_000)
    };
  };

  // set an exact follow alongside a conflicting legacy scalar
  const createFollower = async (subject: string, scheduled: Date) => {
    const { UserSettings } = await import("~/models/UserSettings");
    return UserSettings.create({
      subject,
      favoriteRouteIds: [],
      appMetadata: {
        fcmToken: "legacy-should-never-send",
        alertRules: [
          createOneTimeSailingAlertRule({
            id: "fixture-follow",
            routeKey: "14:5",
            sailingTime: DateTime.fromJSDate(scheduled),
            terminalIds: ["14"]
          })
        ]
      }
    });
  };

  // reserve a replacement and retain its fixture receipt until confirmation
  const startFixtureRotation = async (
    device: Awaited<ReturnType<typeof register>>,
    target: string
  ) => {
    const now = Date.now();
    await models.NotificationRegistrationChallenge.update(
      {
        consumedAt: new Date(now - 120_000),
        createdAt: new Date(now - 180_000),
        expiresAt: new Date(now - 60_000)
      },
      { where: { id: device.attemptId } }
    );
    const attemptId = randomUUID();
    const api = supertest(app);
    await api
      .post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
      .send({
        attemptId,
        expectedInstallationId: device.ready.installationId,
        expectedTokenRevision: 1,
        platform: "web",
        target
      })
      .expect(202);
    const { nonce } =
      provider.sendNotificationRegistrationProof.mock.calls.at(-1)![0];
    return {
      attemptId,
      // confirm the replacement using the independently delivered nonce
      confirm: () =>
        api
          .post(NOTIFICATION_PATHS.confirm)
          .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
          .send({ attemptId, nonce })
          .expect(200)
          .expect(({ body }) =>
            expect(body).toMatchObject({
              installationId: device.ready.installationId,
              status: "ready",
              tokenRevision: 2
            })
          )
    };
  };

  // complete an ordinary rotation through the real registration endpoints
  const rotateFixtureDevice = async (
    device: Awaited<ReturnType<typeof register>>,
    target: string
  ) => {
    const rotation = await startFixtureRotation(device, target);
    await rotation.confirm();
  };

  // preserve independently valid origins through destination confirmation
  it.each([
    "automatic arrival",
    "exact follow",
    "claimed",
    "admitted",
    "admitted after owner loss"
  ] as const)(
    "delivers an eligible %s on the same installation after proof rotation",
    async (scope) => {
      const automatic = scope !== "exact follow";
      const phase = await publicPhase(
        automatic ? "arrived" : "prepare-disembark"
      );
      const device = await register("before-proof-rotation");
      const installationId = device.ready.installationId;
      const { expandNotificationPhases } =
        await import("~/services/notifications/expansion");
      const { sendStagedNotificationIntent } = await import("~/lib/push");
      const Intent = models.NotificationDeliveryIntent;
      // test automatic eligibility without a fallback follow origin
      if (automatic) {
        await models.NotificationCurrentTrip.create({
          ...phase,
          installationId,
          lastUnderwaySourceAt: new Date(Date.now() - 30_000)
        });
      } else {
        await createFollower("auth0|alice", phase.scheduledDepartureAt);
        await supertest(app)
          .put(NOTIFICATION_PATHS.account)
          .set("Authorization", auth())
          .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
          .send({
            expectedInstallationId: installationId,
            expectedBindingRevision: 1
          })
          .expect(200);
      }
      await stage(phase);
      await expandNotificationPhases(() => true);
      const intent = (await Intent.findOne())!;
      expect(Boolean(intent.tripId)).toBe(automatic);
      // verify arrival-only custody is already established
      if (automatic) {
        expect(
          (await models.NotificationCurrentTrip.findByPk(intent.tripId))?.state
        ).toBe("arrived");
      }
      const retryAt = intent.retryAt;
      const ownerLeaves = scope === "admitted after owner loss";
      const marker = ownerLeaves ? "admitted" : scope;
      // rotate after the running sender commits its marker and releases custody
      if (marker === "claimed" || marker === "admitted") {
        let owned = true;
        const original = Intent.prototype.update;
        const update = vi
          .spyOn(Intent.prototype, "update")
          .mockImplementation(function (this: typeof intent, values, options) {
            // intercept exactly the sender's chosen transaction boundary
            if (values.state === marker) {
              options?.transaction?.afterCommit(async () => {
                expect(await intent.reload()).toMatchObject({
                  state: marker,
                  attemptCount: marker === "claimed" ? 0 : 1
                });
                const { claimId, admittedAt } = intent;
                await rotateFixtureDevice(device, "after-proof-rotation");
                expect(await intent.reload()).toMatchObject({
                  state: marker,
                  claimId,
                  admittedAt,
                  expectedTokenRevision: marker === "claimed" ? 2 : 1
                });
                owned = !ownerLeaves;
              });
            }
            return original.call(this, values, options);
          });
        try {
          await sendStagedNotificationIntent(intent.id, () => owned);
        } finally {
          update.mockRestore();
        }
        // a stopped pretransport owner leaves the new revision eligible
        if (ownerLeaves) {
          expect(physical.fetch).not.toHaveBeenCalled();
          expect(await intent.reload()).toMatchObject({
            state: "pending",
            attemptCount: 0,
            expectedTokenRevision: 2
          });
          await sendStagedNotificationIntent(intent.id, () => true);
        }
      } else {
        await rotateFixtureDevice(device, "after-proof-rotation");
        expect(await intent.reload()).toMatchObject({
          state: "pending",
          expectedTokenRevision: 2,
          retryAt
        });
        await sendStagedNotificationIntent(intent.id, () => true);
      }
      expect(await intent.reload()).toMatchObject({
        state: "accepted",
        attemptCount: 1,
        expiresAt: phase.expiresAt
      });
      expect(physical.fetch).toHaveBeenCalledOnce();
      expect(
        JSON.parse(String(physical.fetch.mock.calls[0][1]?.body)).message.token
      ).toBe("after-proof-rotation");
    }
  );

  // prove final or crash-ambiguous claims stay closed after a real rotation
  it("does not carry accepted, unknown or dormant admitted attempts to the verified target", async () => {
    const device = await register("closed-before-proof-rotation");
    const installationId = device.ready.installationId;
    const { expandNotificationPhases } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    const { sweepNotificationDeliveries } =
      await import("~/services/notifications/runner");
    const intents: InstanceType<typeof models.NotificationDeliveryIntent>[] =
      [];
    // create two real receipt dispositions and one persisted crash marker
    for (const outcome of ["accepted", "unknown", "admitted"] as const) {
      const phase = await publicPhase("arrived");
      phase.crossingKey += `:${outcome}`;
      await models.NotificationCurrentTrip.create({
        ...phase,
        installationId,
        lastUnderwaySourceAt: new Date(Date.now() - 30_000)
      });
      await stage(phase);
      await expandNotificationPhases(() => true);
      const intent = (await models.NotificationDeliveryIntent.findOne({
        where: { crossingKey: phase.crossingKey }
      }))!;
      // model a process that died after admission without reporting its disposition
      if (outcome === "admitted") {
        await intent.update({
          state: "admitted",
          admittedAt: new Date(Date.now() - 15_000),
          attemptCount: 1
        });
      } else {
        // a failed transport can be ambiguous after provider admission
        if (outcome === "unknown") {
          physical.fetch.mockRejectedValueOnce(
            new Error("fixture disconnected after admission")
          );
        }
        await sendStagedNotificationIntent(intent.id, () => true);
      }
      expect(await intent.reload()).toMatchObject({
        state: outcome,
        expectedTokenRevision: 1,
        attemptCount: 1
      });
      intents.push(intent);
    }
    // a quarantined device still holds fresh public phase work until its original deadline
    await models.NotificationInstallation.update(
      { targetRejectedAt: new Date() },
      { where: { id: installationId } }
    );
    const observation = await publicPhase("arrived");
    const live = {
      ...observation,
      crossingKey: `${observation.crossingKey}:live-rotation`
    };
    await models.NotificationCurrentTrip.create({
      ...live,
      installationId,
      lastUnderwaySourceAt: new Date(Date.now() - 30_000)
    });
    await stage(live);
    await expandNotificationPhases(() => true);
    const pending = (await models.NotificationDeliveryIntent.findOne({
      where: { crossingKey: live.crossingKey }
    }))!;
    await sendStagedNotificationIntent(pending.id, () => true);
    expect(await pending.reload()).toMatchObject({
      state: "pending",
      attemptCount: 0
    });
    expect(physical.fetch).toHaveBeenCalledTimes(2);
    await rotateFixtureDevice(device, "closed-after-proof-rotation");
    expect(await intents[2].reload()).toMatchObject({
      state: "admitted",
      expectedTokenRevision: 1
    });
    await sweepNotificationDeliveries();
    await expandNotificationPhases(() => true);
    for (const [index, intent] of intents.entries()) {
      await sendStagedNotificationIntent(intent.id, () => true);
      expect(await intent.reload()).toMatchObject({
        state: index === 0 ? "accepted" : "unknown",
        expectedTokenRevision: 1,
        attemptCount: 1
      });
    }
    await sendStagedNotificationIntent(pending.id, () => true);
    expect(await pending.reload()).toMatchObject({
      state: "accepted",
      attemptCount: 1,
      expectedTokenRevision: 2,
      expiresAt: live.expiresAt
    });
    expect(physical.fetch).toHaveBeenCalledTimes(3);
    expect(
      physical.fetch.mock.calls.map(
        ([, options]) => JSON.parse(String(options?.body)).message.token
      )
    ).toEqual([
      "closed-before-proof-rotation",
      "closed-before-proof-rotation",
      "closed-after-proof-rotation"
    ]);
  });

  // retain other live work until a proved replacement settles after rejection
  it.each(["account", "phase"] as const)(
    "quarantines a permanent %s rejection and delivers only live work after rotation",
    async (origin) => {
      const device = await register("rejected-fixture-target");
      const { installationId } = device.ready;
      const {
        NotificationInstallation,
        NotificationCurrentTrip,
        NotificationDeliveryIntent
      } = models;
      const { expandNotificationPhases } =
        await import("~/services/notifications/expansion");
      const { readyAccountPushes } =
        await import("~/services/notifications/recipients");
      const { sendPush, sendStagedNotificationIntent } = await import("~/lib/push");
      const now = Date.now();
      const live = {
        ...(await publicPhase("prepare-disembark", now)),
        explicitEligible: false
      };
      const trigger = {
        ...(await publicPhase("arrived", now - 60_000)),
        sourceObservedAt: new Date(now - 2000),
        explicitEligible: false
      };
      await NotificationCurrentTrip.create({
        ...trigger,
        installationId,
        lastUnderwaySourceAt: new Date(now - 30_000)
      });
      await stage(trigger);
      await expandNotificationPhases(() => true);
      const attempted = (await NotificationDeliveryIntent.findOne())!;
      const tripExpiry = new Date(now + 45_000);
      const trip = await NotificationCurrentTrip.create({
        ...live,
        expiresAt: tripExpiry,
        installationId,
        lastUnderwaySourceAt: new Date(now - 30_000)
      });
      await stage(live);
      await expandNotificationPhases(() => true);
      const pending = (await NotificationDeliveryIntent.findOne({
        where: { tripId: trip.id }
      }))!;
      const originalExpiry = pending.expiresAt;
      const accountQuery = {
        data: { title: "Fixture notice", body: "Fixture body" },
        expiresAt: new Date(now + 60_000),
        subject: "auth0|alice"
      };
      // verify the same durable custody for an anonymous and an account-bound installation
      if (origin === "account") {
        await createFollower(accountQuery.subject, live.scheduledDepartureAt);
        await supertest(app)
          .put(NOTIFICATION_PATHS.account)
          .set("Authorization", auth())
          .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
          .send({
            expectedInstallationId: installationId,
            expectedBindingRevision: 1
          })
          .expect(200);
        await sendStagedNotificationIntent(attempted.id, () => true);
      }
      const installation = (await NotificationInstallation.findByPk(
        installationId
      ))!;
      const installationExpiry = installation.expiresAt;
      const rotation = await startFixtureRotation(
        device,
        "proved-replacement-target"
      );
      const [accountWork] = await Array.fromAsync(readyAccountPushes(accountQuery));
      const submitRejection = origin === "account"
        ? () => sendPush(accountWork)
        : () => sendStagedNotificationIntent(attempted.id, () => true);
      physical.fetch.mockResolvedValueOnce(new Response(JSON.stringify({
        error: {
          details: [{
            "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
            errorCode: "UNREGISTERED"
          }]
        }
      }), { status: 404 }));
      expect(await submitRejection()).toEqual({
        providerSubmission: "not-submitted",
        reason: "failed"
      });
      const originalCalls = origin === "account" ? 2 : 1;
      expect(physical.fetch).toHaveBeenCalledTimes(originalCalls);
      expect(await installation.reload()).toMatchObject({
        expiresAt: installationExpiry,
        targetRejectedAt: expect.any(Date),
        tokenRevision: 1
      });
      await supertest(app)
        .get(NOTIFICATION_PATHS.installation)
        .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
        .expect("Cache-Control", "no-store")
        .expect(200, {
          accountBound: origin === "account",
          bindingRevision: installation.bindingRevision,
          expiresAtMs: installationExpiry.getTime(),
          installationId,
          status: "target-rejected",
          tokenRevision: 1
        });
      await supertest(app)
        .post(NOTIFICATION_PATHS.registrationChallenge)
        .set(NOTIFICATION_CAPABILITY_HEADER, capability())
        .send({
          attemptId: randomUUID(),
          platform: "web",
          target: installation.target
        })
        .expect(409);
      expect(provider.sendNotificationRegistrationProof)
        .toHaveBeenCalledTimes(2);
      expect(
        await models.NotificationRegistrationChallenge.findByPk(rotation.attemptId)
      )
        .toMatchObject({ consumedAt: null, expectedTokenRevision: 1, installationId });
      expect(await Array.fromAsync(readyAccountPushes(accountQuery)))
        .toEqual([]);
      await submitRejection();
      await sendStagedNotificationIntent(pending.id, () => true);
      expect(physical.fetch).toHaveBeenCalledTimes(originalCalls);
      expect(await pending.reload()).toMatchObject({
        attemptCount: 0,
        expiresAt: originalExpiry,
        state: "pending"
      });
      expect(await trip.reload()).toMatchObject({
        expiresAt: tripExpiry,
        state: "active"
      });
      await rotation.confirm();
      expect(await installation.reload()).toMatchObject({
        targetRejectedAt: null,
        tokenRevision: 2
      });
      await submitRejection();
      await sendStagedNotificationIntent(attempted.id, () => true);
      await sendStagedNotificationIntent(pending.id, () => true);
      await sendStagedNotificationIntent(pending.id, () => true);
      expect(physical.fetch).toHaveBeenCalledTimes(originalCalls + 1);
      const [, request] = physical.fetch.mock.calls.at(-1)!;
      expect(JSON.parse(String(request?.body)).message).toMatchObject({
        data: { crossingKey: live.crossingKey },
        token: "proved-replacement-target"
      });
      expect(await attempted.reload()).toMatchObject({
        attemptCount: 1,
        expectedTokenRevision: 1,
        state: origin === "account" ? "accepted" : "failed"
      });
      expect(await pending.reload()).toMatchObject({
        attemptCount: 1,
        expectedTokenRevision: 2,
        expiresAt: originalExpiry,
        state: "accepted"
      });
      expect((await trip.reload()).expiresAt).toEqual(tripExpiry);
    }
  );

  // verify the upgrade keeps preferences and only admits proved devices
  it("retires conflicting and absent legacy tokens after proof without changing subscriptions", async () => {
    const phase = await publicPhase("arrived");
    const first = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    const second = await createFollower(
      "auth0|bob",
      phase.scheduledDepartureAt
    );
    const rules: typeof first.appMetadata = {
      ...first.appMetadata,
      alertSubscriptions: { "14": ["service-alerts"] }
    };
    delete rules.fcmToken;
    await first.update({
      appMetadata: { ...rules, fcmToken: "legacy-should-never-send" }
    });
    await second.update({ appMetadata: rules });
    await supertest(app)
      .get(NOTIFICATION_PATHS.installation)
      .set(NOTIFICATION_CAPABILITY_HEADER, capability())
      .expect(200, { status: "unregistered" });
    expect(await models.NotificationInstallation.count()).toBe(0);

    // prove the old scalar cannot stand in for either real registration
    const alice = await register("proved-alice-destination");
    const bob = await register("proved-bob-destination");
    for (const [subject, device] of [
      ["alice", alice],
      ["bob", bob]
    ] as const) {
      await supertest(app)
        .put(NOTIFICATION_PATHS.account)
        .set("Authorization", auth(subject))
        .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
        .send({
          expectedInstallationId: device.ready.installationId,
          expectedBindingRevision: 1
        })
        .expect(200);
    }

    const retire = require("../../server/migrations/20261228000200-retire-legacy-push-tokens.js");
    await retire.up(db!.getQueryInterface());
    try {
      expect((await first.reload()).appMetadata).toEqual(rules);
      expect((await second.reload()).appMetadata).toEqual(rules);
      expect(
        (await models.NotificationInstallation.findAll())
          .map(({ target }) => target)
          .sort()
      ).toEqual(["proved-alice-destination", "proved-bob-destination"]);
      const [index] = await db!.query<{ indexdef: string }>(
        `SELECT indexdef FROM pg_indexes
         WHERE schemaname = 'public' AND indexname = 'notification_active_trip_source'`,
        { type: QueryTypes.SELECT }
      );
      expect(index.indexdef).toMatch(
        /\("vesselId", "departedAt", "expiresAt"\) WHERE .*state.*active/
      );
      expect(models.NotificationCurrentTrip.options.indexes).toContainEqual(
        expect.objectContaining({
          name: "notification_active_trip_source",
          where: { state: "active" }
        })
      );
    } finally {
      await retire.down(db!.getQueryInterface());
    }
    expect((await first.reload()).appMetadata).toEqual(rules);
  });

  // persist a public phase without acquiring rider-specific locks
  const stage = async (
    ...phases: import("~/services/notifications/phaseObservation").PublicDuePhase[]
  ) => {
    const { stageNotificationPhases } =
      await import("~/services/notifications/phaseObservation");
    return db!.transaction((transaction) =>
      stageNotificationPhases(phases, transaction)
    );
  };

  // merge independent eligibility and submit only one phase on each device
  it("fans out exact follows and delivers automatic work only to its detecting device", async () => {
    const phase = await publicPhase("arrived");
    const follower = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    const later = createOneTimeSailingAlertRule({
      id: "fixture-later-follow",
      routeKey: "14:5",
      sailingTime: DateTime.fromJSDate(phase.scheduledDepartureAt)
        .plus({ hours: 1 }),
      terminalIds: ["14"]
    });
    await follower.update({
      appMetadata: {
        ...follower.appMetadata,
        alertRules: [...follower.appMetadata.alertRules!, later]
      }
    });
    const { NotificationFollowRuleRevision } = models;
    const laterRevision = await NotificationFollowRuleRevision.create({
      subject: follower.subject,
      ruleIdDigest: installations.notificationDigest(later.id)
    });
    const detector = await verifiedDevice("detector", follower.subject);
    const second = await verifiedDevice("second-device", follower.subject);
    await verifiedDevice("anonymous-unrelated");
    await models.NotificationCurrentTrip.create({
      ...phase,
      installationId: detector.id,
      lastUnderwaySourceAt: new Date(Date.now() - 20_000)
    });
    await stage(phase);
    const { expandNotificationPhases, cleanupArrivedRules } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    await expandNotificationPhases(() => true);
    await cleanupArrivedRules();
    expect((await follower.reload()).appMetadata.alertRules).toHaveLength(2);
    const completedRevision = await NotificationFollowRuleRevision.findOne({
      where: {
        subject: follower.subject,
        ruleIdDigest: installations.notificationDigest("fixture-follow")
      }
    });
    expect(completedRevision).not.toBeNull();
    const intents = await models.NotificationDeliveryIntent.findAll();
    expect(intents.map((intent) => intent.installationId).sort()).toEqual(
      [detector.id, second.id].sort()
    );
    expect(
      intents.find((intent) => intent.installationId === detector.id)?.tripId
    ).toEqual(expect.any(String));
    expect(
      intents.find((intent) => intent.installationId === second.id)?.tripId
    ).toBeNull();
    await Promise.all(
      intents.map((intent) =>
        sendStagedNotificationIntent(intent.id, () => true)
      )
    );
    await cleanupArrivedRules();
    expect((await follower.reload()).appMetadata.alertRules).toEqual([later]);
    expect(
      await NotificationFollowRuleRevision.findByPk(completedRevision!.id)
    ).toBeNull();
    expect(await laterRevision.reload()).toMatchObject({
      ruleIdDigest: installations.notificationDigest(later.id)
    });
    const messages = physical.fetch.mock.calls.map(
      ([, options]) => JSON.parse(String(options?.body)).message
    );
    expect(messages.map(({ token }) => token).sort()).toEqual([
      "detector",
      "second-device"
    ]);
    expect(
      messages.every(
        ({ data }) => data.phase === "arrived" && !("userId" in data)
      )
    ).toBe(true);
    await stage({
      ...phase,
      expiresAt: new Date(phase.expiresAt.getTime() + 30_000)
    });
    await expandNotificationPhases(() => true);
    await Promise.all(
      intents.map((intent) =>
        sendStagedNotificationIntent(intent.id, () => true)
      )
    );
    expect(physical.fetch).toHaveBeenCalledTimes(2);
    expect((await models.NotificationDuePhase.findOne())?.expiresAt).toEqual(
      phase.expiresAt
    );
  });

  // fence a concurrent detach and distinguish malformed message from target rejection
  it("holds detach behind a physical send and preserves the target after malformed payload", async () => {
    const phase = await publicPhase("arrived");
    const follower = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    const device = await verifiedDevice("first-device", follower.subject);
    const { previewAdminNotification, sendAdminNotification } =
      await import("~/lib/admin/notificationSend");
    await expect(
      previewAdminNotification({ mode: "broadcast" })
    ).resolves.toEqual({ recipientCount: 1 });
    physical.fetch.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          error: {
            details: [
              {
                "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
                errorCode: "INVALID_ARGUMENT"
              }
            ]
          }
        }),
        { status: 400 }
      )
    );
    await sendAdminNotification({
      mode: "broadcast",
      title: "Fixture",
      body: "Malformed"
    });
    expect(
      await models.NotificationInstallation.findByPk(device.id)
    ).not.toBeNull();
    let release = () => {};
    physical.fetch.mockImplementationOnce(
      async () =>
        new Promise((resolve) => {
          release = () => resolve(new Response(null, { status: 429 }));
        })
    );
    const sending = sendAdminNotification({
      mode: "broadcast",
      title: "Fixture",
      body: "Held"
    });
    await vi.waitFor(() => expect(physical.fetch).toHaveBeenCalledTimes(2));
    const detached = installations.detachNotificationInstallation(
      device.capabilityDigest,
      { expectedInstallationId: device.id, expectedBindingRevision: 1 }
    );
    let committed = false;
    void detached.then(() => {
      committed = true;
    });
    await new Promise((resolve) => setTimeout(resolve, 25));
    expect(committed).toBe(false);
    release();
    await detached;
    await sending;
    expect(physical.fetch).toHaveBeenCalledTimes(2);
    expect((await device.reload()).subject).toBeNull();
  });

  // bind outcome rollback to the real provider admission marker
  it("recovers a committed admission as unknown when storing the provider result fails", async () => {
    const phase = await publicPhase("arrived");
    const follower = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    const device = await verifiedDevice("fault-device", follower.subject);
    await stage(phase);
    const { expandNotificationPhases } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    const { sweepNotificationDeliveries } =
      await import("~/services/notifications/runner");
    await expandNotificationPhases(() => true);
    const intent = await models.NotificationDeliveryIntent.findOne();
    expect(intent).not.toBeNull();
    await db!.query(`
      CREATE OR REPLACE FUNCTION fail_notification_fixture_acceptance() RETURNS trigger LANGUAGE plpgsql AS $$
      BEGIN IF NEW.state = 'accepted' THEN RAISE EXCEPTION 'fixture outcome failure'; END IF; RETURN NEW; END $$;
      CREATE TRIGGER fixture_fail_acceptance BEFORE UPDATE ON "NotificationDeliveryIntents"
        FOR EACH ROW EXECUTE FUNCTION fail_notification_fixture_acceptance()
    `);
    try {
      await expect(
        sendStagedNotificationIntent(intent!.id, () => true)
      ).resolves.toMatchObject({ providerSubmission: "unknown" });
      expect((await intent!.reload()).state).toBe("admitted");
    } finally {
      await db!.query(
        `DROP TRIGGER fixture_fail_acceptance ON "NotificationDeliveryIntents"`
      );
    }
    await intent!.update({ admittedAt: new Date(Date.now() - 15_000) });
    await sweepNotificationDeliveries();
    expect((await intent!.reload()).state).toBe("unknown");
    const trip = await models.NotificationCurrentTrip.create({
      ...phase,
      installationId: device.id,
      lastUnderwaySourceAt: new Date(Date.now() - 30_000)
    });
    await expandNotificationPhases(() => true);
    expect(await intent!.reload()).toMatchObject({
      state: "unknown",
      attemptCount: 1,
      tripId: trip.id
    });
    await sendStagedNotificationIntent(intent!.id, () => true);
    expect(physical.fetch).toHaveBeenCalledOnce();
  });

  // hold the rule while an early page settles and another binding is still unmaterialized
  it("retains the arrived rule across paging and materializes a newly enabled device", async () => {
    const phase = await publicPhase("arrived");
    const follower = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    await Promise.all(
      Array.from({ length: 9 }, (_, index) =>
        verifiedDevice(`ready-page-${index}`, follower.subject)
      )
    );
    await stage(phase);
    const { expandNotificationPhases, cleanupArrivedRules } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    await expandNotificationPhases(() => true);
    const first = await models.NotificationDeliveryIntent.findAll();
    expect(first).toHaveLength(8);
    expect((await models.NotificationPhaseExpansion.findOne())?.state).toBe(
      "pending"
    );
    await Promise.all(
      first.map(({ id }) => sendStagedNotificationIntent(id, () => true))
    );
    await cleanupArrivedRules();
    expect((await follower.reload()).appMetadata.alertRules).toHaveLength(1);
    const late = await verifiedDevice("late-enabled", follower.subject);
    await expandNotificationPhases(() => true);
    const next = await models.NotificationDeliveryIntent.findAll({
      where: { state: "pending" }
    });
    expect(next).toHaveLength(2);
    expect(next.some(({ installationId }) => installationId === late.id)).toBe(
      true
    );
    await Promise.all(
      next.map(({ id }) => sendStagedNotificationIntent(id, () => true))
    );
    await cleanupArrivedRules();
    expect((await follower.reload()).appMetadata.alertRules).toEqual([]);
    expect(physical.fetch).toHaveBeenCalledTimes(10);
  });

  // persist both independent origins and remove only the stale follow revision
  it("revokes an explicit arrival origin while the automatic detector remains authorized", async () => {
    const phase = await publicPhase("arrived");
    const follower = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    const detector = await verifiedDevice(
      "automatic-detector",
      follower.subject
    );
    await verifiedDevice("explicit-only-other", follower.subject);
    await models.NotificationCurrentTrip.create({
      ...phase,
      installationId: detector.id,
      lastUnderwaySourceAt: new Date(Date.now() - 30_000)
    });
    await stage(phase);
    const { expandNotificationPhases } =
      await import("~/services/notifications/expansion");
    const { updateNotificationFollowRuleRevisions } =
      await import("~/services/notifications/followRules");
    const { lockSubjectAuthorization } =
      await import("~/lib/admin/sessionRevocation");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    await expandNotificationPhases(() => true);
    const before = follower.appMetadata.alertRules!;
    await db!.transaction(async (transaction) => {
      await lockSubjectAuthorization(follower.subject, transaction);
      await updateNotificationFollowRuleRevisions(
        follower.subject,
        before,
        [],
        transaction
      );
      await follower.update(
        { appMetadata: { alertRules: [] } },
        { transaction }
      );
    });
    expect(await models.NotificationDeliveryOrigin.count()).toBe(0);
    const intents = await models.NotificationDeliveryIntent.findAll();
    await Promise.all(
      intents.map(({ id }) => sendStagedNotificationIntent(id, () => true))
    );
    expect(physical.fetch).toHaveBeenCalledOnce();
    const [, options] = physical.fetch.mock.calls[0];
    expect(JSON.parse(String(options?.body)).message.token).toBe(
      "automatic-detector"
    );
  });

  // exercise real source qualification and durable staging without wall-clock sleeps
  it.each(["follow", "automatic"] as const)(
    "reopens a definitively unsent arrival for a new %s origin",
    async (origin) => {
      const phase = await publicPhase("arrived");
      const follower = await createFollower(
        "auth0|alice",
        phase.scheduledDepartureAt
      );
      const device = await verifiedDevice(
        `new-${origin}-origin`,
        follower.subject
      );
      const rules = follower.appMetadata.alertRules!;
      const { expandNotificationPhases } =
        await import("~/services/notifications/expansion");
      const { updateNotificationFollowRuleRevisions } =
        await import("~/services/notifications/followRules");
      const { lockSubjectAuthorization } =
        await import("~/lib/admin/sessionRevocation");
      const { sendStagedNotificationIntent } = await import("~/lib/push");
      const Intent = models.NotificationDeliveryIntent;
      await stage(phase);
      await expandNotificationPhases(() => true);
      const intent = (await Intent.findOne())!;

      const originalUpdate = Intent.prototype.update;
      const update = vi
        .spyOn(Intent.prototype, "update")
        .mockImplementation(function (this: typeof intent, values, options) {
          // commit the rule removal between the two real sender transactions
          if (values.state === "admitted") {
            options?.transaction?.afterCommit(async () => {
              await db!.transaction(async (transaction) => {
                await lockSubjectAuthorization(follower.subject, transaction);
                await updateNotificationFollowRuleRevisions(
                  follower.subject,
                  rules,
                  [],
                  transaction
                );
                await follower.update(
                  { appMetadata: { alertRules: [] } },
                  { transaction }
                );
              });
            });
          }
          return originalUpdate.call(this, values, options);
        });
      try {
        await sendStagedNotificationIntent(intent.id, () => true);
      } finally {
        update.mockRestore();
      }
      expect(physical.fetch).not.toHaveBeenCalled();
      expect(await intent.reload()).toMatchObject({
        state: "not_submitted",
        admittedAt: null,
        attemptCount: 0
      });

      // add a fresh independent origin while the original deadline remains open
      if (origin === "follow") {
        await db!.transaction(async (transaction) => {
          await lockSubjectAuthorization(follower.subject, transaction);
          await updateNotificationFollowRuleRevisions(
            follower.subject,
            [],
            rules,
            transaction
          );
          await follower.update(
            { appMetadata: { alertRules: rules } },
            { transaction }
          );
        });
      } else {
        await models.NotificationCurrentTrip.create({
          ...phase,
          installationId: device.id,
          lastUnderwaySourceAt: new Date(Date.now() - 30_000)
        });
      }
      await expandNotificationPhases(() => true);
      expect(await intent.reload()).toMatchObject({
        state: "pending",
        expiresAt: phase.expiresAt
      });
      expect(Boolean(intent.tripId)).toBe(origin === "automatic");
      await sendStagedNotificationIntent(intent.id, () => true);
      await sendStagedNotificationIntent(intent.id, () => true);
      expect(physical.fetch).toHaveBeenCalledOnce();
      expect(await intent.reload()).toMatchObject({
        state: "accepted",
        attemptCount: 1
      });
    }
  );

  // exercise unchanged automatic authority after a temporary final refusal
  it.each(["paused", "unavailable"] as const)(
    "submits the same origin after final %s clears",
    async (reason) => {
      const phase = await publicPhase("prepare-disembark");
      const device = await verifiedDevice("same-valid-origin");
      const trip = await models.NotificationCurrentTrip.create({
        ...phase,
        installationId: device.id,
        lastUnderwaySourceAt: new Date(Date.now() - 30_000)
      });
      await stage(phase);
      const { expandNotificationPhases } =
        await import("~/services/notifications/expansion");
      const { sendStagedNotificationIntent } = await import("~/lib/push");
      const { BackgroundRegistry } = await import("~/lib/serverLifecycle");
      const { configureCompatibilityNotificationRunner } =
        await import("~/services/notifications/runner");
      await expandNotificationPhases(() => true);
      const intent = (await models.NotificationDeliveryIntent.findOne())!;
      const initialRetryAt = intent.retryAt.getTime();
      let admitted = false;
      physical.paused.mockImplementationOnce(async () => {
        admitted = (await intent.reload()).state === "admitted";
        // fail one policy lookup after durable admission
        if (reason === "unavailable") {
          throw new Error("fixture policy unavailable");
        }
        return { paused: true };
      });
      expect(await sendStagedNotificationIntent(intent.id, () => true)).toEqual(
        { providerSubmission: "not-submitted", reason }
      );
      expect(admitted).toBe(true);
      expect(physical.fetch).not.toHaveBeenCalled();
      await intent.reload();
      expect(intent).toMatchObject({
        state: "pending",
        attemptCount: 0,
        admittedAt: null
      });
      expect(intent.retryAt.getTime()).toBeGreaterThan(initialRetryAt);
      const background = new BackgroundRegistry();
      try {
        configureCompatibilityNotificationRunner(background);
        await vi.waitFor(
          async () => {
            expect(await intent.reload()).toMatchObject({
              state: "accepted",
              attemptCount: 1,
              tripId: trip.id,
              expiresAt: phase.expiresAt
            });
            expect(physical.fetch).toHaveBeenCalledOnce();
          },
          { timeout: 3500, interval: 100 }
        );
      } finally {
        expect(await background.stop(Date.now() + 4000)).toBe(true);
      }
    },
    8000
  );

  // hold the last authority read while a real pause transaction commits
  it("honors pause committed between the old policy read and the final source query", async () => {
    const { NotificationControl } =
      await import("../../server/models/NotificationControl");
    const phase = await publicPhase("prepare-disembark");
    const device = await verifiedDevice("committed-pause-at-source-gate");
    await models.NotificationCurrentTrip.create({
      ...phase,
      installationId: device.id,
      lastUnderwaySourceAt: new Date(Date.now() - 30_000)
    });
    await stage(phase);
    const policy = await NotificationControl.create({
      key: "global",
      paused: false
    });
    const { expandNotificationPhases } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    await expandNotificationPhases(() => true);
    const intent = (await models.NotificationDeliveryIntent.findOne())!;
    const release = Promise.withResolvers<void>();
    let oldPolicyRead = false;
    let reachedSource = false;
    physical.paused.mockImplementationOnce(async () => {
      const current = await NotificationControl.findByPk("global");
      oldPolicyRead = true;
      return { paused: current!.paused };
    });
    const realQuery = db!.query.bind(db!);
    const intercepted = vi.spyOn(db!, "query").mockImplementation((async (
      ...args: Parameters<typeof realQuery>
    ) => {
      // hold the final authority dispatch after the earlier PostgreSQL read
      if (
        oldPolicyRead &&
        typeof args[0] === "string" &&
        args[0].includes('"NotificationTripSourceEvidence"')
      ) {
        oldPolicyRead = false;
        reachedSource = true;
        await release.promise;
      }
      return realQuery(...args);
    }) as typeof realQuery);
    const send = () => sendStagedNotificationIntent(intent.id, () => true);
    const gated = send();
    try {
      await vi.waitFor(() => expect(reachedSource).toBe(true));
      await policy.update({ paused: true });
      release.resolve();
      expect(await gated).toEqual({
        providerSubmission: "not-submitted",
        reason: "paused"
      });
      expect(physical.fetch).not.toHaveBeenCalled();
      expect(await intent.reload()).toMatchObject({
        state: "pending",
        attemptCount: 0,
        expiresAt: phase.expiresAt
      });
    } finally {
      release.resolve();
      await gated;
      intercepted.mockRestore();
    }
    await policy.update({ paused: false });
    await vi.waitFor(() =>
      expect(Date.now()).toBeGreaterThan(intent.retryAt.getTime())
    );
    expect(await send()).toEqual({ providerSubmission: "accepted" });
    expect(physical.fetch).toHaveBeenCalledOnce();
    expect(await intent.reload()).toMatchObject({
      state: "accepted",
      attemptCount: 1,
      expiresAt: phase.expiresAt
    });
  });

  // prewire owner losses do not spend any of the physical attempt budget
  it("retains retry capacity after repeated owner losses at the final gate", async () => {
    const phase = await publicPhase("prepare-disembark");
    const device = await verifiedDevice("owner-loss-detector");
    await models.NotificationCurrentTrip.create({
      ...phase,
      installationId: device.id,
      lastUnderwaySourceAt: new Date(Date.now() - 30_000)
    });
    await stage(phase);
    const { expandNotificationPhases } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    await expandNotificationPhases(() => true);
    const intent = (await models.NotificationDeliveryIntent.findOne())!;
    // lose ownership repeatedly after committing the admission marker
    for (let attempt = 0; attempt < 6; attempt += 1) {
      let owns = true;
      physical.paused.mockImplementationOnce(async () => {
        expect(await intent.reload()).toMatchObject({
          state: "admitted",
          attemptCount: 1
        });
        owns = false;
        return { paused: false };
      });
      await sendStagedNotificationIntent(intent.id, () => owns);
      expect(await intent.reload()).toMatchObject({
        state: "pending",
        attemptCount: 0,
        admittedAt: null
      });
    }
    expect(physical.fetch).not.toHaveBeenCalled();
    await sendStagedNotificationIntent(intent.id, () => true);
    expect(physical.fetch).toHaveBeenCalledOnce();
    expect(await intent.reload()).toMatchObject({
      state: "accepted",
      attemptCount: 1
    });
  });

  // make committed source changes win the final gate without acquiring device custody
  it.each([
    { kind: "cancelled", origin: "automatic" },
    { kind: "cancelled", origin: "explicit" },
    { kind: "cancelled", origin: "mixed" },
    { kind: "newer", origin: "automatic" }
  ] as const)(
    "mutes a queued $origin intent when $kind source evidence commits",
    async ({ kind, origin }) => {
      const phase = await publicPhase("prepare-disembark");
      const subject = "auth0|source-follow";
      // stage an exact follow independently of automatic detection
      if (origin !== "automatic") {
        await createFollower(subject, phase.scheduledDepartureAt);
      }
      const device = await verifiedDevice(
        `source-fence-${kind}`,
        origin === "automatic" ? null : subject
      );
      // include the trip origin only in automatic and mixed cases
      if (origin !== "explicit") {
        await models.NotificationCurrentTrip.create({
          ...phase,
          installationId: device.id,
          lastUnderwaySourceAt: new Date(Date.now() - 30_000)
        });
      }
      await stage(phase);
      const { expandNotificationPhases } =
        await import("~/services/notifications/expansion");
      const { stageTripSourceEvidence } =
        await import("~/services/notifications/tripSourceEvidence");
      const { sendStagedNotificationIntent } = await import("~/lib/push");
      await expandNotificationPhases(() => true);
      const intent = (await models.NotificationDeliveryIntent.findOne())!;
      expect(Boolean(intent.tripId)).toBe(origin !== "explicit");
      expect(await models.NotificationDeliveryOrigin.count()).toBe(
        origin === "automatic" ? 0 : 1
      );
      const observation =
        kind === "cancelled"
          ? { kind, crossingKey: phase.crossingKey }
          : {
              kind,
              vesselId: phase.vesselId,
              departedAt: new Date(phase.departedAt.getTime() + 1000)
            };
      let staged = false;
      physical.paused.mockImplementationOnce(async () => {
        // stage during the provider gate while the device and intent are locked
        await db!.transaction(async (transaction) => {
          await stageTripSourceEvidence([observation], new Date(), transaction);
        });
        staged = true;
        return { paused: false };
      });
      await sendStagedNotificationIntent(intent.id, () => true);
      expect(staged).toBe(true);
      expect(physical.fetch).not.toHaveBeenCalled();
      expect(await intent.reload()).toMatchObject({
        state: "not_submitted",
        attemptCount: 0
      });
    }
  );

  // keep expanding while a device lock and the provider outlive the source refresh
  it("polls past recipient page limits and revisits a five-second lock without another refresh", async () => {
    const now = Date.now();
    const phase = {
      ...(await publicPhase("prepare-disembark", now)),
      expiresAt: new Date(now + 30_000)
    };
    const follower = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    const account = await Promise.all(
      Array.from({ length: 20 }, (_, index) =>
        verifiedDevice(`account-page-${index}`, follower.subject)
      )
    );
    const detectors = await Promise.all(
      Array.from({ length: 17 }, (_, index) =>
        verifiedDevice(`detector-page-${index}`)
      )
    );
    const trips = await models.NotificationCurrentTrip.bulkCreate(
      detectors.map(({ id }) => ({
        ...phase,
        id: randomUUID(),
        installationId: id,
        lastUnderwaySourceAt: new Date(now - 30_000)
      }))
    );
    const first = [...trips].sort((a, b) => a.id.localeCompare(b.id))[0];
    const { BackgroundRegistry } = await import("~/lib/serverLifecycle");
    const { configureCompatibilityNotificationRunner } =
      await import("~/services/notifications/runner");
    const background = new BackgroundRegistry();
    const lockReady = Promise.withResolvers<void>();
    const releaseLock = Promise.withResolvers<void>();
    const providerReply = Promise.withResolvers<Response>();
    const held = db!.transaction(async (transaction) => {
      await models.NotificationInstallation.findByPk(first.installationId, {
        transaction,
        lock: transaction.LOCK.UPDATE
      });
      lockReady.resolve();
      await releaseLock.promise;
    });
    physical.fetch.mockImplementationOnce(() => providerReply.promise);
    try {
      await lockReady.promise;
      await stage(phase);
      configureCompatibilityNotificationRunner(background);
      const releaseAt = Date.now() + 5000;
      // materialize other devices while a provider call remains held
      await vi.waitFor(
        async () => {
          const intents = await models.NotificationDeliveryIntent.findAll();
          expect(intents.filter(({ tripId }) => tripId)).toHaveLength(16);
          expect(intents.filter(({ tripId }) => !tripId)).toHaveLength(20);
          expect(physical.fetch).toHaveBeenCalledOnce();
        },
        { timeout: 6500, interval: 100 }
      );
      await new Promise((resolve) =>
        setTimeout(resolve, Math.max(0, releaseAt - Date.now()))
      );
      releaseLock.resolve();
      await held;
      await vi.waitFor(
        async () => {
          expect(await models.NotificationDeliveryIntent.count()).toBe(
            account.length + detectors.length
          );
        },
        { timeout: 4000, interval: 100 }
      );
      providerReply.resolve(new Response(null, { status: 200 }));
      await vi.waitFor(() => expect(physical.fetch).toHaveBeenCalledTimes(37), {
        timeout: 5000,
        interval: 100
      });
      expect((await models.NotificationDuePhase.findOne())?.expiresAt).toEqual(
        phase.expiresAt
      );
    } finally {
      releaseLock.resolve();
      providerReply.resolve(new Response(null, { status: 200 }));
      await held;
      await background.stop(Date.now() + 3000);
    }
  }, 20_000);

  // let next-trip enrollment win the device lock before a staged arrival expands
  it.each(["send", "stop", "expired", "cancelled"] as const)(
    "preserves only the live old dock when enrollment wins expansion (%s)",
    async (action) => {
      const device = await register("next-enrollment-before-expansion");
      const installationId = device.ready.installationId;
      const now = Date.now();
      const phase = await publicPhase("arrived", now - 30_000);
      const old = await models.NotificationCurrentTrip.create({
        ...phase,
        installationId,
        lastUnderwaySourceAt: new Date(now - 60_000)
      });
      const { Terminal } = await import("~/models/Terminal");
      const { Vessel } = await import("~/models/Vessel");
      const { Schedule } = await import("~/models/Schedule");
      const { toWsfDate } = await import("~/lib/wsf/date");
      const { projectCapturedTripSources, stageNotificationPhases } =
        await import("~/services/notifications/phaseObservation");
      const { stageTripSourceEvidence } =
        await import("~/services/notifications/tripSourceEvidence");
      const { expandNotificationPhases } =
        await import("~/services/notifications/expansion");
      const { sendStagedNotificationIntent } = await import("~/lib/push");
      new Terminal({
        id: "14",
        location: { latitude: 47.95, longitude: -122.3 }
      }).save();
      new Terminal({
        id: "5",
        location: { latitude: 48, longitude: -122.3 }
      }).save();
      const lockReady = Promise.withResolvers<number>();
      const release = Promise.withResolvers<void>();
      const held = db!.transaction(async (transaction) => {
        const [holder] = await db!.query<{ pid: number }>(
          "SELECT pg_backend_pid() AS pid",
          {
            type: QueryTypes.SELECT,
            transaction
          }
        );
        await models.NotificationInstallation.findByPk(installationId, {
          transaction,
          lock: transaction.LOCK.UPDATE
        });
        lockReady.resolve(holder.pid);
        await release.promise;
      });
      let enrolling: Promise<unknown> | undefined;
      try {
        const holderPid = await lockReady.promise;
        await db!.transaction(async (transaction) => {
          const arrived = await projectCapturedTripSources(
            [
              {
                vesselId: phase.vesselId,
                departedAt: phase.departedAt.getTime() / 1000,
                inService: true,
                origin: "14",
                destination: "5",
                location: undefined,
                isAtDock: true,
                sourceAt: phase.sourceObservedAt.getTime(),
                receiptAt: phase.observedAt.getTime()
              }
            ],
            [],
            new Date(),
            transaction
          );
          expect(arrived).toHaveLength(1);
          await stageNotificationPhases(arrived, transaction);
        });
        const due = (await models.NotificationDuePhase.findOne())!;
        const deadline = due.expiresAt;
        const departedAt = Math.floor(now / 1000) - 8;
        const departureTerminalId = "5";
        const arrivalTerminalId = "14";
        const vessel = new Vessel({
          id: phase.vesselId,
          statusDepartedAtSeconds: departedAt,
          inService: true,
          statusInService: true,
          departingTerminalId: 5,
          arrivingTerminalId: 14,
          isAtDock: false,
          scheduledDepartureTime: departedAt,
          statusSourceObservedAtMs: now - 3000,
          statusUpdatedAt: now - 2000
        });
        vessel.save();
        const serviceDate = toWsfDate(departedAt);
        new Schedule({
          date: serviceDate,
          terminalId: departureTerminalId,
          mateId: arrivalTerminalId,
          key: Schedule.generateKey(
            departureTerminalId,
            arrivalTerminalId,
            serviceDate
          ),
          slots: [{ time: departedAt, mateId: arrivalTerminalId, vessel }]
        }).save();
        await db!.transaction((transaction) =>
          stageTripSourceEvidence(
            [
              {
                kind: "newer",
                vesselId: phase.vesselId,
                departedAt: new Date(departedAt * 1000)
              }
            ],
            new Date(),
            transaction
          )
        );
        // leave the tombstone in place when its original deadline is closed
        if (action === "expired") {
          await due.update({ expiresAt: new Date(now - 1000) });
          await stage({ ...due.get({ plain: true }), expiresAt: deadline });
          expect((await due.reload()).expiresAt.getTime()).toBe(now - 1000);
        } else if (action === "cancelled") {
          await db!.transaction((transaction) =>
            stageTripSourceEvidence(
              [{ kind: "cancelled", crossingKey: phase.crossingKey }],
              new Date(),
              transaction
            )
          );
        }
        const api = supertest(app);
        const request = api
          .put(NOTIFICATION_PATHS.currentTrip)
          .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
          .send({
            expectedInstallationId: installationId,
            departedAt,
            departureTerminalId,
            arrivalTerminalId,
            vesselId: phase.vesselId
          })
          .then((result) => result);
        enrolling = request;
        await vi.waitFor(async () => {
          const [waiter] = await db!.query<{ waiting: boolean }>(
            `SELECT EXISTS (
          SELECT 1 FROM pg_stat_activity WHERE datname = current_database()
            AND wait_event_type = 'Lock' AND query LIKE '%"NotificationInstallations"%FOR UPDATE%'
            AND $holderPid::integer = ANY(pg_blocking_pids(pid))
        ) AS waiting`,
            { bind: { holderPid }, type: QueryTypes.SELECT }
          );
          expect(waiter.waiting).toBe(true);
        });
        await expandNotificationPhases(() => true);
        expect(await models.NotificationDeliveryIntent.count()).toBe(0);
        release.resolve();
        const enrolled = await request;
        expect(enrolled.status).toBe(200);
        const next = await models.NotificationCurrentTrip.findByPk(
          enrolled.body.tripId
        );
        expect(next).toMatchObject({
          state: "active",
          departedAt: new Date(departedAt * 1000)
        });
        // repeat expansion after enrollment to prove the old crossing is still handled exactly once
        await expandNotificationPhases(() => true);
        // an expired or cancelled dock must never retain the old trip
        if (action === "expired" || action === "cancelled") {
          expect(
            await models.NotificationCurrentTrip.findByPk(old.id)
          ).toBeNull();
          expect(await models.NotificationDeliveryIntent.count()).toBe(0);
          return;
        }
        expect(await old.reload()).toMatchObject({
          state: "arrived",
          expiresAt: phase.expiresAt
        });
        const intent = (await models.NotificationDeliveryIntent.findOne())!;
        expect(intent).toMatchObject({
          phase: "arrived",
          tripId: old.id,
          expiresAt: deadline
        });
        // exact stop removes only the old automatic authorization
        if (action === "stop") {
          physical.paused.mockResolvedValueOnce({ paused: true });
          expect(
            await sendStagedNotificationIntent(intent.id, () => true)
          ).toEqual({
            providerSubmission: "not-submitted",
            reason: "paused"
          });
          expect(physical.fetch).not.toHaveBeenCalled();
          await api
            .delete(NOTIFICATION_PATHS.currentTrip)
            .set(NOTIFICATION_CAPABILITY_HEADER, device.deviceCapability)
            .send({ tripId: old.id })
            .expect(204);
          await intent.reload();
          await vi.waitFor(() =>
            expect(Date.now()).toBeGreaterThan(intent.retryAt.getTime())
          );
        }
        await sendStagedNotificationIntent(intent.id, () => true);
        await sendStagedNotificationIntent(intent.id, () => true);
        expect(physical.fetch).toHaveBeenCalledTimes(action === "send" ? 1 : 0);
        expect((await next!.reload()).state).toBe("active");
      } finally {
        release.resolve();
        await held;
        await enrolling;
      }
    }
  );

  // carry shared underway evidence through every detector page and the next leg
  it("delivers qualifying dock arrival to seventeen detectors with old enrollment anchors", async () => {
    const now = Date.now();
    const phase = await publicPhase("arrived", now - 16 * 60_000);
    const underwayAt = new Date(now - 120_000);
    const dockAt = new Date(now - 10_000);
    const detectors = await Promise.all(
      Array.from({ length: 17 }, (_, index) =>
        verifiedDevice(`old-anchor-${index}`)
      )
    );
    await models.NotificationCurrentTrip.bulkCreate(
      detectors.map(({ id }) => ({
        ...phase,
        id: randomUUID(),
        installationId: id,
        expiresAt: new Date(now + 100_000),
        lastUnderwaySourceAt: new Date(now - 12 * 60_000)
      }))
    );
    const { Terminal } = await import("~/models/Terminal");
    const { projectCapturedTripSources, stageNotificationPhases } =
      await import("~/services/notifications/phaseObservation");
    const { stageTripSourceEvidence } =
      await import("~/services/notifications/tripSourceEvidence");
    const { expandNotificationPhases } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    new Terminal({
      id: "14",
      location: { latitude: 47.95, longitude: -122.3 }
    }).save();
    new Terminal({
      id: "5",
      location: { latitude: 48, longitude: -122.3 }
    }).save();
    const sample = {
      vesselId: phase.vesselId,
      departedAt: phase.departedAt.getTime() / 1000,
      inService: true,
      origin: "14",
      destination: "5",
      location: undefined
    };
    await db!.transaction(async (transaction) => {
      const evidence: Parameters<typeof stageTripSourceEvidence>[0] = [];
      const status = {
        ...sample,
        sourceAt: underwayAt.getTime(),
        receiptAt: underwayAt.getTime(),
        isAtDock: false
      };
      expect(
        await projectCapturedTripSources(
          [status],
          evidence,
          new Date(now - 119_000),
          transaction
        )
      ).toEqual([]);
      await stageTripSourceEvidence(
        evidence,
        new Date(now - 119_000),
        transaction
      );
    });
    await db!.transaction(async (transaction) => {
      const status = {
        ...sample,
        sourceAt: dockAt.getTime(),
        receiptAt: dockAt.getTime(),
        isAtDock: true
      };
      const arrival = await projectCapturedTripSources(
        [status],
        [],
        new Date(now),
        transaction
      );
      expect(arrival).toMatchObject([
        { phase: "arrived", publicUnderwayAt: underwayAt }
      ]);
      await stageNotificationPhases(arrival, transaction);
    });
    await db!.transaction(async (transaction) => {
      await stageTripSourceEvidence(
        [
          {
            kind: "newer",
            vesselId: phase.vesselId,
            departedAt: new Date(now - 1000)
          }
        ],
        new Date(now),
        transaction
      );
    });
    await expandNotificationPhases(() => true);
    await expandNotificationPhases(() => true);
    const intents = await models.NotificationDeliveryIntent.findAll();
    expect(intents).toHaveLength(17);
    // all original arrivals remain eligible across the later vessel departure
    for (const { id } of intents) {
      await sendStagedNotificationIntent(id, () => true);
    }
    expect(physical.fetch).toHaveBeenCalledTimes(17);
  });

  // exercise real source qualification and durable staging without wall-clock sleeps
  it.each([
    ["prepare-disembark", "detector"],
    ["arrived", "detector"],
    ["prepare-disembark", "follow"],
    ["arrived", "follow"],
    ["arrived", "merged"]
  ] as const)(
    "stages fresh %s after stale evidence and rollback for %s",
    async (kind, scope) => {
      const { toWsfDate } = await import("~/lib/wsf/date");
      const started = Date.now();
      // keep the synthetic explicit crossing on one pacific service day
      const baseline =
        toWsfDate((started - 300_000) / 1000) ===
        toWsfDate((started + 360_000) / 1000)
          ? started
          : started + 720_000;
      const phase = await publicPhase(kind, baseline);
      const { Schedule } = await import("~/models/Schedule");
      const { Vessel } = await import("~/models/Vessel");
      const { Terminal } = await import("~/models/Terminal");
      const {
        capturePublicVesselStatuses,
        captureSailingLifecycleNotifications
      } = await import("~/lib/sailingLifecycleNotifications");
      const { projectCapturedTripSources, stageNotificationPhases } =
        await import("~/services/notifications/phaseObservation");
      const { expandNotificationPhases } =
        await import("~/services/notifications/expansion");
      const { sendStagedNotificationIntent } = await import("~/lib/push");
      Schedule.purge();
      Vessel.purge();
      Terminal.purge();
      const arrived = kind === "arrived";
      // use a single, uniquely assigned directed sailing with live public data
      for (const [id, latitude] of [
        ["14", 47.95],
        ["5", 48.0]
      ] as const) {
        new Terminal({
          id,
          name: id,
          slug: id,
          location: { latitude, longitude: -122.3 }
        }).save();
      }
      const firstUnderwayAt = baseline - 230_000;
      const departure = phase.scheduledDepartureAt.getTime() / 1000;
      const vessel = new Vessel({
        id: "7",
        name: "Fixture ferry",
        inService: true,
        statusInService: true,
        inMaintenance: false,
        isAtDock: false,
        departingTerminalId: 14,
        arrivingTerminalId: 5,
        departedTime: departure,
        statusDepartedAtSeconds: departure,
        statusSourceObservedAtMs: firstUnderwayAt,
        statusUpdatedAt: firstUnderwayAt + 100,
        scheduledDepartureTime: departure,
        estimatedArrivalTime: baseline / 1000 + 120
      });
      vessel.save();
      new Schedule({
        date: phase.serviceDate,
        terminalId: "14",
        mateId: "5",
        key: Schedule.generateKey("14", "5", phase.serviceDate),
        slots: [{ time: departure, mateId: "5", vessel }]
      }).save();
      captureSailingLifecycleNotifications(
        new Date(firstUnderwayAt + 200),
        false
      );
      const follower =
        scope === "detector"
          ? null
          : await createFollower("auth0|alice", phase.scheduledDepartureAt);
      const device = await verifiedDevice(
        "fixture-replayed-observation",
        follower?.subject
      );
      // give the detector its independently committed underway evidence
      if (scope !== "follow") {
        await models.NotificationCurrentTrip.create({
          ...phase,
          installationId: device.id,
          lastUnderwaySourceAt: new Date(firstUnderwayAt),
          expiresAt: new Date(phase.departedAt.getTime() + 4 * 60 * 60_000)
        });
      }
      // reproduced stale raw source, with the generic dock transition already set
      vessel.update({
        isAtDock: arrived,
        dockedTime: arrived ? baseline - 1000 : undefined,
        location: arrived ? Terminal.getByIndex("5")!.location : undefined,
        statusSourceObservedAtMs: baseline - 210_000,
        statusUpdatedAt: baseline - 1000
      });

      // follow the source capture and staging transaction of a notifying refresh
      const captureAndStage = (nowMs: number, fail = false) =>
        db!.transaction(async (transaction) => {
          const now = new Date(nowMs);
          const capture = captureSailingLifecycleNotifications(now, false);
          const automatic = await projectCapturedTripSources(
            capturePublicVesselStatuses(),
            capture.trips,
            now,
            transaction
          );
          const phases = [...capture.due, ...automatic];
          await stageNotificationPhases(phases, transaction);
          // simulate a failure before the refresh settlement commits
          if (fail) {
            expect(phases.length).toBeGreaterThan(0);
            throw new Error("fixture staging rollback");
          }
          return phases;
        });

      // reject a fresh dock response whose source predates confirmed underway
      if (arrived) {
        vessel.update({
          statusSourceObservedAtMs: firstUnderwayAt - 1000,
          statusUpdatedAt: baseline - 100_000
        });
        expect(await captureAndStage(baseline - 99_000)).toEqual([]);
        vessel.update({
          statusSourceObservedAtMs: baseline - 210_000,
          statusUpdatedAt: baseline - 1000
        });
      }
      expect(await captureAndStage(baseline)).toEqual([]);
      expect(await models.NotificationDuePhase.count()).toBe(0);
      const freshAt = baseline + (arrived ? 360_000 : 180_000);
      vessel.update({
        dockedTime: undefined,
        statusSourceObservedAtMs: freshAt - 2000,
        statusUpdatedAt: freshAt - 1000,
        estimatedArrivalTime: (freshAt + 120_000) / 1000
      });
      await expect(captureAndStage(freshAt, true)).rejects.toThrow(
        "fixture staging rollback"
      );
      expect(await models.NotificationDuePhase.count()).toBe(0);
      // repeat the still-fresh source with a later fetch receipt after rollback
      vessel.update({
        statusUpdatedAt: freshAt + 1000,
        estimatedArrivalTime: (freshAt + 180_000) / 1000
      });
      const phases = await captureAndStage(freshAt + 2000);
      expect(phases.length).toBeGreaterThan(0);
      const original = await models.NotificationDuePhase.findOne();
      expect(original?.phase).toBe(kind);
      expect(original?.observedAt).toEqual(new Date(freshAt - 1000));
      const originalExpiry = original?.expiresAt;
      await captureAndStage(freshAt + 3000);
      expect((await original!.reload()).expiresAt).toEqual(originalExpiry);
      await expandNotificationPhases(() => true);
      const intents = await models.NotificationDeliveryIntent.findAll();
      expect(intents).toHaveLength(1);
      expect(intents[0].installationId).toBe(device.id);
      expect(Boolean(intents[0].tripId)).toBe(scope !== "follow");
      expect(await models.NotificationDeliveryOrigin.count()).toBe(
        scope === "detector" ? 0 : 1
      );
      await sendStagedNotificationIntent(intents[0].id, () => true);
      await sendStagedNotificationIntent(intents[0].id, () => true);
      expect(physical.fetch).toHaveBeenCalledOnce();
    }
  );

  // resolve active public crossing identity without a current schedule or signed-in rider
  it("stages and sends a flipped-dock arrival to the anonymous detector only", async () => {
    const phase = await publicPhase("arrived");
    const detector = await verifiedDevice("anonymous-detector");
    await verifiedDevice("anonymous-bystander");
    await models.NotificationCurrentTrip.create({
      ...phase,
      installationId: detector.id,
      lastUnderwaySourceAt: new Date(Date.now() - 60_000)
    });
    const { Terminal } = await import("~/models/Terminal");
    const { projectCapturedTripSources, stageNotificationPhases } =
      await import("~/services/notifications/phaseObservation");
    const { expandNotificationPhases } =
      await import("~/services/notifications/expansion");
    const { sendStagedNotificationIntent } = await import("~/lib/push");
    const { sweepNotificationDeliveries } =
      await import("~/services/notifications/runner");
    new Terminal({
      id: "14",
      location: { latitude: 47.95, longitude: -122.3 }
    }).save();
    new Terminal({
      id: "5",
      location: { latitude: 48, longitude: -122.3 }
    }).save();
    const statuses = [
      {
        vesselId: phase.vesselId,
        departedAt: phase.departedAt.getTime() / 1000,
        receiptAt: phase.observedAt.getTime(),
        sourceAt: phase.sourceObservedAt.getTime(),
        inService: true,
        isAtDock: true,
        origin: "5",
        destination: "14",
        location: { ...Terminal.getByIndex("5")!.location }
      }
    ];
    await db!.transaction(async (transaction) => {
      const due = await projectCapturedTripSources(
        statuses,
        [],
        new Date(),
        transaction
      );
      expect(due).toMatchObject([
        {
          crossingKey: phase.crossingKey,
          automaticEligible: true,
          explicitEligible: false
        }
      ]);
      await stageNotificationPhases(due, transaction);
    });
    await expandNotificationPhases(() => true);
    const intent = await models.NotificationDeliveryIntent.findOne();
    expect(intent?.installationId).toBe(detector.id);
    await sendStagedNotificationIntent(intent!.id, () => true);
    expect(physical.fetch).toHaveBeenCalledOnce();
    // expiry cleanup keeps the phase tombstone and dead admission window
    const expired = new Date(Date.now() - 1000);
    await models.NotificationDuePhase.update(
      {
        observedAt: new Date(Date.now() - 3000),
        expiresAt: expired
      },
      { where: { crossingKey: phase.crossingKey, phase: phase.phase } }
    );
    await sweepNotificationDeliveries();
    await stage(phase);
    expect((await models.NotificationDuePhase.findOne())?.expiresAt).toEqual(
      expired
    );
    await sendStagedNotificationIntent(intent!.id, () => true);
    expect(physical.fetch).toHaveBeenCalledOnce();
  });

  // expired unused identities must be discarded even without another registration call
  it("sweeps abandoned proof targets and idle bindings without a repeated capability", async () => {
    const phase = await publicPhase("arrived");
    const follower = await createFollower(
      "auth0|alice",
      phase.scheduledDepartureAt
    );
    const idle = await verifiedDevice("idle-test-binding", follower.subject);
    const keep = await verifiedDevice("still-ready");
    const now = Date.now();
    await idle.update({
      lastSeenAt: new Date(now - 120_000),
      expiresAt: new Date(now - 60_000)
    });
    const challenge = await models.NotificationRegistrationChallenge.create({
      id: randomUUID(),
      capabilityDigest: installations.notificationDigest(capability()),
      nonceDigest: installations.notificationDigest(capability()),
      platform: "web",
      providerProject: "notification-fixture",
      targetKind: "fcm-token",
      target: "abandoned-proof-target",
      createdAt: new Date(now - 150_000),
      expiresAt: new Date(now - 45_000)
    });
    const { sweepNotificationDeliveries } =
      await import("~/services/notifications/runner");
    await sweepNotificationDeliveries();
    expect(
      await models.NotificationRegistrationChallenge.findByPk(challenge.id)
    ).toBeNull();
    expect(await models.NotificationInstallation.findByPk(idle.id)).toBeNull();
    expect(
      await models.NotificationInstallation.findByPk(keep.id)
    ).not.toBeNull();
    expect((await follower.reload()).appMetadata.alertRules).toHaveLength(1);
  });
});
