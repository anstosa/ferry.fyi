import {
  type NotificationDeviceState,
  type NotificationStorage,
  withoutStoredProofNonce,
} from "./notificationAdapter";

let database: Promise<IDBDatabase> | undefined;

// open the one shared origin store used by the page and service worker
const openDeviceDatabase = (): Promise<IDBDatabase> => {
  database ??= new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open("ferry-notifications", 2);
    // create the bounded local installation record once
    request.onupgradeneeded = (event) => {
      // retain device setup from earlier versions
      if (event.oldVersion < 1) {
        request.result.createObjectStore("device");
      }
      request.result
        .createObjectStore("display", { keyPath: "id" })
        .createIndex("expiry", "expiresAt");
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () =>
      reject(new Error("Notification storage unavailable"));
  }).catch((error) => {
    database = undefined;
    throw error;
  });
  return database;
};

// complete all browser mutations in one read-write transaction
const access = async (
  change?: Parameters<NotificationStorage["update"]>[0]
): Promise<NotificationDeviceState | null> => {
  const db = await openDeviceDatabase();
  return new Promise((resolve, reject) => {
    const transaction = db.transaction("device", "readwrite");
    const store = transaction.objectStore("device");
    const request = store.get("current");
    let result: NotificationDeviceState | null = null;
    // apply a local compare-and-set before releasing the shared row
    request.onsuccess = () => {
      const stored =
        (request.result as NotificationDeviceState | undefined) ?? null;
      const current = withoutStoredProofNonce(stored);
      result = change ? withoutStoredProofNonce(change(current)) : current;
      // scrub legacy proof data during the same transaction as the read
      if (change || current !== stored) {
        if (result) {
          store.put(result, "current");
        } else {
          store.delete("current");
        }
      }
    };
    transaction.oncomplete = () => resolve(result);
    const failed = () => reject(new Error("Notification storage unavailable"));
    transaction.onerror = failed;
    transaction.onabort = failed;
  });
};

export const browserNotificationStorage: NotificationStorage = {
  read: () =>
    typeof indexedDB === "undefined" ? Promise.resolve(null) : access(),
  update: (change) => access(change),
};

// grant at most one browser context display custody of a provider message
export const claimNotificationDisplay = async (
  id: string
): Promise<boolean> => {
  // unknown provider identity cannot coordinate cross-window display
  if (!id || id.length > 256) {
    return false;
  }
  const db = await openDeviceDatabase();
  return new Promise((resolve, reject) => {
    const transaction = db.transaction("display", "readwrite");
    const store = transaction.objectStore("display");
    const now = Date.now();
    const expired = store
      .index("expiry")
      .openCursor(IDBKeyRange.upperBound(now));
    let remaining = 32;
    let won = false;
    // prune bounded stale claims before checking the retained keys
    expired.onsuccess = () => {
      const cursor = expired.result;
      if (cursor && remaining > 0) {
        remaining -= 1;
        cursor.delete();
        cursor.continue();
        return;
      }
      const old = store.get(id);
      old.onsuccess = () => {
        // another handler already owns display
        if (old.result?.expiresAt > now) {
          return;
        }
        const count = store.count();
        count.onsuccess = () => {
          // keep deduplication bounded under a full provider burst
          if (count.result >= 256) {
            return;
          }
          store.put({ id, expiresAt: now + 5 * 60_000 });
          won = true;
        };
      };
    };
    transaction.oncomplete = () => resolve(won);
    const failed = () => reject(new Error("Notification display unavailable"));
    transaction.onerror = failed;
    transaction.onabort = failed;
  });
};
