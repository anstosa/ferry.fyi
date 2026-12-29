import { App } from "@capacitor/app";
import { Capacitor } from "@capacitor/core";
import { PushNotifications } from "@capacitor/push-notifications";
import {
  NOTIFICATION_REGISTRATION_PROOF_TYPE,
  NOTIFICATION_TARGET_MAX_LENGTH,
} from "shared/contracts/notifications";

import type {
  NotificationAccess,
  NotificationAdapter,
} from "./notificationAdapter";
import {
  hasNativeNotificationStorage,
  NotificationDevice,
} from "./notificationNativeStorage";

// keep filesystem and provider use behind the native plugin availability checks
const nativePluginsAvailable = (): boolean =>
  hasNativeNotificationStorage() &&
  Capacitor.isPluginAvailable("PushNotifications") &&
  Capacitor.isPluginAvailable("App");

// keep provider and token details out of registration errors
const registrationUnavailable = () =>
  new Error("Notification registration unavailable");

// read delivery permission independently from provider registration
const notificationAccess = async (
  request: boolean
): Promise<NotificationAccess> => {
  // an ota bundle can arrive before its required native plugins
  if (!nativePluginsAvailable()) {
    return "unsupported";
  }
  try {
    const { available, blocked } = await NotificationDevice.status();
    // check for firebase initialization before calling the native push plugin
    if (!available) {
      return "unsupported";
    }
    // respect app-level and channel-level android blocking
    if (blocked) {
      return "denied";
    }
    const { receive } = await (request
      ? PushNotifications.requestPermissions()
      : PushNotifications.checkPermissions());
    return receive === "prompt-with-rationale" ? "denied" : receive;
  } catch {
    return "unsupported";
  }
};

// build one adapter for the native webview lifetime
export const createNativeNotificationAdapter = (): NotificationAdapter => {
  const platform = Capacitor.getPlatform() === "ios" ? "ios" : "android";
  let token: string | undefined;
  let pending: Promise<string | undefined> | undefined;
  let settle: ((value?: string, error?: Error) => void) | undefined;
  let listening = false;

  return {
    platform,
    permission: () => notificationAccess(false),
    requestPermission: () => notificationAccess(true),
    // obtain only the fcm destination published by the native plugin
    async target() {
      // registration can emit its token immediately
      if (!listening || (await notificationAccess(false)) !== "granted") {
        return undefined;
      }
      // refresh on resume and update immediately on a token rotation
      if (token) {
        return token;
      }
      pending ??= new Promise<string | undefined>((resolve, reject) => {
        // leave registration pending when the os has yet to return a token
        const timeout = setTimeout(() => finish(), 6000);
        const finish = (value?: string, error?: Error) => {
          // ignore late completion from an earlier registration request
          if (settle !== finish) {
            return;
          }
          clearTimeout(timeout);
          settle = undefined;
          // report native registration errors without sdk payloads
          if (error) {
            reject(error);
          } else {
            resolve(value);
          }
        };
        settle = finish;
        PushNotifications.register().catch(() => {
          finish(undefined, registrationUnavailable());
        });
      }).finally(() => {
        pending = undefined;
      });
      return pending;
    },
    // install receipt and rotation listeners before requesting registration
    async listen(handlers) {
      // older binary startup has no native events
      if (!nativePluginsAvailable() || listening) {
        return () => undefined;
      }
      listening = true;
      let active = true;
      // recover remote setup receipts which appeared while ios was suspended
      const recoverSetup = async () => {
        // android exposes notification data on receipt or tap
        if (platform !== "ios") {
          return;
        }
        const { receipts } =
          await NotificationDevice.deliveredSetupReceipts().catch(() => ({
            receipts: [],
          }));
        // ignore callbacks that outlived this listener session
        if (active) {
          // relay only the receipt payload
          receipts.forEach((receipt) => handlers.receipt(receipt));
        }
      };
      const subscriptions = await Promise.allSettled([
        PushNotifications.addListener("registration", ({ value }) => {
          // accept only bounded opaque provider destinations
          if (
            typeof value !== "string" ||
            !value ||
            value.length > NOTIFICATION_TARGET_MAX_LENGTH ||
            /\s/.test(value)
          ) {
            settle?.(undefined, registrationUnavailable());
            return;
          }
          const changed = value !== token;
          token = value;
          settle?.(value);
          // treat rotations as a new destination requiring proof
          if (changed) {
            handlers.targetChanged();
          }
        }),
        PushNotifications.addListener("registrationError", () => {
          settle?.(undefined, registrationUnavailable());
        }),
        PushNotifications.addListener(
          "pushNotificationReceived",
          ({ data }) => {
            handlers.receipt(data);
          }
        ),
        PushNotifications.addListener(
          "pushNotificationActionPerformed",
          ({ actionId, notification }) => {
            // honor only a system tap
            if (actionId !== "tap") {
              return;
            }
            const { data } = notification;
            handlers.receipt(data);
            // setup taps verify the installation without changing routes
            if (data?.type !== NOTIFICATION_REGISTRATION_PROOF_TYPE) {
              handlers.openUrl(data?.url);
            }
          }
        ),
        App.addListener("appStateChange", ({ isActive }) => {
          // check current permission and token after returning to the app
          if (!isActive) {
            return;
          }
          token = undefined;
          handlers.resume();
          recoverSetup();
        }),
      ]);
      // remove any subscriptions that were installed before a bridge failure
      const stop = () => {
        active = false;
        listening = false;
        token = undefined;
        settle?.();
        subscriptions.forEach((subscription) => {
          // leave unrelated listeners registered
          if (subscription.status === "fulfilled") {
            subscription.value.remove().catch(() => undefined);
          }
        });
      };
      // avoid attempting token registration with missing receipt listeners
      if (
        subscriptions.some((subscription) => subscription.status === "rejected")
      ) {
        stop();
        throw new Error("Notification receiver unavailable");
      }
      recoverSetup();
      return stop;
    },
  };
};
