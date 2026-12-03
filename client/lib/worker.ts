import { Capacitor } from "@capacitor/core";
import { Workbox } from "workbox-window";

import { captureReportedException } from "~/lib/errorReporting";

let registration: ServiceWorkerRegistration | undefined;
let registrationPromise = Promise.resolve<
  ServiceWorkerRegistration | undefined
>(undefined);
let registrationPlanned = false;
let registrationStarted = false;
let nativeCleanupState: "idle" | "planned" | "started" = "idle";
let resolveRegistration: (
  value: ServiceWorkerRegistration | undefined
) => void = () => undefined;

// read active registration
export const getRegistration = () =>
  registration ? Promise.resolve(registration) : registrationPromise;

const planRegistration = () => {
  if (registrationPlanned) {
    return;
  }
  registrationPlanned = true;
  registrationPromise = new Promise((resolve) => {
    resolveRegistration = resolve;
  });
};

const registerServiceWorker = async () => {
  planRegistration();
  if (registrationStarted) {
    return registrationPromise;
  }
  registrationStarted = true;
  const isProduction = process.env.NODE_ENV === "production";
  const workbox = new Workbox(
    isProduction ? "/service-worker.js" : "/dev-sw.js?dev-sw",
    {
      type: isProduction ? "classic" : "module",
      updateViaCache: "none",
    }
  );

  workbox.addEventListener("installed", (event) => {
    // reload updated app
    if (event.isUpdate) {
      window.location.reload();
    }
  });

  // registration fallback
  try {
    registration = await workbox.register();
    resolveRegistration(registration);
  } catch {
    resolveRegistration(undefined);
  }
  return registrationPromise;
};

// remove stale native browser workers
const cleanupNativeServiceWorkers = async (): Promise<void> => {
  try {
    const registrations = await navigator.serviceWorker.getRegistrations();
    const results = await Promise.allSettled(
      registrations.map((entry) => entry.unregister())
    );
    // report each failed cleanup without rejecting the caller
    results.forEach((result) => {
      // rejected cleanup guard
      if (result.status === "rejected") {
        captureReportedException(result.reason);
      }
    });
  } catch (error) {
    // report registration lookup failures without rejecting the caller
    captureReportedException(error);
  }
};

// start native cleanup once
const startNativeServiceWorkerCleanup = (): void => {
  // preserve completed cleanup across later remounts
  if (nativeCleanupState === "started") {
    return;
  }
  nativeCleanupState = "started";
  cleanupNativeServiceWorkers();
};

/** Register or remove browser service workers after the React tree commits. */
export const initializeServiceWorker = (): (() => void) => {
  if (typeof navigator === "undefined" || typeof window === "undefined") {
    return () => undefined;
  }
  const canRegisterServiceWorker =
    "serviceWorker" in navigator && !Capacitor.isNativePlatform();

  if (canRegisterServiceWorker) {
    planRegistration();
    if (document.readyState === "complete") {
      registerServiceWorker().catch(() => undefined);
      return () => undefined;
    }
    const register = () => {
      registerServiceWorker().catch(() => undefined);
    };
    window.addEventListener("load", register, { once: true });
    return () => window.removeEventListener("load", register);
  } else if ("serviceWorker" in navigator) {
    // Native WebViews do not use the browser service worker. Remove any worker
    // left behind by an older build instead of waiting forever for a browser
    // registration that cannot exist in the native runtime.
    // repeated initialization must not repeat planned or completed cleanup
    if (nativeCleanupState !== "idle") {
      return () => undefined;
    }
    if (document.readyState === "complete") {
      startNativeServiceWorkerCleanup();
      return () => undefined;
    }
    nativeCleanupState = "planned";
    window.addEventListener("load", startNativeServiceWorkerCleanup, {
      once: true,
    });
    return () => {
      window.removeEventListener("load", startNativeServiceWorkerCleanup);
      // reschedule only when cleanup never started
      if (nativeCleanupState === "planned") {
        nativeCleanupState = "idle";
      }
    };
  }
  return () => undefined;
};
