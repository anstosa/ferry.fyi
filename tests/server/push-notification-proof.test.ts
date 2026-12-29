import { createHash } from "node:crypto";

import { Op } from "sequelize";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const policy = vi.hoisted(() => ({ getNotificationPolicy: vi.fn() }));
const status = vi.hoisted(() => ({
  notificationDequeued: vi.fn(),
  notificationFinished: vi.fn(),
  notificationQueued: vi.fn()
}));
const authorization = vi.hoisted(() => ({
  getNotificationAuthorization: vi.fn()
}));
const challenge = vi.hoisted(() => ({ findOne: vi.fn() }));
const storage = vi.hoisted(() => ({ withLockedInstallations: vi.fn() }));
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
vi.mock("~/models/Notifications", () => ({
  NotificationRegistrationChallenge: challenge
}));
vi.mock("~/services/notifications/installations", () => ({
  ...storage,
  // keep installation lifetime independent from destination quarantine
  isCurrentInstallation: (row: FixtureInstallation | undefined, now: Date) =>
    Boolean(
      row && row.expiresAt > now && row.providerProject === fixtureProject
    ),
  notificationDigest: (value: string) =>
    createHash("sha256").update(value).digest("hex"),
  notificationProject: () => fixtureProject
}));

import { sendNotificationRegistrationProof } from "../../server/lib/push";

const fixtureProject = "notification-fixture";

type FixtureInstallation = ReturnType<typeof fixtureInstallation>;

// provide a distinct installation for the requested capability or destination
const fixtureInstallation = (capabilityDigest: string, target: string) => ({
  id: "fixture-installation",
  capabilityDigest,
  expiresAt: new Date(Date.now() + 60_000),
  providerProject: fixtureProject,
  target,
  targetKind: "fcm-token",
  targetRejectedAt: null as Date | null,
  tokenRevision: 1
});

// create one queued proof with a fixed independent receipt nonce
const makeProof = () => ({
  attemptId: "8e8461d9-9111-4f44-a743-e8c995a77fa0",
  capabilityDigest: "fixture-digest",
  expiresAt: new Date(Date.now() + 20_000),
  nonce: "fixture-proof-nonce",
  providerProject: fixtureProject,
  target: "fixture-token"
});

