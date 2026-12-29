import { randomUUID } from "node:crypto";

import { Op, type Transaction } from "sequelize";
import type { AppMetadata } from "shared/contracts/user";
import {
  type AlertRuleMatchInput,
  hasAlertRuleSubscription,
} from "shared/lib/alertSubscriptions";

import { lockSubjectAuthorization } from "~/lib/admin/sessionRevocation";
import { normalizeAppMetadata } from "~/lib/alertMetadata";
import { db } from "~/lib/db";
import {
  NotificationFollowRuleRevision,
  NotificationInstallation,
} from "~/models/Notifications";
import { UserSettings } from "~/models/UserSettings";

import { exactLifecycleFollow } from "./followRules";
import {
  notificationDigest,
  notificationProject,
  readyAccountInstallationWhere,
} from "./installations";

export type AccountPushScope =
  | { kind: "admin" }
  | { kind: "route"; match: AlertRuleMatchInput }
  | { kind: "follow"; match: AlertRuleMatchInput; revisions: string[] };

export type NotificationOwnership = (() => boolean) & {
  signal?: AbortSignal;
  beforeAccountSend?: () => Promise<void>;
};

export interface AccountPush {
  kind: "account";
  installationId: string;
  tokenRevision: number;
  bindingRevision: number;
  subject: string;
  expiresAt: Date;
  stillOwned?: NotificationOwnership;
  data: Record<string, string>;
  scope: AccountPushScope;
}

const PAGE_SIZE = 32;

// read legacy preferences without persisting a stale settings snapshot
export const notificationRules = (metadata: AppMetadata | undefined) =>
  normalizeAppMetadata(metadata ?? {}).alertRules ?? [];

// keep admin consent consistent in preview and final submission
const hasAccountConsent = (metadata: AppMetadata | undefined): boolean =>
  notificationRules(metadata).some(
    (rule) => rule.enabled !== false && rule.channels.length > 0
  );

// revalidate a bound account's current rule or consent
export const isAccountPushAuthorized = async (
  subject: string,
  scope: AccountPushScope,
  transaction: Transaction
): Promise<boolean> => {
  const settings = await UserSettings.findByPk(subject, {
    logging: false,
    transaction,
  });
  // a deleted account has no scope
  if (!settings) {
    return false;
  }
  // owner notices still require opt-in
  if (scope.kind === "admin") {
    return hasAccountConsent(settings.appMetadata);
  }
  const rules = notificationRules(settings.appMetadata);
  // route events recheck the original source window with current settings
  if (scope.kind === "route") {
    return hasAlertRuleSubscription(rules, scope.match);
  }
  const revisions = await NotificationFollowRuleRevision.findAll({
    logging: false,
    transaction,
    where: { id: { [Op.in]: scope.revisions }, subject },
  });
  const digests = new Set(revisions.map((revision) => revision.ruleIdDigest));
  return hasAlertRuleSubscription(
    rules.filter((rule) => digests.has(notificationDigest(rule.id))),
    scope.match
  );
};

// give a pre-migration rule its first instance identity under the subject lock
export const resolveFollowRuleRevision = async (
  subject: string,
  ruleId: string,
  transaction: Transaction
): Promise<NotificationFollowRuleRevision> => {
  const ruleIdDigest = notificationDigest(ruleId);
  const where = { subject, ruleIdDigest };
  return (
    (await NotificationFollowRuleRevision.findOne({
      logging: false,
      transaction,
      where,
    })) ??
    NotificationFollowRuleRevision.create(
      { id: randomUUID(), ...where },
      { logging: false, transaction }
    )
  );
};

// resolve the exact subscribed rule instances for legacy lifecycle sends
const followScope = (subject: string, match: AlertRuleMatchInput) =>
  db.transaction(async (transaction) => {
    await lockSubjectAuthorization(subject, transaction);
    const settings = await UserSettings.findByPk(subject, {
      logging: false,
      transaction,
    });
    const matched = notificationRules(settings?.appMetadata).filter(
      (rule) =>
        exactLifecycleFollow(rule) && hasAlertRuleSubscription([rule], match)
    );
    const revisions = [];
    // snapshot exact revisions while settings changes are excluded
    for (const rule of matched) {
      revisions.push(
        (await resolveFollowRuleRevision(subject, rule.id, transaction)).id
      );
    }
    return revisions;
  });

// page accounts and resolve only verified destinations in the configured project
export async function* readyAccountPushes({
  data,
  expiresAt,
  match,
  subject,
}: {
  data: Record<string, string>;
  expiresAt: Date;
  match?: AlertRuleMatchInput;
  subject?: string;
}): AsyncGenerator<AccountPush> {
  const providerProject = notificationProject();
  // unconfigured projects have no verified destinations
  if (!providerProject) {
    return;
  }
  let cursor: string | undefined;
  // stable subject pagination caps memory during broadcasts
  while (expiresAt > new Date()) {
    const after = cursor ? { subject: { [Op.gt]: cursor } } : {};
    const users: UserSettings[] = await UserSettings.findAll({
      limit: PAGE_SIZE,
      logging: false,
      order: [["subject", "ASC"]],
      where: subject ? { subject } : after,
    });
    // process one account before loading the next page
    for (const user of users) {
      const rules = notificationRules(user.appMetadata);
      const eligible = match
        ? hasAlertRuleSubscription(rules, match)
        : hasAccountConsent(user.appMetadata);
      // disabled rules or missing consent cannot fan out
      if (!eligible) {
        continue;
      }
      let scope: AccountPushScope = { kind: "admin" };
      // capture exact follow instances for boarding and departure
      if (match?.oneTimeOnly) {
        const revisions = await followScope(user.subject, match);
        // preference changed before the snapshot lock
        if (!revisions.length) {
          continue;
        }
        scope = { kind: "follow", match, revisions };
      } else if (match) {
        scope = { kind: "route", match };
      }
      const devices = await NotificationInstallation.findAll({
        attributes: ["id", "tokenRevision", "bindingRevision"],
        logging: false,
        order: [["id", "ASC"]],
        where: readyAccountInstallationWhere(user.subject, providerProject),
      });
      // never carry the provider token in queued work
      for (const device of devices) {
        yield {
          kind: "account",
          data,
          expiresAt,
          scope,
          subject: user.subject,
          installationId: device.id,
          tokenRevision: device.tokenRevision,
          bindingRevision: device.bindingRevision,
        };
      }
    }
    // targeted lookups and short pages are complete
    if (subject || users.length < PAGE_SIZE) {
      return;
    }
    cursor = users[users.length - 1]?.subject;
  }
}
