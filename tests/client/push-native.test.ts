import { beforeEach, describe, expect, it, vi } from "vitest";

import { nativeNotificationStorage } from "../../client/lib/notificationNativeStorage";
import { createNativeNotificationAdapter } from "../../client/lib/pushNative";
import { NOTIFICATION_REGISTRATION_PROOF_TYPE } from "../../shared/contracts/notifications";

const native = vi.hoisted(() => {
  const listeners = new Map<string, (payload: unknown) => void>();
  // model the capacitor listener handle without a web implementation
  const addListener = vi.fn(
    async (event: string, callback: (payload: unknown) => void) => {
      listeners.set(event, callback);
      return {
        remove: async () => {
          listeners.delete(event);
        }
      };
    }
  );
  return {
    addListener,
    listeners,
    platform: vi.fn(() => "android"),
    isPluginAvailable: vi.fn((_name: string) => true),
    checkPermissions: vi.fn(async () => ({ receive: "granted" })),
    requestPermissions: vi.fn(async () => ({ receive: "granted" })),
    register: vi.fn(async () => undefined),
    status: vi.fn(async () => ({ available: true, blocked: false })),
    deliveredSetupReceipts: vi.fn(async () => ({ receipts: [] as unknown[] })),
    readState: vi.fn(async (): Promise<{ value?: string }> => ({})),
    writeState: vi.fn(async (_options: { value: string | null }) => undefined)
  };
});

vi.mock("@capacitor/core", () => ({
  Capacitor: {
    isNativePlatform: () => true,
    isPluginAvailable: native.isPluginAvailable,
    getPlatform: native.platform
  },
  registerPlugin: () => native
}));
vi.mock("@capacitor/app", () => ({ App: native }));
vi.mock("@capacitor/push-notifications", () => ({ PushNotifications: native }));

// track only the runtime events exposed by the adapter
const handlers = () => ({
  targetChanged: vi.fn(),
  receipt: vi.fn(),
  openUrl: vi.fn(),
  resume: vi.fn()
});

const proof = {
  type: NOTIFICATION_REGISTRATION_PROOF_TYPE,
  attemptId: "65fa5b3e-cdb1-4809-9223-711bc1b02847",
  nonce: "A".repeat(43),
  url: "/"
};

beforeEach(() => {
  vi.resetAllMocks();
  native.listeners.clear();
});