describe("fixed notification proof at the final provider boundary", () => {
  const fetch = providerTransport;
  let installations: FixtureInstallation[];
  let pending: {
    expiresAt: Date;
    consumedAt: Date | null;
    nonceDigest: string;
    expectedTokenRevision: number | null;
    installationId: string | null;
  };
  let proof: ReturnType<typeof makeProof>;

  // install isolated persistence and physical transport fixtures
  beforeEach(() => {
    vi.clearAllMocks();
    vi.useFakeTimers({ toFake: ["Date"] });
    fetch.mockReset().mockResolvedValue(new Response(null, { status: 200 }));
    proof = makeProof();
    installations = [];
    pending = {
      consumedAt: null,
      expectedTokenRevision: null,
      expiresAt: proof.expiresAt,
      installationId: null,
      nonceDigest: createHash("sha256").update(proof.nonce).digest("hex")
    };
    challenge.findOne.mockImplementation(async ({ where }) => {
      return where.nonceDigest === pending.nonceDigest &&
        pending.consumedAt === where.consumedAt &&
        pending.expiresAt > where.expiresAt[Op.gt] &&
        pending.expiresAt === where.expiresAt[Op.eq]
        ? pending
        : null;
    });
    storage.withLockedInstallations.mockImplementation(
      (where, action) => {
        const [owner, destination] = where[Op.or];
        const locked = installations.filter(
          (row) =>
            row.capabilityDigest === owner.capabilityDigest ||
            (row.target === destination.target &&
              row.targetKind === destination.targetKind &&
              row.providerProject === destination.providerProject)
        );
        return action(locked, { LOCK: { UPDATE: "UPDATE" } });
      }
    );
    policy.getNotificationPolicy.mockResolvedValue({ paused: false });
    authorization.getNotificationAuthorization.mockResolvedValue(
      "fixture-bearer"
    );
  });

  // restore process globals after the isolated fixture
  afterEach(() => {
    vi.useRealTimers();
  });

  // inspect the actual fixed fcm request before returning fixture acceptance
  it("uses visible provider fields, one valid nonce and a bounded request", async () => {
    await expect(sendNotificationRegistrationProof(proof)).resolves.toEqual({
      providerSubmission: "accepted"
    });
    const [url, options] = fetch.mock.calls[0];
    expect(url).toBe(
      "https://fcm.googleapis.com/v1/projects/notification-fixture/messages:send"
    );
    expect(JSON.parse(String(options?.body))).toMatchObject({
      message: {
        android: { ttl: "20s" },
        data: {
          attemptId: proof.attemptId,
          nonce: proof.nonce,
          type: "notification-registration-proof",
          url: "/"
        },
        notification: { title: "Set up Ferry FYI notifications" },
        token: proof.target,
        webpush: { headers: { TTL: "20" } }
      }
    });
    expect(String(options?.body)).not.toContain(proof.capabilityDigest);
  });

  // prove that stale queued work cannot reach the transport
  it.each(["expired", "consumed", "superseded nonce", "changed revision"])(
    "suppresses a queued proof when %s",
    async (reason) => {
      await expect(
        sendNotificationRegistrationProof({
          ...proof,
          attemptId: "prior-proof"
        })
      ).resolves.toEqual({ providerSubmission: "accepted" });
      const entered = Promise.withResolvers<void>();
      const read = Promise.withResolvers<void>();
      const takeCustody =
        storage.withLockedInstallations.getMockImplementation()!;
      // hold the next turn just before the fresh database reads
      storage.withLockedInstallations.mockImplementationOnce(
        async (...args) => {
          entered.resolve();
          await read.promise;
          return takeCustody(...args);
        }
      );
      const delivery = sendNotificationRegistrationProof(proof);
      try {
        await entered.promise;
        // change only the state represented by this scenario
        if (reason === "expired") {
          vi.setSystemTime(new Date(proof.expiresAt.getTime() + 1));
        } else if (reason === "consumed") {
          pending.consumedAt = new Date();
        } else if (reason === "superseded nonce") {
          pending.nonceDigest = "another-pending-nonce-digest";
        } else {
          pending.installationId = "fixture-installation";
          pending.expectedTokenRevision = 1;
          installations.push({
            ...fixtureInstallation(proof.capabilityDigest, "different-token"),
            tokenRevision: 2
          });
        }
      } finally {
        // always release the pending custody read
        read.resolve();
      }
      await expect(delivery).resolves.toEqual({
        providerSubmission: "not-submitted",
        reason: "unavailable"
      });
      expect(fetch).toHaveBeenCalledOnce();
    }
  );

  // suppress setup traffic to a rejected destination owned by another capability
  it("refuses a quarantined proof target before any provider request", async () => {
    installations.push({
      ...fixtureInstallation("different-capability-digest", proof.target),
      targetRejectedAt: new Date()
    });
    await expect(sendNotificationRegistrationProof(proof)).resolves.toEqual({
      providerSubmission: "not-submitted",
      reason: "unavailable"
    });
    expect(fetch).not.toHaveBeenCalled();
    expect(challenge.findOne).not.toHaveBeenCalled();
  });

  // retain capability for proof sent to a different destination
  it("sends a replacement proof for a current quarantined installation", async () => {
    const quarantined = {
      ...fixtureInstallation(proof.capabilityDigest, "rejected-old-token"),
      targetRejectedAt: new Date()
    };
    installations.push(quarantined);
    pending.installationId = quarantined.id;
    pending.expectedTokenRevision = quarantined.tokenRevision;
    await expect(sendNotificationRegistrationProof(proof)).resolves.toEqual({
      providerSubmission: "accepted"
    });
    expect(fetch).toHaveBeenCalledOnce();
    expect(JSON.parse(String(fetch.mock.calls[0][1]?.body)).message.token).toBe(
      proof.target
    );
  });

  // avoid retry when transport cannot establish whether fcm accepted the proof
  it("leaves an interrupted request unknown without resubmitting", async () => {
    fetch.mockRejectedValueOnce(new Error("fixture connection reset"));
    await expect(sendNotificationRegistrationProof(proof)).resolves.toEqual({
      providerSubmission: "unknown",
      reason: "unavailable"
    });
    expect(fetch).toHaveBeenCalledOnce();
    expect(status.notificationFinished).toHaveBeenCalledWith("unknown");
  });

  // enforce the policy again before a definite provider retry
  it("honors a pause before retrying a definitive rejection", async () => {
    fetch.mockResolvedValueOnce(new Response(null, { status: 429 }));
    policy.getNotificationPolicy
      .mockResolvedValueOnce({ paused: false })
      .mockResolvedValueOnce({ paused: true });
    await expect(sendNotificationRegistrationProof(proof)).resolves.toEqual({
      providerSubmission: "not-submitted",
      reason: "paused"
    });
    expect(fetch).toHaveBeenCalledOnce();
    expect(challenge.findOne).toHaveBeenCalledTimes(2);
    expect(policy.getNotificationPolicy).toHaveBeenCalledTimes(2);
  });
});
