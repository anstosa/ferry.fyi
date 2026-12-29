import clsx from "clsx";
import React, { type FunctionComponent, useState } from "react";

import {
  enableDeviceNotifications,
  useNotificationReadiness,
} from "~/lib/push";
import BellSlashIcon from "~/static/images/icons/solid/bell-slash.svg";

interface Props {
  className?: string;
  hasAlerts: boolean;
}

const readinessCopy = {
  checking: "Checking notification setup on this device.",
  denied:
    "Allow notifications in your app or browser settings, then return to Ferry FYI.",
  device_limit: "This account has reached its notification device limit.",
  paused: "Notification setup is temporarily paused.",
  pending:
    "Waiting for the Ferry FYI setup notification to verify this device.",
  prompt: "Allow notifications to receive your alerts here.",
  ready: "Connecting this device to your account alerts.",
  unavailable:
    "Ferry FYI could not verify notification setup. Try again when you are online.",
  unsupported:
    "Notifications are unavailable here. On iPhone or iPad, open Ferry FYI from an installed Home Screen app or the native app.",
};

// show local delivery readiness independently from saved alert settings
export const NotificationPermissionWarning: FunctionComponent<Props> = ({
  className,
  hasAlerts,
}) => {
  const { status, accountReady, accountStatus } = useNotificationReadiness();
  const [requesting, setRequesting] = useState(false);
  const state = accountStatus ?? status;
  // no warning is needed when these alerts already reach this device
  if (!hasAlerts || accountReady) {
    return null;
  }
  const canRetry =
    state === "prompt" ||
    state === "unavailable" ||
    state === "paused" ||
    state === "pending";
  const actionLabel =
    state === "prompt" ? "Allow notifications" : "Check setup";
  return (
    <section
      className={clsx(
        "rounded-2xl border border-stale-light bg-stale-light/10 p-4 text-gray-darkest",
        "dark:border-stale-dark dark:bg-stale-dark/20 dark:text-white",
        className
      )}
    >
      <div className="flex items-start gap-3">
        <BellSlashIcon className="mt-0.5 h-5 w-5 shrink-0 text-stale-dark dark:text-stale-light" />
        <div className="min-w-0 flex-1">
          <h2 className="font-bold">Notifications on this device</h2>
          <p className="mt-1 text-sm leading-relaxed" role="status">
            Your alerts are saved. {readinessCopy[state]}
          </p>
          {canRetry && (
            <button
              className="button button-primary mt-3 hover:bg-green-dark"
              disabled={requesting}
              type="button"
              onClick={() => {
                setRequesting(true);
                enableDeviceNotifications()
                  .catch(() => false)
                  .finally(() => setRequesting(false));
              }}
            >
              {requesting ? "Checking…" : actionLabel}
            </button>
          )}
        </div>
      </div>
    </section>
  );
};
