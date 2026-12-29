// @vitest-environment jsdom

import {
  NOTIFICATION_PATHS,
  NOTIFICATION_REGISTRATION_PROOF_TYPE
} from "shared/contracts/notifications";
import { afterEach, describe, expect, it, vi } from "vitest";

import type {
  NotificationAdapter,
  NotificationDeviceState,
  NotificationStorage
} from "../../client/lib/notificationAdapter";
import {
  NotificationApiError,
  type NotificationRequest,
  notificationResponse} from "../../client/lib/notificationApi";
import {
  createNotificationRuntime,
  notificationTripKey
} from "../../client/lib/notificationRuntime";
import { requestNotificationPermission } from "../../client/lib/push";

const capability = "A".repeat(43);
const nonce = `${"B".repeat(42)}A`;
const id = "5720fce4-b932-4fb4-b0ce-85ee0671ba25";
const crossing = {
  vesselId: "7",
  departureTerminalId: "14",
  arrivalTerminalId: "5",
  departedAt: 1_780_000_000
};

// prepare a committed synthetic installation response
const ready = (revision = 1, accountBound = false) => ({
  status: "ready" as const,
  installationId: id,
  tokenRevision: 1,
  bindingRevision: revision,
  accountBound,
  expiresAtMs: Date.now() + 24 * 60 * 60_000
});

// retain one shared mutation record for simulated app windows
const storageFixture = (
  initial: NotificationDeviceState | null
): NotificationStorage => {
  let state = initial;
  return {
    read: async () => state,
    update: async (change) => {
      state = change(state);
      return state;
    }
  };
};

// isolate transport and OS permission from the real runtime queue
const nativeFixture = (
  initial: NotificationDeviceState | null = null,
  shared?: NotificationStorage,
  currentSubject?: () => Promise<string | null | undefined>
) => {
  const publish = vi.fn();
  const ports = vi.fn();
  const storage = shared ?? storageFixture(initial);
  const adapter: NotificationAdapter = {
    platform: "android",
    permission: vi.fn(async () => "granted"),
    requestPermission: vi.fn(async () => "granted"),
    target: vi.fn(async () => "test-provider-destination"),
    listen: vi.fn(async () => () => undefined)
  };
  const runtime = createNotificationRuntime({
    adapter,
    storage,
    api: ports as NotificationRequest,
    publish,
    openUrl: vi.fn(),
    currentSubject
  });
  return { adapter, storage, ports, publish, runtime };
};