describe("native ferry notifications", () => {
  it("stays unsupported in an old binary and cannot fall back to webview storage", async () => {
    native.isPluginAvailable.mockImplementation(
      (name) => name !== "NotificationDevice"
    );
    const adapter = createNativeNotificationAdapter();
    const stop = await adapter.listen(handlers());
    expect(await adapter.permission()).toBe("unsupported");
    expect(await adapter.requestPermission()).toBe("unsupported");
    expect(await adapter.target()).toBeUndefined();
    expect(await nativeNotificationStorage.read()).toBeNull();
    await expect(
      nativeNotificationStorage.update(() => ({ capability: proof.nonce }))
    ).rejects.toThrow("Notification installation storage unavailable");
    expect(native.status).not.toHaveBeenCalled();
    expect(native.register).not.toHaveBeenCalled();
    expect(native.addListener).not.toHaveBeenCalled();
    expect(native.writeState).not.toHaveBeenCalled();
    stop();
  });

  it("guards firebase initialization and honors a blocked android channel", async () => {
    const adapter = createNativeNotificationAdapter();
    const stop = await adapter.listen(handlers());
    native.status.mockResolvedValue({ available: false, blocked: false });
    expect(await adapter.permission()).toBe("unsupported");
    expect(await adapter.requestPermission()).toBe("unsupported");
    expect(await adapter.target()).toBeUndefined();
    native.status.mockResolvedValue({ available: true, blocked: true });
    expect(await adapter.permission()).toBe("denied");
    expect(await adapter.requestPermission()).toBe("denied");
    expect(await adapter.target()).toBeUndefined();
    expect(native.register).not.toHaveBeenCalled();
    expect(native.requestPermissions).not.toHaveBeenCalled();
    native.status.mockResolvedValue({ available: true, blocked: false });
    native.checkPermissions.mockResolvedValue({
      receive: "prompt-with-rationale"
    });
    expect(await adapter.permission()).toBe("denied");
    expect(await adapter.requestPermission()).toBe("granted");
    stop();
  });

  it("observes a synchronous registration callback, token rotation and a resume refresh", async () => {
    const events = handlers();
    const adapter = createNativeNotificationAdapter();
    const stop = await adapter.listen(events);
    native.register.mockImplementation(async () => {
      native.listeners.get("registration")?.({ value: "fcm-initial" });
    });
    expect(await adapter.target()).toBe("fcm-initial");
    expect(events.targetChanged).toHaveBeenCalledTimes(1);
    native.listeners.get("registration")?.({ value: "fcm-rotated" });
    expect(await adapter.target()).toBe("fcm-rotated");
    expect(events.targetChanged).toHaveBeenCalledTimes(2);
    expect(native.register).toHaveBeenCalledTimes(1);

    native.listeners.get("appStateChange")?.({ isActive: false });
    expect(events.resume).not.toHaveBeenCalled();
    native.listeners.get("appStateChange")?.({ isActive: true });
    native.register.mockImplementation(async () => {
      native.listeners.get("registration")?.({ value: "fcm-after-resume" });
    });
    expect(events.resume).toHaveBeenCalledTimes(1);
    expect(await adapter.target()).toBe("fcm-after-resume");
    stop();
    expect(native.listeners.size).toBe(0);
  });

  it("relays sanitized registration errors", async () => {
    const adapter = createNativeNotificationAdapter();
    const stop = await adapter.listen(handlers());
    native.register.mockImplementation(async () => {
      native.listeners.get("registrationError")?.({
        error: "private transport details"
      });
    });
    await expect(adapter.target()).rejects.toThrow(
      "Notification registration unavailable"
    );
    stop();
  });

  it("uses ios delivered proof recovery and honors only taps for navigation", async () => {
    native.platform.mockReturnValue("ios");
    native.deliveredSetupReceipts.mockResolvedValue({ receipts: [proof] });
    const events = handlers();
    const adapter = createNativeNotificationAdapter();
    const stop = await adapter.listen(events);
    await vi.waitFor(() => expect(events.receipt).toHaveBeenCalledWith(proof));
    native.listeners.get("pushNotificationReceived")?.({ data: proof });
    native.listeners.get("pushNotificationActionPerformed")?.({
      actionId: "tap",
      notification: { data: proof }
    });
    expect(events.receipt).toHaveBeenCalledTimes(3);
    expect(events.openUrl).not.toHaveBeenCalled();
    const notification = { data: { url: "/routes" } };
    native.listeners.get("pushNotificationActionPerformed")?.({
      actionId: "dismiss",
      notification
    });
    expect(events.openUrl).not.toHaveBeenCalled();
    native.listeners.get("pushNotificationActionPerformed")?.({
      actionId: "tap",
      notification
    });
    expect(events.openUrl).toHaveBeenCalledExactlyOnceWith("/routes");
    native.listeners.get("appStateChange")?.({ isActive: true });
    expect(native.deliveredSetupReceipts).toHaveBeenCalledTimes(2);
    stop();
  });
});

describe("protected native device state", () => {
  it("scrubs a legacy receipt nonce on first read while preserving the pending installation", async () => {
    const expected = {
      capability: proof.nonce,
      target: "old-fcm",
      attempt: {
        attemptId: proof.attemptId,
        target: "replacement-fcm",
        expiresAtMs: 1_800_000_000_000,
        expectedTokenRevision: 2
      },
      binding: { subject: "rider", revision: 2 }
    };
    native.readState.mockResolvedValue({
      value: JSON.stringify({
        ...expected,
        attempt: { ...expected.attempt, receiptNonce: "legacy-proof" }
      })
    });
    native.writeState.mockResolvedValue(undefined);
    await expect(nativeNotificationStorage.read()).resolves.toEqual(expected);
    expect(native.writeState).toHaveBeenCalledExactlyOnceWith({
      value: JSON.stringify(expected)
    });
  });

  it("serializes setup and proof writes and recovers after bridge failure", async () => {
    let value: string | null = null;
    native.readState.mockImplementation(async () =>
      value === null ? {} : { value }
    );
    native.writeState.mockImplementation(async (options) => {
      ({ value } = options);
    });
    const state = { capability: proof.nonce, target: "fcm-initial" };
    const write = nativeNotificationStorage.update(() => ({
      capability: proof.nonce
    }));
    const rotate = nativeNotificationStorage.update((current) => {
      expect(current?.capability).toBe(proof.nonce);
      return state;
    });
    await Promise.all([write, rotate]);
    expect(await nativeNotificationStorage.read()).toEqual(state);

    native.writeState.mockRejectedValueOnce(new Error("bridge failure"));
    await expect(nativeNotificationStorage.update(() => null)).rejects.toThrow(
      "bridge failure"
    );
    expect(await nativeNotificationStorage.read()).toEqual(state);
    expect(await nativeNotificationStorage.update(() => null)).toBeNull();
    expect(await nativeNotificationStorage.read()).toBeNull();
  });
});
