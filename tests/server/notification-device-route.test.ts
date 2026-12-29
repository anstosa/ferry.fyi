import { createHash } from "node:crypto";
import { gzipSync } from "node:zlib";

import express, { type RequestHandler } from "express";
import request from "supertest";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { NOTIFICATION_CAPABILITY_HEADER, NOTIFICATION_MAX_BODY_BYTES, NOTIFICATION_PATHS } from "../../shared/contracts/notifications";

const installations = vi.hoisted(() => ({
  bindNotificationInstallation: vi.fn(),
  detachNotificationInstallation: vi.fn(),
  getNotificationInstallation: vi.fn(),
  refreshNotificationInstallation: vi.fn(),
  revokeNotificationInstallation: vi.fn(),
}));
const registration = vi.hoisted(() => ({
  confirmNotificationRegistration: vi.fn(),
  startNotificationRegistration: vi.fn(),
}));
const trips = vi.hoisted(() => ({
  enrollNotificationTrip: vi.fn(),
  stopNotificationTrip: vi.fn(),
}));

vi.mock("~/services/notifications/installations", () => ({
  ...installations,
  notificationDigest: (value: string) => createHash("sha256").update(value).digest("hex"),
}));
vi.mock("~/services/notifications/registration", () => registration);
vi.mock("~/services/notifications/currentTrip", () => trips);
vi.mock("~/lib/wsf/api", () => ({ getWsfStatus: () => ({ offline: false }) }));
vi.mock("~/controllers/api/auth", () => {
  // supply one already verified account to this routing fixture
  const requireAuth: RequestHandler = (req, response, next) => {
    // require an authenticated account for this route
    if (req.get("Authorization") !== "Bearer fixture") {
      response.status(401).send({ error: "unauthorized" });
      return;
    }
    response.locals.user = { iat: 123, sub: "auth0|fixture" };
    next();
  };
  return { requireAuth };
});

import { notificationsRouter } from "../../server/controllers/api/notifications";
import { apiErrorHandler, denyUntrustedNotificationOrigin, wrapApiResponse } from "../../server/lib/httpApiPolicy";

const attemptId = "b37dc0ce-76a5-4d5a-9c15-188096d6e34d";
const expectedInstallationId = "1be05490-8e40-495e-9ede-d33c5de54807";
const tripId = "a7181cd4-30a5-4be6-97aa-1b69cc2148f2";
const capability = Buffer.alloc(32, 1).toString("base64url");
const nonce = Buffer.alloc(32, 2).toString("base64url");
const digest = createHash("sha256").update(capability).digest("hex");
const ready = { accountBound: false, bindingRevision: 1, expiresAtMs: 1000, installationId: expectedInstallationId, status: "ready", tokenRevision: 2 };

// run the same notification request envelope and bounded parser
const createApp = () => {
  const app = express();
  app.use("/api/notifications", express.json({ inflate: false, limit: NOTIFICATION_MAX_BODY_BYTES }), wrapApiResponse, denyUntrustedNotificationOrigin, notificationsRouter);
  app.use(apiErrorHandler);
  return app;
};

