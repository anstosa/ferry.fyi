import {
  accountEmailVerificationCommandSchema,
  accountEmailVerificationResultSchema,
  accountEmailVerificationSchema,
} from "./accountEmailVerification";
import type { JsonObject } from "./json";

export type PublicApiAuthClass = "bearer" | "public" | "sensitive-id";
export type PublicApiCacheClass = "live-no-store" | "private-no-store";
export type PublicApiRateClass =
  | "anonymous-read"
  | "authenticated"
  | "paid-provider"
  | "sensitive-lookup"
  | "upstream-refresh";

export interface PublicApiOperation {
  advertiseInLlms: boolean;
  auth: PublicApiAuthClass;
  cache: PublicApiCacheClass;
  documentInDataSources: boolean;
  featureGate?: "leaderboards";
  freshness: string;
  includeInOpenApi: boolean;
  method: "DELETE" | "GET" | "POST";
  operationId: string;
  path: string;
  rate: PublicApiRateClass;
  requestExample?: JsonObject;
  requestSchema?: JsonObject;
  responseClass: "collection" | "resource" | "status";
  responseExample?: JsonObject;
  responseSchema?: JsonObject;
  errorStatuses?: readonly number[];
  summary: string;
}

export const publicApiOperations = [
  {
    advertiseInLlms: false,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness:
      "Ephemeral Google Places address suggestions while editing the Navigation form. Queries and predictions are not retained. Default-off until Places provider and owner cost-alert readiness gates pass. Do not automate precise origins.",
    includeInOpenApi: true,
    method: "POST",
    operationId: "suggestStartingAddress",
    path: "/api/sailing-recommendations/address-suggestions",
    rate: "paid-provider",
    requestExample: { input: "Seattle" },
    responseClass: "collection",
    summary: "Suggest starting addresses with Google Places",
  },
  {
    advertiseInLlms: false,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness:
      "Explicit leave-now request using a transient origin. Returns terminal arrival, traffic-delay severity, adjacent sailing chances and buffer-indexed details. Chances combine assumed travel and depletion distributions, not measured boarding success; missing inventory remains unknown and non-driving estimates use timing only. Results expire within two minutes and do not model booth lines, reservations or boarding guarantees. Production is default-off until provider and cost-alert readiness gates pass.",
    includeInOpenApi: true,
    method: "POST",
    operationId: "recommendSailing",
    path: "/api/sailing-recommendations",
    rate: "paid-provider",
    requestExample: {
      arrivingTerminalId: "5",
      bufferMinutes: 5,
      departingTerminalId: "14",
      mode: "walk",
      origin: { address: "Mukilteo, WA", kind: "address" },
    },
    responseClass: "resource",
    summary: "Estimate terminal arrival and an eligible current-day sailing",
  },
  // prettier-ignore
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness:
      "Route-specific NWS weather advisories, independent of WSF service alerts. Only current results before freshUntil establish coverage; unavailable results and expired messages never establish no weather hazards. Coverage includes crossing marine waters and land at either terminal. No push notifications or forecast changes.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getRouteWeatherAdvisories",
    path: "/api/weather-advisories/{departingId}/{arrivingId}",
    rate: "anonymous-read",
    responseClass: "resource",
    responseSchema: {
      oneOf: [
        {
          type: "object",
          required: [
            "source",
            "departingId",
            "arrivingId",
            "status",
            "checkedAt",
            "freshUntil",
            "sourceUpdatedAt",
            "advisories"
          ],
          properties: {
            source: { const: "nws" },
            departingId: { type: "string" },
            arrivingId: { type: "string" },
            status: { const: "current" },
            checkedAt: { type: "string", format: "date-time" },
            freshUntil: { type: "string", format: "date-time" },
            sourceUpdatedAt: {
              type: ["string", "null"],
              format: "date-time"
            },
            advisories: {
              type: "array",
              items: {
                type: "object",
                required: [
                  "id",
                  "event",
                  "headline",
                  "area",
                  "description",
                  "instruction",
                  "severity",
                  "urgency",
                  "certainty",
                  "sentAt",
                  "effectiveAt",
                  "expiresAt",
                  "displayUntil",
                  "onsetAt",
                  "endsAt",
                  "url",
                  "relevance"
                ],
                properties: {
                  id: { type: "string", minLength: 1 },
                  event: { type: "string", minLength: 1 },
                  headline: { type: "string" },
                  area: { type: "string" },
                  description: { type: "string" },
                  instruction: { type: ["string", "null"] },
                  severity: { type: "string" },
                  urgency: { type: "string" },
                  certainty: { type: "string" },
                  sentAt: { type: "string", format: "date-time" },
                  effectiveAt: { type: "string", format: "date-time" },
                  expiresAt: { type: "string", format: "date-time" },
                  displayUntil: { type: "string", format: "date-time" },
                  onsetAt: { type: ["string", "null"], format: "date-time" },
                  endsAt: { type: ["string", "null"], format: "date-time" },
                  url: { type: ["string", "null"] },
                  relevance: {
                    type: "object",
                    required: ["crossing", "terminalIds"],
                    anyOf: [
                      { properties: { crossing: { const: true } } },
                      { properties: { terminalIds: { minItems: 1 } } }
                    ],
                    properties: {
                      crossing: { type: "boolean" },
                      terminalIds: {
                        type: "array",
                        items: { type: "string" }
                      }
                    }
                  }
                }
              }
            }
          }
        },
        {
          type: "object",
          not: { required: ["advisories"] },
          required: [
            "source",
            "departingId",
            "arrivingId",
            "status",
            "reason",
            "lastCheckedAt"
          ],
          properties: {
            source: { const: "nws" },
            departingId: { type: "string" },
            arrivingId: { type: "string" },
            status: { const: "unavailable" },
            reason: {
              enum: [
                "source-unavailable",
                "incomplete",
                "coverage-unavailable"
              ]
            },
            lastCheckedAt: { type: ["string", "null"], format: "date-time" }
          }
        }
      ]
    },
    responseExample: {
      source: "nws",
      departingId: "3",
      arrivingId: "7",
      status: "unavailable",
      reason: "source-unavailable",
      lastCheckedAt: null
    },
    summary:
      "Get NWS weather advisories for a ferry crossing and its terminals"
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness:
      "Terminal and bulletin fields include upstream observation context when available.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "listTerminals",
    path: "/api/terminals",
    rate: "anonymous-read",
    responseClass: "collection",
    summary: "List ferry terminals",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness:
      "Live terminal context; callers must retain timestamps and WSF status.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getTerminal",
    path: "/api/terminals/{terminalId}",
    rate: "anonymous-read",
    responseClass: "resource",
    summary: "Get one ferry terminal",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness: "Returns the latest known bulletin source timestamp.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getBulletinFreshness",
    path: "/api/terminals/bulletins/freshness",
    rate: "anonymous-read",
    responseClass: "status",
    summary: "Get bulletin freshness",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness:
      "Live schedule; observed and predictive fields must remain distinguished.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getCurrentSchedule",
    path: "/api/schedule/{departingId}/{arrivingId}",
    rate: "anonymous-read",
    responseClass: "resource",
    summary: "Get today's directional schedule",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness:
      "Live schedule; observed and predictive fields must remain distinguished.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getDatedSchedule",
    path: "/api/schedule/{departingId}/{arrivingId}/{date}",
    rate: "anonymous-read",
    responseClass: "resource",
    summary: "Get a dated directional schedule",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness:
      "Vessel status is live and can become unavailable between observations.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "listVessels",
    path: "/api/vessels",
    rate: "anonymous-read",
    responseClass: "collection",
    summary: "List vessels",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness:
      "Includes sourceUpdatedAt for the oldest represented vessel observation.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getVesselSnapshot",
    path: "/api/vessels/snapshot",
    rate: "anonymous-read",
    responseClass: "collection",
    summary: "Get the live vessel snapshot",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness:
      "Live vessel context; callers must retain timestamps and WSF status.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getVessel",
    path: "/api/vessels/{vesselId}",
    rate: "anonymous-read",
    responseClass: "resource",
    summary: "Get one vessel",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness:
      "Camera metadata is observational and may be stale or unavailable.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getCameraFrames",
    path: "/api/cameras/frames",
    rate: "anonymous-read",
    responseClass: "collection",
    summary: "Get camera-frame metadata",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness:
      "Line detection reports four-state spatial occupancy per configured queue or holding area and must not be presented as exact queue length or vehicle count.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getCameraLineDetection",
    path: "/api/cameras/line-detection",
    rate: "anonymous-read",
    responseClass: "collection",
    summary: "Get public camera spatial-occupancy states",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness:
      "Fare state and freshness fields determine whether values are current. Optional defaultRates compare one adult passenger and one standard vehicle with driver; each amount has independent state and freshness, and null means unavailable.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getFareCatalog",
    path: "/api/fares/catalog",
    rate: "anonymous-read",
    responseClass: "resource",
    summary: "Get a fare catalog",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: true,
    freshness:
      "Fare state and freshness fields determine whether values are current.",
    includeInOpenApi: true,
    method: "POST",
    operationId: "quoteFare",
    path: "/api/fares/quote",
    rate: "anonymous-read",
    responseClass: "resource",
    summary: "Quote selected fare items",
  },
  {
    advertiseInLlms: true,
    auth: "bearer",
    cache: "private-no-store",
    documentInDataSources: false,
    freshness:
      "Private account state; never cache or disclose across subjects.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getCurrentUser",
    path: "/api/user",
    rate: "authenticated",
    responseClass: "resource",
    summary: "Get current user settings",
  },
  {
    advertiseInLlms: true,
    auth: "bearer",
    cache: "private-no-store",
    documentInDataSources: false,
    freshness:
      "Private account state; never cache or disclose across subjects.",
    includeInOpenApi: true,
    method: "POST",
    operationId: "updateCurrentUser",
    path: "/api/user",
    rate: "authenticated",
    responseClass: "resource",
    summary: "Update current user settings",
  },
  {
    advertiseInLlms: true,
    auth: "bearer",
    cache: "private-no-store",
    documentInDataSources: false,
    freshness:
      "Current Auth0 email verification for the authenticated subject only. Provider failures remain unavailable, never an unverified result.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getCurrentEmailVerification",
    path: "/api/user/email-verification",
    rate: "authenticated",
    responseClass: "resource",
    responseExample: { email: "rider@example.test", verified: false },
    responseSchema: accountEmailVerificationSchema,
    errorStatuses: [403, 405],
    summary: "Get current account email verification",
  },
  {
    advertiseInLlms: true,
    auth: "bearer",
    cache: "private-no-store",
    documentInDataSources: false,
    freshness:
      "Explicit, rate-limited verification email request for the authenticated subject. Accepts no target identity. Provider acceptance does not prove delivery or verification. Development sending is unavailable; do not automate resends.",
    includeInOpenApi: true,
    method: "POST",
    operationId: "resendCurrentEmailVerification",
    path: "/api/user/email-verification",
    rate: "sensitive-lookup",
    requestExample: {},
    responseClass: "status",
    requestSchema: accountEmailVerificationCommandSchema,
    responseExample: { status: "sent" },
    responseSchema: accountEmailVerificationResultSchema,
    errorStatuses: [403, 405, 409, 413, 415],
    summary: "Resend current account verification email",
  },
  {
    advertiseInLlms: true,
    auth: "bearer",
    cache: "private-no-store",
    documentInDataSources: false,
    freshness:
      "Permanently deletes the authenticated Ferry FYI account after exact confirmation; never submit this request on a user's behalf.",
    includeInOpenApi: true,
    method: "DELETE",
    operationId: "deleteCurrentUser",
    path: "/api/user",
    rate: "sensitive-lookup",
    requestExample: { confirmation: "DELETE" },
    responseClass: "status",
    summary: "Permanently delete the current account",
  },
  {
    advertiseInLlms: true,
    auth: "sensitive-id",
    cache: "private-no-store",
    documentInDataSources: false,
    freshness:
      "Sensitive holder-supplied lookup; optional bearer authentication enables a 30-minute account-scoped latest-result cache, while anonymous results are not persisted.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getTicket",
    path: "/api/tickets/{ticketId}",
    rate: "sensitive-lookup",
    responseClass: "resource",
    summary: "Look up a supplied ticket identifier",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    featureGate: "leaderboards",
    freshness:
      "Feature-gated, sanitized public ranking; disabled state is 404.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getTerminalLeaderboard",
    path: "/api/leaderboards/terminals/{terminalId}",
    rate: "anonymous-read",
    responseClass: "collection",
    summary: "Get a public terminal leaderboard",
  },
  {
    advertiseInLlms: true,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    featureGate: "leaderboards",
    freshness:
      "Feature-gated, sanitized public ranking; disabled state is 404.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getVesselLeaderboard",
    path: "/api/leaderboards/vessels/{vesselId}",
    rate: "anonymous-read",
    responseClass: "collection",
    summary: "Get a public vessel leaderboard",
  },
  {
    advertiseInLlms: false,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness: "Global public feature status.",
    includeInOpenApi: true,
    method: "GET",
    operationId: "getPublicFeatures",
    path: "/api/features",
    rate: "anonymous-read",
    responseClass: "status",
    summary: "Get public feature flags",
  },
  {
    advertiseInLlms: false,
    auth: "public",
    cache: "live-no-store",
    documentInDataSources: false,
    freshness: "Operational refresh that can call an upstream source.",
    includeInOpenApi: false,
    method: "POST",
    operationId: "refreshVesselsInternal",
    path: "/api/vessels/refresh",
    rate: "upstream-refresh",
    responseClass: "status",
    summary: "Internal vessel refresh",
  },
] as const satisfies readonly PublicApiOperation[];

export const advertisedPublicApiOperations = publicApiOperations.filter(
  ({ advertiseInLlms }) => advertiseInLlms
);
export const dataSourcesPublicApiOperations = publicApiOperations.filter(
  ({ documentInDataSources }) => documentInDataSources
);
export const openApiOperations = publicApiOperations.filter(
  ({ includeInOpenApi }) => includeInOpenApi
);
