import {
  getMessaging,
  getToken,
  isSupported,
  type MessagePayload,
  onMessage,
} from "firebase/messaging";

import { firebaseApp } from "./firebase";
import type {
  NotificationAccess,
  NotificationAdapter,
} from "./notificationAdapter";
import { claimNotificationDisplay } from "./notificationBrowserStorage";
import { notificationContent } from "./notificationDisplay";
import { getRegistration } from "./worker";

// web permission stays independent from verified installation readiness
const browserNotificationPermission = (): NotificationAccess => {
  if (
    typeof Notification === "undefined" ||
    typeof navigator === "undefined" ||
    !("serviceWorker" in navigator) ||
    !("indexedDB" in globalThis)
  ) {
    return "unsupported";
  }
  return Notification.permission === "default"
    ? "prompt"
    : Notification.permission;
};

// retain shared display custody for any message forwarded by firebase
const showBrowserForegroundNotification = async (
  payload: MessagePayload
): Promise<boolean> => {
  const content = notificationContent(
    payload.data ?? payload.notification,
    window.location.origin
  );
  const registration = await getRegistration();
  // a foreground message may race permission or service worker teardown
  if (
    !content ||
    !registration ||
    browserNotificationPermission() !== "granted" ||
    !(await claimNotificationDisplay(payload.messageId))
  ) {
    return false;
  }
  await registration.showNotification(content.title, content.options);
  return true;
};

// create one page receiver and leave setup prompts to a rider gesture
export const createBrowserNotificationAdapter = (): NotificationAdapter => {
  let messaging: ReturnType<typeof getMessaging> | undefined;
  let support: Promise<boolean> | undefined;
  // probe platform support without asking the rider for permission
  const supported = () => {
    support ??= isSupported().catch(() => false);
    return support;
  };
  return {
    platform: "web",
    permission: async () => {
      const permission = browserNotificationPermission();
      return permission === "unsupported" || !(await supported())
        ? "unsupported"
        : permission;
    },
    requestPermission: async () => {
      // preserve the browser gesture across the permission prompt itself
      if (browserNotificationPermission() === "prompt") {
        await Notification.requestPermission();
      }
      return browserNotificationPermission();
    },
    target: async () => {
      const serviceWorkerRegistration = await getRegistration();
      // receiver installation and a worker are required before creating a target
      if (!messaging || !serviceWorkerRegistration) {
        return undefined;
      }
      return getToken(messaging, {
        serviceWorkerRegistration,
        vapidKey: import.meta.env.VITE_FIREBASE_VAPID_KEY,
      });
    },
    listen: async (handlers) => {
      // validate supported browser messaging before attaching the one receiver
      if (!(await supported())) {
        return () => undefined;
      }
      messaging = getMessaging(firebaseApp);
      const received = onMessage(messaging, (payload) => {
        // ferry worker-owned messages never reach this sdk fallback
        handlers.receipt(payload.data);
        showBrowserForegroundNotification(payload).catch(() => undefined);
      });
      // a cold worker can confirm setup without a warm tab
      const workerMessage = (event: MessageEvent) => {
        if (event.data?.type === "ferry-notification-ready") {
          handlers.targetChanged();
        }
      };
      navigator.serviceWorker.addEventListener("message", workerMessage);
      return () => {
        received();
        navigator.serviceWorker.removeEventListener("message", workerMessage);
      };
    },
  };
};