describe("notification device routes", () => {
  // reset the service boundary results for each literal witness
  beforeEach(() => {
    vi.resetAllMocks();
    installations.getNotificationInstallation.mockResolvedValue(ready);
    installations.refreshNotificationInstallation.mockResolvedValue(ready);
    installations.bindNotificationInstallation.mockResolvedValue({ ...ready, accountBound: true });
    registration.confirmNotificationRegistration.mockResolvedValue(ready);
    trips.enrollNotificationTrip.mockResolvedValue({ expiresAtMs: 1000, status: "active", tripId });
  });

  // verify bounded setup and confirmation route projections
  it("starts and confirms registration with the installation capability", async () => {
    const app = createApp();
    const candidate = { attemptId, platform: "ios", target: "synthetic" };
    registration.startNotificationRegistration.mockResolvedValueOnce({ attemptId, status: "pending" });
    await request(app).post(NOTIFICATION_PATHS.registrationChallenge)
      .set(NOTIFICATION_CAPABILITY_HEADER, capability).send(candidate)
      .expect("Cache-Control", "no-store").expect(202, { body: { attemptId, status: "pending" }, wsfStatus: { offline: false } });
    expect(registration.startNotificationRegistration).toHaveBeenCalledWith(digest, candidate, expect.any(String));

    await request(app).post(NOTIFICATION_PATHS.confirm)
      .set(NOTIFICATION_CAPABILITY_HEADER, capability).send({ attemptId, nonce })
      .expect(200, { body: ready, wsfStatus: { offline: false } });
    expect(registration.confirmNotificationRegistration).toHaveBeenCalledWith(digest, { attemptId, nonce });
  });

  // verify the shared device capability guards read and mutation verbs
  it("protects installation lookup, renewal and revocation with a device capability", async () => {
    const app = createApp();
    await request(app).get(NOTIFICATION_PATHS.installation).expect(401);
    expect(installations.getNotificationInstallation).not.toHaveBeenCalled();
    await request(app).get(NOTIFICATION_PATHS.installation).set(NOTIFICATION_CAPABILITY_HEADER, capability)
      .expect("Cache-Control", "no-store").expect(200);
    expect(installations.getNotificationInstallation).toHaveBeenCalledWith(digest);
    const renew = { expectedInstallationId, expectedTokenRevision: 2, target: "synthetic" };
    await request(app).put(NOTIFICATION_PATHS.installation).set(NOTIFICATION_CAPABILITY_HEADER, capability).send(renew).expect(200);
    expect(installations.refreshNotificationInstallation).toHaveBeenCalledWith(digest, renew);
    await request(app).delete(NOTIFICATION_PATHS.installation).set(NOTIFICATION_CAPABILITY_HEADER, capability).send({ expectedInstallationId, expectedTokenRevision: 2 }).expect(204);
    expect(installations.revokeNotificationInstallation).toHaveBeenCalledWith(digest, { expectedInstallationId, expectedTokenRevision: 2 });
  });

  // verify attachment and detachment have the intended authentication boundaries
  it("requires an account only when attaching an installation", async () => {
    const app = createApp();
    const binding = { expectedInstallationId, expectedBindingRevision: 1 };
    await request(app).put(NOTIFICATION_PATHS.account).set(NOTIFICATION_CAPABILITY_HEADER, capability).send(binding).expect(401);
    await request(app).put(NOTIFICATION_PATHS.account).set("Authorization", "Bearer fixture").send(binding).expect(401);
    expect(installations.bindNotificationInstallation).not.toHaveBeenCalled();
    await request(app).put(NOTIFICATION_PATHS.account).set("Authorization", "Bearer fixture")
      .set(NOTIFICATION_CAPABILITY_HEADER, capability).send(binding).expect(200);
    expect(installations.bindNotificationInstallation).toHaveBeenCalledWith(digest, binding, "auth0|fixture", 123);
    await request(app).delete(NOTIFICATION_PATHS.account).set(NOTIFICATION_CAPABILITY_HEADER, capability).send(binding).expect(204);
    expect(installations.detachNotificationInstallation).toHaveBeenCalledWith(digest, binding);
  });

  // verify the anonymous trip routes accept only public crossing identity
  it("enrolls and stops a device trip with public identity fields only", async () => {
    const app = createApp();
    const hint = { expectedInstallationId, arrivalTerminalId: "3", departedAt: 1000, departureTerminalId: "2", vesselId: "7" };
    await request(app).put(NOTIFICATION_PATHS.currentTrip).set(NOTIFICATION_CAPABILITY_HEADER, capability)
      .send({ ...hint, latitude: 42 }).expect(400);
    expect(trips.enrollNotificationTrip).not.toHaveBeenCalled();
    await request(app).put(NOTIFICATION_PATHS.currentTrip).set(NOTIFICATION_CAPABILITY_HEADER, capability).send(hint).expect(200);
    expect(trips.enrollNotificationTrip).toHaveBeenCalledWith(digest, hint);
    await request(app).delete(NOTIFICATION_PATHS.currentTrip).set(NOTIFICATION_CAPABILITY_HEADER, capability).send({ tripId }).expect(204);
    expect(trips.stopNotificationTrip).toHaveBeenCalledWith(digest, { tripId });
  });

  // verify untrusted origins and unaccepted body encodings cannot request proof
  it("rejects foreign origins, compressed bodies and oversized setup before service work", async () => {
    const app = createApp();
    const candidate = { attemptId, platform: "web", target: "synthetic" };
    await request(app).post(NOTIFICATION_PATHS.registrationChallenge).set("Origin", "https://untrusted.example")
      .set(NOTIFICATION_CAPABILITY_HEADER, capability).send(candidate).expect(403);
    await request(app).post(NOTIFICATION_PATHS.registrationChallenge).set("Content-Type", "application/json").set("Content-Encoding", "gzip")
      .set(NOTIFICATION_CAPABILITY_HEADER, capability).send(gzipSync(JSON.stringify(candidate))).expect(415);
    await request(app).post(NOTIFICATION_PATHS.registrationChallenge).set(NOTIFICATION_CAPABILITY_HEADER, capability)
      .send({ ...candidate, target: "x".repeat(NOTIFICATION_MAX_BODY_BYTES) }).expect(413);
    expect(registration.startNotificationRegistration).not.toHaveBeenCalled();
  });
});
