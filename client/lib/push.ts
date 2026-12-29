import { useAuth0 } from "@auth0/auth0-react";
import { Capacitor } from "@capacitor/core";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { useNavigate } from "react-router-dom";
import type { NotificationTripHint } from "shared/contracts/notifications";

import {
  notificationHeaders,
  type NotificationRequest,
  notificationResponse,
  requestBrowserNotification,
} from "./notificationApi";
import { notificationPath } from "./notificationDisplay";
import {
  createNotificationRuntime,
  initialNotificationSnapshot,
  type NotificationSnapshot,
} from "./notificationRuntime";

type Runtime = ReturnType<typeof createNotificationRuntime>;
let runtimePromise: Promise<Runtime> | undefined;
let activeRuntime: Runtime | undefined;
let latest = initialNotificationSnapshot;
let navigateNotification: (path: string) => void = () => undefined;
let readCurrentSubject: (() => Promise<string | null | undefined>) | undefined;
const listeners = new Set<() => void>();

// read only public readiness fields from the external store
const readiness = () => latest;
const serverReadiness = () => initialNotificationSnapshot;
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

// retain separator between the native api bridge and same-origin web requests
const requestNativeNotification: NotificationRequest = async (
  method,
  route,
  capability,
  data,
  token
) => {
  const { CapacitorHttp } = await import("@capacitor/core");
  const targetOrigin = new URL(process.env.BASE_URL as string).origin;
  const result = await CapacitorHttp.request({
    method,
    url: `${targetOrigin}${route}`,
    headers: notificationHeaders(capability, token),
    data,
    disableRedirects: true,
    connectTimeout: 5000,
    readTimeout: 10000,
  });
  return notificationResponse(result.status, result.data);
};

// initialize exactly one platform receiver after the app mounts
const runtime = (): Promise<Runtime> => {
  runtimePromise ??= (async () => {
    const native = Capacitor.isNativePlatform();
    const [adapter, storage] = native
      ? await Promise.all([
          import("./pushNative").then(({ createNativeNotificationAdapter }) =>
            createNativeNotificationAdapter()
          ),
          import("./notificationNativeStorage").then(
            ({ nativeNotificationStorage }) => nativeNotificationStorage
          ),
        ])
      : await Promise.all([
          import("./pushBrowser").then(({ createBrowserNotificationAdapter }) =>
            createBrowserNotificationAdapter()
          ),
          import("./notificationBrowserStorage").then(
            ({ browserNotificationStorage }) => browserNotificationStorage
          ),
        ]);
    activeRuntime = createNotificationRuntime({
      adapter,
      storage,
      api: native ? requestNativeNotification : requestBrowserNotification,
      currentSubject: () =>
        readCurrentSubject?.() ?? Promise.resolve(undefined),
      publish: (snapshot) => {
        latest = snapshot;
        listeners.forEach((listener) => listener());
      },
      openUrl: (value) => {
        const origin = native
          ? new URL(process.env.BASE_URL as string).origin
          : window.location.origin;
        navigateNotification(notificationPath(value, origin));
      },
    });
    return activeRuntime;
  })().catch((error) => {
    runtimePromise = undefined;
    throw error;
  });
  return runtimePromise;
};

// preserve the local browser permission check used by leaderboard notices
export const getNotificationPermission = (): NotificationPermission | null =>
  typeof Notification === "undefined" ? null : Notification.permission;

// preserve the existing explicit browser gesture helper
export const requestNotificationPermission = async (): Promise<boolean> => {
  const permission = getNotificationPermission();
  // blocked or unsupported browsers cannot be prompted again
  if (permission !== "default") {
    return permission === "granted";
  }
  return (await Notification.requestPermission()) === "granted";
};

// start registration only after OS permission has been granted
export const requestPushInitialization = (): void => {
  runtime()
    .then((service) => service.refresh())
    .catch(() => undefined);
};

// let ferry UI explicitly request permission on the current platform
export const enableDeviceNotifications = async (): Promise<boolean> => {
  // web permission must be requested directly within the click gesture
  if (!Capacitor.isNativePlatform()) {
    const granted = await requestNotificationPermission();
    requestPushInitialization();
    return granted;
  }
  return (
    activeRuntime?.requestPermission() ?? (await runtime()).requestPermission()
  );
};

// expose installation and account readiness without access to device credentials
export const useNotificationReadiness = (): NotificationSnapshot =>
  useSyncExternalStore(subscribe, readiness, serverReadiness);

// await exact binding detach before clearing or switching authentication
export const detachDeviceNotifications = async (
  subject?: string,
  forced = false
): Promise<void> => {
  await (await runtime()).detach(subject, forced);
};

// send only the validated public crossing hint
export const enrollCurrentSailingNotifications = async (
  hint: NotificationTripHint
) => (await runtime()).enrollTrip(hint);

// stop the existing local trip while retaining followed sailing notifications
export const stopCurrentSailingNotifications = async (
  tripId: string
): Promise<void> => (await runtime()).stopTrip(tripId);

// track runtime readiness on launch, visible resume and reconnect
export const usePush = (): void => {
  const navigate = useNavigate();
  const {
    user,
    isAuthenticated,
    isLoading,
    error,
    getAccessTokenSilently,
    getIdTokenClaims,
  } = useAuth0();
  const tokenRef = useRef(getAccessTokenSilently);
  tokenRef.current = getAccessTokenSilently;
  const subject = isAuthenticated ? user?.sub : undefined;
  const authResolved =
    !isLoading && (Boolean(subject) || (!isAuthenticated && !error));
  useEffect(() => {
    navigateNotification = (path) => {
      navigate(path);
    };
    // focus and visible events never request OS permission
    const resume = () => {
      if (document.visibilityState !== "hidden") {
        requestPushInitialization();
      }
    };
    resume();
    window.addEventListener("focus", resume);
    window.addEventListener("online", resume);
    document.addEventListener("visibilitychange", resume);
    return () => {
      window.removeEventListener("focus", resume);
      window.removeEventListener("online", resume);
      document.removeEventListener("visibilitychange", resume);
    };
  }, [navigate]);
  useEffect(() => {
    let current = true;
    // read the sdk's current shared session without refreshing credentials
    const getCurrentSubject = async () => {
      // loading and auth errors cannot authorize an automatic detach
      if (!authResolved) {
        return undefined;
      }
      const claims = await getIdTokenClaims();
      const cachedSubject = claims ? claims.sub : null;
      return current ? cachedSubject : undefined;
    };
    readCurrentSubject = getCurrentSubject;
    runtime()
      .then((service) => {
        // ignore a superseded react auth observation
        if (!current) {
          return;
        }
        const desired = subject
          ? {
              subject,
              token: () =>
                tokenRef.current({
                  authorizationParams: {
                    audience: process.env.AUTH0_CLIENT_AUDIENCE,
                    scope:
                      "openid profile email read:current_user offline_access",
                  },
                }),
            }
          : null;
        service.setAuth(authResolved ? desired : undefined);
      })
      .catch(() => undefined);
    return () => {
      current = false;
      // preserve the newer coordinator if it already subscribed
      if (readCurrentSubject === getCurrentSubject) {
        readCurrentSubject = undefined;
      }
    };
  }, [authResolved, getIdTokenClaims, subject]);
};
