import { beforeEach, describe, expect, it, vi } from "vitest";

const policy = vi.hoisted(() => ({ getNotificationPolicy: vi.fn() }));
const status = vi.hoisted(() => ({
  notificationDequeued: vi.fn().mockResolvedValue(undefined),
  notificationFinished: vi.fn().mockResolvedValue(undefined),
  notificationQueued: vi.fn().mockResolvedValue(undefined)
}));
const authorization = vi.hoisted(() => ({
  getNotificationAuthorization: vi.fn()
}));
const devices = vi.hoisted(() => ({
  rejectInstallationTarget: vi.fn(),
  withLockedInstallations: vi.fn()
}));
const prefs = vi.hoisted(() => ({ isAccountPushAuthorized: vi.fn() }));
const providerTransport = vi.hoisted(() => vi.fn<typeof globalThis.fetch>());
vi.mock("../../server/lib/firebaseTransport", async () => {
  const { openFixtureFirebaseRequest } =
    await import("./notification-firebase-transport-fixture");
  return {
    openFirebaseRequest: (endpoint: URL, authorization: string) =>
      openFixtureFirebaseRequest(providerTransport, endpoint, authorization)
  };
});
vi.mock("~/lib/admin/notificationPolicy", () => policy);
vi.mock("~/lib/admin/notificationStatus", () => status);
vi.mock("~/services/notifications/providerAuthorization", () => authorization);
vi.mock("~/services/notifications/installations", () => ({
  ...devices,
  isReadyInstallation: (device?: { targetRejectedAt: Date | null }) =>
    device?.targetRejectedAt === null,
  notificationProject: () => "notification-fixture"
}));
vi.mock("~/services/notifications/recipients", () => prefs);

import { sendPush } from "../../server/lib/push";

// capture a verified binding without carrying its current target
const makeWork = () => ({
  kind: "account" as const,
  scope: { kind: "admin" as const },
  subject: "fixture",
  installationId: "fixture-device",
  tokenRevision: 2,
  bindingRevision: 3,
  data: { body: "Fixture body", title: "Fixture title", url: "/" },
  expiresAt: new Date(Date.now() + 30_000)
});

