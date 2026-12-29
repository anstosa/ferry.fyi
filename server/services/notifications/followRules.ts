import { randomUUID } from "node:crypto";
import { isDeepStrictEqual } from "node:util";

import { Op, type Transaction } from "sequelize";
import type { AlertRule } from "shared/contracts/user";
import { isOneTimeAlertRule } from "shared/lib/alertSubscriptions";

import { NotificationFollowRuleRevision } from "~/models/Notifications";

import { notificationDigest } from "./installations";

// revision only exact sailing rules that could supply lifecycle eligibility
export const exactLifecycleFollow = (rule: AlertRule): boolean =>
  isOneTimeAlertRule(rule) &&
  rule.startTime === rule.endTime &&
  rule.enabled !== false &&
  rule.channels.includes("sailing-updates");

// index current rule instances under the account authorization lock
const indexFollowRules = (rules: AlertRule[]): Map<string, AlertRule> =>
  new Map(rules.filter(exactLifecycleFollow).map((rule) => [rule.id, rule]));

// retire changed rules without touching any automatic trip origins
export const updateNotificationFollowRuleRevisions = async (
  subject: string,
  previous: AlertRule[],
  next: AlertRule[],
  transaction: Transaction
): Promise<void> => {
  const before = indexFollowRules(previous);
  const after = indexFollowRules(next);
  const retired = [...before].filter(
    ([id, rule]) => !isDeepStrictEqual(rule, after.get(id))
  );
  const added = [...after].filter(
    ([id, rule]) => !isDeepStrictEqual(rule, before.get(id))
  );
  // remove old origin and expansion rows through their revision foreign key
  if (retired.length) {
    await NotificationFollowRuleRevision.destroy({
      logging: false,
      transaction,
      where: {
        subject,
        ruleIdDigest: {
          [Op.in]: retired.map(([id]) => notificationDigest(id)),
        },
      },
    });
  }
  // give each changed or re-added rule a distinct instance
  if (added.length) {
    await NotificationFollowRuleRevision.bulkCreate(
      added.map(([id]) => ({
        id: randomUUID(),
        ruleIdDigest: notificationDigest(id),
        subject,
      })),
      { logging: false, transaction }
    );
  }
};
