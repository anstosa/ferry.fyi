#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import {
  discoverSharedInventory,
  mergeInventoryReviews,
  renderSharedInventory,
  validateSharedInventory,
} from "../../scripts/inventory-shared-types.mjs";
import { NOTIFICATION_DATA_NAMES } from "./generate-notification-contract.mjs";

export const COVERAGE_FORMAT_VERSION = 1;

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const DEFAULT_INVENTORY_PATH =
  "docs/backend-inventory/shared-contract-inventory.json";
const DATA_CLASSIFICATIONS = new Set([
  "explicit-semantic-library-mapping",
  "generated-data",
]);
const RETAINED_CLASSIFICATIONS = new Set([
  "executable-nondata",
  "node-only-callable",
]);
const RUST_TYPE_DECLARATION_KINDS = new Set([
  "enum",
  "struct",
  "trait",
  "type",
  "union",
]);
const RUST_DECLARATION_PATTERN =
  /^pub(?:\([^\n)]*\))?\s+(const|enum|fn|static|struct|trait|type|union)\s+([A-Za-z_][A-Za-z0-9_]*)/gmu;

// hash exact evidence bytes
const sha256 = (value) =>
  crypto.createHash("sha256").update(value).digest("hex");

// compare stable identifiers
const compareText = (left, right) => left.localeCompare(right, "en");

// build one reviewed binding-to-symbol assertion
const binding = (sourcePath, exportName, rustSymbol = exportName) => ({
  id: `${sourcePath}#${exportName}`,
  rustSymbol,
});

// expand reviewed same-name assertions without discovering by name
const sameBindings = (sourcePath, exportNames) =>
  exportNames.map((exportName) => binding(sourcePath, exportName));

const USER_SOURCE = "shared/contracts/user.ts";
const ALERT_SOURCE = "shared/lib/alertSubscriptions.ts";
const BACKEND_OPERATIONS_SOURCE = "shared/contracts/backendOperations.ts";
const OTA_CONTRACT_SOURCE = "shared/contracts/ota.ts";
const OTA_LIBRARY_SOURCE = "shared/lib/ota.ts";
const OBSERVABILITY_SOURCE = "shared/lib/observability.ts";
const TICKET_CONTRACT_SOURCE = "shared/contracts/tickets.ts";
const TICKET_LIBRARY_SOURCE = "shared/lib/tickets.ts";
const SEO_SOURCE = "shared/lib/seo.ts";
const JSON_SOURCE = "shared/contracts/json.ts";
const SSR_DOCUMENT_SOURCE = "shared/contracts/ssrDocument.ts";
const IOS_MIGRATION_SOURCE = "shared/contracts/iosMigration.ts";
const SUPPORTER_SOURCE = "shared/contracts/supporter.ts";
const ADMIN_SOURCE = "shared/contracts/admin.ts";
const CAMERA_DIAGNOSTICS_SOURCE = "shared/contracts/openaiCameraDiagnostics.ts";
const ADS_SOURCE = "shared/contracts/ads.ts";
const ADDRESS_SUGGESTIONS_SOURCE = "shared/contracts/addressSuggestions.ts";
const BOARDING_RULES_SOURCE = "shared/data/boardingRules.ts";
const SAILING_RECOMMENDATIONS_SOURCE =
  "shared/contracts/sailingRecommendations.ts";
const SSR_SNAPSHOT_SOURCE = "shared/contracts/ssr.ts";