describe("notification device runtime", () => {
  // restore fixture permission and connectivity properties
  afterEach(() => vi.unstubAllGlobals());

  it("requests browser permission only from an explicit gesture", async () => {
    const prompt = vi.fn().mockResolvedValue("granted");
    vi.stubGlobal("Notification", {
      permission: "default",
      requestPermission: prompt
    });
    const { runtime, adapter, ports } = nativeFixture();
    vi.mocked(adapter.permission).mockResolvedValue("prompt");
    await runtime.refresh();
    expect(ports).not.toHaveBeenCalled();
    expect(adapter.requestPermission).not.toHaveBeenCalled();
    expect(prompt).not.toHaveBeenCalled();
    await expect(requestNotificationPermission()).resolves.toBe(true);
    expect(prompt).toHaveBeenCalledOnce();
  });

  it("persists the attempt before post and does not downgrade a racing proof", async () => {
    const { adapter, ports, storage, publish, runtime } = nativeFixture();
    const held = Promise.withResolvers<unknown>();
    let device = false;
    ports.mockImplementation(async (method, path, _capability, body) => {
      if (path === NOTIFICATION_PATHS.registrationChallenge) {
        expect(adapter.listen).toHaveBeenCalledOnce();
        expect((await storage.read())?.attempt?.attemptId).toBe(body.attemptId);
        return held.promise;
      }
      if (path === NOTIFICATION_PATHS.confirm) {
        device = true;
        return ready();
      }
      return device && method === "GET" ? ready() : { status: "unregistered" };
    });
    const started = runtime.refresh();
    await vi.waitFor(() =>
      expect(ports).toHaveBeenCalledWith(
        "POST",
        NOTIFICATION_PATHS.registrationChallenge,
        expect.any(String),
        expect.any(Object)
      )
    );
    const attempt = (await storage.read())!.attempt!;
    const listener = vi.mocked(adapter.listen).mock.calls[0][0];
    listener.receipt({
      type: NOTIFICATION_REGISTRATION_PROOF_TYPE,
      attemptId: attempt.attemptId,
      nonce
    });
    await vi.waitFor(async () =>
      expect((await storage.read())?.ready?.status).toBe("ready")
    );
    held.resolve({ status: "pending", attemptId: attempt.attemptId });
    await started;
    expect(publish).toHaveBeenLastCalledWith(
      expect.objectContaining({ status: "ready" })
    );
    expect((await storage.read())?.attempt).toBeUndefined();
  });

  // retain the original trip and proof through destination quarantine
  it.each(["pending replacement", "new replacement", "stopped trip"] as const)(
    "recovers a rejected target with a %s without another trip enrollment",
    async (replacement) => {
      const original = ready();
      const rejected = { ...original, status: "target-rejected" };
      const rotated = { ...original, tokenRevision: 2 };
      const trip = {
        status: "active" as const,
        tripId: id,
        key: notificationTripKey(crossing),
        expiresAtMs: Date.now() + 60_000
      };
      const target = "new-provider-destination";
      const inProgress = replacement !== "new replacement";
      const stopWhileRejected = replacement === "stopped trip";
      const { adapter, ports, publish, runtime, storage } = nativeFixture({
        capability,
        target: "test-provider-destination",
        ready: original,
        trip,
        attempt: inProgress
          ? {
              attemptId: id,
              expectedInstallationId: id,
              expectedTokenRevision: 1,
              started: true,
              target,
              expiresAtMs: Date.now() + 60_000
            }
          : undefined
      });
      let received = false;
      ports.mockImplementation(async (method, path, _capability, body) => {
        // reflect only the proved replacement as ready
        if (path === NOTIFICATION_PATHS.installation && method === "GET") {
          return received ? rotated : rejected;
        }
        // keep the proof independently pending until the platform receipt appears
        if (path === NOTIFICATION_PATHS.registrationChallenge) {
          expect(body).toMatchObject({
            expectedInstallationId: id,
            expectedTokenRevision: 1,
            target
          });
          return { attemptId: body.attemptId, status: "pending" };
        }
        // explicit Stop retains the exact enrolled trip and capability context
        if (path === NOTIFICATION_PATHS.currentTrip) {
          expect(method).toBe("DELETE");
          expect(body).toEqual({ tripId: trip.tripId });
          return undefined;
        }
        expect(path).toBe(NOTIFICATION_PATHS.confirm);
        received = true;
        vi.mocked(adapter.target).mockResolvedValue(target);
        return rotated;
      });
      await runtime.refresh();
      expect(publish).toHaveBeenLastCalledWith(expect.objectContaining({
        status: inProgress ? "pending" : "unavailable",
        accountReady: false,
        trip
      }));
      expect((await storage.read())?.ready).toEqual(rejected);
      expect(ports.mock.calls.map(([method]) => method)).toEqual(["GET"]);
      // a fresh provider token can start proof using the saved capability generation
      if (!inProgress) {
        vi.mocked(adapter.target).mockResolvedValue(target);
        await runtime.refresh();
      }
      // keep an explicit stop effective through the replacement receipt
      if (stopWhileRejected) {
        await runtime.stopTrip(trip.tripId);
        expect((await storage.read())?.trip).toBeUndefined();
      }
      const attempt = (await storage.read())?.attempt;
      expect(attempt).toMatchObject({
        ...(inProgress ? { attemptId: id } : {}),
        target,
        started: true
      });
      const listener = vi.mocked(adapter.listen).mock.calls[0][0];
      listener.receipt({
        type: NOTIFICATION_REGISTRATION_PROOF_TYPE,
        attemptId: attempt!.attemptId,
        nonce
      });
      const expectedTrip = stopWhileRejected ? undefined : trip;
      await vi.waitFor(() => expect(publish).toHaveBeenLastCalledWith(
        expectedTrip
          ? expect.objectContaining({ status: "ready", trip: expectedTrip })
          : expect.objectContaining({ status: "ready", stoppedTripKey: trip.key })
      ));
      expect(await storage.read()).toMatchObject({
        capability,
        target,
        ready: rotated
      });
      expect((await storage.read())?.trip).toEqual(expectedTrip);
      // a resumed foreground match cannot re-enroll the stopped crossing
      if (stopWhileRejected) {
        await expect(runtime.enrollTrip(crossing)).resolves.toBeUndefined();
      }
      expect((await storage.read())?.attempt).toBeUndefined();
      expect(adapter.requestPermission).not.toHaveBeenCalled();
      expect(
        ports.mock.calls.filter(([, path]) => path === NOTIFICATION_PATHS.currentTrip)
      ).toHaveLength(stopWhileRejected ? 1 : 0);
    }
  );

  it("refreshes a verified destination without prompting and enrolls an anonymous trip only after commit", async () => {
    const { runtime, adapter, ports, publish, storage } = nativeFixture({
      capability,
      target: "test-provider-destination",
      ready: ready()
    });
    const held = Promise.withResolvers<unknown>();
    ports.mockImplementation(async (_method, path) =>
      path === NOTIFICATION_PATHS.currentTrip ? held.promise : ready()
    );
    await runtime.refresh();
    const trip = runtime.enrollTrip(crossing);
    await vi.waitFor(() =>
      expect(ports).toHaveBeenCalledWith(
        "PUT",
        NOTIFICATION_PATHS.currentTrip,
        capability,
        { ...crossing, expectedInstallationId: id }
      )
    );
    expect(publish.mock.calls.at(-1)?.[0].trip).toBeUndefined();
    expect(adapter.requestPermission).not.toHaveBeenCalled();
    held.resolve({
      status: "active",
      tripId: id,
      expiresAtMs: Date.now() + 120_000
    });
    await expect(trip).resolves.toMatchObject({ tripId: id });
    await expect(runtime.enrollTrip(crossing)).resolves.toMatchObject({
      tripId: id
    });
    expect(
      ports.mock.calls.filter(
        ([, path]) => path === NOTIFICATION_PATHS.currentTrip
      )
    ).toHaveLength(1);
    expect((await storage.read())?.trip?.key).toBe(
      notificationTripKey(crossing)
    );
  });

  it("waits for an in-flight bind and exact detach before logout can complete", async () => {
    const { runtime, ports, storage } = nativeFixture({
      capability,
      target: "test-provider-destination",
      ready: ready()
    });
    const bind = Promise.withResolvers<unknown>();
    const drop = Promise.withResolvers<unknown>();
    let committed = ready();
    ports.mockImplementation(async (method, path) => {
      if (path === NOTIFICATION_PATHS.account && method === "PUT") {
        await bind.promise;
        committed = ready(2, true);
        return committed;
      }
      // keep logout pending while the fixture holds the detach
      if (path === NOTIFICATION_PATHS.account && method === "DELETE") {
        return drop.promise;
      }
      return committed;
    });
    runtime.setAuth({ subject: "rider", token: async () => "token" });
    await vi.waitFor(() =>
      expect(ports).toHaveBeenCalledWith(
        "PUT",
        NOTIFICATION_PATHS.account,
        capability,
        { expectedInstallationId: id, expectedBindingRevision: 1 },
        "token"
      )
    );
    const done = vi.fn();
    const loggingOut = runtime.detach("rider").then(done);
    expect(done).not.toHaveBeenCalled();
    bind.resolve(undefined);
    await vi.waitFor(() =>
      expect(ports).toHaveBeenCalledWith(
        "DELETE",
        NOTIFICATION_PATHS.account,
        capability,
        { expectedInstallationId: id, expectedBindingRevision: 2 }
      )
    );
    expect(done).not.toHaveBeenCalled();
    drop.resolve(undefined);
    await loggingOut;
    expect(done).toHaveBeenCalledOnce();
    expect((await storage.read())?.binding).toBeUndefined();
  });

  it("leaves a failed offline detach pending and never rebinds before reconciliation", async () => {
    const { runtime, storage, ports } = nativeFixture({
      capability,
      target: "test-provider-destination",
      ready: ready(2, true),
      binding: { subject: "rider", revision: 2 }
    });
    vi.stubGlobal("navigator", { onLine: false });
    await runtime.detach("rider", true);
    expect(ports).not.toHaveBeenCalled();
    expect((await storage.read())?.pendingDetach).toMatchObject({
      installationId: id,
      revision: 2
    });
    ports.mockImplementation(async (method) => {
      // leave the local receipt pending when the server cannot confirm
      if (method === "DELETE") {
        throw new NotificationApiError(503, "unavailable");
      }
      return ready(2, true);
    });
    runtime.setAuth({ subject: "other", token: async () => "token" });
    await runtime.refresh();
    expect(
      ports.mock.calls.some(
        ([method, path]) =>
          method === "PUT" && path === NOTIFICATION_PATHS.account
      )
    ).toBe(false);
    expect((await storage.read())?.pendingDetach).toMatchObject({
      installationId: id,
      revision: 2
    });
  });

  it("never detaches a newer account when a stale shared-window session wakes", async () => {
    const shared = storageFixture({
      capability,
      target: "test-provider-destination",
      ready: ready(3, true),
      binding: { subject: "new", revision: 3 }
    });
    const old = nativeFixture(null, shared);
    const current = nativeFixture(null, shared);
    old.ports.mockResolvedValue(ready(3, true));
    current.ports.mockResolvedValue(ready(3, true));
    current.runtime.setAuth({ subject: "new", token: async () => "new-token" });
    old.runtime.setAuth({ subject: "old", token: async () => "old-token" });
    await Promise.all([old.runtime.refresh(), current.runtime.refresh()]);
    await old.runtime.detach("old");
    expect(
      old.ports.mock.calls.some(
        ([, path]) => path === NOTIFICATION_PATHS.account
      )
    ).toBe(false);
    expect((await shared.read())?.binding).toEqual({
      subject: "new",
      revision: 3
    });
  });

  it.each([null, "bob"])(
    "reconciles a cold Alice binding before using definitive auth %s",
    async (subject) => {
      const { runtime, ports, storage } = nativeFixture(
        {
          capability,
          target: "test-provider-destination",
          ready: ready(2, true),
          binding: { subject: "alice", revision: 2 }
        },
        undefined,
        async () => subject
      );
      const remote = { committed: ready(2, true) };
      const drop = Promise.withResolvers<void>();
      // hold server detach to prove the exact local receipt precedes submission
      ports.mockImplementation(async (method, path, _capability, body) => {
        // bob cannot bind while alice is still attached
        if (path === NOTIFICATION_PATHS.account && method === "PUT") {
          expect(remote.committed.accountBound).toBe(false);
          remote.committed = ready(4, true);
        }
        // record only the old generation and binding revision
        if (path === NOTIFICATION_PATHS.account && method === "DELETE") {
          expect(body).toEqual({
            expectedInstallationId: id,
            expectedBindingRevision: 2
          });
          expect((await storage.read())?.pendingDetach).toMatchObject({
            installationId: id,
            revision: 2,
            subject: "alice"
          });
          return drop.promise.then(() => {
            remote.committed = ready(3);
            return remote.committed;
          });
        }
        return remote.committed;
      });
      runtime.setAuth(
        subject ? { subject, token: async () => "bob-token" } : null
      );
      await vi.waitFor(() =>
        expect(ports).toHaveBeenCalledWith(
          "DELETE",
          NOTIFICATION_PATHS.account,
          capability,
          expect.any(Object)
        )
      );
      expect(
        ports.mock.calls.some(
          ([method, path]) =>
            method === "PUT" && path === NOTIFICATION_PATHS.account
        )
      ).toBe(false);
      drop.resolve();
      await runtime.refresh();
      expect((await storage.read())?.pendingDetach).toBeUndefined();
      expect((await storage.read())?.binding?.subject ?? null).toBe(subject);
    }
  );

  it.each([null, "alice"])(
    "ignores stale window auth %s while the shared session owns Bob",
    async (subject) => {
      const { ports, runtime, storage } = nativeFixture(
        {
          capability,
          target: "test-provider-destination",
          ready: ready(3, true),
          binding: { subject: "bob", revision: 3 }
        },
        undefined,
        async () => "bob"
      );
      ports.mockResolvedValue(ready(3, true));
      runtime.setAuth(
        subject ? { subject, token: async () => "alice-token" } : null
      );
      await runtime.refresh();
      // subjectless forced logout requires the same current session
      await runtime.detach(undefined, true);
      expect(
        ports.mock.calls.some(([, path]) => path === NOTIFICATION_PATHS.account)
      ).toBe(false);
      expect((await storage.read())?.binding?.subject).toBe("bob");
      expect((await storage.read())?.pendingDetach).toBeUndefined();
    }
  );

  it("retains an offline cold exit and fences the delayed old bind on reconnect", async () => {
    const trip = {
      status: "active" as const,
      tripId: id,
      key: notificationTripKey(crossing),
      expiresAtMs: Date.now() + 60_000
    };
    const { runtime, ports, publish, storage } = nativeFixture(
      {
        capability,
        target: "test-provider-destination",
        ready: ready(),
        bindingAttempt: { subject: "alice", expectedRevision: 1 },
        trip
      },
      undefined,
      async () => null
    );
    const network = { onLine: false };
    vi.stubGlobal("navigator", network);
    runtime.setAuth(null);
    await runtime.refresh();
    expect(ports).not.toHaveBeenCalled();
    expect(publish).toHaveBeenLastCalledWith(
      expect.objectContaining({ accountReady: false, trip })
    );
    expect((await storage.read())?.pendingDetach).toMatchObject({
      installationId: id,
      subject: "alice",
      expectedUnboundRevision: 1,
      revision: 2
    });
    let committed = ready();
    // the empty detach advances the revision the old put already captured
    ports.mockImplementation(async (method, path, _capability, body) => {
      // fence exactly the pending initial bind
      if (method === "DELETE" && path === NOTIFICATION_PATHS.account) {
        expect(body).toEqual({
          expectedInstallationId: id,
          expectedBindingRevision: 1
        });
        committed = ready(2);
      }
      return committed;
    });
    network.onLine = true;
    await runtime.refresh();
    expect(committed.bindingRevision).toBe(2);
    expect((await storage.read())?.pendingDetach).toBeUndefined();
    expect((await storage.read())?.trip).toEqual(trip);
  });

  it("detaches only the staged binding if the old bind wins the empty fence", async () => {
    const { runtime, ports, storage } = nativeFixture(
      {
        capability,
        target: "test-provider-destination",
        ready: ready(),
        bindingAttempt: { subject: "alice", expectedRevision: 1 }
      },
      undefined,
      async () => null
    );
    const requests: unknown[] = [];
    let committed = ready();
    // force Alice's old bind to commit just ahead of the fence
    ports.mockImplementation(async (method, path, _capability, body) => {
      // the second delete must use the inferred old binding revision
      if (method === "DELETE" && path === NOTIFICATION_PATHS.account) {
        requests.push(body);
        // the first delete sees the exact unbound revision already consumed
        if (requests.length === 1) {
          committed = ready(2, true);
          throw new NotificationApiError(409, "conflict");
        }
        committed = ready(3);
      }
      return committed;
    });
    runtime.setAuth(null);
    await runtime.refresh();
    expect(requests).toEqual([
      { expectedInstallationId: id, expectedBindingRevision: 1 },
      { expectedInstallationId: id, expectedBindingRevision: 2 }
    ]);
    expect((await storage.read())?.pendingDetach).toBeUndefined();
  });

  it("never rebases an old detach onto a replacement with matching revisions", async () => {
    const installationId = "20571bd3-e724-4c78-99a3-7defabba5e24";
    const { runtime, ports, storage } = nativeFixture(
      {
        capability,
        target: "test-provider-destination",
        ready: ready(2, true),
        binding: { installationId: id, subject: "alice", revision: 2 }
      },
      undefined,
      async () => null
    );
    ports.mockImplementation(async (method, path, _capability, body) =>
      path === NOTIFICATION_PATHS.registrationChallenge && method === "POST"
        ? { status: "pending", attemptId: body.attemptId }
        : { ...ready(2, true), installationId }
    );
    runtime.setAuth(null);
    await runtime.refresh();
    expect(
      ports.mock.calls.some(([, path]) => path === NOTIFICATION_PATHS.account)
    ).toBe(false);
    expect((await storage.read())?.pendingDetach).toBeUndefined();
    expect((await storage.read())?.attempt?.expectedInstallationId).toBe(
      installationId
    );
  });

  it("permits a fresh sign-in to restore the same account after logout", async () => {
    const { storage, ports, runtime } = nativeFixture({
      capability,
      target: "test-provider-destination",
      ready: ready(2, true),
      binding: { subject: "rider", revision: 2 }
    });
    let committed = ready(2, true);
    ports.mockImplementation(async (method, path) => {
      if (path === NOTIFICATION_PATHS.account && method === "DELETE") {
        committed = ready(3);
        return null;
      }
      if (path === NOTIFICATION_PATHS.account && method === "PUT") {
        committed = ready(4, true);
      }
      return committed;
    });
    runtime.setAuth({ subject: "rider", token: async () => "old-token" });
    await runtime.refresh();
    await runtime.detach("rider");
    runtime.setAuth(null);
    runtime.setAuth({ subject: "rider", token: async () => "new-token" });
    await vi.waitFor(async () =>
      expect((await storage.read())?.binding).toEqual({
        installationId: id,
        subject: "rider",
        revision: 4
      })
    );
    expect(ports).toHaveBeenCalledWith(
      "PUT",
      NOTIFICATION_PATHS.account,
      capability,
      { expectedInstallationId: id, expectedBindingRevision: 3 },
      "new-token"
    );
  });

  it("creates a strict v4 setup attempt in a webview without randomUUID", async () => {
    const random = crypto.getRandomValues.bind(crypto);
    vi.stubGlobal("crypto", { getRandomValues: random });
    const { runtime, ports } = nativeFixture();
    ports.mockImplementation(async (method, _path, _capability, body) =>
      method === "POST"
        ? { status: "pending", attemptId: body.attemptId }
        : { status: "unregistered" }
    );
    await runtime.refresh();
    expect(ports).toHaveBeenCalledWith(
      "POST",
      NOTIFICATION_PATHS.registrationChallenge,
      expect.any(String),
      {
        attemptId: expect.stringMatching(
          /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/u
        ),
        platform: "android",
        target: "test-provider-destination"
      }
    );
  });

  it("keeps a definitive unsent setup truthful through cooldown and starts a new attempt after it", async () => {
    const { runtime, ports, publish, storage } = nativeFixture();
    const now = Date.now();
    const retryAtMs = now + 120_000;
    const attempts: string[] = [];
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(now);
    // only the first setup attempt has a definite no-send disposition
    ports.mockImplementation(async (method, _path, _capability, body) => {
      // reads observe no confirmed installation
      if (method === "GET") {
        return { status: "unregistered" };
      }
      attempts.push(body.attemptId);
      // pause retains the original cooldown and attempt id
      if (attempts.length === 1) {
        return notificationResponse(503, {
          error: "paused",
          proofDisposition: "not-submitted",
          retryAtMs
        });
      }
      return { status: "pending", attemptId: body.attemptId };
    });
    try {
      await runtime.refresh();
      await runtime.refresh();
      expect(attempts).toHaveLength(1);
      expect(publish).toHaveBeenLastCalledWith(
        expect.objectContaining({ status: "paused" })
      );
      expect((await storage.read())?.attempt).toMatchObject({
        unsent: { status: "paused", retryAtMs }
      });
      vi.setSystemTime(retryAtMs + 1);
      await runtime.refresh();
      expect(attempts).toHaveLength(2);
      expect(attempts[0]).not.toBe(attempts[1]);
      expect((await storage.read())?.attempt).toMatchObject({ started: true });
    } finally {
      vi.useRealTimers();
    }
  });

  it("uses the original attempt for an ambiguous response and only accepts its own pending receipt", async () => {
    const { runtime, ports, publish, storage } = nativeFixture();
    const attempts: string[] = [];
    // the same proof remains eligible for a later receipt
    ports.mockImplementation(async (method, _path, _capability, body) => {
      // the first two refreshes must keep the original attempt
      if (method === "GET") {
        return { status: "unregistered" };
      }
      attempts.push(body.attemptId);
      // ordinary 503 has no proof disposition
      if (attempts.length === 1) {
        return notificationResponse(503, { error: "unavailable" });
      }
      return {
        status: "pending",
        attemptId: attempts.length === 2 ? id : body.attemptId
      };
    });
    await runtime.refresh();
    await runtime.refresh();
    expect((await storage.read())?.attempt?.started).toBeUndefined();
    expect(publish).toHaveBeenLastCalledWith(
      expect.objectContaining({ status: "unavailable" })
    );
    await runtime.refresh();
    expect(attempts).toHaveLength(3);
    expect(new Set(attempts).size).toBe(1);
    expect((await storage.read())?.attempt?.started).toBe(true);
  });

  it("unwraps the Rust and compatibility route responses and preserves typed failures", () => {
    expect(
      notificationResponse(200, { wsfStatus: {}, body: ready() })
    ).toMatchObject({ status: "ready" });
    expect(notificationResponse(200, ready())).toMatchObject({
      status: "ready"
    });
    expect(() =>
      notificationResponse(503, { wsfStatus: {}, body: { error: "paused" } })
    ).toThrow(NotificationApiError);
  });
});
