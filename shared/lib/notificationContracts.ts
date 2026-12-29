import {
  NOTIFICATION_TARGET_MAX_LENGTH,
  type NotificationBindingRequest,
  type NotificationChallengeRequest,
  type NotificationConfirmRequest,
  type NotificationPlatform,
  type NotificationRefreshRequest,
  type NotificationTokenRevisionRequest,
  type NotificationTripHint,
  type NotificationTripRequest,
  type NotificationTripStopRequest,
} from "../contracts/notifications";

// constrain identifiers to the wire representation
const UUID_V4 =
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}(?![\s\S])/u;
const BASE64URL_32_BYTES = /^[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048](?![\s\S])/u;
const PUBLIC_WSF_ID = /^[1-9][0-9]{0,9}(?![\s\S])/u;
const INVALID_TARGET_CHARACTER = /[^\x21-\x7e]/u;
const MAX_REVISION = 2_147_483_647;
const MAX_UNIX_SECOND = 253_402_300_799;

// read own fields on supported runtimes
const hasOwn = (value: object, key: string): boolean =>
  Object.prototype.hasOwnProperty.call(value, key);

// require exactly the declared fields
const hasFields = (
  value: unknown,
  required: readonly string[],
  optional: readonly string[] = []
): value is Record<string, unknown> => {
  // reject non-json object types
  if (value === null || typeof value !== "object") {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return (
    (prototype === Object.prototype || prototype === null) &&
    required.every((key) => hasOwn(value, key)) &&
    Object.keys(value).every(
      (key) => required.includes(key) || optional.includes(key)
    )
  );
};

// require a canonical attempt or trip id
const isUuidV4 = (value: unknown): value is string =>
  typeof value === "string" && UUID_V4.test(value);

// validate one installation credential or proof nonce
export const isNotificationCapability = (value: unknown): value is string =>
  typeof value === "string" && BASE64URL_32_BYTES.test(value);

// allow only supported receiving platforms
const isPlatform = (value: unknown): value is NotificationPlatform =>
  value === "web" || value === "android" || value === "ios";

// keep provider targets opaque and bounded
const isTarget = (value: unknown): value is string =>
  typeof value === "string" &&
  value.length > 0 &&
  value.length <= NOTIFICATION_TARGET_MAX_LENGTH &&
  !INVALID_TARGET_CHARACTER.test(value);

// match the database revision range
const isRevision = (value: unknown): value is number =>
  typeof value === "number" &&
  Number.isInteger(value) &&
  value > 0 &&
  value <= MAX_REVISION;

// admit only a public numeric vessel or terminal identity
const isWsfId = (value: unknown): value is string =>
  typeof value === "string" && PUBLIC_WSF_ID.test(value);

// preserve single-unit public departure times
const isUnixSecond = (value: unknown): value is number =>
  typeof value === "number" &&
  Number.isSafeInteger(value) &&
  value > 0 &&
  value <= MAX_UNIX_SECOND;

// parse an initial setup or rotation request
export const parseNotificationChallengeRequest = (
  value: unknown
): NotificationChallengeRequest | null => {
  // reject unsupported fields and unbounded provider targets
  if (
    !hasFields(
      value,
      ["attemptId", "platform", "target"],
      ["expectedInstallationId", "expectedTokenRevision"]
    ) ||
    !isUuidV4(value.attemptId) ||
    !isPlatform(value.platform) ||
    !isTarget(value.target)
  ) {
    return null;
  }

  const {
    attemptId,
    expectedInstallationId,
    expectedTokenRevision,
    platform,
    target,
  } = value;
  // require both generation and revision when rotating
  if (
    hasOwn(value, "expectedInstallationId") ||
    hasOwn(value, "expectedTokenRevision")
  ) {
    return isUuidV4(expectedInstallationId) && isRevision(expectedTokenRevision)
      ? {
          attemptId,
          expectedInstallationId,
          expectedTokenRevision,
          platform,
          target,
        }
      : null;
  }
  return { attemptId, platform, target };
};

// parse a receipt from the current installation
export const parseNotificationConfirmRequest = (
  value: unknown
): NotificationConfirmRequest | null =>
  hasFields(value, ["attemptId", "nonce"]) &&
  isUuidV4(value.attemptId) &&
  isNotificationCapability(value.nonce)
    ? { attemptId: value.attemptId, nonce: value.nonce }
    : null;

// parse the versioned installation revocation request
export const parseNotificationTokenRevisionRequest = (
  value: unknown
): NotificationTokenRevisionRequest | null =>
  hasFields(value, ["expectedInstallationId", "expectedTokenRevision"]) &&
  isUuidV4(value.expectedInstallationId) &&
  isRevision(value.expectedTokenRevision)
    ? {
        expectedInstallationId: value.expectedInstallationId,
        expectedTokenRevision: value.expectedTokenRevision,
      }
    : null;

// parse renewal for the already verified target
export const parseNotificationRefreshRequest = (
  value: unknown
): NotificationRefreshRequest | null =>
  hasFields(value, [
    "expectedInstallationId",
    "expectedTokenRevision",
    "target",
  ]) &&
  isUuidV4(value.expectedInstallationId) &&
  isRevision(value.expectedTokenRevision) &&
  isTarget(value.target)
    ? {
        expectedInstallationId: value.expectedInstallationId,
        expectedTokenRevision: value.expectedTokenRevision,
        target: value.target,
      }
    : null;

// parse a versioned account attachment change
export const parseNotificationBindingRequest = (
  value: unknown
): NotificationBindingRequest | null =>
  hasFields(value, ["expectedInstallationId", "expectedBindingRevision"]) &&
  isUuidV4(value.expectedInstallationId) &&
  isRevision(value.expectedBindingRevision)
    ? {
        expectedInstallationId: value.expectedInstallationId,
        expectedBindingRevision: value.expectedBindingRevision,
      }
    : null;

const tripHintFields = [
  "arrivalTerminalId",
  "departedAt",
  "departureTerminalId",
  "vesselId",
];

// verify public identifiers after checking the request shape
const parseTripFields = (
  value: Record<string, unknown>
): NotificationTripHint | null => {
  // reject coordinates and ambiguous directions
  if (
    !isWsfId(value.arrivalTerminalId) ||
    !isWsfId(value.departureTerminalId) ||
    value.arrivalTerminalId === value.departureTerminalId ||
    !isWsfId(value.vesselId) ||
    !isUnixSecond(value.departedAt)
  ) {
    return null;
  }

  const { arrivalTerminalId, departedAt, departureTerminalId, vesselId } =
    value;
  return { arrivalTerminalId, departedAt, departureTerminalId, vesselId };
};

// parse public data before adding a local installation identity
export const parseNotificationTripHint = (
  value: unknown
): NotificationTripHint | null =>
  hasFields(value, tripHintFields) ? parseTripFields(value) : null;

// require the same installation that observed the crossing
export const parseNotificationTripRequest = (
  value: unknown
): NotificationTripRequest | null => {
  // reject missing or extra fields at the wire boundary
  if (
    !hasFields(value, [...tripHintFields, "expectedInstallationId"]) ||
    !isUuidV4(value.expectedInstallationId)
  ) {
    return null;
  }
  const hint = parseTripFields(value);
  return (
    hint && { ...hint, expectedInstallationId: value.expectedInstallationId }
  );
};

// prevent a delayed stop from removing a newer trip
export const parseNotificationTripStopRequest = (
  value: unknown
): NotificationTripStopRequest | null =>
  hasFields(value, ["tripId"]) && isUuidV4(value.tripId)
    ? { tripId: value.tripId }
    : null;