export const SOURCE_GENERATOR_FAMILIES = [
  {
    id: "address-suggestions",
    generatorPath: "rust/src/api/generate-address-suggestions-contract.mjs",
    inputSourcePaths: [ADDRESS_SUGGESTIONS_SOURCE],
    outputPath: "rust/src/api/generated_address_suggestions.rs",
    mappings: sameBindings(ADDRESS_SUGGESTIONS_SOURCE, [
      "AddressSuggestion",
      "AddressSuggestionsResponse",
    ]),
  },
  {
    id: "ads",
    generatorPath: "rust/tools/generate-ad-contract.mjs",
    inputSourcePaths: [ADS_SOURCE],
    outputPath: "rust/src/contract/generated_ads.rs",
    mappings: sameBindings(ADS_SOURCE, [
      "AD_SLOT_IDS",
      "AdCampaign",
      "AdCampaignCreative",
      "AdCampaignReport",
      "AdConfiguration",
      "AdDailyMetrics",
      "AdExposure",
      "AdInventoryDailyMetrics",
      "AdInventoryHourMetrics",
      "AdInventoryPlacementBreakdown",
      "AdInventoryPlacementSummary",
      "AdInventoryReport",
      "AdInventoryWeekdayMetrics",
      "AdMeasurementEvent",
      "AdPlacement",
      "AdReportShareCreated",
      "AdReportShareSummary",
      "AdSlotId",
      "ParsedAdPlacementKey",
    ]),
  },
  {
    id: "admin",
    generatorPath: "rust/tools/generate-admin-contract.mjs",
    inputSourcePaths: [ADMIN_SOURCE],
    outputPath: "rust/src/contract/generated_admin.rs",
    mappings: [
      binding(
        ADMIN_SOURCE,
        "adminConfirmationActions",
        "ADMIN_CONFIRMATION_ACTIONS"
      ),
      ...sameBindings(ADMIN_SOURCE, [
        "AdminConfirmationAction",
        "AdminConfirmationPayload",
        "AdminUserList",
        "AdminUserListItem",
      ]),
    ],
  },
  {
    id: "alert-subscriptions",
    generatorPath: "rust/tools/generate-alert-subscription-contract.mjs",
    inputSourcePaths: [ALERT_SOURCE, USER_SOURCE],
    outputPath: "rust/src/contract/generated_alert_subscriptions.rs",
    mappings: [
      binding(USER_SOURCE, "AlertSubscriptionChannel"),
      ...sameBindings(ALERT_SOURCE, [
        "ALERT_SUBSCRIPTION_CHANNEL_IDS",
        "ALERT_SUBSCRIPTION_CHANNELS",
        "AlertSubscriptionChannelOption",
        "EVERY_DAY_DAYS",
        "ONE_TIME_SAILING_ALERT_CHANNELS",
        "WEEKDAY_DAYS",
        "WEEKEND_DAYS",
      ]),
    ],
  },
  {
    id: "backend-operations",
    generatorPath: "rust/tools/generate-backend-operations-contract.mjs",
    inputSourcePaths: [BACKEND_OPERATIONS_SOURCE],
    outputPath: "rust/src/contract/generated_backend_operations.rs",
    mappings: [
      ...sameBindings(BACKEND_OPERATIONS_SOURCE, [
        "BACKEND_OPERATIONS_FORMAT_VERSION",
        "BACKEND_OPERATIONS_MANIFEST_VERSION",
        "BACKEND_OPERATIONS_SEMANTIC_HASH",
        "BackendHttpOperation",
        "BackendJobConfigurationSelector",
        "BackendJobDefinition",
        "BackendJobEntrypointSelector",
        "BackendJobInvocation",
        "BackendPublicApiEffectReference",
        "BackendRuntimeEnvironment",
      ]),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendHttpOperations",
        "BACKEND_HTTP_OPERATIONS"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendJobDefinitions",
        "BACKEND_JOB_DEFINITIONS"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendJobInvocations",
        "BACKEND_JOB_INVOCATIONS"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendPublicApiEffectReferences",
        "BACKEND_PUBLIC_API_EFFECT_REFERENCES"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendRouteGuards",
        "BACKEND_ROUTE_GUARDS"
      ),
    ],
  },
  {
    id: "boarding-rules",
    generatorPath: "rust/src/api/generate-boarding-rules.mjs",
    inputSourcePaths: [
      BOARDING_RULES_SOURCE,
      "shared/data/route-terminal-ids.json",
    ],
    outputPath: "rust/src/api/generated_boarding_rules.rs",
    mappings: [binding(BOARDING_RULES_SOURCE, "BoardingRule")],
  },
  {
    id: "camera-diagnostics",
    generatorPath: "rust/tools/generate-camera-diagnostics-contract.mjs",
    inputSourcePaths: [CAMERA_DIAGNOSTICS_SOURCE],
    outputPath: "rust/src/contract/generated_camera_diagnostics.rs",
    mappings: sameBindings(CAMERA_DIAGNOSTICS_SOURCE, [
      "OpenaiCameraCropPreview",
      "OpenaiCameraLaneContours",
      "OpenaiCameraLanePolygon",
      "OpenaiCameraPixelBounds",
      "OpenaiCameraPreparedDisplay",
      "OpenaiCameraPreparedSection",
      "OpenaiCameraSourcePoint",
      "OpenaiDiagnosticArtifact",
      "OpenaiDiagnosticAttempt",
      "OpenaiDiagnosticRunRequest",
      "OpenaiDiagnosticImage",
      "OpenaiDiagnosticRun",
      "OpenaiDiagnosticRunSummary",
      "OpenaiDiagnosticStatus",
      "OpenaiTrialHumanOccupancy",
      "OpenaiTrialReviewLabel",
      "OpenaiTrialReviewIdentity",
      "OpenaiTrialReviewRequest",
      "OpenaiTrialReviewFrame",
      "OpenaiTrialReviews",
    ]),
  },
  {
    id: "ios-migration",
    generatorPath: "rust/tools/generate-ios-migration-contract.mjs",
    inputSourcePaths: [IOS_MIGRATION_SOURCE],
    outputPath: "rust/src/contract/generated_ios_migration.rs",
    mappings: sameBindings(IOS_MIGRATION_SOURCE, [
      "AUTH0_DATABASE_CONNECTION",
      "AUTH0_GOOGLE_CONNECTION",
      "IosMigrationLinkRequest",
      "IosMigrationLinkResponse",
      "IosMigrationState",
      "IosMigrationStatus",
      "IosMigrationVerificationEmailResponse",
    ]),
  },
  {
    generatedHeader:
      "// @generated by wsf_fare_policy_generator.cjs; do not edit.",
    id: "fare-collection-policy",
    generatorPath: "rust/src/jobs/wsf_fare_policy_generator.cjs",
    inputSourcePaths: ["shared/lib/fareCollectionPolicy.ts"],
    outputPath: "rust/src/jobs/wsf_fare_policy_generated.rs",
    mappings: sameBindings("shared/lib/fareCollectionPolicy.ts", [
      "FARE_COLLECTION_POLICY",
      "FARE_POLICY_REVIEWED_AT",
      "FARE_POLICY_REVIEWED_BY",
      "FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION",
      "MAX_POLICY_REVIEW_AGE_DAYS",
    ]),
  },
  {
    id: "native-checkin-policy",
    generatorPath: "rust/tools/generate-native-checkin-policy.mjs",
    inputSourcePaths: [
      "server/controllers/api/leaderboardAutomaticNative.ts",
      "server/services/leaderboardAutomaticCandidateReceipts.ts",
      "server/services/leaderboardAutomaticTerminalProof.ts",
      "shared/contracts/leaderboards.ts",
      "shared/data/terminals.json",
    ],
    outputPath: "rust/src/contract/generated_native_checkin_policy.rs",
    mappings: sameBindings("shared/contracts/leaderboards.ts", [
      "AUTOMATIC_CHECKIN_AGGREGATE_OUTCOMES",
      "AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS",
      "AUTOMATIC_CHECKIN_CAPABILITY_VERSION",
      "AUTOMATIC_CHECKIN_CREDENTIAL_EXPIRY_BUCKETS",
      "AUTOMATIC_CHECKIN_MAX_BODY_BYTES",
      "AUTOMATIC_CHECKIN_MONITOR_HEALTH",
      "AUTOMATIC_CHECKIN_NATIVE_SCOPES",
      "AUTOMATIC_CHECKIN_OUTCOMES",
      "AUTOMATIC_CHECKIN_PERMISSION_HEALTH",
      "AUTOMATIC_CHECKIN_SCHEMA_VERSION",
      "AutomaticCheckinAggregateOutcome",
      "AutomaticCheckinCandidateV1",
      "AutomaticCheckinCredentialExpiryBucket",
      "AutomaticCheckinMonitorHealth",
      "AutomaticCheckinNativeScope",
      "AutomaticCheckinOutcome",
      "AutomaticCheckinPermissionHealth",
      "AutomaticCheckinResponseV1",
      "AutomaticEnrollmentBootstrapRequestV1",
      "AutomaticEnrollmentCapabilityV1",
      "AutomaticEnrollmentCleanupCheckV1",
      "AutomaticEnrollmentCleanupClearV1",
      "AutomaticEnrollmentCleanupStageV1",
      "AutomaticEnrollmentCredentialV1",
      "AutomaticEnrollmentDevicesV1",
      "AutomaticEnrollmentDeviceV1",
      "AutomaticEnrollmentDisableRequestV1",
      "AutomaticEnrollmentDisableResultV1",
      "AutomaticEnrollmentHealthResultV1",
      "AutomaticEnrollmentHealthUpdateV1",
      "AutomaticEnrollmentIdentityBindingV1",
      "AutomaticEnrollmentIdentityCheckV1",
      "AutomaticEnrollmentIdentityRequestV1",
      "AutomaticEnrollmentPermissionResultV1",
      "AutomaticEnrollmentPlatform",
      "AutomaticEnrollmentRotationRequestV1",
      "AutomaticEnrollmentSettingsResultV1",
      "AutomaticEnrollmentStatusV1",
      "AutomaticNativeConfigV1",
      "AutomaticNativeEndpointUrlsV1",
      "AutomaticNativePolicyStatusV1",
      "AutomaticNativeRevokeResultV1",
      "AutomaticTerminalCheckinCandidateV1",
      "AutomaticTerminalRegionV1",
      "AutomaticVesselCheckinCandidateV1",
      "ForegroundTerminalCheckInRequest",
      "ForegroundTerminalCheckInResult",
      "ForegroundTerminalPresenceResult",
      "LeaderboardCheckInStatus",
      "LeaderboardPreferences",
      "LeaderboardPreferencesUpdate",
      "VesselCheckInRequest",
      "VesselCheckInResult",
    ]),
  },
  {
    bindingCommentRegistry: true,
    id: "notifications",
    generatorPath: "rust/tools/generate-notification-contract.mjs",
    inputSourcePaths: ["shared/contracts/notifications.ts"],
    outputPath: "rust/src/contract/generated_notifications.rs",
    mappings: sameBindings("shared/contracts/notifications.ts", NOTIFICATION_DATA_NAMES)
  },
  {
    id: "observability",
    generatorPath: "rust/tools/generate-observability-contract.mjs",
    inputSourcePaths: [OBSERVABILITY_SOURCE],
    outputPath: "rust/src/contract/generated_observability.rs",
    mappings: sameBindings(OBSERVABILITY_SOURCE, [
      "AvailabilityInput",
      "AvailabilityResult",
      "OBSERVABILITY_SCHEMA_VERSION",
      "OperationLagInput",
      "OperationLagOutcome",
      "OperationLagResult",
      "SourceAgeResult",
    ]),
  },
  {
    id: "ota",
    generatorPath: "rust/tools/generate-ota-contract.mjs",
    inputSourcePaths: [OTA_CONTRACT_SOURCE, OTA_LIBRARY_SOURCE],
    outputPath: "rust/src/contract/generated_ota.rs",
    mappings: [
      ...sameBindings(OTA_CONTRACT_SOURCE, [
        "OTA_CHANNELS",
        "OTA_CLIENT_ENV_KEYS",
        "OTA_INFRA_ENV_KEYS",
        "OTA_PUBLISH_ENV_KEYS",
        "OTA_SERVER_ENV_KEYS",
        "OtaAppVersion",
        "OtaAvailableUpdate",
        "OtaChannel",
        "OtaClientConfig",
        "OtaClientEnvironment",
        "OtaClientEnvKey",
        "OtaImmutableBundleUrl",
        "OtaNoUpdate",
        "OtaPlatform",
        "OtaRelease",
        "OtaSemverVersion",
        "OtaSha256Checksum",
        "OtaUpdateManifest",
        "OtaUpdateRequest",
      ]),
      binding(OTA_LIBRARY_SOURCE, "OTA_APP_VERSION_PATTERN_SOURCE"),
    ],
  },
  {
    id: "sailing-recommendations",
    generatorPath: "rust/src/api/generate-sailing-recommendation-request.mjs",
    inputSourcePaths: [SAILING_RECOMMENDATIONS_SOURCE],
    outputPath: "rust/src/api/generated_sailing_recommendation_request.rs",
    mappings: sameBindings(SAILING_RECOMMENDATIONS_SOURCE, [
      "BufferOutcomeBand",
      "FillTimingCapacity",
      "RecommendationFailureReason",
      "RecommendationOrigin",
      "RecommendationOutcome",
      "RecommendedSailing",
      "SailingAssessment",
      "SailingRecommendationRequest",
      "SailingRecommendationResponse",
      "SailingSkipReason",
      "TravelMode",
      "TravelUncertainty",
    ]),
  },
  {
    id: "schedule-domain",
    generatorPath: "rust/tools/generate-schedule-contract.mjs",
    inputSourcePaths: [
      "shared/contracts/bulletins.ts",
      "shared/contracts/cameraDetection.ts",
      "shared/contracts/cameraFrames.ts",
      "shared/contracts/cameras.ts",
      "shared/contracts/fares.ts",
      "shared/contracts/leaderboards.ts",
      "shared/contracts/routes.ts",
      "shared/contracts/schedules.ts",
      "shared/contracts/terminalLocations.ts",
      "shared/contracts/terminals.ts",
      "shared/contracts/vessels.ts",
    ],
    outputPath: "rust/src/contract/generated_schedule.rs",
    mappings: [
      ...sameBindings("shared/contracts/bulletins.ts", ["Bulletin", "Level"]),
      binding("shared/contracts/bulletins.ts", "SortedLevels", "SORTED_LEVELS"),
      ...sameBindings("shared/contracts/cameraDetection.ts", [
        "CameraAreaOccupancy",
        "CameraAreaOccupancyState",
        "CameraDetectionArea",
        "CameraDetectionAreasConfig",
        "CameraDetectionAreaType",
        "CameraDetectionCameraConfig",
        "CameraDetectionExclusionType",
        "CameraDetectionPoint",
        "CameraLineDetectionDisposition",
        "CameraLineDetectionResponse",
        "CameraLineDetectionResult",
        "CameraLineDetectionStatus",
        "CameraLineVehicleDetection",
        "VehicleDetection",
        "VehicleDetectionBox",
      ]),
      ...sameBindings("shared/contracts/cameraFrames.ts", [
        "CameraFrameStatus",
        "CameraFrameStatusEnvelope",
        "CameraFrameStatusResponse",
        "PublicSsrCameraFrameStatus",
        "PublicSsrCameraFrameStatusEnvelope",
      ]),
      ...sameBindings("shared/contracts/cameras.ts", [
        "Camera",
        "CameraImage",
        "MapPoint",
      ]),
      ...sameBindings("shared/contracts/fares.ts", [
        "FareCatalog",
        "FareCatalogApiResponse",
        "FareCatalogResult",
        "FareQuoteApiResponse",
        "FareQuoteResult",
        "FareCurrentCatalogResponse",
        "FareCurrentQuoteResponse",
        "FareDefaultRate",
        "FareDefaultRateComparison",
        "FareDefaultRates",
        "FareFreshness",
        "FareLineItem",
        "FareLineItemSelection",
        "FareNoFare",
        "FareNoFareResponse",
        "FareQuote",
        "FareQuoteRequest",
        "FareStaleQuoteResponse",
        "FareTotal",
        "FareTripDate",
        "FareTripRequest",
        "FareUnavailableResponse",
      ]),
      ...sameBindings("shared/contracts/leaderboards.ts", [
        "Leaderboard",
        "LeaderboardPeriod",
        "LeaderboardRank",
      ]),
      ...sameBindings("shared/contracts/routes.ts", [
        "GalleyHoursRule",
        "Route",
      ]),
      ...sameBindings("shared/contracts/schedules.ts", [
        "CancellationReason",
        "Crossing",
        "CrossingEstimate",
        "ForecastConfidence",
        "ForecastFactor",
        "ForecastFactorImpact",
        "ForecastFullRisk",
        "ForecastRouteClass",
        "ForecastSource",
        "Schedule",
        "Slot",
        "SlotTide",
        "SlotWeather",
        "ValidRange",
      ]),
      ...sameBindings("shared/contracts/terminalLocations.ts", [
        "AdminTerminalLocation",
        "AdminTerminalLocationsResponse",
        "TerminalLocationPoints",
        "TerminalPoint",
      ]),
      ...sameBindings("shared/contracts/terminals.ts", [
        "Address",
        "Terminal",
        "TerminalInfo",
        "TerminalLocation",
        "WaitTime",
      ]),
      ...sameBindings("shared/contracts/vessels.ts", [
        "GpsDelayConfidence",
        "GpsDelayDetails",
        "GpsDelaySignals",
        "Vessel",
        "VesselSnapshot",
      ]),
    ],
  },
  {
    id: "shared-api-operations",
    generatorPath: "scripts/generate-rust-contracts.mjs",
    inputSourcePaths: [
      "shared/contracts/api.ts",
      "shared/contracts/backendOperations.ts",
      "shared/contracts/publicApiOperations.ts",
    ],
    outputPath: "rust/src/contract/generated.rs",
    mappings: [binding("shared/contracts/api.ts", "WSFStatus", "WsfStatus")],
  },
  {
    bindingCommentRegistry: true,
    id: "shared-scalars",
    generatorPath: "rust/tools/generate-shared-scalar-contract.mjs",
    inputSourcePaths: [
      "shared/contracts/fares.ts",
      "shared/lib/arrays.ts",
      "shared/lib/projectedTiming.ts",
      "shared/lib/ssrCachePolicy.ts",
      "shared/lib/ssrRefreshWindow.ts",
      "shared/lib/tidalCancellationRisk.ts",
    ],
    outputPath: "rust/src/contract/generated_shared_scalars.rs",
    mappings: [
      binding("shared/contracts/fares.ts", "FareSourceValidation"),
      binding("shared/contracts/fares.ts", "WSDOT_FARE_API_CAPABILITIES"),
      binding("shared/contracts/fares.ts", "WSDOT_FARE_SERVER_ENV_KEYS"),
      binding("shared/contracts/fares.ts", "WsdotFareCapabilityMetadata"),
      binding("shared/contracts/fares.ts", "WsdotFareEndpointCapability"),
      binding("shared/contracts/fares.ts", "WsdotFareLineItemResponse"),
      binding("shared/contracts/fares.ts", "WsdotFareTotalResponse"),
      binding("shared/lib/arrays.ts", "Order"),
      binding(
        "shared/lib/projectedTiming.ts",
        "EARLY_DEPARTURE_TOLERANCE_SECONDS"
      ),
      binding("shared/lib/ssrCachePolicy.ts", "SAILING_DAY_BOUNDARY_HOUR"),
      binding("shared/lib/ssrCachePolicy.ts", "SAILING_DAY_ZONE"),
      binding("shared/lib/ssrRefreshWindow.ts", "SSR_REFRESH_WINDOW_HOURS"),
      binding("shared/lib/ssrRefreshWindow.ts", "SSR_REFRESH_WINDOW_ZONE"),
      binding("shared/lib/tidalCancellationRisk.ts", "TidalCancellationRisk"),
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "shared-composites",
    generatorPath: "rust/tools/generate-shared-composite-contract.mjs",
    inputSourcePaths: [
      "shared/api/schedules.ts",
      "shared/contracts/json.ts",
      "shared/contracts/schedules.ts",
      "shared/data/boardingRules.ts",
      "shared/lib/fareCollectionPolicy.ts",
      "shared/lib/seo.ts",
      "shared/lib/ssrSailingDay.ts",
      "shared/lib/ssrCachePolicy.ts",
    ],
    outputPath: "rust/src/contract/generated_shared_composites.rs",
    mappings: [
      binding("shared/api/schedules.ts", "GetScheduleResponse"),
      binding(JSON_SOURCE, "JsonScalar"),
      binding(BOARDING_RULES_SOURCE, "BOARDING_CUTOFF_SECONDS"),
      binding("shared/lib/fareCollectionPolicy.ts", "FareCollectionPolicy"),
      {
        ...binding(SEO_SOURCE, "SeoRouteTerminal"),
        semanticTargets: ["collection-cardinality-only"],
      },
      ...sameBindings("shared/lib/ssrSailingDay.ts", [
        "SAILING_DAY_BOUNDARY_HOUR",
        "SAILING_DAY_ZONE",
      ]),
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "ssr-routing",
    generatorPath: "rust/tools/generate-ssr-routing-contract.mjs",
    inputSourcePaths: [SSR_SNAPSHOT_SOURCE, "shared/contracts/ssrRouting.ts"],
    outputPath: "rust/src/contract/generated_ssr_routing.rs",
    mappings: [
      ...sameBindings("shared/contracts/ssrRouting.ts", [
        "PublicSsrIndexabilityPolicy",
        "PublicSsrLoader",
        "PublicSsrPlaceholder",
        "PublicSsrQueryName",
        "PublicSsrRefresh",
        "PublicSsrRouteDefinition",
        "PublicSsrRouteId",
        "PublicSsrRouteKind",
        "PublicSsrRouteParams",
        "PublicSsrSourceKey",
        "PublicSsrView",
      ]),
      ...sameBindings(SSR_SNAPSHOT_SOURCE, [
        "PublicSsrRouteDefinition",
        "PublicSsrRouteId",
        "PublicSsrRouteParams",
        "PublicSsrSourceKey",
      ]),
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "public-api-operation-contract",
    generatorPath: "rust/tools/generate-public-api-operations-contract.mjs",
    inputSourcePaths: ["shared/contracts/publicApiOperations.ts", JSON_SOURCE],
    outputPath: "rust/src/contract/generated_public_api_operations.rs",
    mappings: [
      ...sameBindings("shared/contracts/publicApiOperations.ts", [
        "PublicApiAuthClass",
        "PublicApiCacheClass",
        "PublicApiRateClass",
        "PublicApiOperation",
      ]),
      binding(
        "shared/contracts/publicApiOperations.ts",
        "publicApiOperations",
        "PUBLIC_API_OPERATIONS"
      ),
      binding(
        "shared/contracts/publicApiOperations.ts",
        "advertisedPublicApiOperations",
        "ADVERTISED_PUBLIC_API_OPERATIONS"
      ),
      binding(
        "shared/contracts/publicApiOperations.ts",
        "dataSourcesPublicApiOperations",
        "DATA_SOURCES_PUBLIC_API_OPERATIONS"
      ),
      binding(
        "shared/contracts/publicApiOperations.ts",
        "openApiOperations",
        "OPEN_API_OPERATIONS"
      ),
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "ssr-shared-types",
    generatorPath: "rust/tools/generate-ssr-shared-types.mjs",
    inputSourcePaths: [
      "shared/lib/ssrAdPlacement.ts",
      "shared/lib/ssrQueryPolicy.ts",
      "shared/lib/ssrRouteMatch.ts",
      ADS_SOURCE,
      "shared/contracts/ssrRouting.ts",
    ],
    outputPath: "rust/src/contract/generated_ssr_shared_types.rs",
    mappings: [
      ...sameBindings("shared/lib/ssrAdPlacement.ts", [
        "PublicSsrAdPlacementBinding",
        "PublicSsrAdRouteIdentity",
        "PublicSsrAdRouteSeed",
        "PublicSsrAdServingBinding",
      ]),
      binding("shared/lib/ssrQueryPolicy.ts", "NormalizedPublicQuery"),
      ...sameBindings("shared/lib/ssrRouteMatch.ts", [
        "PublicSsrHostProfile",
        "PublicSsrRouteMatch",
      ]),
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "backend-operation-values",
    generatorPath: "rust/tools/generate-backend-operation-values-contract.mjs",
    inputSourcePaths: [
      BACKEND_OPERATIONS_SOURCE,
      "shared/contracts/publicApiOperations.ts",
      "shared/lib/ssrRoutes.ts",
    ],
    outputPath: "rust/src/contract/generated_backend_operation_values.rs",
    mappings: [
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendBootJobSelectors",
        "BACKEND_BOOT_JOB_SELECTORS"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendOperationsDiscovery",
        "BACKEND_OPERATIONS_DISCOVERY"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendP1Compatibility",
        "BACKEND_P1_COMPATIBILITY"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendPublicApiOperations",
        "BACKEND_PUBLIC_API_OPERATIONS"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendPublicSsrRouteManifest",
        "BACKEND_PUBLIC_SSR_ROUTE_MANIFEST"
      ),
      binding(
        "shared/lib/ssrRoutes.ts",
        "PUBLIC_SSR_ROUTE_MANIFEST",
        "BACKEND_PUBLIC_SSR_ROUTE_MANIFEST"
      ),
      binding(
        BACKEND_OPERATIONS_SOURCE,
        "backendRuntimeSemantics",
        "BACKEND_RUNTIME_SEMANTICS"
      ),
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "automatic-utility",
    generatorPath: "rust/tools/generate-automatic-utility-contract.mjs",
    inputSourcePaths: [
      "shared/contracts/leaderboards.ts",
      "shared/lib/leaderboardAutomaticClock.ts",
      "shared/lib/leaderboardAutomaticContracts.ts",
    ],
    outputPath: "rust/src/contract/generated_automatic_utility.rs",
    mappings: [
      ...sameBindings("shared/lib/leaderboardAutomaticClock.ts", [
        "AutomaticCandidateServerTimeDecisionV1",
        "AutomaticQueueCapacityResultV1",
        "AutomaticTrustedClockAnchorV1",
        "AutomaticTrustedClockSampleV1",
      ]),
      ...sameBindings("shared/lib/leaderboardAutomaticContracts.ts", [
        "AutomaticCheckinCandidateJsonError",
        "AutomaticCheckinCandidateJsonResult",
      ]),
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "temporal",
    generatorPath: "rust/tools/generate-temporal-contract.mjs",
    inputSourcePaths: [
      ALERT_SOURCE,
      "shared/lib/projectedTiming.ts",
      "shared/lib/ssrRefreshWindow.ts",
    ],
    outputPath: "rust/src/contract/generated_temporal.rs",
    mappings: [
      ...sameBindings(ALERT_SOURCE, [
        "AlertRuleMatchInput",
        "SailingAlertRuleInput",
      ]).map((item) => ({ ...item, semanticTargets: ["LuxonZonedDateTime"] })),
      {
        ...binding("shared/lib/projectedTiming.ts", "ProjectedTiming"),
        semanticTargets: ["LuxonZonedDateTime"],
      },
      {
        ...binding("shared/lib/ssrRefreshWindow.ts", "SsrRefreshWindow"),
        semanticTargets: ["JavaScriptDateInstant"],
      },
    ],
  },
  {
    bindingCommentRegistry: true,
    id: "ssr-renderer-data",
    generatorPath: "rust/tools/generate-ssr-renderer-contract.mjs",
    checkCommand: [
      "rust/tools/generate-ssr-renderer-contract.mjs",
      "--data-check",
    ],
    inputSourcePaths: [
      "server/ssr/renderer/protocol.ts",
      BACKEND_OPERATIONS_SOURCE,
      "shared/contracts/ssrRenderer.ts",
    ],
    outputPath: "rust/src/ssr/generated_renderer_data.rs",
    mappings: [
      {
        ...binding(
          "shared/contracts/ssrRenderer.ts",
          "PublicSsrRenderDocumentInput"
        ),
        semanticTargets: ["UnvalidatedJson<PublicSsrSnapshot>"],
      },
      binding(
        "shared/contracts/ssrRenderer.ts",
        "PublicSsrRenderDocumentResult"
      ),
    ],
  },
  {
    id: "seo",
    generatorPath: "rust/tools/generate-seo-contract.mjs",
    inputSourcePaths: [JSON_SOURCE, SEO_SOURCE],
    outputPath: "rust/src/contract/generated_seo.rs",
    mappings: [
      ...sameBindings(JSON_SOURCE, ["JsonObject", "JsonValue"]),
      ...sameBindings(SEO_SOURCE, [
        "SEO_APP_NAME",
        "SEO_CONTENT_LAST_MODIFIED",
        "SEO_DEFAULT_DESCRIPTION",
        "SEO_DEFAULT_TITLE",
        "SEO_DESCRIPTION_EDITORIAL_REVIEW_LENGTH",
        "SEO_DESCRIPTION_FAILURE_LENGTH",
        "SEO_DESCRIPTION_LONG_REVIEW_NOTES",
        "SEO_DESCRIPTION_SHORT_RATIONALES",
        "SEO_DESCRIPTION_TARGET_MAX_LENGTH",
        "SEO_DESCRIPTION_TARGET_MIN_LENGTH",
        "SEO_HOW_MANY_BOATS_BASE_URL",
        "SEO_HOW_MANY_BOATS_HOST",
        "SEO_INDEXABLE_PATHS",
        "SEO_INDEXABLE_ROUTE_VIEWS",
        "SEO_ROUTE_VIEWS",
        "SeoDescriptionAuditEntry",
        "SeoDescriptionAuditResult",
        "SeoDescriptionAuditReviews",
        "SeoMetadata",
        "SeoProfile",
        "SeoTerminal",
        "SeoView",
      ]),
    ],
  },
  {
    id: "ssr-document",
    generatorPath: "rust/tools/generate-ssr-document-contract.mjs",
    inputSourcePaths: [SSR_DOCUMENT_SOURCE],
    outputPath: "rust/src/ssr/generated_document_contract.rs",
    mappings: sameBindings(SSR_DOCUMENT_SOURCE, [
      "PUBLIC_SSR_DOCUMENT_MODE_ATTRIBUTE",
      "PUBLIC_SSR_DOCUMENT_MODES",
      "PUBLIC_SSR_SNAPSHOT_SCRIPT_ID",
      "PublicSsrDocumentMode",
    ]),
  },
  {
    commonJsExport: "generateSnapshotSchemaProjectionSource",
    id: "ssr-snapshot-constants",
    generatorPath: "rust/src/ssr/generate_snapshot_schema_projection.cjs",
    inputSourcePaths: [SSR_SNAPSHOT_SOURCE],
    outputPath: "rust/src/ssr/snapshot_schema_projection.rs",
    mappings: sameBindings(SSR_SNAPSHOT_SOURCE, [
      "PUBLIC_SSR_FORBIDDEN_KEYS",
      "PUBLIC_SSR_SNAPSHOT_VERSION",
    ]),
  },
  {
    id: "ssr-renderer-protocol",
    generatorPath: "rust/tools/generate-ssr-renderer-contract.mjs",
    inputSourcePaths: [
      "server/ssr/renderer/protocol.ts",
      "shared/contracts/backendOperations.ts",
      "shared/contracts/ssrRenderer.ts",
    ],
    outputPath: "rust/src/ssr/generated_renderer_contract.rs",
    mappings: [
      binding(
        "shared/contracts/ssrRenderer.ts",
        "PUBLIC_SSR_RENDERER_ARTIFACT_VERSION"
      ),
    ],
  },
  {
    checkCommand: [
      "scripts/register-esbuild.js",
      "rust/src/ssr/generate_route_projection.cjs",
      "--check",
    ],
    generatedHeader:
      "// @generated by generate_route_projection.cjs from canonical TypeScript sources",
    id: "ssr-route-manifest",
    generatorPath: "rust/src/ssr/generate_route_projection.cjs",
    inputSourcePaths: [
      "shared/data/terminals.json",
      "shared/lib/seo.ts",
      "shared/lib/ssrRouteMatch.ts",
      "shared/lib/ssrRoutes.ts",
    ],
    outputPath: "rust/src/ssr/route_projection.rs",
    // retain verification of the runtime projection without crediting it as the complete source value
    mappings: [],
  },
  {
    commonJsExport: "generateSnapshotContractTypesSource",
    id: "ssr-snapshot-types",
    generatorPath: "rust/src/ssr/generate_snapshot_schema_projection.cjs",
    inputSourcePaths: [SSR_SNAPSHOT_SOURCE],
    outputPath: "rust/src/ssr/generated_snapshot_contract.rs",
    mappings: sameBindings(SSR_SNAPSHOT_SOURCE, [
      "PUBLIC_SSR_EMPTY_DATA",
      "PublicSsrAd",
      "PublicSsrAddress",
      "PublicSsrAlertGuidance",
      "PublicSsrAnnouncement",
      "PublicSsrEditorial",
      "PublicSsrEmptyPayloadMap",
      "PublicSsrFarePayload",
      "PublicSsrFeatures",
      "PublicSsrLeaderboard",
      "PublicSsrLeaderboardIndex",
      "PublicSsrLoaderOnlyOutcome",
      "PublicSsrMetadata",
      "PublicSsrNotices",
      "PublicSsrPayloadMap",
      "PublicSsrRoute",
      "PublicSsrRoutePayload",
      "PublicSsrRouteSourceMap",
      "PublicSsrSnapshot",
      "PublicSsrSourceOutcome",
      "PublicSsrSourcesFor",
      "PublicSsrTerminal",
      "PublicSsrTerminalIdentity",
      "PublicSsrTerminalLocation",
      "PublicSsrTerminalSummary",
      "PublicSsrTicketGuidance",
      "PublicSsrTransientUnavailableReason",
      "PublicSsrUnavailableReason",
      "PublicSsrVessel",
    ]),
  },
  {
    id: "supporter",
    generatorPath: "rust/tools/generate-supporter-contract.mjs",
    inputSourcePaths: [SUPPORTER_SOURCE],
    outputPath: "rust/src/contract/generated_supporter.rs",
    mappings: sameBindings(SUPPORTER_SOURCE, [
      "SUPPORTER_ENTITLEMENT_IDENTIFIER",
      "SUPPORTER_OFFERING_IDENTIFIER",
      "SupporterAccessState",
      "SupporterCheckoutAvailability",
      "SupporterEnvironment",
      "SupporterLifecycleState",
      "SupporterManagementResult",
      "SupporterPlanInterval",
      "SupporterProductOption",
      "SupporterPurchaseResult",
      "SupporterReconcileResult",
      "SupporterSource",
      "SupporterStatus",
      "SupporterStore",
      "SupporterSummary",
    ]),
  },
  {
    id: "tickets",
    generatorPath: "rust/tools/generate-ticket-contract.mjs",
    inputSourcePaths: [TICKET_CONTRACT_SOURCE, TICKET_LIBRARY_SOURCE],
    outputPath: "rust/src/contract/generated_tickets.rs",
    mappings: [
      ...sameBindings(TICKET_CONTRACT_SOURCE, [
        "ReservationAccount",
        "Ticket",
        "TICKET_LOOKUP_USER_AGENT_PROFILES",
        "TicketCodeFormat",
        "TicketLookupAdminSettings",
        "TicketLookupUserAgentProfileId",
        "TicketStorage",
      ]),
      ...sameBindings(TICKET_LIBRARY_SOURCE, [
        "DisplayTicketInfo",
        "SavedTicketReference",
        "TicketProductKind",
      ]),
    ],
  },
  {
    id: "user",
    generatorPath: "rust/tools/generate-user-contract.mjs",
    inputSourcePaths: [USER_SOURCE],
    outputPath: "rust/src/contract/generated_user.rs",
    mappings: sameBindings(USER_SOURCE, [
      "ACCOUNT_DELETION_CONFIRMATION",
      "AccountDeletionPayload",
      "AccountDeletionResult",
      "AlertRule",
      "AlertSubscriptions",
      "AppMetadata",
      "CurrentUser",
      "UserMetadata",
      "UserUpdatePayload",
    ]),
  },
];

// parse public rust declarations without treating references as declarations
export function rustDeclarations(source) {
  const declarations = [];
  RUST_DECLARATION_PATTERN.lastIndex = 0;
  let match;
  // collect every public top-level declaration
  while ((match = RUST_DECLARATION_PATTERN.exec(source)) !== null) {
    declarations.push({ kind: match[1], symbol: match[2] });
  }
  return declarations;
}

// read exact generator-emitted source binding identities
export function sourceBindingComments(source) {
  return [...source.matchAll(/^\/\/ Source binding: (.+)$/gmu)]
    .map((match) => match[1])
    .sort(compareText);
}

// execute one source generator and capture exact checked-in evidence
function loadFamilyEvidence(repositoryRoot, family) {
  const generatorFile = path.join(repositoryRoot, family.generatorPath);
  const outputFile = path.join(repositoryRoot, family.outputPath);
  const checkedInSource = fs.existsSync(outputFile)
    ? fs.readFileSync(outputFile, "utf8")
    : null;
  const generatorSource = fs.readFileSync(generatorFile);
  const inputSourceEvidence = family.inputSourcePaths.map((sourcePath) => {
    const source = fs.readFileSync(path.join(repositoryRoot, sourcePath));
    return { path: sourcePath, sha256: sha256(source) };
  });
  const invocation = family.checkCommand
    ? family.checkCommand
    : family.commonJsExport
      ? [
          "-e",
          `const generator = require(${JSON.stringify(generatorFile)}); process.stdout.write(generator[${JSON.stringify(family.commonJsExport)}]());`,
        ]
      : [generatorFile, "--stdout"];
  const result = spawnSync(process.execPath, invocation, {
    cwd: repositoryRoot,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  // retain generator failure as gate evidence
  if (result.error || result.status !== 0) {
    return {
      ...family,
      error:
        result.error?.message ?? result.stderr.trim() ?? "generator failed",
      generatedSource: family.checkCommand
        ? (checkedInSource ?? "")
        : (result.stdout ?? ""),
      checkedInSource,
      generatorSha256: sha256(generatorSource),
      inputSourceEvidence,
    };
  }
  return {
    ...family,
    checkedInSource,
    generatedSource: family.checkCommand
      ? (checkedInSource ?? "")
      : result.stdout,
    generatorSha256: sha256(generatorSource),
    inputSourceEvidence,
  };
}

// load every configured family in stable order
export function loadSourceGeneratorFamilies(
  repositoryRoot = REPOSITORY_ROOT,
  configuredFamilies = SOURCE_GENERATOR_FAMILIES
) {
  return [...configuredFamilies]
    .sort((left, right) => compareText(left.id, right.id))
    .map((family) => loadFamilyEvidence(repositoryRoot, family));
}

// count reviewed classification rows
function classificationCounts(bindings) {
  const counts = {};
  // count each canonical review class
  for (const item of bindings) {
    const classification = item.review?.classification ?? "unclassified";
    counts[classification] = (counts[classification] ?? 0) + 1;
  }
  return Object.fromEntries(
    Object.entries(counts).sort(([left], [right]) => compareText(left, right))
  );
}

// group exact remaining ids by canonical source
function remainingBySource(remainingIds) {
  const groups = new Map();
  // retain every exact binding id in its source family
  for (const id of remainingIds) {
    const [sourcePath] = id.split("#", 1);
    const ids = groups.get(sourcePath) ?? [];
    ids.push(id);
    groups.set(sourcePath, ids);
  }
  return [...groups]
    .map(([sourcePath, ids]) => ({
      count: ids.length,
      ids: ids.sort(compareText),
      sourcePath,
    }))
    .sort(
      (left, right) =>
        right.count - left.count ||
        compareText(left.sourcePath, right.sourcePath)
    );
}

// evaluate explicit source-backed generator evidence against one inventory
export function analyzeSharedContractCoverage({ inventory, families }) {
  const errors = [];
  const bindingsById = new Map(
    inventory.bindings.map((item) => [item.id, item])
  );
  const evidencePaths = new Set([
    ...(inventory.sourceFiles ?? []).map((item) => item.id),
    ...(inventory.rawJson ?? []).map((item) => item.id),
  ]);
  const mappingOwners = new Map();
  const acceptedMappings = [];
  const familyReports = [];
  // identify ambiguous registry rows before validating any family
  for (const family of families) {
    // record every explicit claimant
    for (const mapping of family.mappings) {
      const owners = mappingOwners.get(mapping.id) ?? [];
      owners.push(family.id);
      mappingOwners.set(mapping.id, owners);
    }
  }
  // validate each generator family independently
  for (const family of [...families].sort((left, right) =>
    compareText(left.id, right.id)
  )) {
    const familyErrors = [];
    const familyCandidates = [];
    const sourcePathSet = new Set(family.inputSourcePaths);
    // require every claimed input in canonical discovery
    for (const sourcePath of family.inputSourcePaths) {
      if (
        sourcePath.startsWith("shared/") &&
        evidencePaths.size > 0 &&
        !evidencePaths.has(sourcePath)
      ) {
        familyErrors.push(`unknown generator input ${sourcePath}`);
      }
    }
    // reject generator execution failures before mappings
    if (family.error) familyErrors.push(`generator failed: ${family.error}`);
    // reject absent or stale checked-in output
    if (family.checkedInSource === null) {
      familyErrors.push(`missing output ${family.outputPath}`);
    } else if (family.generatedSource !== family.checkedInSource) {
      familyErrors.push(`stale output ${family.outputPath}`);
    }
    const expectedHeader =
      family.generatedHeader ??
      `// @generated by ${family.generatorPath}; do not edit.`;
    // bind checked-in bytes to their declared generator
    if (!family.generatedSource.startsWith(expectedHeader)) {
      familyErrors.push(`missing generator header ${expectedHeader}`);
    }
    // require comment-registry generators to expose every configured binding
    if (family.bindingCommentRegistry) {
      const commentIds = sourceBindingComments(family.generatedSource);
      const mappingIds = family.mappings
        .map((mapping) => mapping.id)
        .sort(compareText);
      if (JSON.stringify(commentIds) !== JSON.stringify(mappingIds)) {
        familyErrors.push(
          `source binding comments differ from mappings: comments=${commentIds.join(",")} mappings=${mappingIds.join(",")}`
        );
      }
    }
    const declarations = rustDeclarations(family.generatedSource);
    const declarationsBySymbol = new Map();
    // index actual rust declarations without resolving by name
    for (const declaration of declarations) {
      const matches = declarationsBySymbol.get(declaration.symbol) ?? [];
      matches.push(declaration);
      declarationsBySymbol.set(declaration.symbol, matches);
    }
    // verify every explicit reviewed mapping
    for (const mapping of family.mappings) {
      const owners = mappingOwners.get(mapping.id) ?? [];
      // fail on multiple generators claiming one canonical binding
      if (owners.length !== 1) {
        familyErrors.push(
          `ambiguous binding ${mapping.id}: ${owners.sort(compareText).join(", ")}`
        );
      }
      const item = bindingsById.get(mapping.id);
      // reject mappings deleted from compiler discovery
      if (!item) {
        familyErrors.push(`stale mapping ${mapping.id}`);
        continue;
      }
      // reject retained callable/nondata rows in generated coverage
      if (!DATA_CLASSIFICATIONS.has(item.review?.classification)) {
        familyErrors.push(
          `nondata mapping ${mapping.id}: ${item.review?.classification ?? "unclassified"}`
        );
      }
      // require the exact reviewed semantic mapping domain rather than a type-name match
      if (item.review?.classification === "explicit-semantic-library-mapping") {
        const targets = (item.review.semanticMappings ?? [])
          .map((entry) => entry.targetDomain)
          .sort(compareText);
        if (
          targets.length === 0 ||
          JSON.stringify(targets) !==
            JSON.stringify(
              [...(mapping.semanticTargets ?? [])].sort(compareText)
            )
        ) {
          familyErrors.push(
            `semantic mapping target mismatch for ${mapping.id}`
          );
        }
      }
      const sourcePath = mapping.id.slice(0, mapping.id.lastIndexOf("#"));
      // require the generator to identify the binding source as an input
      if (!sourcePathSet.has(sourcePath)) {
        familyErrors.push(
          `unbound generator input for ${mapping.id}: ${sourcePath}`
        );
      }
      // never credit opaque json strings as generated rust contracts
      if (mapping.rustSymbol.endsWith("_JSON")) {
        familyErrors.push(
          `opaque JSON rust symbol is not contract coverage for ${mapping.id}: ${mapping.rustSymbol}`
        );
      }
      const rustMatches = declarationsBySymbol.get(mapping.rustSymbol) ?? [];
      // require one exact emitted declaration rather than a reference hit
      if (rustMatches.length !== 1) {
        familyErrors.push(
          `rust symbol ${mapping.rustSymbol} for ${mapping.id} has ${rustMatches.length} public declarations`
        );
      }
      const rustKind = rustMatches[0]?.kind;
      // require type-only bindings to emit an actual rust type
      if (
        item.meaning?.hasType === true &&
        item.meaning?.hasValue === false &&
        !RUST_TYPE_DECLARATION_KINDS.has(rustKind)
      ) {
        familyErrors.push(
          `type binding ${mapping.id} maps to non-type rust ${rustKind ?? "missing"} ${mapping.rustSymbol}`
        );
      }
      // require value-only bindings to emit static data rather than behavior
      if (
        item.meaning?.hasType === false &&
        item.meaning?.hasValue === true &&
        !["const", "static"].includes(rustKind)
      ) {
        familyErrors.push(
          `value binding ${mapping.id} maps to non-data rust ${rustKind ?? "missing"} ${mapping.rustSymbol}`
        );
      }
      // preserve enum ownership across both namespaces
      if (
        item.meaning?.hasType === true &&
        item.meaning?.hasValue === true &&
        rustKind !== "enum"
      ) {
        familyErrors.push(
          `type/value binding ${mapping.id} maps to non-enum rust ${rustKind ?? "missing"} ${mapping.rustSymbol}`
        );
      }
      // retain valid candidates until the whole family passes
      if (rustMatches.length === 1) {
        familyCandidates.push({
          bindingId: mapping.id,
          familyId: family.id,
          rustDeclaration: rustMatches[0],
          rustSymbol: mapping.rustSymbol,
        });
      }
    }
    // accept no partial output from a failed generator family
    if (familyErrors.length === 0) {
      acceptedMappings.push(...familyCandidates);
    }
    errors.push(...familyErrors.map((error) => `${family.id}: ${error}`));
    familyReports.push({
      errors: familyErrors.sort(compareText),
      generatedSha256: sha256(family.generatedSource),
      generatorPath: family.generatorPath,
      generatorSha256: family.generatorSha256 ?? null,
      id: family.id,
      inputSourceEvidence: family.inputSourceEvidence ?? null,
      inputSourcePaths: [...family.inputSourcePaths].sort(compareText),
      mappedBindingCount:
        familyErrors.length === 0 ? family.mappings.length : 0,
      outputPath: family.outputPath,
      outputSha256:
        family.checkedInSource === null ? null : sha256(family.checkedInSource),
    });
  }
  const acceptedIds = new Set(acceptedMappings.map((item) => item.bindingId));
  const dataRows = inventory.bindings.filter((item) =>
    DATA_CLASSIFICATIONS.has(item.review?.classification)
  );
  const remainingDataIds = dataRows
    .map((item) => item.id)
    .filter((id) => !acceptedIds.has(id))
    .sort(compareText);
  const bySource = remainingBySource(remainingDataIds);
  const generatedRows = dataRows.filter(
    (item) => item.review.classification === "generated-data"
  );
  const mappedGeneratedCount = generatedRows.filter((item) =>
    acceptedIds.has(item.id)
  ).length;
  const semanticRows = dataRows.filter(
    (item) => item.review.classification === "explicit-semantic-library-mapping"
  );
  const mappedSemanticCount = semanticRows.filter((item) =>
    acceptedIds.has(item.id)
  ).length;
  const reviewedClassificationCounts = classificationCounts(inventory.bindings);
  const unexpectedRows = inventory.bindings.filter(
    (item) =>
      !DATA_CLASSIFICATIONS.has(item.review?.classification) &&
      !RETAINED_CLASSIFICATIONS.has(item.review?.classification)
  );
  // reject unreviewed or unsupported classifications globally
  if (unexpectedRows.length > 0) {
    errors.push(
      `unsupported classifications: ${unexpectedRows.map((item) => item.id).join(", ")}`
    );
  }
  return {
    complete: errors.length === 0 && remainingDataIds.length === 0,
    counts: {
      classifications: reviewedClassificationCounts,
      explicitSemanticLibraryMapping: {
        generatorBacked: mappedSemanticCount,
        remaining: semanticRows.length - mappedSemanticCount,
        total: semanticRows.length,
      },
      generatedData: {
        generatorBacked: mappedGeneratedCount,
        remaining: generatedRows.length - mappedGeneratedCount,
        total: generatedRows.length,
      },
      retained: {
        executableNondata:
          reviewedClassificationCounts["executable-nondata"] ?? 0,
        nodeOnlyCallable:
          reviewedClassificationCounts["node-only-callable"] ?? 0,
      },
      totalBindings: inventory.bindings.length,
    },
    errors: errors.sort(compareText),
    families: familyReports,
    formatVersion: COVERAGE_FORMAT_VERSION,
    inventoryContentHash: inventory.contentHash ?? null,
    inventoryEvidence: {
      compiler: inventory.compiler ?? null,
      rawJson: (inventory.rawJson ?? [])
        .map((item) => ({ contentHash: item.contentHash, id: item.id }))
        .sort((left, right) => compareText(left.id, right.id)),
      sourceFiles: (inventory.sourceFiles ?? [])
        .map((item) => ({ contentHash: item.contentHash, id: item.id }))
        .sort((left, right) => compareText(left.id, right.id)),
    },
    mappings: acceptedMappings.sort((left, right) =>
      compareText(left.bindingId, right.bindingId)
    ),
    nextMissingFamily: bySource[0] ?? null,
    remainingBySource: bySource,
    remainingDataIds,
  };
}

// rediscover all shared declarations and validate canonical inventory bytes
export function loadVerifiedInventory(
  repositoryRoot = REPOSITORY_ROOT,
  inventoryPath = DEFAULT_INVENTORY_PATH
) {
  const inventoryFile = path.resolve(repositoryRoot, inventoryPath);
  const canonicalBytes = fs.readFileSync(inventoryFile, "utf8");
  const canonical = JSON.parse(canonicalBytes);
  const discovered = discoverSharedInventory(repositoryRoot);
  const current = mergeInventoryReviews(discovered, canonical);
  const errors = validateSharedInventory(current, canonical, repositoryRoot);
  // require exact canonical bytes after recursive compiler discovery
  if (renderSharedInventory(current) !== canonicalBytes) {
    errors.push(
      `Inventory bytes are stale: ${inventoryPath}; run inventory-shared-types.mjs --update and review the diff.`
    );
  }
  return { errors, inventory: current };
}

// render one deterministic machine-readable report
export function renderSharedContractCoverage(report) {
  return `${JSON.stringify(report, null, 2)}\n`;
}

// parse one side-effect-free report or fail-closed check mode
function parseMode(argumentsList) {
  const mode = argumentsList[0] ?? "--check";
  // accept one explicit mode only
  if (argumentsList.length > 1 || !["--check", "--report"].includes(mode)) {
    throw new Error(
      "usage: generate-shared-contract-coverage.mjs [--check|--report]"
    );
  }
  return mode;
}

// run fresh discovery, generators, and global closure analysis
export function runSharedContractCoverage({
  argumentsList = process.argv.slice(2),
  repositoryRoot = REPOSITORY_ROOT,
} = {}) {
  const mode = parseMode(argumentsList);
  const verified = loadVerifiedInventory(repositoryRoot);
  const families = loadSourceGeneratorFamilies(repositoryRoot);
  const report = analyzeSharedContractCoverage({
    families,
    inventory: verified.inventory,
  });
  report.errors = [...verified.errors, ...report.errors].sort(compareText);
  report.complete =
    report.errors.length === 0 && report.remainingDataIds.length === 0;
  process.stdout.write(renderSharedContractCoverage(report));
  // fail closed only in check mode
  if (mode === "--check" && !report.complete) {
    process.stderr.write(
      `shared contract coverage incomplete: ${report.counts.generatedData.remaining} generated-data and ${report.counts.explicitSemanticLibraryMapping.remaining} semantic-mapping bindings remain; next ${report.nextMissingFamily?.sourcePath ?? "none"} (${report.nextMissingFamily?.count ?? 0})\n`
    );
    process.exitCode = 1;
  }
  return report;
}

const isDirect =
  process.argv[1] !== undefined &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
// execute only as the requested cli
if (isDirect) {
  try {
    runSharedContractCoverage();
  } catch (error) {
    const message = error instanceof Error ? error.stack : String(error);
    process.stderr.write(`generate-shared-contract-coverage: ${message}\n`);
    process.exitCode = 1;
  }
}