describe("final push provider boundary", () => {
  const physical = providerTransport;
  const device = {
    subject: "fixture",
    tokenRevision: 2,
    bindingRevision: 3,
    target: "ready-target",
    providerProject: "notification-fixture",
    expiresAt: new Date(Date.now() + 120_000),
    targetRejectedAt: null as Date | null
  };

  // isolate all storage, credentials and physical transport
  beforeEach(() => {
    vi.clearAllMocks();
    physical
      .mockReset()
      .mockImplementation(async () => new Response(null, { status: 200 }));
    policy.getNotificationPolicy.mockResolvedValue({ paused: false });
    authorization.getNotificationAuthorization.mockResolvedValue(
      "synthetic-access"
    );
    prefs.isAccountPushAuthorized.mockResolvedValue(true);
    Object.assign(device, { targetRejectedAt: null, tokenRevision: 2 });
    // persist quarantine on the exact locked fixture generation
    devices.rejectInstallationTarget.mockImplementation(async (row) => {
      row.targetRejectedAt = new Date();
      return row;
    });
    devices.withLockedInstallations.mockImplementation(async (_where, action) =>
      action([device], {})
    );
  });

  // exercise one accepted request and inspect the actual provider envelope
  it("submits the current verified target without account identifiers", async () => {
    await expect(sendPush(makeWork())).resolves.toEqual({
      providerSubmission: "accepted"
    });
    expect(policy.getNotificationPolicy).toHaveBeenCalledOnce();
    const [, request] = physical.mock.calls[0];
    expect(JSON.parse(String(request?.body)).message).toMatchObject({
      token: "ready-target",
      notification: { title: "Fixture title", body: "Fixture body" }
    });
    expect(String(request?.body)).not.toContain("userId");
    expect(status.notificationFinished).toHaveBeenCalledWith("accepted");
  });

  // preserve useful delivery when encoding crosses a whole ttl second
  it("recomputes ttl when the first payload crosses a deadline second", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      const start = Date.now();
      const work = makeWork();
      Object.defineProperty(work.data, "title", {
        enumerable: true,
        // advance only to the next millisecond during payload construction
        get() {
          vi.setSystemTime(start + 1);
          return "Fixture title";
        }
      });
      await expect(sendPush(work)).resolves.toEqual({
        providerSubmission: "accepted"
      });
      expect(physical).toHaveBeenCalledOnce();
      const [, request] = physical.mock.calls[0];
      expect(JSON.parse(String(request?.body)).message).toMatchObject({
        android: { ttl: "29s" },
        apns: {
          headers: {
            "apns-expiration": String(Math.floor(work.expiresAt.getTime() / 1000))
          }
        },
        webpush: { headers: { TTL: "29" } }
      });
    } finally {
      vi.useRealTimers();
    }
  });

  // policy and provider availability fail closed at the physical boundary
  it("suppresses attempts when paused, unreadable or unconfigured", async () => {
    policy.getNotificationPolicy
      .mockResolvedValueOnce({ paused: true })
      .mockRejectedValueOnce(new Error("fixture"));
    await expect(sendPush(makeWork())).resolves.toMatchObject({
      reason: "paused"
    });
    await expect(sendPush(makeWork())).resolves.toMatchObject({
      reason: "unavailable"
    });
    authorization.getNotificationAuthorization.mockResolvedValueOnce(undefined);
    await expect(sendPush(makeWork())).resolves.toMatchObject({
      reason: "unavailable"
    });
    expect(physical).not.toHaveBeenCalled();
  });

  // suppress a later physical retry when the pause changes in backoff
  it("rechecks pause immediately before retrying a definitive rejection", async () => {
    physical.mockResolvedValueOnce(new Response(null, { status: 429 }));
    policy.getNotificationPolicy
      .mockResolvedValueOnce({ paused: false })
      .mockResolvedValueOnce({ paused: true });
    await expect(sendPush(makeWork())).resolves.toMatchObject({
      reason: "paused"
    });
    expect(physical).toHaveBeenCalledOnce();
    expect(devices.withLockedInstallations).toHaveBeenCalledTimes(2);
  });

  // task drain aborts the pending retry timer
  it("cancels retry wait at shutdown and does not start another request", async () => {
    const controller = new AbortController();
    const stillOwned = Object.assign(() => !controller.signal.aborted, {
      signal: controller.signal
    });
    physical.mockImplementationOnce(async () => {
      controller.abort();
      return new Response(null, { status: 503 });
    });
    await expect(
      sendPush({ ...makeWork(), stillOwned })
    ).resolves.toMatchObject({ reason: "unavailable" });
    expect(physical).toHaveBeenCalledOnce();
  });

  // only structured permanent destination evidence quarantines the locked target
  it("quarantines an exact permanent rejection and preserves a rotated target after a malformed request", async () => {
    physical.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          error: {
            details: [
              {
                "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
                errorCode: "UNREGISTERED"
              }
            ]
          }
        }),
        { status: 404 }
      )
    );
    await expect(sendPush(makeWork())).resolves.toMatchObject({
      reason: "failed"
    });
    expect(devices.rejectInstallationTarget).toHaveBeenCalledWith(device, {});
    await expect(sendPush(makeWork())).resolves.toMatchObject({
      reason: "unavailable"
    });
    await expect(
      sendPush({ ...makeWork(), tokenRevision: 1 })
    ).resolves.toMatchObject({ reason: "unavailable" });
    expect(physical).toHaveBeenCalledOnce();
    // simulate a verified replacement before testing a malformed payload response
    Object.assign(device, { targetRejectedAt: null, tokenRevision: 3 });
    physical.mockResolvedValueOnce(new Response(null, { status: 400 }));
    await expect(
      sendPush({ ...makeWork(), tokenRevision: 3 })
    ).resolves.toMatchObject({ reason: "failed" });
    expect(devices.rejectInstallationTarget).toHaveBeenCalledOnce();
    expect(device.targetRejectedAt).toBeNull();
  });
});
