import { Capacitor, registerPlugin } from "@capacitor/core";
import { isNotificationCapability } from "shared/lib/notificationContracts";

import {
  type NotificationDeviceState,
  type NotificationStorage,
  withoutStoredProofNonce,
} from "./notificationAdapter";

const pluginName = "NotificationDevice";
export const NotificationDevice = registerPlugin<{
  status(): Promise<{ available: boolean; blocked: boolean }>;
  readState(): Promise<{ value?: string }>;
  writeState(options: { value: string | null }): Promise<void>;
  deliveredSetupReceipts(): Promise<{ receipts: unknown[] }>;
}>(pluginName);

// guard over-the-air updates running in older native binaries
export const hasNativeNotificationStorage = (): boolean =>
  Capacitor.isNativePlatform() && Capacitor.isPluginAvailable(pluginName);

// keep the protected state separate from webview storage
const readState = async (): Promise<NotificationDeviceState | null> => {
  // old binaries have no notification installation records
  if (!hasNativeNotificationStorage()) {
    return null;
  }
  const { value } = await NotificationDevice.readState();
  // the native bridge omits the value for a fresh installation
  if (value === undefined) {
    return null;
  }
  const state: NotificationDeviceState | null = JSON.parse(value);
  // reject unusable records without discarding an existing binding
  if (!state || !isNotificationCapability(state.capability)) {
    throw new Error("Notification installation storage unavailable");
  }
  return state;
};

let updates: Promise<unknown> = Promise.resolve();

// serialize receipt migration and capability updates from app callbacks
const access = (change?: Parameters<NotificationStorage["update"]>[0]) => {
  const update = updates.then(async () => {
    // never fall back to unprotected storage on an older binary
    if (change && !hasNativeNotificationStorage()) {
      throw new Error("Notification installation storage unavailable");
    }
    const stored = await readState();
    const current = withoutStoredProofNonce(stored);
    const next = change ? withoutStoredProofNonce(change(current)) : current;
    const previous = stored === null ? null : JSON.stringify(stored);
    const value = next === null ? null : JSON.stringify(next);
    // avoid rewriting secured state during no-op refreshes
    if (value !== previous) {
      await NotificationDevice.writeState({ value });
    }
    return next;
  });
  updates = update.catch(() => undefined);
  return update;
};

export const nativeNotificationStorage: NotificationStorage = {
  read: () => access(),
  update: (change) => access(change),
};
