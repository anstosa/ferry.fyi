import { type RequestHandler, Router } from "express";
import { rateLimit } from "express-rate-limit";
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
import {
  getAuth0EmailVerification,
  sendAuth0AccountVerificationEmail,
} from "~/lib/auth0Admin";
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

const limitVerificationEmail = rateLimit({
  identifier: "account-email-verification",
  // enforce the same cooldown across devices signed into this account
  keyGenerator: (_request, response) => response.locals.user.sub,
  legacyHeaders: false,
  limit: 1,
  message: { error: "email_verification_rate_limited" },
  standardHeaders: "draft-8",
  windowMs: 60_000,
});

// report the current authenticated account's verification status
const getAccountEmailVerification: RequestHandler = async (
  request,
  response
) => {
  response.set("Cache-Control", "no-store");
  // the read takes neither a caller-supplied selector nor a body
  const contentLength = request.get("content-length");
  if (
    request.url !== "/email-verification" ||
    request.get("transfer-encoding") ||
    (contentLength !== undefined && contentLength !== "0")
  ) {
    return response
      .status(400)
      .send({ error: "invalid_email_verification_request" });
  }
  try {
    return response.send(
      await getAuth0EmailVerification(response.locals.user.sub)
    );
  } catch {
    return response
      .status(503)
      .send({ error: "email_verification_unavailable" });
  }
};

// validate the request and deployment before consuming the account cooldown
const admitAccountEmailVerification: RequestHandler = (
  request,
  response,
  next
) => {
  response.set("Cache-Control", "no-store");
  // keep shared-tenant development mail read-only
  if (
    process.env.NODE_ENV !== "production" ||
    process.env.BASE_URL !== "https://ferry.fyi"
  ) {
    return response
      .status(503)
      .send({ error: "email_verification_resend_unavailable" });
  }
  // accept only a same-origin browser or a signed native request
  const origin = request.get("origin");
  if (origin && origin !== "https://ferry.fyi") {
    return response.status(403).send({ error: "untrusted_origin" });
  }
  // bound the command to one empty JSON object
  if (!request.is("application/json") || request.get("content-encoding")) {
    return response
      .status(415)
      .send({ error: "invalid_email_verification_request" });
  }
  if (
    request.url !== "/email-verification" ||
    !isObject(request.body) ||
    Array.isArray(request.body) ||
    Object.keys(request.body).length !== 0
  ) {
    return response
      .status(400)
      .send({ error: "invalid_email_verification_request" });
  }
  return next();
};

// select the current subject after authentication and recheck its mailbox
const resendAccountEmailVerification: RequestHandler = async (
  _request,
  response
) => {
  const { sub: subject, iat = 0 } = response.locals.user;
  try {
    const status = await withTicketWalletSettingsWrite(
      subject,
      iat,
      false,
      async () => {
        const verification = await getAuth0EmailVerification(subject);
        // avoid a provider send when the profile is already verified
        if (verification.verified) {
          return "already-verified" as const;
        }
        // a profile without a destination cannot receive a verification link
        if (!verification.email) {
          return null;
        }
        await sendAuth0AccountVerificationEmail(subject);
        return "sent" as const;
      }
    );
    // explain why this signed-in account cannot receive a link
    if (!status) {
      return response.status(409).send({ error: "email_address_required" });
    }
    return response.send({ status });
  } catch (error) {
    // reject a session revoked after middleware authentication
    if (ticketWalletErrorStatus(error) === 401) {
      return response.status(401).send({ error: "unauthorized" });
    }
    return response
      .status(503)
      .send({ error: "email_verification_unavailable" });
  }
};

userRouter.get("/email-verification", getAccountEmailVerification);
userRouter.post(
  "/email-verification",
  admitAccountEmailVerification,
  limitVerificationEmail,
  resendAccountEmailVerification
);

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
