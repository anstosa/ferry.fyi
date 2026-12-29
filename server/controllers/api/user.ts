import { Router } from "express";
import type { Transaction } from "sequelize";
import {
  ACCOUNT_DELETION_CONFIRMATION,
  AppMetadata,
  CurrentUser,
  UserUpdatePayload,
} from "shared/contracts/user";
import { isObject } from "shared/lib/objects";
import { getSavedTicketLookupId } from "shared/lib/tickets";

import {
  ContinuingBillingAcknowledgementRequiredError,
  deleteFerryUserAccount,
} from "~/lib/accountDeletion";
import {
  getAlertRules,
  getAlertSubscriptions,
  getStringList,
  hasAppMetadataChanged,
  normalizeAppMetadata,
} from "~/lib/alertMetadata";
import { getSupporterSummaryForSubject } from "~/lib/supporter";
import {
  mutateTicketWallet,
  parseTicketWalletCommand,
  ticketWalletErrorStatus,
  withTicketWalletSettingsWrite,
} from "~/lib/ticketWallet";
import { deleteUnsavedUserTickets } from "~/lib/wsf/userTicketCache";
import { UserSettings } from "~/models/UserSettings";

const userRouter = Router();

const normalizeFavoriteRouteIds = (routeIds: unknown): string[] => {
  const stringRouteIds = getStringList(routeIds);
  // valid list guard
  if (!stringRouteIds) {
    return [];
  }
  return Array.from(new Set(stringRouteIds)).sort((left, right) =>
    left.localeCompare(right)
  );
};

const sanitizeAppMetadata = (input: unknown): AppMetadata | undefined => {
  // metadata object guard
  if (!isObject(input)) {
    return undefined;
  }
  const metadata: AppMetadata = {};
  const alertRules = getAlertRules(input.alertRules);
  // alert rules allow-list
  if (alertRules) {
    metadata.alertRules = alertRules;
  }
  const tickets = getStringList(input.tickets);
  // tickets allow-list
  if (tickets) {
    metadata.tickets = tickets;
  }
  const alertSubscriptions = getAlertSubscriptions(input.alertSubscriptions);
  // old route alert conversion
  if (alertSubscriptions) {
    metadata.alertSubscriptions = alertSubscriptions;
  }
  const subscribedTerminals = getStringList(input.subscribedTerminals);
  // old terminal alert conversion
  if (subscribedTerminals) {
    metadata.subscribedTerminals = subscribedTerminals;
  }
  const normalizedMetadata = normalizeAppMetadata(metadata);
  // empty metadata guard
  if (Object.keys(normalizedMetadata).length === 0) {
    return undefined;
  }
  return normalizedMetadata;
};

export const sanitizeUserUpdate = (input: unknown): UserUpdatePayload => {
  // payload object guard
  if (!isObject(input)) {
    return {};
  }
  const payload: UserUpdatePayload = {};
  const appMetadata = sanitizeAppMetadata(input.app_metadata);
  // app metadata guard
  if (appMetadata) {
    payload.app_metadata = appMetadata;
  }
  const favoriteRouteIds = getStringList(input.favoriteRouteIds);
  // DB-backed route favorites allow-list
  if (favoriteRouteIds) {
    payload.favoriteRouteIds = normalizeFavoriteRouteIds(favoriteRouteIds);
  }
  return payload;
};

// find or create app settings
const getUserSettings = async (
  subject: string,
  transaction?: Transaction
): Promise<UserSettings> => {
  const [settings] = await UserSettings.findOrCreate({
    defaults: { appMetadata: {}, favoriteRouteIds: [], subject },
    where: { subject },
    ...(transaction ? { transaction } : {}),
  });
  return settings;
};

// persisted metadata migration
const getNormalizedAppMetadata = async (
  settings: UserSettings,
  transaction?: Transaction
): Promise<AppMetadata> => {
  const currentMetadata = settings.appMetadata ?? {};
  const nextMetadata = normalizeAppMetadata(currentMetadata);
  // stale metadata guard
  if (hasAppMetadataChanged(currentMetadata, nextMetadata)) {
    await settings.update(
      { appMetadata: nextMetadata },
      transaction ? { transaction } : undefined
    );
  }
  return nextMetadata;
};

// user response body
const serializeUserSettings = (
  settings: UserSettings,
  appMetadata: AppMetadata,
  supporter: CurrentUser["supporter"]
): CurrentUser => {
  const publicMetadata = { ...appMetadata };
  delete publicMetadata.fcmToken;
  return {
    app_metadata: publicMetadata,
    favoriteRouteIds: normalizeFavoriteRouteIds(settings.favoriteRouteIds),
    supporter,
    user_id: settings.subject,
  };
};

