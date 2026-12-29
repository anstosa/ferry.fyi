import { DateTime } from "luxon";
import type { AlertRuleMatchInput } from "shared/lib/alertSubscriptions";

import { readyAccountPushes } from "~/services/notifications/recipients";

export interface SubscribedTerminalPushInput extends AlertRuleMatchInput {
  data: Record<string, string>;
  expiresAt?: Date;
}

// lazily fan out in account and installation order with the original source window
export const getSubscribedTerminalPushMessages = ({
  data,
  expiresAt = new Date(Date.now() + 5 * 60_000),
  ...match
}: SubscribedTerminalPushInput) =>
  readyAccountPushes({
    data,
    expiresAt,
    match: { currentTime: DateTime.local(), ...match },
  });
