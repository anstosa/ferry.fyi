import type { NotificationDeviceState } from "../../../client/lib/notificationAdapter";
import { browserNotificationStorage } from "../../../client/lib/notificationBrowserStorage";
import { createBrowserNotificationAdapter } from "../../../client/lib/pushBrowser";
import {
  getRegistration,
  initializeServiceWorker,
} from "../../../client/lib/worker";

let foregroundReceipts = 0;

// read actual indexeddb results without the production store's sanitizing read
const readRaw = <T>(request: IDBRequest<T>): Promise<T> =>
  new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });

// complete test-only raw records before another context touches the store
const withRawDeviceStore = async <T>(
  work: (store: IDBObjectStore) => Promise<T>
): Promise<T> => {
  const database = await readRaw(indexedDB.open("ferry-notifications", 2));
  try {
    const transaction = database.transaction("device", "readwrite");
    const committed = new Promise<void>((resolve, reject) => {
      transaction.oncomplete = () => resolve();
      transaction.onabort = () => reject(transaction.error);
    });
    const [result] = await Promise.all([
      work(transaction.objectStore("device")),
      committed,
    ]);
    return result;
  } finally {
    database.close();
  }
};

Object.assign(window, {
  // use the production page store to seed the synthetic pending installation
  saveFixtureAttempt: (state: NotificationDeviceState) =>
    browserNotificationStorage.update(() => state).then(() => undefined),
  // expose only a readiness disposition across the browser boundary
  fixtureDeviceReady: async () => {
    const state = await browserNotificationStorage.read();
    return state?.ready?.status === "ready" && !state.attempt;
  },
  // put a historical nonce directly into a pending attempt on a verified device
  seedFixtureLegacyNonce: (attemptId: string) =>
    withRawDeviceStore(async (store) => {
      const original = (await readRaw(
        store.get("current")
      )) as NotificationDeviceState;
      // keep the existing verified identity and restore it after the negative proof
      if (!original.ready) throw new Error("Fixture device is not verified");
      const { installationId, tokenRevision } = original.ready;
      const expiresAtMs = Date.now() + 120_000;
      const expected = {
        ...original,
        attempt: {
          attemptId,
          target: "fixture-legacy-pending",
          expiresAtMs,
          expectedInstallationId: installationId,
          expectedTokenRevision: tokenRevision,
          started: true,
        },
        binding: {
          subject: "fixture-legacy-account",
          installationId,
          revision: 1,
        },
        trip: {
          key: "fixture-legacy-trip",
          tripId: crypto.randomUUID(),
          status: "active",
          expiresAtMs,
        },
      };
      store.put(original, "fixture-legacy-original");
      store.put(expected, "fixture-legacy-expected");
      store.put(
        {
          ...expected,
          attempt: { ...expected.attempt, receiptNonce: "fixture-old-proof" },
        },
        "current"
      );
      const seeded = await readRaw(store.get("current"));
      return Object.hasOwn(seeded.attempt, "receiptNonce");
    }),
  // compare before restoring the private test profile without returning any row
  verifyFixtureLegacyNonce: () =>
    withRawDeviceStore(async (store) => {
      const [current, expected, original] = await Promise.all([
        readRaw(store.get("current")),
        readRaw(store.get("fixture-legacy-expected")),
        readRaw(store.get("fixture-legacy-original")),
      ]);
      store.put(original, "current");
      store.delete("fixture-legacy-expected");
      store.delete("fixture-legacy-original");
      return {
        nonceRemoved:
          Boolean(current?.attempt) &&
          !Object.hasOwn(current.attempt, "receiptNonce"),
        remainingStatePreserved:
          JSON.stringify(current) === JSON.stringify(expected),
      };
    }),
  // install the real Firebase receiver without requesting a provider token
  startFixtureReceiver: async () => {
    initializeServiceWorker();
    if (!(await getRegistration()))
      throw new Error("Fixture worker unavailable");
    await createBrowserNotificationAdapter().listen({
      // count an actual Firebase receipt without storing its contents
      receipt: () => {
        foregroundReceipts++;
      },
      targetChanged: () => undefined,
      openUrl: () => undefined,
      resume: () => undefined,
    });
  },
  fixtureForegroundReceipts: () => foregroundReceipts,
});