// serialize find-or-create and normalization with account erasure
userRouter.get("/", async (request, response) => {
  const subject = response.locals.user.sub;
  // keep implicit read-side writes behind the same authorization fence
  try {
    const result = await withTicketWalletSettingsWrite(
      subject,
      response.locals.user.iat ?? 0,
      false,
      async (transaction) => {
        const settings = await getUserSettings(subject, transaction);
        const appMetadata = await getNormalizedAppMetadata(
          settings,
          transaction
        );
        return { settings, appMetadata };
      }
    );
    const supporter = await getSupporterSummaryForSubject(subject);
    return response.send(
      serializeUserSettings(result.settings, result.appMetadata, supporter)
    );
  } catch (error) {
    // do not recreate settings from a revoked in-flight request
    if (ticketWalletErrorStatus(error) === 401) {
      return response.status(401).send({ error: "unauthorized" });
    }
    throw error;
  }
});

// mutate only the authenticated wallet
userRouter.post("/tickets", async (request, response) => {
  const command = parseTicketWalletCommand(request.body);
  // reject invalid or privileged commands
  if (!command) {
    return response
      .status(400)
      .send({ error: "invalid_ticket_wallet_command" });
  }
  // keep database conflict details private
  try {
    await mutateTicketWallet(
      response.locals.user.sub,
      command,
      response.locals.user.iat ?? 0
    );
    return response.status(204).end();
  } catch (error) {
    const status = ticketWalletErrorStatus(error);
    // reject a deletion that won after middleware authentication
    if (status === 401) {
      return response.status(401).send({ error: "unauthorized" });
    }
    // retain actionable wallet failures
    if (status) {
      return response.status(status).send({
        error:
          status === 409
            ? "ticket_wallet_changed"
            : "invalid_ticket_wallet_command",
      });
    }
    throw new Error("Ticket wallet update unavailable");
  }
});

// persist supported settings without bypassing wallet protection
userRouter.post("/", async (request, response) => {
  const update = sanitizeUserUpdate(request.body);
  const subject = response.locals.user.sub;
  // preserve the existing account deletion transaction boundary
  try {
    const result = await withTicketWalletSettingsWrite(
      subject,
      response.locals.user.iat ?? 0,
      update.app_metadata?.tickets !== undefined,
      async (transaction) => {
        const settings = await getUserSettings(subject, transaction);
        const previousMetadata = normalizeAppMetadata(
          settings.appMetadata ?? {}
        );
        const appMetadata = normalizeAppMetadata({
          ...previousMetadata,
          ...(update.app_metadata ?? {}),
        });
        // retire explicit origins during the same authorized rule mutation
        if (update.app_metadata?.alertRules !== undefined) {
          const { updateNotificationFollowRuleRevisions } =
            await import("~/services/notifications/followRules");
          await updateNotificationFollowRuleRevisions(
            subject,
            previousMetadata.alertRules ?? [],
            appMetadata.alertRules ?? [],
            transaction
          );
        }
        const changes = {
          appMetadata,
          ...(update.favoriteRouteIds
            ? { favoriteRouteIds: update.favoriteRouteIds }
            : {}),
        };
        // force explicit legacy list writes through the locked guard
        if (update.app_metadata?.tickets) {
          settings.changed("appMetadata", true);
        }
        await settings.update(changes, {
          fields: Object.keys(changes),
          transaction,
        });
        // prune only the list committed by this authorized transaction
        if (update.app_metadata?.tickets) {
          await deleteUnsavedUserTickets(
            subject,
            (appMetadata.tickets ?? []).map(getSavedTicketLookupId),
            transaction
          );
        }
        return { settings, appMetadata };
      }
    );
    const supporter = await getSupporterSummaryForSubject(subject);
    return response.send(
      serializeUserSettings(result.settings, result.appMetadata, supporter)
    );
  } catch (error) {
    const status = ticketWalletErrorStatus(error);
    // reject stale sessions without leaking account state
    if (status === 401) {
      return response.status(401).send({ error: "unauthorized" });
    }
    // tell old clients to refresh rather than discard imported tickets
    if (status === 409) {
      return response.status(409).send({ error: "ticket_wallet_changed" });
    }
    throw error;
  }
});

userRouter.delete("/", async (request, response) => {
  response.set("Cache-Control", "no-store");
  // destructive confirmation guard
  if (request.body?.confirmation !== ACCOUNT_DELETION_CONFIRMATION) {
    return response.status(400).send({ error: "confirmation_required" });
  }
  // isolate continuing billing acknowledgement
  try {
    return response.send(
      await deleteFerryUserAccount(
        response.locals.user.sub,
        request.body?.continuingBillingAcknowledged === true
      )
    );
  } catch (error) {
    // billing acknowledgement guard
    if (error instanceof ContinuingBillingAcknowledgementRequiredError) {
      return response.status(409).send({
        error: "continuing_billing_acknowledgement_required",
      });
    }
    throw error;
  }
});

export { userRouter };
