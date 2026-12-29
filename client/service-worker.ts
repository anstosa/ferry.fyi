/// <reference lib="webworker" />
export default null;
declare let self: ServiceWorkerGlobalScope;

import { getMessaging, onBackgroundMessage } from "firebase/messaging/sw";
import { clientsClaim } from "workbox-core";
import { ExpirationPlugin } from "workbox-expiration";
import * as googleAnalytics from "workbox-google-analytics";
import {
  cleanupOutdatedCaches,
  matchPrecache,
  precacheAndRoute,
} from "workbox-precaching";
import { registerRoute } from "workbox-routing";
import {
  CacheFirst,
  NetworkOnly,
  StaleWhileRevalidate,
} from "workbox-strategies";

import { firebaseApp } from "./lib/firebase";
import {
  browserNotificationStorage,
  claimNotificationDisplay,
} from "./lib/notificationBrowserStorage";
import {
  notificationContent,
  notificationPath,
} from "./lib/notificationDisplay";
import {
  acceptNotificationSetupReceipt,
  notificationProof,
} from "./lib/notificationSetup";
import { getServiceWorkerApiPolicy } from "./lib/serviceWorkerApiPolicy";
import { registerNetworkOnlyNavigationRoute } from "./lib/serviceWorkerNavigation";

// confirm proof while the worker is alive and refresh any open rider view
const confirmSetupAndNotifyClients = async (data: unknown): Promise<void> => {
  // only setup proof touches storage and failed confirmations leave display intact
  const committed = await acceptNotificationSetupReceipt(
    browserNotificationStorage,
    data
  ).catch(() => false);
  // avoid waking the page for a stale or failed confirmation
  if (committed) {
    const windows = await self.clients.matchAll({
      type: "window",
      includeUncontrolled: true,
    });
    // publish readiness without targeting or proof data
    for (const window of windows) {
      window.postMessage({ type: "ferry-notification-ready" });
    }
  }
};

// own recognized ferry pushes before firebase can forward them to visible pages
self.addEventListener("push", (event: PushEvent) => {
  let envelope: { fcmMessageId?: unknown; data?: unknown } | null;
  // leave unsupported envelopes to the sdk
  try {
    envelope = event.data?.json() ?? null;
  } catch {
    return;
  }
  const id = envelope?.fcmMessageId;
  const data = envelope?.data;
  const content = notificationContent(data, self.location.origin);
  // consume only messages with bounded identity and vetted display fields
  if (
    typeof id !== "string" ||
    !id ||
    id.length > 256 ||
    !content ||
    typeof indexedDB === "undefined" ||
    typeof self.registration.showNotification !== "function"
  ) {
    return;
  }
  event.stopImmediatePropagation();
  event.waitUntil(
    Promise.all([
      // the claim also fences replays once the page or worker restarts
      claimNotificationDisplay(id)
        .then(async (claimed) => {
          // a replay still has no second display owner
          if (claimed) {
            await self.registration.showNotification(
              content.title,
              content.options
            );
          }
        })
        .catch(() => undefined),
      // confirm setup independently from the display claim without relaying its nonce
      notificationProof(data) ? confirmSetupAndNotifyClients(data) : undefined,
    ])
  );
});

// install the validated click handler before firebase registers its own handler
self.addEventListener("notificationclick", (event: NotificationEvent) => {
  event.stopImmediatePropagation();
  event.notification.close();
  const data = event.notification.data as {
    FCM_MSG?: { data?: unknown; fcmOptions?: { link?: unknown } };
    url?: unknown;
  } | null;
  const payload = data?.FCM_MSG?.data as { url?: unknown } | undefined;
  const url = new URL(
    notificationPath(
      data?.url ?? payload?.url ?? data?.FCM_MSG?.fcmOptions?.link,
      self.location.origin
    ),
    self.location.origin
  );
  event.waitUntil(
    (async () => {
      // start proof acknowledgement and tap navigation together
      const acknowledgement = confirmSetupAndNotifyClients(payload);
      const clients = await self.clients.matchAll({
        type: "window",
        includeUncontrolled: true,
      });
      const existing = clients[0];
      // reuse a matching application window if it can be navigated
      if (existing) {
        const navigated = await existing.navigate(url.href).catch(() => null);
        if (navigated) {
          await navigated.focus();
          await acknowledgement;
          return;
        }
      }
      await self.clients.openWindow(url.href);
      await acknowledgement;
    })()
  );
});

// retain firebase subscription renewal and unmatched message handling
try {
  // reject absent worker APIs without delaying supported cold event binding
  if (
    typeof indexedDB === "undefined" ||
    typeof PushManager === "undefined" ||
    typeof Notification === "undefined" ||
    typeof self.registration.showNotification !== "function"
  ) {
    throw new Error("Push is unavailable");
  }
  const messaging = getMessaging(firebaseApp);
  onBackgroundMessage(messaging, async (payload) => {
    await confirmSetupAndNotifyClients(payload.data);
    // firebase already owns visible notification-payload display in background
    if (payload.notification) {
      return;
    }
    const content = notificationContent(payload.data, self.location.origin);
    // support legacy data-only notifications through the same display API
    if (content) {
      await self.registration.showNotification(content.title, content.options);
    }
  });
} catch {
  console.warn("Background notifications unavailable");
}

self.skipWaiting();
clientsClaim();

// Always ask the server for documents so an installed PWA receives the current
// SSR response. Only a failed navigation may use the dedicated offline shell.
registerNetworkOnlyNavigationRoute({
  matchPrecache,
  NetworkOnly,
  registerRoute,
});

const precacheManifest = (self as any).__WB_MANIFEST;
// vite-plugin-pwa leaves the injection marker undefined in its module-based
// development worker. Production builds replace it with the offline assets.
if (Array.isArray(precacheManifest)) {
  precacheAndRoute(precacheManifest);
}
cleanupOutdatedCaches();

googleAnalytics.initialize();

const CACHE_FONTS = "fonts";
const CACHE_OTHER = "other";

// cache all first-party requests

registerRoute(
  ({ request, url }) =>
    getServiceWorkerApiPolicy({ request, url }) === "network-only",
  new NetworkOnly()
);

// Aggresively cache fonts
registerRoute(
  new RegExp("https://fonts\\.(googleapis|gstatic)\\.com/.*"),
  new CacheFirst({
    cacheName: CACHE_FONTS,
    plugins: [
      new ExpirationPlugin({
        maxEntries: 10,
      }),
    ],
  })
);

// Aggressively cache small static resources. Do not intercept JS/CSS: hashed
// application bundles should stream directly through the browser HTTP cache so a
// service-worker cache fill cannot block first paint or update loads.
registerRoute(
  new RegExp("\\.(?:gif|ico|jpe?g|png|svg|webp|woff2?)$"),
  new StaleWhileRevalidate({
    cacheName: CACHE_OTHER,
    plugins: [
      new ExpirationPlugin({
        maxEntries: 100,
      }),
    ],
  })
);
