import type { JsonObject, JsonValue } from "./json";
import type { SupporterSummary } from "./supporter";

export type AlertSubscriptionChannel =
  | "cancellations"
  | "delays"
  | "sailing-updates"
  | "service-alerts"
  | "wait-times";

export type AlertSubscriptions = Record<string, AlertSubscriptionChannel[]>;

export interface AlertRule {
  channels: AlertSubscriptionChannel[];
  date?: string;
  daysOfWeek: number[];
  enabled?: boolean;
  endTime: string;
  id: string;
  nickname?: string;
  routeKey: string;
  startTime: string;
  terminalIds: string[];
}

export interface AppMetadata {
  alertRules?: AlertRule[];
  alertSubscriptions?: AlertSubscriptions;
  tickets?: string[];
  /** Server-owned receipt provenance for the saved barcode fallback. */
  emailImportedTickets?: string[];
  subscribedTerminals?: string[];
  fcmToken?: string | null;
}

export type UserMetadata = JsonObject;

export interface CurrentUser {
  [key: string]:
    AppMetadata | JsonValue | string[] | SupporterSummary | undefined;
  app_metadata?: AppMetadata;
  favoriteRouteIds?: string[];
  supporter?: SupporterSummary;
  user_id?: string;
  user_metadata?: UserMetadata;
}

export interface UserUpdatePayload {
  app_metadata?: AppMetadata;
  favoriteRouteIds?: string[];
}

export const ACCOUNT_DELETION_CONFIRMATION = "DELETE";

export interface AccountDeletionPayload {
  confirmation: string;
  continuingBillingAcknowledged?: boolean;
}

export interface AccountDeletionResult {
  status: "complete";
}
