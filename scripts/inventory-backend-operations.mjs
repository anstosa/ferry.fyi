#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

import { format as formatSource } from "prettier";
import ts from "typescript";

import { buildCaseBoundInventory } from "./backend-operation-case-evidence.mjs";

export const P1_MANIFEST_VERSION =
  "p1-7521915bfc771ee8a1383d53d456dc994cdf80a2336cd904e7dfcba529dbc7e1";

const ROUTE_METHODS = new Set([
  "all",
  "delete",
  "get",
  "head",
  "options",
  "patch",
  "post",
  "put",
  "use",
]);

const EXPRESS_NON_REGISTRATION_METHODS = new Set([
  "disable",
  "enable",
  "listen",
  "param",
  "route",
  "set",
]);

const ASYNC_INITIATOR_NAMES = new Set([
  "beginOperationInBackground",
  "deferStartupMaintenance",
  "refreshEstimatesBestEffort",
  "refreshTideForecastsBestEffort",
  "refreshWeatherForecastsBestEffort",
  "scheduleJob",
  "sendNotificationRegistrationProof",
  "sendStagedNotificationIntent",
  "sendPush",
  "setImmediate",
  "warmFareCatalogInBackground",
  "warmFareQuoteInBackground",
]);

const EFFECT_IDS = {
  adminLease: "effect.db.admin-operation-lease",
  applicationRead: "effect.db.application-read",
  applicationWrite: "effect.db.application-write",
  auth0Management: "effect.provider.auth0-management-mutation",
  auth0Userinfo: "effect.provider.auth0-userinfo-read",
  cache: "effect.cache.runtime-memory",
  cameraDiagnostics: "effect.fs.camera-diagnostics",
  cameraRecorder: "effect.process.camera-recorder",
  capacityCommit: "effect.db.capacity-observation-commit",
  detector: "effect.provider.detector-compute",
  diagnosticOwnerProbe: "effect.process.diagnostic-owner-probe",
  devDiagnostics: "effect.fs.dev-diagnostics",
  fareCommit: "effect.db.fare-cache-commit",
  fcm: "effect.provider.fcm-send",
  forecastWorker: "effect.process.forecast-worker",
  googleMonitoring: "effect.provider.google-monitoring-read",
  googlePlaces: "effect.provider.google-places-read",
  googleRoutes: "effect.provider.google-routes-call",
  googleUsageCommit: "effect.db.google-routes-usage-commit",
  leaderboardCommit: "effect.db.leaderboard-automatic-commit",
  openai: "effect.provider.openai-response",
  openaiCommit: "effect.db.openai-camera-slot-commit",
  revenueCatCommit: "effect.db.revenuecat-webhook-commit",
  revenueCatMutation: "effect.provider.revenuecat-management-mutation",
  revenueCatRead: "effect.provider.revenuecat-read",
  runtimeTelemetry: "effect.telemetry.runtime",
  s3: "effect.provider.s3-ota-read",
  scheduler: "effect.timer.scheduler",
  supporterCommit: "effect.db.supporter-commit",
  supporterLocalWrite: "effect.db.supporter-local-write",
  ticketCurl: "effect.process.ticket-curl",
  ticketProvider: "effect.provider.wsf-ticket-read",
  ticketTemp: "effect.fs.ticket-temp",
  timeoutRetry: "effect.timer.timeout-retry",
  weatherCommit: "effect.db.weather-tide-demand-commit",
  weatherProvider: "effect.provider.weather-tide-demand-read",
  wsdotCamera: "effect.provider.wsdot-camera-read",
  wsfCommit: "effect.db.wsf-refresh-commit",
  wsfProvider: "effect.provider.wsf-read",
};

const TOPOLOGY = {
  "server/controllers/api/addressSuggestions.ts#createAddressSuggestionRouter":
    {
      environment: "all",
      order: 610,
      prefix: "/api/sailing-recommendations/address-suggestions",
      surface: "api-address-suggestions",
    },
  "server/controllers/api/admin.ts#<module>": {
    environment: "all",
    order: 800,
    prefix: "/api/admin",
    surface: "api-admin",
  },
  "server/controllers/api/admin/ads.ts#<module>": {
    environment: "all",
    order: 811,
    prefix: "/api/admin/ads",
    surface: "api-admin-ads",
  },
  "server/controllers/api/admin/cameraDetectionAi.ts#createCameraDetectionAiRouter":
    {
      environment: "development",
      order: 821,
      prefix: "/api/admin/camera-detection",
      surface: "api-admin-camera-ai",
    },
  "server/controllers/api/admin/content.ts#<module>": {
    environment: "all",
    order: 814,
    prefix: "/api/admin/content",
    surface: "api-admin-content",
  },
  "server/controllers/api/admin/features.ts#registerFeatureFlagRoutes": {
    environment: "all",
    order: 819,
    prefix: "/api/admin/features",
    surface: "api-admin-features",
  },
  "server/controllers/api/admin/leaderboards.ts#<module>": {
    environment: "all",
    order: 812,
    prefix: "/api/admin/leaderboards",
    surface: "api-admin-leaderboards",
  },
  "server/controllers/api/admin/notifications.ts#<module>": {
    environment: "all",
    order: 815,
    prefix: "/api/admin/notifications",
    surface: "api-admin-notifications",
  },
  "server/controllers/api/admin/openaiCameras.ts#<module>": {
    environment: "all",
    order: 813,
    prefix: "/api/admin/openai-cameras",
    surface: "api-admin-openai-cameras",
  },
  "server/controllers/api/admin/operations.ts#<module>": {
    environment: "all",
    order: 816,
    prefix: "/api/admin/operations",
    surface: "api-admin-operations",
  },
  "server/controllers/api/admin/terminalLocations.ts#<module>": {
    environment: "all",
    order: 818,
    prefix: "/api/admin/terminal-locations",
    surface: "api-admin-terminal-locations",
  },
  "server/controllers/api/admin/tickets.ts#<module>": {
    environment: "all",
    order: 817,
    prefix: "/api/admin/tickets",
    surface: "api-admin-tickets",
  },
  "server/controllers/api/admin/users.ts#<module>": {
    environment: "all",
    order: 810,
    prefix: "/api/admin/users",
    surface: "api-admin-users",
  },
  "server/controllers/api/ads.ts#<module>": {
    environment: "all",
    order: 520,
    prefix: "/api/ads",
    surface: "api-ads",
  },
  "server/controllers/api/cameraDetectionDebugger.ts#createCameraDetectionDebuggerPageRouter":
    {
      environment: "development",
      order: 1110,
      prefix: "/dev/camera-detection",
      surface: "development-camera-pages",
    },
  "server/controllers/api/cameraDetectionDebugger.ts#createCameraDetectionDebuggerRouter":
    [
      {
        environment: "development",
        order: 750,
        prefix: "/api/debug/camera-detection",
        surface: "api-debug-camera",
      },
      {
        environment: "development",
        order: 822,
        prefix: "/api/admin/camera-detection",
        surface: "api-admin-camera-debug",
      },
    ],
  "server/controllers/api/cameras.ts#<module>": {
    environment: "all",
    order: 500,
    prefix: "/api/cameras",
    surface: "api-cameras",
  },
  "server/controllers/api/debug.ts#<module>": {
    environment: "development",
    order: 760,
    prefix: "/api/debug",
    surface: "api-debug",
  },
  "server/controllers/api/fares.ts#createFareRouter": {
    environment: "all",
    order: 630,
    prefix: "/api/fares",
    surface: "api-fares",
  },
  "server/controllers/api/features.ts#<module>": {
    environment: "all",
    order: 640,
    prefix: "/api/features",
    surface: "api-features",
  },
  "server/controllers/api/iosMigration.ts#createIosMigrationRouter": {
    environment: "all",
    order: 830,
    prefix: "/api/ios-migration",
    surface: "api-ios-migration",
  },
  "server/controllers/api/leaderboardAutomaticNative.ts#createAutomaticLeaderboardNativeRouter":
    {
      environment: "all",
      order: 300,
      prefix: "/api/leaderboards/native",
      surface: "native-automatic-leaderboard",
    },
  "server/controllers/api/leaderboards.ts#<module>": {
    environment: "all",
    order: 660,
    prefix: "/api/leaderboards",
    surface: "api-leaderboards",
  },
  "server/controllers/api/notifications.ts#<module>": {
    environment: "all",
    order: 835,
    prefix: "/api/notifications",
    surface: "api-notifications"
  },
  "server/controllers/api/ota.ts#<module>": {
    environment: "all",
    order: 410,
    prefix: "/api/ota",
    surface: "api-ota",
  },
  "server/controllers/api/sailingRecommendations.ts#createSailingRecommendationRouter":
    {
      environment: "all",
      order: 620,
      prefix: "/api/sailing-recommendations",
      surface: "api-sailing-recommendations",
    },
  "server/controllers/api/schedule.ts#<module>": {
    environment: "all",
    order: 590,
    prefix: "/api/schedule",
    surface: "api-schedule",
  },
  "server/controllers/api/supporter.ts#<module>": {
    environment: "all",
    order: 850,
    prefix: "/api/supporter",
    surface: "api-supporter",
  },
  "server/controllers/api/terminals.ts#<module>": {
    environment: "all",
    order: 580,
    prefix: "/api/terminals",
    surface: "api-terminals",
  },
  "server/controllers/api/weatherAdvisories.ts#<module>": {
    environment: "all",
    order: 605,
    prefix: "/api/weather-advisories",
    surface: "api-weather-advisories"
  },
  "server/controllers/api/tickets.ts#<module>": {
    environment: "all",
    order: 650,
    prefix: "/api/tickets",
    surface: "api-tickets",
  },
  "server/controllers/api/user.ts#<module>": {
    environment: "all",
    order: 840,
    prefix: "/api/user",
    surface: "api-user",
  },
  "server/controllers/api/vessels.ts#<module>": {
    environment: "all",
    order: 570,
    prefix: "/api/vessels",
    surface: "api-vessels",
  },
  "server/controllers/revenueCatWebhook.ts#createRevenueCatWebhookRouter": {
    environment: "all",
    order: 200,
    prefix: "/api/supporter/revenuecat/webhook",
    surface: "revenuecat-webhook",
  },
  "server/controllers/static/adReports.ts#createAdReportRouter": {
    environment: "all",
    order: 150,
    prefix: "/ad-reports",
    surface: "ad-reports",
  },
  "server/controllers/static/adReports.ts#createLegacyAdReportRedirectRouter": {
    environment: "all",
    order: 140,
    prefix: "",
    surface: "legacy-ad-report-host",
  },
  "server/controllers/static/browser.ts#createBrowserRouter": {
    environment: "all",
    order: 1400,
    prefix: "",
    surface: "browser",
  },
  "server/controllers/static/index.ts#createStaticPolicyRouter": {
    environment: "all",
    order: 1210,
    prefix: "",
    surface: "static-policy",
  },
  "server/controllers/static/index.ts#createStaticRouter": {
    environment: "all",
    order: 1200,
    prefix: "",
    surface: "static",
  },
  "server/lib/serverRuntime.ts#createHealthRouter": {
    environment: "all",
    order: 100,
    prefix: "",
    surface: "health",
  },
};

const JOB_DEFINITIONS = [
  {
    effectIds: [EFFECT_IDS.capacityCommit],
    id: "job.capacity-observation-retention",
    lease:
      "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update",
    notifications: "none",
    registryOperation: "capacity-observation-retention",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.capacity-observation-retention",
  },
  {
    effectIds: [EFFECT_IDS.googleMonitoring, EFFECT_IDS.googleUsageCommit],
    id: "job.google-routes-usage-export",
    lease:
      "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update",
    notifications: "no app notification send",
    registryOperation: "google-routes-usage-export",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.google-routes-usage-export",
  },
  {
    effectIds: [EFFECT_IDS.wsdotCamera, EFFECT_IDS.detector, EFFECT_IDS.cache],
    id: "job.camera-line-detection-refresh",
    lease:
      "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update",
    notifications: "none",
    registryOperation: "camera-line-detection-refresh",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.camera-line-detection-refresh",
  },
  {
    effectIds: [
      EFFECT_IDS.wsdotCamera,
      EFFECT_IDS.detector,
      EFFECT_IDS.openai,
      EFFECT_IDS.openaiCommit,
    ],
    id: "job.openai-camera-line-detection-refresh",
    lease:
      "fixed five-minute slot ending ten seconds before the next boundary; no heartbeat; final update is token-conditional but provider effects are not generally fenced",
    notifications: "none",
    registryOperation: "openai-camera-line-detection-refresh",
    retry:
      "no registry retry; provider/runtime behavior remains separately bounded",
    shutdown:
      "tracked only when invoked through the server background registry; abortability is provider-specific",
    source:
      "server/lib/admin/operations.ts:operationRegistry.openai-camera-line-detection-refresh",
  },
  {
    effectIds: [EFFECT_IDS.cache],
    id: "job.clear-wsf-memory-cache",
    lease:
      "its own 15-minute registry lease with 7.5-minute heartbeat and token-conditional final update",
    notifications: "none",
    registryOperation: "clear-wsf-memory-cache",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.clear-wsf-memory-cache",
  },
  {
    effectIds: [EFFECT_IDS.weatherProvider, EFFECT_IDS.weatherCommit],
    id: "job.demand-events-refresh",
    lease:
      "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update",
    notifications: "none",
    registryOperation: "demand-events-refresh",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.demand-events-refresh",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.fareCommit],
    id: "job.fare-catalog-refresh",
    lease:
      "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update",
    notifications: "none",
    registryOperation: "fare-catalog-refresh",
    retry:
      "no operation retry; per-entry warm failures are swallowed and due entries are launched without awaiting completion",
    shutdown:
      "registry wrapper is tracked; inner due-entry background warms are untracked",
    source:
      "server/lib/admin/operations.ts:operationRegistry.fare-catalog-refresh",
  },
  {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    id: "job.leaderboard-rebuild",
    lease:
      "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update",
    notifications: "none",
    registryOperation: "leaderboard-rebuild",
    retry: "manual only; no automatic retry",
    shutdown:
      "admin HTTP request lifetime; not registered in the background registry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.leaderboard-rebuild",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.wsfCommit, EFFECT_IDS.cache],
    id: "job.schedule-refresh",
    lease: "shared WSF registry lease",
    notifications: "none",
    registryOperation: "schedule-refresh",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source: "server/lib/admin/operations.ts:operationRegistry.schedule-refresh",
  },
  {
    effectIds: [
      EFFECT_IDS.revenueCatRead,
      EFFECT_IDS.supporterCommit,
      EFFECT_IDS.supporterLocalWrite,
    ],
    id: "job.supporter-entitlement-reconcile",
    lease:
      "15-minute registry lease for registry invocation; direct recovery uses the supporter's inner coordination only",
    notifications: "none",
    registryOperation: "supporter-entitlement-reconcile",
    retry: "bounded pending-work recovery defined by supporter state",
    shutdown: "scheduled direct and registry invocations are tracked",
    source:
      "server/lib/admin/operations.ts:operationRegistry.supporter-entitlement-reconcile",
  },
  {
    effectIds: [EFFECT_IDS.supporterLocalWrite],
    id: "job.supporter-provider-action-window-cleanup",
    lease:
      "15-minute registry lease for registry invocation; direct hourly callback has no universal registry lease",
    notifications: "none",
    registryOperation: "supporter-provider-action-window-cleanup",
    retry: "no automatic retry",
    shutdown: "scheduled direct and registry invocations are tracked",
    source:
      "server/lib/admin/operations.ts:operationRegistry.supporter-provider-action-window-cleanup",
  },
  {
    effectIds: [EFFECT_IDS.weatherProvider, EFFECT_IDS.weatherCommit],
    id: "job.tide-forecast-refresh",
    lease:
      "15-minute registry lease when forced manually; nested best-effort refresh uses a process-local overlap/rate guard",
    notifications: "none",
    registryOperation: "tide-forecast-refresh",
    retry: "no automatic retry",
    shutdown: "nested promise is untracked by BackgroundRegistry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.tide-forecast-refresh",
  },
  {
    effectIds: [EFFECT_IDS.weatherProvider, EFFECT_IDS.weatherCommit],
    id: "job.weather-forecast-refresh",
    lease:
      "15-minute registry lease when forced manually; nested best-effort refresh uses a process-local overlap/rate guard",
    notifications: "none",
    registryOperation: "weather-forecast-refresh",
    retry: "no automatic retry",
    shutdown: "nested promise is untracked by BackgroundRegistry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.weather-forecast-refresh",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.wsfCommit],
    id: "job.wsf-daily-refresh",
    lease: "shared WSF registry lease",
    notifications: "none",
    registryOperation: "wsf-daily-refresh",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source:
      "server/lib/admin/operations.ts:operationRegistry.wsf-daily-refresh",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.wsfCommit, EFFECT_IDS.cache,
      EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite, EFFECT_IDS.fcm],
    id: "job.wsf-long-refresh",
    lease: "shared WSF registry lease plus process-local overlap guard",
    notifications: "captures bulletin candidates for post-settlement delivery by the notification owner",
    registryOperation: "wsf-long-refresh",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source: "server/lib/admin/operations.ts:operationRegistry.wsf-long-refresh",
  },
  {
    effectIds: [
      EFFECT_IDS.wsfProvider,
      EFFECT_IDS.wsfCommit,
      EFFECT_IDS.cache,
      EFFECT_IDS.forecastWorker,
      EFFECT_IDS.weatherProvider,
      EFFECT_IDS.weatherCommit,
    ],
    id: "job.wsf-refresh",
    lease:
      "shared WSF registry lease; nested estimate/tide/weather work has process-local overlap/rate guards",
    notifications: "explicit no-notification WSF path",
    registryOperation: "wsf-refresh",
    retry: "no automatic retry",
    shutdown:
      "outer registry invocation tracked; nested best-effort promises untracked",
    source: "server/lib/admin/operations.ts:operationRegistry.wsf-refresh",
  },
  {
    effectIds: [
      EFFECT_IDS.wsfProvider,
      EFFECT_IDS.wsfCommit,
      EFFECT_IDS.cache,
      EFFECT_IDS.forecastWorker,
      EFFECT_IDS.weatherProvider,
      EFFECT_IDS.weatherCommit,
      EFFECT_IDS.fcm,
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite
    ],
    id: "job.wsf-short-notifying-refresh",
    lease:
      "shared WSF registry lease plus process-local short-refresh overlap guard",
    notifications:
      "stages public crossing observations under the refresh lease; committed handoff wakes tracked notification expansion and submission",
    registryOperation: "wsf-short-notifying-refresh",
    retry:
      "no refresh retry; the independent delivery owner applies bounded retries only for known temporary rejections",
    shutdown:
      "outer registry invocation tracked; nested estimate/tide/weather work untracked",
    source:
      "server/lib/admin/operations.ts:operationRegistry.wsf-short-notifying-refresh",
  },
  {
    effectIds: [
      EFFECT_IDS.wsfProvider,
      EFFECT_IDS.wsfCommit,
      EFFECT_IDS.cache,
      EFFECT_IDS.forecastWorker,
      EFFECT_IDS.weatherProvider,
      EFFECT_IDS.weatherCommit,
    ],
    id: "job.wsf-short-refresh",
    lease:
      "shared WSF registry lease plus process-local short-refresh overlap guard",
    notifications: "explicit no-notification WSF path",
    registryOperation: "wsf-short-refresh",
    retry: "no automatic retry",
    shutdown:
      "outer registry invocation tracked; nested estimate/tide/weather work untracked",
    source:
      "server/lib/admin/operations.ts:operationRegistry.wsf-short-refresh",
  },
  {
    effectIds: [
      EFFECT_IDS.wsfProvider,
      EFFECT_IDS.wsfCommit,
      EFFECT_IDS.cache,
      EFFECT_IDS.forecastWorker,
      EFFECT_IDS.weatherProvider,
      EFFECT_IDS.weatherCommit,
      EFFECT_IDS.fcm,
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite
    ],
    id: "job.wsf-notifying-refresh",
    lease:
      "shared WSF registry lease; nested work retains its process-local guards",
    notifications:
      "captures bulletin and crossing work, with fixed public staging and exact lease settlement before notification dispatch",
    registryOperation: "wsf-notifying-refresh",
    retry: "no job retry; provider acceptance is not delivery",
    shutdown:
      "outer registry invocation tracked; nested estimate/tide/weather work untracked",
    source:
      "server/lib/admin/operations.ts:operationRegistry.wsf-notifying-refresh",
  },
  {
    effectIds: [EFFECT_IDS.applicationWrite],
    id: "job.ad-exposure-cleanup",
    lease: "no universal registry lease",
    notifications: "none",
    retry:
      "up to twenty sequential batches of 5,000 per hourly callback; callback failures are logged, not retried",
    shutdown: "tracked by BackgroundRegistry",
    source: "server/server.ts:scheduleAdExposureCleanup",
  },
  {
    effectIds: [EFFECT_IDS.leaderboardCommit],
    id: "job.automatic-leaderboard-cleanup",
    lease:
      "no universal registry lease; steps run receipts, enrollments, then configs and reduce failures independently",
    notifications: "none",
    retry: "no automatic retry",
    shutdown:
      "daily callback tracked; fired deferred-startup promise is not tracked",
    source: "server/server.ts:runAutomaticLeaderboardCleanup",
  },
  {
    effectIds: [
      EFFECT_IDS.revenueCatCommit,
      EFFECT_IDS.supporterCommit,
      EFFECT_IDS.supporterLocalWrite,
    ],
    id: "job.revenuecat-event-reconciliation",
    lease:
      "durable event state provides domain coordination; no BackgroundRegistry lease",
    notifications: "none",
    retry: "later supporter recovery handles bounded pending work",
    shutdown:
      "setImmediate callback and promise are untracked after HTTP acknowledgement",
    source: "server/controllers/revenueCatWebhook.ts:handleWebhook",
  },
  {
    effectIds: [EFFECT_IDS.forecastWorker, EFFECT_IDS.applicationWrite],
    id: "job.forecast-estimate-refresh",
    lease: "process-local overlap guard and five-minute start-rate guard",
    notifications: "none",
    retry: "best effort; failure logged without retry",
    shutdown: "promise is untracked by BackgroundRegistry",
    source: "server/lib/wsf/index.ts:refreshEstimatesBestEffort",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.wsfCommit, EFFECT_IDS.cache],
    id: "job.request-vessel-refresh",
    lease: "process-local promise coalescing only",
    notifications: "none",
    retry: "no automatic retry",
    shutdown:
      "awaited by its HTTP request; not registered separately in BackgroundRegistry",
    source: "server/controllers/api/vessels.ts:POST /refresh",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.cache],
    id: "job.request-bulletin-refresh",
    lease:
      "process-local promise coalescing and sixty-second freshness condition",
    notifications: "none",
    retry: "no automatic retry",
    shutdown:
      "awaited by its HTTP request; not registered separately in BackgroundRegistry",
    source: "server/controllers/api/terminals.ts:POST /bulletins/refresh",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.fareCommit],
    id: "job.request-fare-catalog-warm",
    lease: "process-local key coalescing",
    notifications: "none",
    retry: "best effort; failure swallowed while cached data remains usable",
    shutdown: "untracked fire-and-forget promise",
    source: "server/services/public/fares.ts:getCatalog",
  },
  {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.fareCommit],
    id: "job.request-fare-quote-warm",
    lease: "process-local key coalescing",
    notifications: "none",
    retry: "best effort; failure swallowed while cached data remains usable",
    shutdown: "untracked fire-and-forget promise",
    source: "server/services/public/fares.ts:getQuote",
  },
  {
    effectIds: [EFFECT_IDS.cache],
    id: "job.initialize-wsf-seed",
    lease: "none",
    notifications: "none",
    retry: "no automatic retry",
    shutdown: "synchronous startup work before listen readiness",
    source: "server/server.ts:startServer",
  },
  {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.fcm,
      EFFECT_IDS.timeoutRetry,
    ],
    id: "job.push-queue-submit",
    lease: "one process-local serial turn per physical attempt; no durable queue lease",
    notifications:
      "final shared policy is checked before every Firebase submission; accepted means provider acceptance only",
    retry:
      "retry known temporary rejections within the current custody and expiry bounds; verified rotation preserves live unsubmitted phase work; backoff releases the sender turn and keeps one logical receipt; interrupted provider handoffs remain unknown",
    shutdown:
      "BackgroundRegistry tracks separate bounded phase and ordered legacy drains sharing the sender; admitted provider requests finish within their bounded transport timeout",
    source: "server/lib/push.ts:sendPush/sendNotificationRegistrationProof/sendStagedNotificationIntent/enqueuePush/queueTurn/trySend/submitPush"
  },
];

const MANUAL_INVOCATIONS = [
  {
    cadence: "once after dbInit on every production or development web process",
    environment: "all",
    id: "invoke.startup.initialize-wsf-seed",
    kind: "startup",
    mode: "always",
    operationId: "job.initialize-wsf-seed",
    source: "server/server.ts:startServer:initializeWsfSeed",
    timezone: "process startup",
  },
  {
    cadence: "immediately after scheduler selection",
    environment: "all",
    id: "invoke.startup.wsf-notifying-refresh",
    kind: "startup",
    mode: "scheduler-active",
    operationId: "job.wsf-notifying-refresh",
    source: "server/server.ts:startScheduler:beginOperationInBackground",
    timezone: "process startup",
  },
  {
    cadence: "immediately after scheduler selection",
    environment: "all",
    id: "invoke.startup.wsf-refresh-fallback",
    kind: "startup",
    mode: "scheduler-fallback",
    operationId: "job.wsf-refresh",
    source:
      "server/server.ts:startWsfCacheRefreshJobs:beginOperationInBackground",
    timezone: "process startup",
  },
  {
    cadence: "60,000 ms after startup; timer unref'd",
    environment: "all",
    id: "invoke.deferred.fare-catalog-active",
    kind: "deferred-startup",
    mode: "scheduler-active",
    operationId: "job.fare-catalog-refresh",
    source: "server/server.ts:startScheduler:deferStartupMaintenance",
    timezone: "relative monotonic delay",
  },
  {
    cadence: "60,000 ms after startup; timer unref'd",
    environment: "all",
    id: "invoke.deferred.fare-catalog-fallback",
    kind: "deferred-startup",
    mode: "scheduler-fallback",
    operationId: "job.fare-catalog-refresh",
    source: "server/server.ts:startWsfCacheRefreshJobs:deferStartupMaintenance",
    timezone: "relative monotonic delay",
  },
  {
    cadence: "60,000 ms after startup; timer unref'd",
    environment: "all",
    id: "invoke.deferred.demand-events",
    kind: "deferred-startup",
    mode: "scheduler-active",
    operationId: "job.demand-events-refresh",
    source: "server/server.ts:startScheduler:deferStartupMaintenance",
    timezone: "relative monotonic delay",
  },
  {
    cadence: "60,000 ms after startup; timer unref'd",
    environment: "all",
    id: "invoke.deferred.camera-line-detection",
    kind: "deferred-startup",
    mode: "scheduler-active",
    operationId: "job.camera-line-detection-refresh",
    source: "server/server.ts:startScheduler:deferStartupMaintenance",
    timezone: "relative monotonic delay",
  },
  {
    cadence: "60,000 ms after startup on every web process; timer unref'd",
    environment: "all",
    id: "invoke.deferred.automatic-leaderboard-cleanup",
    kind: "deferred-startup",
    mode: "always",
    operationId: "job.automatic-leaderboard-cleanup",
    source:
      "server/server.ts:scheduleAutomaticLeaderboardCleanup:deferStartupMaintenance",
    timezone: "relative monotonic delay",
  },
  {
    cadence:
      "after each successfully ingested RevenueCat acknowledgement, including deduplicated events",
    environment: "all",
    id: "invoke.deferred.revenuecat-event-reconciliation",
    kind: "deferred-request",
    mode: "request-initiated",
    operationId: "job.revenuecat-event-reconciliation",
    source:
      "server/controllers/revenueCatWebhook.ts:handleWebhook:setImmediate",
    timezone: "event loop",
  },
  {
    cadence:
      "after each short WSF refresh when schedules exist and five minutes elapsed",
    environment: "all",
    id: "invoke.nested.forecast-estimate-refresh",
    kind: "nested-best-effort",
    mode: "all-wsf-short-refreshes",
    operationId: "job.forecast-estimate-refresh",
    source: "server/lib/wsf/index.ts:refreshEstimatesBestEffort",
    timezone: "relative milliseconds",
  },
  {
    cadence: "after each short WSF refresh finally block when one hour elapsed",
    environment: "all",
    id: "invoke.nested.tide-forecast-refresh",
    kind: "nested-best-effort",
    mode: "all-wsf-short-refreshes",
    operationId: "job.tide-forecast-refresh",
    source: "server/lib/wsf/index.ts:refreshTideForecastsBestEffort",
    timezone: "relative milliseconds",
  },
  {
    cadence: "after each short WSF refresh finally block when one hour elapsed",
    environment: "all",
    id: "invoke.nested.weather-forecast-refresh",
    kind: "nested-best-effort",
    mode: "all-wsf-short-refreshes",
    operationId: "job.weather-forecast-refresh",
    source: "server/lib/wsf/index.ts:refreshWeatherForecastsBestEffort",
    timezone: "relative milliseconds",
  },
  {
    cadence: "POST /api/vessels/refresh",
    environment: "all",
    id: "invoke.request.vessel-refresh",
    kind: "request",
    mode: "request-initiated",
    operationId: "job.request-vessel-refresh",
    source: "server/controllers/api/vessels.ts:vesselRouter.post(/refresh)",
    timezone: "request time",
  },
  {
    cadence:
      "POST /api/terminals/bulletins/refresh when missing or older than sixty seconds",
    environment: "all",
    id: "invoke.request.bulletin-refresh",
    kind: "request",
    mode: "request-initiated",
    operationId: "job.request-bulletin-refresh",
    source:
      "server/controllers/api/terminals.ts:terminalRouter.post(/bulletins/refresh)",
    timezone: "request time",
  },
  {
    cadence: "GET /api/fares/catalog on usable but aged cache",
    environment: "all",
    id: "invoke.request.fare-catalog-warm",
    kind: "request",
    mode: "request-initiated",
    operationId: "job.request-fare-catalog-warm",
    source: "server/services/public/fares.ts:getCatalog",
    timezone: "request time",
  },
  {
    cadence:
      "each of up to twelve due fare catalog entries selected by the hourly registry operation",
    environment: "all",
    id: "invoke.nested.fare-due-entry-warm",
    kind: "nested-best-effort",
    mode: "registry-inner-untracked",
    operationId: "job.request-fare-catalog-warm",
    source: "server/lib/fareCache.ts:warmDueFareCatalogs",
    timezone: "operation time",
  },
  {
    cadence: "POST /api/fares/quote on usable but aged cache",
    environment: "all",
    id: "invoke.request.fare-quote-warm",
    kind: "request",
    mode: "request-initiated",
    operationId: "job.request-fare-quote-warm",
    source: "server/services/public/fares.ts:getQuote",
    timezone: "request time",
  },
  {
    cadence: "eligible new high-priority WSF bulletin messages",
    environment: "all",
    id: "invoke.notification.bulletin-push",
    kind: "nested-notification",
    mode: "tracked-after-refresh-settlement",
    operationId: "job.push-queue-submit",
    source: "server/lib/wsf/updateTerminals.ts:updateTerminals; server/services/notifications/runner.ts:drainLegacyBatches",
    timezone: "upstream refresh time",
  },
  {
    cadence:
      "cancellation, delay, and sailing-lifecycle notification categories after notifying short WSF refresh",
    environment: "all",
    id: "invoke.notification.wsf-status-push",
    kind: "nested-notification",
    mode: "tracked-after-refresh-settlement",
    operationId: "job.push-queue-submit",
    source: "server/lib/admin/operations.ts:settleNotificationOperation; server/services/notifications/runner.ts:drainPhases/drainLegacyBatches",
    timezone: "WSF short refresh time",
  },
  {
    cadence: "owner-admin previewed broadcast, targeted, or test send request",
    environment: "all",
    id: "invoke.notification.admin-push",
    kind: "request-notification",
    mode: "awaited-serial-provider-submission",
    operationId: "job.push-queue-submit",
    source: "server/lib/admin/notificationSend.ts:sendAdminNotification",
    timezone: "request time",
  },
  {
    cadence: "one admitted fixed proof for a fresh registration challenge",
    environment: "all",
    id: "invoke.notification.registration-proof",
    kind: "request-notification",
    mode: "awaited-serial-provider-submission",
    operationId: "job.push-queue-submit",
    source: "server/services/notifications/registration.ts:startNotificationRegistration",
    timezone: "request time"
  }
];

const SCHEDULE_LABELS = {
  "automatic leaderboard cleanup": "job.automatic-leaderboard-cleanup",
  "capacity observation retention": "job.capacity-observation-retention",
  "daily WSF route-vessel inference": "job.wsf-daily-refresh",
  "daily WSF schedule refresh": "job.schedule-refresh",
  "daily demand event refresh": "job.demand-events-refresh",
  "daily fare catalog warmup": "job.fare-catalog-refresh",
  "daily in-memory cache purge": "job.clear-wsf-memory-cache",
  "expired ad exposure cleanup": "job.ad-exposure-cleanup",
  "Google Routes billing month reset": "job.google-routes-usage-export",
  "Google Routes usage export": "job.google-routes-usage-export",
  "hourly fare catalog cache refresh": "job.fare-catalog-refresh",
  "long WSF refresh": "job.wsf-long-refresh",
  "OpenAI camera pipeline": "job.openai-camera-line-detection-refresh",
  "short WSF cache refresh": "job.wsf-short-refresh",
  "short WSF refresh": "job.wsf-short-notifying-refresh",
  "supporter action window cleanup":
    "job.supporter-provider-action-window-cleanup",
  "supporter reconciliation recovery": "job.supporter-entitlement-reconcile",
  "camera line detection refresh": "job.camera-line-detection-refresh",
};

// reject an unsupported entry without describing its target
const unsupportedSourcePath = (root, filePath) =>
  new Error(
    `unsupported backend inventory source path: ${path.relative(root, filePath).split(path.sep).join("/")}`
  );

// validate each component before a fixed evidence path is read
const requireSourcePath = (root, relativePath, kind = "file") => {
  const components = relativePath.split("/");
  let filePath = root;
  // do not resolve a leaf through an unreviewed ancestor
  for (const [index, component] of components.entries()) {
    filePath = path.join(filePath, component);
    const info = fs.lstatSync(filePath, { throwIfNoEntry: false });
    const directory = index < components.length - 1 || kind === "directory";
    // refuse aliases, missing paths, and special files
    if (!(directory ? info?.isDirectory() : info?.isFile())) {
      throw unsupportedSourcePath(root, filePath);
    }
  }
  return filePath;
};

// list typescript sources only after proving a real source tree
const listTypeScriptFiles = (root) => {
  const files = [];
  // visit one validated directory without following aliases
  const walk = (directory) => {
    // scan every entry in stable order
    for (const entry of fs
      .readdirSync(directory, { withFileTypes: true })
      .sort((left, right) => left.name.localeCompare(right.name))) {
      const filePath = path.join(directory, entry.name);
      // descend into real source directories only
      if (entry.isDirectory()) {
        walk(filePath);
        continue;
      }
      // refuse aliases even when their names have no source extension
      if (!entry.isFile()) throw unsupportedSourcePath(root, filePath);
      // retain executable typescript only
      if (/\.(?:[cm]?ts|tsx)$/u.test(entry.name)) files.push(filePath);
    }
  };
  walk(requireSourcePath(root, "server", "directory"));
  return files;
};

// return one stable sha-256 digest
const sha256 = (value) =>
  crypto.createHash("sha256").update(value).digest("hex");

// sort object keys recursively
const canonicalize = (value) => {
  // preserve arrays in declared order
  if (Array.isArray(value)) {
    return value.map(canonicalize);
  }
  // preserve scalar values
  if (value === null || typeof value !== "object") {
    return value;
  }
  const result = {};
  // sort every object key
  for (const key of Object.keys(value).sort()) {
    result[key] = canonicalize(value[key]);
  }
  return result;
};

// hash canonical semantic content
export const hashCanonical = (value) =>
  sha256(JSON.stringify(canonicalize(value)));

// hash every source that can carry backend operation semantics
export const discoverSemanticSourceEvidence = (root) => {
  // exclude the separately generated reverse-join ledger
  const serverFiles = listTypeScriptFiles(root).filter(
    (filePath) =>
      path.relative(root, filePath).split(path.sep).join("/") !==
      "server/contracts/backendEffects.ts"
  );
  const files = [
    ...serverFiles,
    requireSourcePath(root, "shared/contracts/notifications.ts"),
    requireSourcePath(root, "shared/contracts/publicApiOperations.ts"),
    requireSourcePath(root, "shared/lib/notificationContracts.ts"),
    requireSourcePath(root, "shared/lib/ssrRoutes.ts")
  ];
  // retain stable repository-relative fingerprints
  return files.map((filePath) => ({
    path: path.relative(root, filePath).split(path.sep).join("/"),
    sha256: sha256(fs.readFileSync(filePath)),
  }));
};

// evaluate one generated data-only literal without importing server code
const evaluateDataLiteral = (node, sourceFile) => {
  const value = unwrapDataExpression(node);
  // read scalar literals
  if (ts.isStringLiteralLike(value)) return value.text;
  if (ts.isNumericLiteral(value)) return Number(value.text);
  if (value.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (value.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (value.kind === ts.SyntaxKind.NullKeyword) return null;
  // read literal arrays
  if (ts.isArrayLiteralExpression(value)) {
    return value.elements.map((element) =>
      evaluateDataLiteral(element, sourceFile)
    );
  }
  // read literal objects
  if (ts.isObjectLiteralExpression(value)) {
    const result = {};
    // retain every explicit data property
    for (const property of value.properties) {
      // reject computed, spread, and shorthand ledger drift
      if (!ts.isPropertyAssignment(property)) {
        throw new Error(
          `unsupported effect policy property: ${property.getText(sourceFile)}`
        );
      }
      const key =
        ts.isIdentifier(property.name) || ts.isStringLiteralLike(property.name)
          ? property.name.text
          : property.name.getText(sourceFile);
      result[key] = evaluateDataLiteral(property.initializer, sourceFile);
    }
    return result;
  }
  throw new Error(
    `unsupported effect policy literal: ${value.getText(sourceFile)}`
  );
};

// hash effect semantics while excluding only reverse operation links
export const readEffectPolicyProjection = (root) => {
  const relativePath = "server/contracts/backendEffects.ts";
  const sourceText = fs.readFileSync(
    requireSourcePath(root, relativePath),
    "utf8"
  );
  const sourceFile = ts.createSourceFile(
    relativePath,
    sourceText,
    ts.ScriptTarget.Latest,
    true
  );
  let initializer;
  // locate the generated data-only effect ledger
  for (const statement of sourceFile.statements) {
    // inspect exported variable declarations only
    if (!ts.isVariableStatement(statement)) continue;
    // inspect every declaration in the statement
    for (const declaration of statement.declarationList.declarations) {
      // retain the canonical ledger initializer
      if (
        ts.isIdentifier(declaration.name) &&
        declaration.name.text === "backendEffectInventory"
      ) {
        initializer = declaration.initializer;
      }
    }
  }
  // fail closed when the effect policy authority is absent
  if (!initializer) {
    throw new Error(`effect policy authority is missing: ${relativePath}`);
  }
  const ledger = evaluateDataLiteral(initializer, sourceFile);
  // reject malformed generated policy data
  if (!Array.isArray(ledger.effects) || !Array.isArray(ledger.exclusions)) {
    throw new Error(`effect policy authority is malformed: ${relativePath}`);
  }
  // remove only reverse operation links from the stable policy projection
  const effects = ledger.effects.map((effect) => {
    const policy = { ...effect };
    delete policy.operationIds;
    return policy;
  });
  const projection = {
    effects,
    exclusions: ledger.exclusions,
    formatVersion: ledger.formatVersion,
  };
  return {
    effectCount: effects.length,
    exclusionCount: ledger.exclusions.length,
    sha256: hashCanonical(projection),
    source: `${relativePath}:backendEffectInventory excluding operationIds`,
  };
};

// find one containing function name
const containingFunctionName = (node, sourceFile) => {
  let current = node.parent;
  // walk ancestors to the first named function
  while (current) {
    // read declarations with names
    if (
      (ts.isFunctionDeclaration(current) ||
        ts.isMethodDeclaration(current) ||
        ts.isFunctionExpression(current)) &&
      current.name
    ) {
      return current.name.getText(sourceFile);
    }
    // read arrow functions assigned to variables
    if (
      ts.isArrowFunction(current) &&
      ts.isVariableDeclaration(current.parent) &&
      ts.isIdentifier(current.parent.name)
    ) {
      return current.parent.name.text;
    }
    current = current.parent;
  }
  return "<module>";
};

// resolve a literal node environment guard
const guardedEnvironment = (node, sourceFile, fallback) => {
  let current = node.parent;
  // inspect containing control flow
  while (current) {
    // classify direct NODE_ENV equality guards
    if (ts.isIfStatement(current)) {
      const expression = current.expression.getText(sourceFile);
      const match = expression.match(
        /process\.env\.NODE_ENV\s*===\s*["'](development|production|test)["']/u
      );
      // return the exact guarded environment
      if (match) {
        return match[1];
      }
    }
    current = current.parent;
  }
  return fallback;
};

// collect literal arrays declared in one source
const collectLiteralArrays = (sourceFile) => {
  const arrays = new Map();
  // visit every syntax node
  const visit = (node) => {
    // retain direct literal arrays
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.initializer
    ) {
      const initializer = unwrapDataExpression(node.initializer);
      // ignore non-array declarations
      if (!ts.isArrayLiteralExpression(initializer)) {
        ts.forEachChild(node, visit);
        return;
      }
      const values = initializer.elements
        .filter(ts.isStringLiteralLike)
        .map((element) => element.text);
      // reject partial array resolution
      if (values.length === initializer.elements.length) {
        arrays.set(node.name.text, values);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return arrays;
};

// unwrap const and satisfies syntax around literal data
const unwrapDataExpression = (node) => {
  let current = node;
  // remove data-only assertion wrappers
  while (ts.isAsExpression(current) || ts.isSatisfiesExpression(current)) {
    current = current.expression;
  }
  return current;
};

// expand one route path expression
const expandRoutePaths = (node, sourceFile, literalArrays) => {
  // accept direct string literals
  if (
    ts.isStringLiteralLike(node) ||
    ts.isNoSubstitutionTemplateLiteral(node)
  ) {
    return [node.text];
  }
  // accept regex catch-alls explicitly
  if (ts.isRegularExpressionLiteral(node)) {
    return ["{*path}"];
  }
  // expand direct arrays
  if (ts.isArrayLiteralExpression(node)) {
    return node.elements.flatMap((element) =>
      expandRoutePaths(element, sourceFile, literalArrays)
    );
  }
  // expand named literal arrays
  if (ts.isIdentifier(node) && literalArrays.has(node.text)) {
    return literalArrays.get(node.text);
  }
  // expand the supported feature template
  if (ts.isTemplateExpression(node)) {
    const placeholders = node.templateSpans.map((span) =>
      span.expression.getText(sourceFile)
    );
    // fail closed on unknown templates
    if (
      placeholders.length !== 1 ||
      placeholders[0] !== "featureFlag" ||
      !literalArrays.has("featureFlags")
    ) {
      throw new Error(
        `unclassified dynamic route path in ${sourceFile.fileName}: ${node.getText(sourceFile)}`
      );
    }
    return literalArrays
      .get("featureFlags")
      .map(
        (featureFlag) =>
          `${node.head.text}${featureFlag}${node.templateSpans[0].literal.text}`
      );
  }
  throw new Error(
    `unclassified route path in ${sourceFile.fileName}: ${node.getText(sourceFile)}`
  );
};

// join one mount prefix and local route path
const joinRoutePath = (prefix, localPath) => {
  const joined = `${prefix}/${localPath}`.replace(/\/+/gu, "/");
  const normalized = joined.length > 1 ? joined.replace(/\/$/u, "") : joined;
  return normalized.replace(/:([A-Za-z0-9_]+)/gu, "{$1}");
};

// derive one stable route id token
const routeToken = (routePath) => {
  const token = routePath
    .replace(/\{\*path\}/gu, "wildcard")
    .replace(/\{([^}]+)\}/gu, "$1")
    .replace(/[^A-Za-z0-9]+/gu, "-")
    .replace(/^-|-$/gu, "")
    .toLowerCase();
  return token || "root";
};

// choose the effective policy chain
const policyFor = (surface, method, routePath) => {
  // isolate health before production https enforcement
  if (surface === "health") {
    return ["telemetry", "security", "cache", "health-before-https"];
  }
  // isolate raw provider bytes before common json
  if (surface === "revenuecat-webhook") {
    return [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "revenuecat-rate-limit",
      "raw-json-256kb",
      "signature-and-ingest",
    ];
  }
  // isolate native policy before common api middleware
  if (surface === "native-automatic-leaderboard") {
    return [
      "telemetry",
      "security",
      "cache",
      "native-https-without-redirect",
      "native-origin",
      "identity-encoding",
      "query-free",
      "strict-route",
      "route-specific-limits-auth-and-enrollment-gates",
    ];
  }
  // isolate private reports outside the spa
  if (surface === "ad-reports") {
    return [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "report-private-headers",
      method === "POST"
        ? "local-json-4kb-then-report-rate-limit"
        : "report-asset",
    ];
  }
  // preserve host-gated legacy redirects
  if (surface === "legacy-ad-report-host") {
    return [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "legacy-report-host-gate",
    ];
  }
  // preserve discovery order before static assets
  if (surface === "static-policy") {
    return [
      "telemetry",
      "security",
      routePath === "/.well-known/assetlinks.json"
        ? "route-owned-cache"
        : "discovery-cache",
      "production-https",
      "compression",
      "discovery-rate-limit",
      "dynamic-discovery-before-static",
    ];
  }
  // preserve static index redirect before compression and assets
  if (surface === "static") {
    return [
      "telemetry",
      "security",
      "route-owned-cache",
      "production-https",
      "index-redirect-before-compression",
    ];
  }
  // preserve browser quota after static wildcard
  if (surface === "browser") {
    const policies = [
      "telemetry",
      "security",
      "route-owned-cache",
      "production-https",
      "compression",
      "discovery",
      "static-file-wildcard",
      "browser-rate-limit",
      "ssr-browser-catch-all",
    ];
    // document the unreachable duplicate redirect layer
    if (routePath === "/index.html") {
      policies.push("shadowed-by-static-index-redirect");
    }
    return policies;
  }
  // preserve development pages before vite
  if (surface === "development-camera-pages") {
    return [
      "telemetry",
      "security",
      "cache",
      "development-public-before-vite",
      "no-store-page",
    ];
  }
  // preserve parser and capability ordering for private device requests
  if (surface === "api-notifications") {
    return [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "notification-json-8kb-before-common-json",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "notification-origin",
      "sensitive-lookup-rate-limit",
      "notification-private-headers",
      ...(method === "PUT" && routePath === "/api/notifications/account"
        ? ["bearer-auth"]
        : []),
      "notification-installation-capability"
    ];
  }
  const policies = [
    "telemetry",
    "security",
    "api-no-store",
    "production-https",
    "api-cors",
  ];
  // preserve ota before envelope and general limiter
  if (surface === "api-ota") {
    return [...policies, "ota-before-envelope-origin-and-general-limiter"];
  }
  policies.push(
    "wsf-envelope",
    "sensitive-preflight-origin",
    "paid-provider-origin",
    "route-class-rate-limit"
  );
  // preserve ads parser order
  if (surface === "api-ads") {
    policies.push("ads-json-2kb-before-common-json");
  } else {
    policies.push("common-json-default-limit");
  }
  // preserve owner boundary
  if (surface.startsWith("api-admin")) {
    policies.push(
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared"
    );
  } else if (
    surface === "api-ios-migration" ||
    surface === "api-user" ||
    surface === "api-supporter"
  ) {
    policies.push("bearer-auth");
  }
  // retain path-specific anonymous paid behavior
  if (routePath.startsWith("/api/sailing-recommendations")) {
    policies.push("paid-provider-daily-limit");
  }
  return policies;
};

// choose the current auth boundary
const authFor = (surface, method, routePath) => {
  // require account identity only when attaching a device
  if (surface === "api-notifications") {
    return method === "PUT" && routePath === "/api/notifications/account"
      ? "bearer-and-notification-installation-capability"
      : "notification-installation-capability";
  }
  // owner-only surfaces
  if (surface.startsWith("api-admin")) {
    return "bearer-owner-admin";
  }
  // native scoped bearer surface
  if (surface === "native-automatic-leaderboard") {
    return "native-scoped-bearer";
  }
  // signed provider webhook surface
  if (surface === "revenuecat-webhook") {
    return "revenuecat-signature";
  }
  // token-bearing private report surface
  if (surface === "ad-reports") {
    return "report-share-token-for-data-and-export";
  }
  // authenticated account surfaces
  if (
    surface === "api-ios-migration" ||
    surface === "api-user" ||
    surface === "api-supporter" ||
    routePath === "/api/features/me" ||
    /\/api\/leaderboards\/(?:automatic|checkins|preferences|presence|account)/u.test(
      routePath
    )
  ) {
    return "bearer";
  }
  return "public-or-route-specific";
};

const EFFECT_BINDING_PROFILES = {
  "ad-reports": {
    GET: [],
    POST: [EFFECT_IDS.applicationRead],
  },
  "api-admin": {
    GET: [EFFECT_IDS.applicationRead],
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  "api-admin-ads": {
    DELETE: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    GET: [EFFECT_IDS.applicationRead],
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  "api-admin-content": {
    GET: [EFFECT_IDS.applicationRead],
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  "api-admin-features": {
    GET: [EFFECT_IDS.applicationRead],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  "api-admin-leaderboards": {
    DELETE: [EFFECT_IDS.applicationRead, EFFECT_IDS.leaderboardCommit],
    GET: [EFFECT_IDS.applicationRead],
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.leaderboardCommit],
  },
  "api-admin-openai-cameras": {
    GET: [EFFECT_IDS.cache],
  },
  "api-admin-operations": {
    GET: [EFFECT_IDS.applicationRead],
  },
  "api-admin-terminal-locations": {
    GET: [EFFECT_IDS.applicationRead],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  "api-admin-tickets": {
    GET: [EFFECT_IDS.applicationRead],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  "api-admin-users": {
    DELETE: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.auth0Management,
    ],
    GET: [EFFECT_IDS.applicationRead],
    POST: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.auth0Management,
    ],
  },
  "api-debug": {
    POST: [EFFECT_IDS.devDiagnostics],
  },
  "api-features": {
    GET: [EFFECT_IDS.applicationRead],
  },
  "api-leaderboards": {
    DELETE: [EFFECT_IDS.applicationRead, EFFECT_IDS.leaderboardCommit],
    GET: [EFFECT_IDS.applicationRead],
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.leaderboardCommit],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.leaderboardCommit],
  },
  "api-notifications": {
    DELETE: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    GET: [EFFECT_IDS.applicationRead],
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    PUT: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite]
  },
  "api-schedule": {
    POST: [EFFECT_IDS.applicationRead],
  },
  "api-tickets": {
    DELETE: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  browser: {
    GET: [EFFECT_IDS.applicationRead, EFFECT_IDS.cache],
  },
  "development-camera-pages": {
    GET: [EFFECT_IDS.devDiagnostics],
  },
  health: {
    GET: [EFFECT_IDS.runtimeTelemetry],
  },
  "legacy-ad-report-host": {
    GET: [],
  },
  // the wallet command reads and rewrites only the bearer's own settings row
  "api-user": {
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
  "native-automatic-leaderboard": {
    DELETE: [EFFECT_IDS.applicationRead, EFFECT_IDS.leaderboardCommit],
    GET: [EFFECT_IDS.applicationRead],
    HEAD: [EFFECT_IDS.applicationRead],
    POST: [EFFECT_IDS.applicationRead, EFFECT_IDS.leaderboardCommit],
  },
  static: {
    GET: [],
  },
  "static-policy": {
    GET: [EFFECT_IDS.applicationRead, EFFECT_IDS.cache],
  },
};

const REVIEWED_EFFECT_OPERATION_KEYS = {
  health: ["GET /healthz", "GET /readyz"],
  "legacy-ad-report-host": ["GET /", "GET /legacy-ad-report-redirect.js"],
  "api-user": ["POST /api/user/tickets"],
  "ad-reports": [
    "GET /ad-reports",
    "GET /ad-reports/report.css",
    "GET /ad-reports/report.js",
    "POST /ad-reports/report-data",
    "POST /ad-reports/report-export",
  ],
  "revenuecat-webhook": [
    "POST /api/supporter/revenuecat/webhook/production",
    "POST /api/supporter/revenuecat/webhook/sandbox",
  ],
  "native-automatic-leaderboard": [
    "HEAD /api/leaderboards/native/config",
    "HEAD /api/leaderboards/native/status",
    "GET /api/leaderboards/native/config",
    "GET /api/leaderboards/native/status",
    "POST /api/leaderboards/native/candidates",
    "DELETE /api/leaderboards/native/enrollment",
  ],
  "api-ota": ["POST /api/ota/manifest"],
  "api-ads": [
    "POST /api/ads/exposures",
    "POST /api/ads/measure",
    "POST /api/ads/click",
  ],
  "api-terminals": ["POST /api/terminals/bulletins/refresh"],
  "api-schedule": [
    "POST /api/schedule/{departingId}/{arrivingId}",
    "POST /api/schedule/{departingId}/{arrivingId}/{date}",
  ],
  "api-sailing-recommendations": ["POST /api/sailing-recommendations/v2"],
  "api-features": ["GET /api/features/me"],
  "api-tickets": ["DELETE /api/tickets/{ticketId}"],
  "api-leaderboards": [
    "POST /api/leaderboards/automatic/disable",
    "POST /api/leaderboards/automatic/enrollments",
    "GET /api/leaderboards/automatic/enrollments",
    "PUT /api/leaderboards/automatic/enrollments/{enrollmentId}/health",
    "POST /api/leaderboards/automatic/enrollments/{enrollmentId}/rotate",
    "POST /api/leaderboards/automatic/enrollments/{enrollmentId}/rotation/acknowledge",
    "DELETE /api/leaderboards/automatic/enrollments/{enrollmentId}",
    "DELETE /api/leaderboards/account",
    "GET /api/leaderboards/checkins/terminals/{terminalId}/status",
    "GET /api/leaderboards/checkins/vessels/{vesselId}/status",
    "POST /api/leaderboards/checkins/vessels",
    "GET /api/leaderboards/preferences",
    "PUT /api/leaderboards/preferences",
    "POST /api/leaderboards/presence/terminals",
    "POST /api/leaderboards/checkins/terminals",
  ],
  "api-debug-camera": [
    "GET /api/debug/camera-detection/camera-detection-areas.json",
    "GET /api/debug/camera-detection/camera-display-overrides.json",
    "GET /api/debug/camera-detection/camera-benchmark.json",
    "GET /api/debug/camera-detection/camera-benchmark-labels.json",
    "GET /api/debug/camera-detection/capture-runs",
    "GET /api/debug/camera-detection/camera-benchmark-frame/{filename}",
  ],
  "api-debug": ["POST /api/debug/alert"],
  "api-admin": [
    "GET /api/admin/features",
    "PUT /api/admin/features",
    "POST /api/admin/__test/confirmed-safe-action",
  ],
  "api-admin-users": [
    "GET /api/admin/users",
    "GET /api/admin/users/lookup",
    "DELETE /api/admin/users/{subject}",
    "POST /api/admin/users/{subject}/force-sign-out",
  ],
  "api-admin-ads": [
    "GET /api/admin/ads",
    "PUT /api/admin/ads/global",
    "GET /api/admin/ads/campaigns",
    "POST /api/admin/ads/campaigns",
    "POST /api/admin/ads/campaigns/{id}/end",
    "GET /api/admin/ads/reports/inventory",
    "GET /api/admin/ads/reports/campaigns/{id}.csv",
    "GET /api/admin/ads/reports/campaigns/{id}",
    "GET /api/admin/ads/campaigns/{id}/shares",
    "POST /api/admin/ads/campaigns/{id}/shares",
    "POST /api/admin/ads/shares/{id}/revoke",
    "PUT /api/admin/ads/placements/{key}",
  ],
  "api-admin-leaderboards": [
    "GET /api/admin/leaderboards/metrics",
    "GET /api/admin/leaderboards/subjects/{subject}",
    "DELETE /api/admin/leaderboards/checkins/{id}",
    "POST /api/admin/leaderboards/subjects/{subject}/hide",
    "POST /api/admin/leaderboards/subjects/{subject}/opt-out",
    "POST /api/admin/leaderboards/subjects/{subject}/reset",
    "POST /api/admin/leaderboards/rebuild",
  ],
  "api-admin-openai-cameras": ["GET /api/admin/openai-cameras"],
  "api-admin-content": [
    "GET /api/admin/content",
    "POST /api/admin/content/announcements",
    "PUT /api/admin/content/announcements/{id}",
    "PUT /api/admin/content/maintenance",
    "PUT /api/admin/content/settings",
    "PUT /api/admin/content/crawler-policy",
    "PUT /api/admin/content/leaderboard-discovery",
  ],
  "api-admin-notifications": [
    "GET /api/admin/notifications",
    "POST /api/admin/notifications/pause",
    "POST /api/admin/notifications/resume",
    "POST /api/admin/notifications/broadcast/preview",
    "POST /api/admin/notifications/broadcast/send",
    "POST /api/admin/notifications/targeted/{subject}/preview",
    "POST /api/admin/notifications/targeted/{subject}/send",
    "POST /api/admin/notifications/test/preview",
    "POST /api/admin/notifications/test/send",
  ],
  "api-admin-operations": [
    "GET /api/admin/operations",
    "POST /api/admin/operations/{operation}/run",
  ],
  "api-admin-tickets": [
    "GET /api/admin/tickets",
    "PUT /api/admin/tickets/settings",
  ],
  "api-admin-terminal-locations": [
    "GET /api/admin/terminal-locations",
    "PUT /api/admin/terminal-locations/{terminalId}",
  ],
  "api-admin-features": [
    "GET /api/admin/features/leaderboards",
    "GET /api/admin/features/automaticLeaderboardCheckins",
    "PUT /api/admin/features/leaderboards",
    "PUT /api/admin/features/automaticLeaderboardCheckins",
    "PUT /api/admin/features/leaderboards/kill-switch",
    "PUT /api/admin/features/automaticLeaderboardCheckins/kill-switch",
  ],
  "api-admin-camera-ai": [
    "POST /api/admin/camera-detection/crop-preview",
    "GET /api/admin/camera-detection/ai",
    "POST /api/admin/camera-detection/ai/runs",
    "GET /api/admin/camera-detection/ai/runs/{runId}",
    "GET /api/admin/camera-detection/ai/runs/{runId}/artifacts/{artifactId}",
    "POST /api/admin/camera-detection/ai/reset",
    "GET /api/admin/camera-detection/ai/trial-reviews",
    "POST /api/admin/camera-detection/ai/trial-reviews",
  ],
  "api-admin-camera-debug": [
    "GET /api/admin/camera-detection/camera-detection-areas.json",
    "GET /api/admin/camera-detection/camera-display-overrides.json",
    "POST /api/admin/camera-detection/save-annotations",
    "GET /api/admin/camera-detection/camera-benchmark.json",
    "GET /api/admin/camera-detection/camera-benchmark-labels.json",
    "GET /api/admin/camera-detection/capture-runs",
    "POST /api/admin/camera-detection/capture-runs",
    "POST /api/admin/camera-detection/capture-runs/{sessionId}/stop",
    "POST /api/admin/camera-detection/capture-runs/{sessionId}/import",
    "DELETE /api/admin/camera-detection/capture-runs/{sessionId}",
    "GET /api/admin/camera-detection/camera-benchmark-frame/{filename}",
    "POST /api/admin/camera-detection/save-benchmark-labels",
    "POST /api/admin/camera-detection/detect-current-image",
  ],
  "api-ios-migration": [
    "GET /api/ios-migration/status",
    "POST /api/ios-migration/verification-email",
    "POST /api/ios-migration/link",
  ],
  "api-notifications": [
    "POST /api/notifications/registration-challenges",
    "POST /api/notifications/registration-challenges/confirm",
    "GET /api/notifications/installation",
    "PUT /api/notifications/installation",
    "DELETE /api/notifications/installation",
    "PUT /api/notifications/account",
    "DELETE /api/notifications/account",
    "PUT /api/notifications/current-trip",
    "DELETE /api/notifications/current-trip"
  ],
  "api-supporter": [
    "GET /api/supporter",
    "POST /api/supporter/reconcile",
    "PUT /api/supporter/preferences",
    "POST /api/supporter/management",
  ],
  "development-camera-pages": [
    "GET /dev/camera-detection",
    "GET /dev/camera-detection/editor",
    "GET /dev/camera-detection/ai",
    "GET /dev/camera-detection/benchmarks",
    "GET /dev/camera-detection/capture",
  ],
  static: ["GET /index.html"],
  "static-policy": [
    "GET /robots.txt",
    "GET /sitemap.xml",
    "GET /llms.txt",
    "GET /openapi.json",
    "GET /.well-known/security.txt",
    "GET /.well-known/assetlinks.json",
  ],
  browser: ["GET /index.html", "GET /{*path}"],
};

const DIAGNOSTIC_OWNER_PROBE_EVIDENCE = [
  {
    markers: ["process.kill(current.pid, 0)"],
    path: "server/lib/openaiCameraDiagnosticStore.ts",
  },
];

const EXACT_EFFECT_BINDINGS = {
  "POST /api/notifications/registration-challenges": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.fcm
    ],
    evidence: [
      {
        path: "server/services/notifications/registration.ts",
        markers: ["reserveRegistrationChallenge", "sendNotificationRegistrationProof"]
      }
    ],
    handlerMarkers: ["startNotificationRegistration"]
  },
  "POST /api/notifications/registration-challenges/confirm": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite
    ],
    evidence: [
      {
        path: "server/services/notifications/registration.ts",
        markers: ["NotificationDeliveryIntent.update(", 'state: { [Op.in]: ["pending", "claimed"] }']
      }
    ],
    handlerMarkers: ["confirmNotificationRegistration"]
  },
  "PUT /api/notifications/current-trip": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.cache
    ],
    evidence: [
      {
        path: "server/services/notifications/currentTrip.ts",
        markers: ["Vessel.getByIndex", "Schedule.getByIndex", "preserveStagedArrival(installation, existing, transaction)"]
      },
      {
        path: "server/services/notifications/expansion.ts",
        markers: ['phase: "arrived"', "materializeAutomaticTrip(phase, device, trip, transaction)"]
      }
    ],
    handlerMarkers: ["enrollNotificationTrip"]
  },
  "POST /api/ads/click": {
    effectIds: [EFFECT_IDS.applicationRead, "effect.db.ad-tracking-claim"],
    handlerMarkers: ["resolveAdClick"],
  },
  "POST /api/ads/exposures": {
    effectIds: [EFFECT_IDS.applicationRead, "effect.db.ad-tracking-claim"],
    handlerMarkers: ["issueAdExposure"],
  },
  "POST /api/ads/measure": {
    effectIds: [EFFECT_IDS.applicationRead, "effect.db.ad-tracking-claim"],
    handlerMarkers: ["claimAdExposure"],
  },
  "POST /api/admin/notifications/broadcast/preview": {
    effectIds: [EFFECT_IDS.applicationRead],
    handlerMarkers: ["previewNotification"],
  },
  "POST /api/admin/notifications/broadcast/send": {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.fcm],
    handlerMarkers: ["notificationAction"],
  },
  "POST /api/admin/notifications/pause": {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    handlerMarkers: ["setNotificationsPaused"],
  },
  "POST /api/admin/notifications/resume": {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
    handlerMarkers: ["setNotificationsPaused"],
  },
  "POST /api/admin/notifications/targeted/{subject}/preview": {
    effectIds: [EFFECT_IDS.applicationRead],
    handlerMarkers: ["previewNotification"],
  },
  "POST /api/admin/notifications/targeted/{subject}/send": {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.fcm],
    handlerMarkers: ["notificationAction"],
  },
  "POST /api/admin/notifications/test/preview": {
    effectIds: [EFFECT_IDS.applicationRead],
    handlerMarkers: ["previewNotification"],
  },
  "POST /api/admin/notifications/test/send": {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.fcm],
    handlerMarkers: ["notificationAction"],
  },
  "GET /api/admin/notifications": {
    effectIds: [EFFECT_IDS.applicationRead],
    handlerMarkers: ["getNotificationDashboard"],
  },
  "POST /api/admin/operations/{operation}/run": {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.adminLease],
    handlerMarkers: ["runAdminOperation"],
  },
  "POST /api/admin/camera-detection/crop-preview": {
    effectIds: [EFFECT_IDS.cameraDiagnostics, EFFECT_IDS.detector],
    handlerMarkers: ["createOpenaiCameraCropPreview"],
  },
  "GET /api/admin/camera-detection/ai": {
    effectIds: [EFFECT_IDS.cameraDiagnostics, EFFECT_IDS.diagnosticOwnerProbe],
    evidence: DIAGNOSTIC_OWNER_PROBE_EVIDENCE,
    handlerMarkers: ["status"],
  },
  "POST /api/admin/camera-detection/ai/runs": {
    effectIds: [
      EFFECT_IDS.cameraDiagnostics,
      EFFECT_IDS.diagnosticOwnerProbe,
      EFFECT_IDS.openai,
      EFFECT_IDS.openaiCommit,
    ],
    evidence: DIAGNOSTIC_OWNER_PROBE_EVIDENCE,
    handlerMarkers: ["start"],
  },
  "GET /api/admin/camera-detection/ai/runs/{runId}": {
    effectIds: [
      EFFECT_IDS.cache,
      EFFECT_IDS.cameraDiagnostics,
      EFFECT_IDS.diagnosticOwnerProbe,
      EFFECT_IDS.detector,
    ],
    evidence: [
      ...DIAGNOSTIC_OWNER_PROBE_EVIDENCE,
      {
        path: "server/lib/openaiCameraTrialPreparedDisplay.ts",
        markers: ["prepare-review"],
      },
    ],
    handlerMarkers: ["getRun"],
  },
  "GET /api/admin/camera-detection/ai/runs/{runId}/artifacts/{artifactId}": {
    effectIds: [EFFECT_IDS.cameraDiagnostics, EFFECT_IDS.diagnosticOwnerProbe],
    evidence: DIAGNOSTIC_OWNER_PROBE_EVIDENCE,
    handlerMarkers: ["readArtifact"],
  },
  "POST /api/admin/camera-detection/ai/reset": {
    effectIds: [EFFECT_IDS.cameraDiagnostics, EFFECT_IDS.diagnosticOwnerProbe],
    evidence: DIAGNOSTIC_OWNER_PROBE_EVIDENCE,
    handlerMarkers: ["reset"],
  },
  // archived trial reads and sidecars never have a provider effect
  "GET /api/admin/camera-detection/ai/trial-reviews": {
    effectIds: [EFFECT_IDS.cameraDiagnostics],
    handlerMarkers: ["trialReviews"],
  },
  "POST /api/admin/camera-detection/ai/trial-reviews": {
    effectIds: [EFFECT_IDS.cameraDiagnostics],
    handlerMarkers: ["saveTrialReview"],
  },
  "POST /api/ota/manifest": {
    effectIds: [EFFECT_IDS.s3],
    handlerMarkers: ["getOtaUpdateManifest"],
  },
  "POST /api/sailing-recommendations/v2": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.googleRoutes,
      EFFECT_IDS.googleUsageCommit,
    ],
    handlerMarkers: ["recommend"],
  },
  "POST /api/terminals/bulletins/refresh": {
    effectIds: [EFFECT_IDS.wsfProvider, EFFECT_IDS.cache],
    handlerMarkers: ["refreshPublicBulletins"],
  },
  "GET /api/ios-migration/status": {
    effectIds: [EFFECT_IDS.applicationRead],
  },
  "POST /api/ios-migration/link": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.auth0Userinfo,
      EFFECT_IDS.auth0Management,
    ],
  },
  "POST /api/ios-migration/verification-email": {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.auth0Management],
  },
  "GET /api/supporter": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.supporterLocalWrite,
    ],
    evidence: [
      {
        markers: ["getOrCreateSupporterCustomer", "loadRuntimeProjection"],
        path: "server/lib/supporter.ts",
      },
    ],
    handlerMarkers: ["getSupporterStatus"],
  },
  "POST /api/supporter/management": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.supporterLocalWrite,
      EFFECT_IDS.revenueCatMutation,
    ],
    handlerMarkers: ["createSupporterManagementLink"],
  },
  "PUT /api/supporter/preferences": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.supporterLocalWrite,
    ],
    handlerMarkers: ["setSupporterAdsEnabled"],
  },
  "POST /api/supporter/reconcile": {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.supporterCommit,
      EFFECT_IDS.supporterLocalWrite,
      EFFECT_IDS.revenueCatRead,
    ],
    handlerMarkers: ["reconcileSupporterSubject"],
  },
};

const PUBLIC_EFFECT_BINDINGS = {
  getRouteWeatherAdvisories: { effectIds: [] },
  deleteCurrentUser: {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.auth0Management,
    ],
  },
  getBulletinFreshness: { effectIds: [EFFECT_IDS.applicationRead] },
  getCameraFrames: {
    effectIds: [
      EFFECT_IDS.cache,
      EFFECT_IDS.timeoutRetry,
      EFFECT_IDS.wsdotCamera,
    ],
    evidence: [
      {
        markers: ['method: "HEAD"', "setTimeout(() => controller.abort()"],
        path: "server/lib/cameraFrames.ts",
      },
    ],
    handlerMarkers: ["getPublicCameraFrames"],
  },
  getCameraLineDetection: {
    effectIds: [EFFECT_IDS.cache],
    evidence: [
      {
        markers: ["refresh: false"],
        path: "server/services/public/cameras.ts",
      },
    ],
    handlerMarkers: ["getPublicCameraLineDetections"],
  },
  getCurrentEmailVerification: {
    effectIds: [EFFECT_IDS.auth0Userinfo],
    evidence: [
      {
        markers: ["getAuth0EmailVerification", '"user_id,email,email_verified"'],
        path: "server/lib/auth0Admin.ts",
      },
      {
        markers: ["getAuth0EmailVerification(response.locals.user.sub)"],
        path: "server/controllers/api/user.ts",
      },
    ],
    handlerMarkers: ["getAccountEmailVerification"],
  },
  getCurrentSchedule: { effectIds: [EFFECT_IDS.applicationRead] },
  getCurrentUser: { effectIds: [EFFECT_IDS.applicationRead] },
  getDatedSchedule: { effectIds: [EFFECT_IDS.applicationRead] },
  getFareCatalog: {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.fareCommit,
      EFFECT_IDS.wsfProvider,
    ],
  },
  getPublicFeatures: { effectIds: [EFFECT_IDS.applicationRead] },
  getTerminal: { effectIds: [EFFECT_IDS.applicationRead] },
  getTerminalLeaderboard: { effectIds: [EFFECT_IDS.applicationRead] },
  getTicket: {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.ticketProvider,
      EFFECT_IDS.ticketTemp,
      EFFECT_IDS.ticketCurl,
    ],
  },
  getVessel: { effectIds: [EFFECT_IDS.applicationRead] },
  getVesselLeaderboard: { effectIds: [EFFECT_IDS.applicationRead] },
  getVesselSnapshot: { effectIds: [EFFECT_IDS.applicationRead] },
  listTerminals: { effectIds: [EFFECT_IDS.applicationRead] },
  listVessels: { effectIds: [EFFECT_IDS.applicationRead] },
  quoteFare: {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.fareCommit,
      EFFECT_IDS.wsfProvider,
    ],
  },
  recommendSailing: {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.googleRoutes,
      EFFECT_IDS.googleUsageCommit,
    ],
  },
  refreshVesselsInternal: {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.cache,
      EFFECT_IDS.wsfCommit,
      EFFECT_IDS.wsfProvider,
    ],
  },
  resendCurrentEmailVerification: {
    bodyParser:
      "non-inflated application/json, 256 byte limit before common parser; explicit empty object command",
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.auth0Management,
      EFFECT_IDS.auth0Userinfo,
    ],
    evidence: [
      {
        markers: [
          'app.use("/api/user/email-verification", parseAccountEmailVerificationCommand)',
        ],
        path: "server/server.ts",
      },
      {
        markers: ["inflate: false", "limit: 256", "bytes.length === 0"],
        path: "server/lib/accountEmailVerificationCommand.ts",
      },
      {
        markers: [
          "sendAuth0AccountVerificationEmail",
          '"jobs/verification-email"',
        ],
        path: "server/lib/auth0Admin.ts",
      },
      {
        markers: [
          "withTicketWalletSettingsWrite",
          "lockSubjectAuthorization",
          "isApplicationTokenRevoked",
        ],
        path: "server/lib/ticketWallet.ts",
      },
      {
        markers: [
          "getAuth0EmailVerification(subject)",
          "sendAuth0AccountVerificationEmail(subject)",
          "withTicketWalletSettingsWrite(",
        ],
        path: "server/controllers/api/user.ts",
      },
    ],
    handlerMarkers: [
      "admitAccountEmailVerification",
      "limitVerificationEmail",
      "resendAccountEmailVerification",
    ],
  },
  suggestStartingAddress: {
    effectIds: [
      EFFECT_IDS.applicationRead,
      EFFECT_IDS.applicationWrite,
      EFFECT_IDS.googlePlaces,
      EFFECT_IDS.googleUsageCommit,
    ],
  },
  updateCurrentUser: {
    effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.applicationWrite],
  },
};

// verify one reviewed binding against its route and transitive evidence
const validateEffectBinding = (root, declaration, binding) => {
  const handlerText = declaration.handlerExpressions.join(" ");
  // verify every declared handler edge
  for (const marker of binding.handlerMarkers ?? []) {
    // fail closed when the registered handler no longer names the reviewed edge
    if (!handlerText.includes(marker)) {
      throw new Error(
        `effect binding handler changed: ${declaration.method} ${declaration.path} ${marker}`
      );
    }
  }
  const evidence = [
    { markers: [], path: declaration.source },
    ...(binding.evidence ?? []),
  ];
  // verify every transitive source marker
  for (const item of evidence) {
    const source = fs.readFileSync(path.join(root, item.path), "utf8");
    // verify every marker in its declared source
    for (const marker of item.markers) {
      // fail closed when a reviewed call edge changes
      if (!source.includes(marker)) {
        throw new Error(
          `effect binding evidence changed: ${item.path} ${marker}`
        );
      }
    }
  }
  return {
    effectEvidence: evidence.map(({ markers, path: evidencePath }) =>
      markers.length > 0 ? `${evidencePath}#${markers.join("+")}` : evidencePath
    ),
    effectIds: [...new Set(binding.effectIds)].sort(),
  };
};

// resolve one non-public route through reviewed exact or source profiles
const reviewedEffectsFor = (root, declaration) => {
  const key = `${declaration.method} ${declaration.path}`;
  const reviewedKeys = REVIEWED_EFFECT_OPERATION_KEYS[declaration.surface];
  // require an exact reviewed surface, method, and path before classification
  if (!reviewedKeys?.includes(key)) {
    throw new Error(
      `unreviewed effect operation: ${declaration.surface} ${key}`
    );
  }
  let binding = EXACT_EFFECT_BINDINGS[key];
  // classify the two reviewed debug-camera source families
  if (
    !binding &&
    (declaration.surface === "api-debug-camera" ||
      declaration.surface === "api-admin-camera-debug")
  ) {
    const effects = [EFFECT_IDS.cameraDiagnostics, EFFECT_IDS.devDiagnostics];
    // retain recorder process effects only for capture lifecycle endpoints
    if (declaration.path.includes("capture-runs")) {
      effects.push(EFFECT_IDS.cameraRecorder);
    }
    // retain detector effects only for the explicit detector endpoint
    if (declaration.path.endsWith("/detect-current-image")) {
      effects.push(EFFECT_IDS.detector);
    }
    binding = { effectIds: effects };
  }
  // classify webhook persistence without provider-management claims
  if (!binding && declaration.surface === "revenuecat-webhook") {
    binding = {
      effectIds: [
        EFFECT_IDS.applicationWrite,
        EFFECT_IDS.revenueCatCommit,
        EFFECT_IDS.supporterCommit,
        EFFECT_IDS.supporterLocalWrite,
      ],
    };
  }
  // select an explicitly declared source/method profile
  if (!binding) {
    const profile = EFFECT_BINDING_PROFILES[declaration.surface];
    const effectIds = profile?.[declaration.method];
    // fail closed on every new surface or method
    if (!effectIds) {
      throw new Error(
        `unreviewed effect binding: ${declaration.surface} ${key}`
      );
    }
    binding = { effectIds };
  }
  return validateEffectBinding(root, declaration, binding);
};

// resolve local express application and router identities
const collectExpressProvenance = (sourceFile) => {
  const expressFactories = new Set();
  const routerFactories = new Set();
  const receivers = new Map();
  // collect express imports first
  for (const statement of sourceFile.statements) {
    // retain only express imports
    if (
      !ts.isImportDeclaration(statement) ||
      !ts.isStringLiteralLike(statement.moduleSpecifier) ||
      statement.moduleSpecifier.text !== "express" ||
      !statement.importClause
    ) {
      continue;
    }
    // retain the default express callable
    if (statement.importClause.name) {
      expressFactories.add(statement.importClause.name.text);
    }
    const bindings = statement.importClause.namedBindings;
    // retain named Router aliases
    if (bindings && ts.isNamedImports(bindings)) {
      // inspect every named import
      for (const element of bindings.elements) {
        const imported = element.propertyName?.text ?? element.name.text;
        // retain only the Router value import
        if (imported === "Router" && !statement.importClause.isTypeOnly) {
          routerFactories.add(element.name.text);
        }
      }
    }
    // retain namespace express imports
    if (bindings && ts.isNamespaceImport(bindings)) {
      expressFactories.add(bindings.name.text);
    }
  }
  const declarations = [];
  // collect every named variable initializer
  const collect = (node) => {
    // retain identifier declarations only
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.initializer
    ) {
      declarations.push(node);
    }
    ts.forEachChild(node, collect);
  };
  collect(sourceFile);
  let changed = true;
  // resolve aliases to a fixed point
  while (changed) {
    changed = false;
    // inspect every declaration until no new receiver appears
    for (const declaration of declarations) {
      const name = declaration.name.text;
      // preserve the first resolved provenance
      if (receivers.has(name)) {
        continue;
      }
      const initializer = unwrapDataExpression(declaration.initializer);
      let kind;
      // resolve direct Router() and express() calls
      if (ts.isCallExpression(initializer)) {
        const expression = initializer.expression;
        // resolve imported Router aliases
        if (
          ts.isIdentifier(expression) &&
          routerFactories.has(expression.text)
        ) {
          kind = "router";
          // resolve default express application calls
        } else if (
          ts.isIdentifier(expression) &&
          expressFactories.has(expression.text)
        ) {
          kind = "application";
          // resolve express.Router() calls
        } else if (
          ts.isPropertyAccessExpression(expression) &&
          ts.isIdentifier(expression.expression) &&
          expressFactories.has(expression.expression.text) &&
          expression.name.text === "Router"
        ) {
          kind = "router";
        }
        // resolve direct aliases
      } else if (ts.isIdentifier(initializer)) {
        kind = receivers.get(initializer.text);
      }
      // record newly proven receivers
      if (kind) {
        receivers.set(name, kind);
        changed = true;
      }
    }
  }
  return receivers;
};

// read one direct or chained express registration
const readExpressRegistration = ({
  literalArrays,
  node,
  provenance,
  relativePath,
  sourceFile,
}) => {
  // ignore non-property calls
  if (!ts.isPropertyAccessExpression(node.expression)) {
    return undefined;
  }
  const method = node.expression.name.text.toLowerCase();
  const receiverExpression = node.expression.expression;
  let receiver;
  let receiverKind;
  let pathNode;
  let handlerArguments;
  let chained = false;
  // resolve direct app/router methods
  if (ts.isIdentifier(receiverExpression)) {
    receiver = receiverExpression.text;
    receiverKind = provenance.get(receiver);
    // ignore calls without proven express provenance
    if (!receiverKind) {
      return undefined;
    }
    // reject unknown receiver methods instead of silently skipping them
    if (
      !ROUTE_METHODS.has(method) &&
      !EXPRESS_NON_REGISTRATION_METHODS.has(method)
    ) {
      throw new Error(
        `unsupported express receiver method in ${relativePath}: ${receiver}.${method}`
      );
    }
    // ignore proven non-registration configuration methods
    if (!ROUTE_METHODS.has(method)) {
      return undefined;
    }
    // classify middleware-only use calls without a path
    if (method === "use") {
      const first = node.arguments[0];
      const directPath =
        first &&
        (ts.isStringLiteralLike(first) ||
          ts.isNoSubstitutionTemplateLiteral(first) ||
          ts.isRegularExpressionLiteral(first) ||
          ts.isArrayLiteralExpression(first) ||
          (ts.isIdentifier(first) && literalArrays.has(first.text)) ||
          ts.isTemplateExpression(first));
      // reject ambiguous multi-argument dynamic mounts
      if (!directPath && node.arguments.length > 1 && ts.isIdentifier(first)) {
        throw new Error(
          `unsupported dynamic express use path in ${relativePath}: ${first.getText(sourceFile)}`
        );
      }
      pathNode = directPath ? first : undefined;
      handlerArguments = directPath
        ? node.arguments.slice(1)
        : node.arguments.slice(0);
    } else {
      pathNode = node.arguments[0];
      handlerArguments = node.arguments.slice(1);
    }
    // resolve router.route(path).method(handler) chains
  } else if (ts.isCallExpression(receiverExpression)) {
    let routeCall = receiverExpression;
    // walk a chained route builder to its route(path) origin
    while (
      ts.isPropertyAccessExpression(routeCall.expression) &&
      routeCall.expression.name.text !== "route" &&
      ts.isCallExpression(routeCall.expression.expression)
    ) {
      routeCall = routeCall.expression.expression;
    }
    // reject unrelated call receivers
    if (
      !ts.isPropertyAccessExpression(routeCall.expression) ||
      routeCall.expression.name.text !== "route" ||
      !ts.isIdentifier(routeCall.expression.expression)
    ) {
      return undefined;
    }
    receiver = routeCall.expression.expression.text;
    receiverKind = provenance.get(receiver);
    // ignore non-express route-like chains
    if (!receiverKind) {
      return undefined;
    }
    // require a supported chained registration method
    if (!ROUTE_METHODS.has(method) || method === "use") {
      throw new Error(
        `unsupported chained express method in ${relativePath}: ${method}`
      );
    }
    pathNode = routeCall.arguments[0];
    handlerArguments = node.arguments.slice(0);
    chained = true;
  } else {
    return undefined;
  }
  // require a path for every non-middleware registration
  if (method !== "use" && !pathNode) {
    throw new Error(
      `express registration lacks a path in ${relativePath}: ${node.getText(sourceFile)}`
    );
  }
  // require at least one mounted handler or child router
  if (handlerArguments.length === 0) {
    throw new Error(
      `express registration lacks a handler in ${relativePath}: ${node.getText(sourceFile)}`
    );
  }
  const paths = pathNode
    ? expandRoutePaths(pathNode, sourceFile, literalArrays)
    : [null];
  const line =
    sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile)).line +
    1;
  return {
    chained,
    environment: guardedEnvironment(node, sourceFile, "all"),
    functionName: containingFunctionName(node, sourceFile),
    handlerExpressions: handlerArguments.map((argument) =>
      argument.getText(sourceFile).replace(/\s+/gu, " ").trim()
    ),
    line,
    method: method.toUpperCase(),
    paths,
    receiver,
    receiverKind,
    source: relativePath,
  };
};

// discover every express registration with proven receiver provenance
export const discoverExpressRegistrations = (root) => {
  const registrations = [];
  // inspect every server source and typescript extension
  for (const filePath of listTypeScriptFiles(root)) {
    const relativePath = path
      .relative(root, filePath)
      .split(path.sep)
      .join("/");
    const sourceText = fs.readFileSync(filePath, "utf8");
    const sourceFile = ts.createSourceFile(
      relativePath,
      sourceText,
      ts.ScriptTarget.Latest,
      true
    );
    const literalArrays = collectLiteralArrays(sourceFile);
    const provenance = collectExpressProvenance(sourceFile);
    // visit every syntax node
    const visit = (node) => {
      // inspect every call against proven express receivers
      if (ts.isCallExpression(node)) {
        // reject computed registration calls on proven receivers
        if (
          ts.isElementAccessExpression(node.expression) &&
          ts.isIdentifier(node.expression.expression) &&
          provenance.has(node.expression.expression.text)
        ) {
          throw new Error(
            `unsupported computed express receiver method in ${relativePath}: ${node.expression.getText(sourceFile)}`
          );
        }
        const registration = readExpressRegistration({
          literalArrays,
          node,
          provenance,
          relativePath,
          sourceFile,
        });
        // retain supported registration rows
        if (registration) {
          registrations.push(registration);
        }
      }
      ts.forEachChild(node, visit);
    };
    visit(sourceFile);
  }
  return registrations.sort(
    (left, right) =>
      left.source.localeCompare(right.source) ||
      left.line - right.line ||
      left.method.localeCompare(right.method)
  );
};

// expand raw leaves under each known mount without claiming admission
const declarationsFromRegistrations = (registrations) => {
  const declarations = [];
  // classify every non-mount registration through explicit topology
  for (const registration of registrations) {
    // retain use rows as composition evidence rather than leaf operations
    if (registration.method === "USE") {
      continue;
    }
    const topologyKey = `${registration.source}#${registration.functionName}`;
    const topology = TOPOLOGY[topologyKey];
    // fail closed on any route-bearing source without topology
    if (!topology) {
      throw new Error(`unclassified route source: ${topologyKey}`);
    }
    const topologies = Array.isArray(topology) ? topology : [topology];
    // materialize every effective mount
    for (const oneTopology of topologies) {
      // materialize every expanded path
      for (const localPath of registration.paths) {
        // leaf routes always have a path
        if (localPath === null) {
          throw new Error(`leaf route lacks a path: ${topologyKey}`);
        }
        declarations.push({
          environment:
            registration.environment === "all"
              ? oneTopology.environment
              : registration.environment,
          functionName: registration.functionName,
          handlerExpressions: registration.handlerExpressions,
          line: registration.line,
          localPath,
          method: registration.method,
          order: oneTopology.order + declarations.length / 10_000,
          path: joinRoutePath(oneTopology.prefix, localPath),
          receiver: registration.receiver,
          receiverKind: registration.receiverKind,
          source: registration.source,
          surface: oneTopology.surface,
        });
      }
    }
  }
  return declarations.sort(
    (left, right) =>
      left.order - right.order ||
      left.source.localeCompare(right.source) ||
      left.line - right.line ||
      left.path.localeCompare(right.path)
  );
};

// expose the raw leaf projection for static inspection tools
export const discoverRouteDeclarations = (root) =>
  declarationsFromRegistrations(discoverExpressRegistrations(root));

// discover every known asynchronous initiation primitive
export const discoverAsyncInitiators = (root) => {
  const initiators = [];
  // scan every server source without a directory subset
  for (const filePath of listTypeScriptFiles(root)) {
    const relativePath = path
      .relative(root, filePath)
      .split(path.sep)
      .join("/");
    const sourceText = fs.readFileSync(filePath, "utf8");
    const sourceFile = ts.createSourceFile(
      relativePath,
      sourceText,
      ts.ScriptTarget.Latest,
      true
    );
    // visit every call expression
    const visit = (node) => {
      // retain named asynchronous boundaries
      if (
        ts.isCallExpression(node) &&
        ts.isIdentifier(node.expression) &&
        ASYNC_INITIATOR_NAMES.has(node.expression.text)
      ) {
        const line =
          sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile))
            .line + 1;
        initiators.push({
          callee: node.expression.text,
          functionName: containingFunctionName(node, sourceFile),
          line,
          source: relativePath,
        });
      }
      ts.forEachChild(node, visit);
    };
    visit(sourceFile);
  }
  return initiators.sort(
    (left, right) =>
      left.source.localeCompare(right.source) ||
      left.line - right.line ||
      left.callee.localeCompare(right.callee)
  );
};

// parse the existing public api authority without importing runtime code
const readPublicApiAuthority = (root) => {
  const filePath = path.join(root, "shared/contracts/publicApiOperations.ts");
  const sourceText = fs.readFileSync(filePath, "utf8");
  const sourceFile = ts.createSourceFile(
    "shared/contracts/publicApiOperations.ts",
    sourceText,
    ts.ScriptTarget.Latest,
    true
  );
  const operations = [];
  // read one literal object property
  const propertyValue = (object, name) => {
    const property = object.properties.find(
      (candidate) =>
        ts.isPropertyAssignment(candidate) &&
        candidate.name.getText(sourceFile).replace(/^['"]|['"]$/gu, "") === name
    );
    // fail closed on malformed authority rows
    if (!property || !ts.isPropertyAssignment(property)) {
      throw new Error(`public api authority row is missing ${name}`);
    }
    // accept literal authority values only
    if (!ts.isStringLiteralLike(property.initializer)) {
      throw new Error(`public api authority ${name} must remain literal`);
    }
    return property.initializer.text;
  };
  // locate the canonical array
  const visit = (node) => {
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === "publicApiOperations" &&
      node.initializer &&
      ts.isSatisfiesExpression(node.initializer)
    ) {
      const array = unwrapDataExpression(node.initializer);
      // reject authority shape drift
      if (!ts.isArrayLiteralExpression(array)) {
        throw new Error("public api authority is not a literal array");
      }
      // retain identity and matching data only in the verifier
      for (const element of array.elements) {
        // reject authority row drift
        if (!ts.isObjectLiteralExpression(element)) {
          throw new Error("public api authority contains a non-object row");
        }
        operations.push({
          auth: propertyValue(element, "auth"),
          cache: propertyValue(element, "cache"),
          method: propertyValue(element, "method"),
          operationId: propertyValue(element, "operationId"),
          path: propertyValue(element, "path"),
          rate: propertyValue(element, "rate"),
          responseClass: propertyValue(element, "responseClass"),
          summary: propertyValue(element, "summary"),
        });
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  // fail closed when the authority cannot be read
  if (operations.length === 0) {
    throw new Error("public api authority discovery returned no operations");
  }
  return { operations, sha256: sha256(sourceText) };
};

// read the logical ssr authority without copying its paths
const readSsrAuthority = (root) => {
  const filePath = path.join(root, "shared/lib/ssrRoutes.ts");
  const sourceText = fs.readFileSync(filePath, "utf8");
  const sourceFile = ts.createSourceFile(
    "shared/lib/ssrRoutes.ts",
    sourceText,
    ts.ScriptTarget.Latest,
    true
  );
  let staticRows = 0;
  let dynamicRows = 0;
  let viewCount = 0;
  // count manifest expressions structurally
  const visit = (node) => {
    // count the dynamic terminal view authority
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === "PUBLIC_SSR_VIEWS" &&
      node.initializer
    ) {
      const views = unwrapDataExpression(node.initializer);
      // require a literal view list
      if (!ts.isArrayLiteralExpression(views)) {
        throw new Error("ssr view authority is not a literal array");
      }
      viewCount = views.elements.length;
    }
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === "PUBLIC_SSR_ROUTE_MANIFEST" &&
      node.initializer &&
      ts.isSatisfiesExpression(node.initializer)
    ) {
      const array = unwrapDataExpression(node.initializer);
      // reject manifest shape drift
      if (!ts.isArrayLiteralExpression(array)) {
        throw new Error("ssr route authority is not a literal array");
      }
      // count direct rows and the dynamic terminal spread
      for (const element of array.elements) {
        // resolve the sole dynamic spread from its declared view count
        if (ts.isSpreadElement(element)) {
          dynamicRows += viewCount * 2;
        } else {
          staticRows += 1;
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return { count: staticRows + dynamicRows, sha256: sha256(sourceText) };
};

// discover registry operation names
const discoverRegistryOperations = (root) => {
  const relativePath = "server/lib/admin/operations.ts";
  const sourceText = fs.readFileSync(path.join(root, relativePath), "utf8");
  const sourceFile = ts.createSourceFile(
    relativePath,
    sourceText,
    ts.ScriptTarget.Latest,
    true
  );
  const operations = [];
  // visit the registry declaration
  const visit = (node) => {
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === "operationRegistry" &&
      node.initializer &&
      ts.isObjectLiteralExpression(node.initializer)
    ) {
      // retain every explicit registry row
      for (const property of node.initializer.properties) {
        // reject registry spread or computed rows
        if (!ts.isPropertyAssignment(property)) {
          throw new Error(
            "admin operation registry contains an unsupported row"
          );
        }
        const name = property.name
          .getText(sourceFile)
          .replace(/^['"]|['"]$/gu, "");
        // require one static registry definition
        if (!ts.isObjectLiteralExpression(property.initializer)) {
          throw new Error(
            `admin operation registry row is not static: ${name}`
          );
        }
        const adminAllowedProperty = property.initializer.properties.find(
          (candidate) =>
            ts.isPropertyAssignment(candidate) &&
            candidate.name.getText(sourceFile) === "adminAllowed"
        );
        // require explicit manual exposure policy
        if (
          !adminAllowedProperty ||
          !ts.isPropertyAssignment(adminAllowedProperty) ||
          (adminAllowedProperty.initializer.kind !==
            ts.SyntaxKind.TrueKeyword &&
            adminAllowedProperty.initializer.kind !==
              ts.SyntaxKind.FalseKeyword)
        ) {
          throw new Error(
            `admin operation registry row lacks literal adminAllowed: ${name}`
          );
        }
        operations.push({
          adminAllowed:
            adminAllowedProperty.initializer.kind === ts.SyntaxKind.TrueKeyword,
          name,
        });
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return operations.sort((left, right) => left.name.localeCompare(right.name));
};

// discover every scheduler callback
export const discoverScheduledInvocations = (root) => {
  const relativePath = "server/server.ts";
  const sourceText = fs.readFileSync(path.join(root, relativePath), "utf8");
  const sourceFile = ts.createSourceFile(
    relativePath,
    sourceText,
    ts.ScriptTarget.Latest,
    true
  );
  const invocations = [];
  // visit every scheduler call
  const visit = (node) => {
    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === "scheduleJob"
    ) {
      // require the fixed schedule wrapper shape
      if (node.arguments.length !== 2) {
        throw new Error("scheduleJob must retain exactly two arguments");
      }
      const callback = node.arguments[1];
      // require the safe callback wrapper
      if (
        !ts.isCallExpression(callback) ||
        !ts.isIdentifier(callback.expression) ||
        callback.expression.text !== "safeScheduledTask" ||
        !ts.isStringLiteralLike(callback.arguments[0])
      ) {
        throw new Error(
          `unclassified scheduler callback: ${callback.getText(sourceFile)}`
        );
      }
      const label = callback.arguments[0].text;
      const operationId = SCHEDULE_LABELS[label];
      // fail closed on a new schedule label
      if (!operationId) {
        throw new Error(`unclassified scheduler label: ${label}`);
      }
      const functionName = containingFunctionName(node, sourceFile);
      const line =
        sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile))
          .line + 1;
      const cadence = node.arguments[0]
        .getText(sourceFile)
        .replace(/\s+/gu, " ")
        .trim();
      const mode =
        functionName === "startScheduler"
          ? "scheduler-active"
          : functionName === "startWsfCacheRefreshJobs"
            ? "scheduler-fallback"
            : "always";
      invocations.push({
        cadence,
        environment: "all",
        id: `invoke.schedule.${functionName}.${routeToken(label)}`,
        kind: "scheduled",
        mode,
        operationId,
        source: `${relativePath}:${functionName}:scheduleJob@${line}`,
        timezone: cadence.includes("America/Los_Angeles")
          ? "America/Los_Angeles"
          : "server local time",
      });
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return invocations;
};

const CAMERA_ROUTE_GUARD_SOURCE_PINS = Object.freeze({
  "server/controllers/api/debug.ts":
    "0f072fa1bd0f8889c75154bbaaaeeb482062f8943dfcdeced0ad1531a739c49e",
  "server/controllers/api/index.ts":
    "4873c9f8e5ee3675d220ae6ce4bbef638ac90b3cd5a403ca293910481adf9a84",
  "server/controllers/api/admin.ts":
    "ba2326057dc2f15352c4b79836760d8445c5517928793c2a10018a1a7cb8b248",
});

const CAMERA_ROUTE_GUARD_BLOCKED_DECLARATIONS = Object.freeze([
  { method: "HEAD", path: "/api/debug/camera-detection/camera-benchmark-frame/{filename}" },
  { method: "HEAD", path: "/api/debug/camera-detection/camera-benchmark-labels.json" },
  { method: "HEAD", path: "/api/debug/camera-detection/camera-benchmark.json" },
  { method: "HEAD", path: "/api/debug/camera-detection/camera-detection-areas.json" },
  { method: "HEAD", path: "/api/debug/camera-detection/camera-display-overrides.json" },
  { method: "HEAD", path: "/api/debug/camera-detection/capture-runs" },
  { method: "POST", path: "/api/debug/camera-detection/capture-runs" },
  { method: "DELETE", path: "/api/debug/camera-detection/capture-runs/{sessionId}" },
  { method: "POST", path: "/api/debug/camera-detection/capture-runs/{sessionId}/import" },
  { method: "POST", path: "/api/debug/camera-detection/capture-runs/{sessionId}/stop" },
  { method: "POST", path: "/api/debug/camera-detection/detect-current-image" },
  { method: "POST", path: "/api/debug/camera-detection/save-annotations" },
  { method: "POST", path: "/api/debug/camera-detection/save-benchmark-labels" },
]);

// compare paths without locale-dependent ordering
const compareCameraGuardPair = (left, right) => {
  // order by path before method
  if (left.path !== right.path) {
    return left.path < right.path ? -1 : 1;
  }
  // order duplicate paths by method
  if (left.method !== right.method) {
    return left.method < right.method ? -1 : 1;
  }
  return 0;
};

// require exact source bytes for every ancestor that changes admission
const verifyCameraGuardSourcePins = (root) => {
  // check each fixed source rather than accepting a semantic near-match
  for (const [relativePath, expected] of Object.entries(
    CAMERA_ROUTE_GUARD_SOURCE_PINS
  )) {
    const body = fs.readFileSync(path.join(root, relativePath));
    // stop before deriving route policy from changed bytes
    if (sha256(body) !== expected) {
      throw new Error(`camera route guard source changed: ${relativePath}`);
    }
  }
};

// identify one exact registration and reject ambiguous or drifted matches
const exactCameraGuardRegistration = (registrations, expected, label) => {
  const matches = registrations.filter(
    (registration) =>
      registration.source === expected.source &&
      registration.receiver === expected.receiver &&
      registration.method === expected.method &&
      hashCanonical(registration.handlerExpressions) ===
        expected.facts.handlerExpressionsSha256 &&
      JSON.stringify(registration.paths) === JSON.stringify(expected.paths)
  );
  // a duplicate or missing registration cannot own the guard
  if (matches.length !== 1) {
    throw new Error(`camera route guard registration count changed: ${label}`);
  }
  const [registration] = matches;
  const actual = {
    chained: registration.chained,
    environment: registration.environment,
    functionName: registration.functionName,
    handlerExpressionsSha256: hashCanonical(registration.handlerExpressions),
    line: registration.line,
    receiverKind: registration.receiverKind,
  };
  // bind handler order and the containing environment, not just a prefix
  if (JSON.stringify(actual) !== JSON.stringify(expected.facts)) {
    throw new Error(`camera route guard registration changed: ${label}`);
  }
  return registration;
};

const CAMERA_ROUTE_GUARD_REGISTRATIONS = Object.freeze([
  {
    label: "public camera child",
    key: "guardMount",
    source: "server/controllers/api/debug.ts",
    receiver: "debugRouter",
    method: "USE",
    paths: ["/camera-detection"],
    facts: {
      chained: false,
      environment: "all",
      functionName: "<module>",
      handlerExpressionsSha256:
        "c8b21debf80d4e731b3b4c195b04828e69afcb2c379d177da8463e0bc03f0284",
      line: 9,
      receiverKind: "router",
    },
  },
  {
    label: "development debug parent",
    key: "apiMount",
    source: "server/controllers/api/index.ts",
    receiver: "apiRouter",
    method: "USE",
    paths: ["/debug"],
    facts: {
      chained: false,
      environment: "development",
      functionName: "<module>",
      handlerExpressionsSha256:
        "a59c365a58a5b1d62304b273e7e4b0032398b85bea7acf6f070ee152fe0c8b66",
      line: 65,
      receiverKind: "router",
    },
  },
  {
    label: "authenticated admin parent",
    key: "apiAdminMount",
    source: "server/controllers/api/index.ts",
    receiver: "apiRouter",
    method: "USE",
    paths: ["/admin"],
    facts: {
      chained: false,
      environment: "all",
      functionName: "<module>",
      handlerExpressionsSha256:
        "04e20f51a1cf5eedf6955bd94598bf6ad91b03e08849346caa0d3843df7b573c",
      line: 68,
      receiverKind: "router",
    },
  },
  {
    label: "admin cache parent",
    key: "adminCache",
    source: "server/controllers/api/admin.ts",
    receiver: "adminRouter",
    method: "USE",
    paths: [null],
    facts: {
      chained: false,
      environment: "all",
      functionName: "<module>",
      handlerExpressionsSha256:
        "60943042199307416ef146d3f41eb9ffda727d38828024d55bab644a6efa8423",
      line: 35,
      receiverKind: "router",
    },
  },
  {
    label: "admin owner parent",
    key: "adminOwner",
    source: "server/controllers/api/admin.ts",
    receiver: "adminRouter",
    method: "USE",
    paths: [null],
    facts: {
      chained: false,
      environment: "all",
      functionName: "<module>",
      handlerExpressionsSha256:
        "56da32d2b8887914b645580e96c0f568128493eb05c2e5d3b013152244428da8",
      line: 36,
      receiverKind: "router",
    },
  },
  {
    label: "admin camera ai child",
    key: "adminAi",
    source: "server/controllers/api/admin.ts",
    receiver: "adminRouter",
    method: "USE",
    paths: ["/camera-detection"],
    facts: {
      chained: false,
      environment: "development",
      functionName: "<module>",
      handlerExpressionsSha256:
        "f95de93764969e4f1f8e087da233ce25dcde7e6390921f18a3eb06bd4c439162",
      line: 50,
      receiverKind: "router",
    },
  },
  {
    label: "admin camera debugger child",
    key: "adminDebugger",
    source: "server/controllers/api/admin.ts",
    receiver: "adminRouter",
    method: "USE",
    paths: ["/camera-detection"],
    facts: {
      chained: false,
      environment: "development",
      functionName: "<module>",
      handlerExpressionsSha256:
        "290ac344a2836d731e85161e62b64e0c343d1c819122259ce021a6ae66a42ac5",
      line: 51,
      receiverKind: "router",
    },
  },
]);

// discover one source-pinned ancestor guard without hiding raw registrations
const discoverCameraRouteGuard = (root, declarations, registrations) => {
  verifyCameraGuardSourcePins(root);
  const admitted = {};
  // bind every source and parent policy edge independently
  for (const expected of CAMERA_ROUTE_GUARD_REGISTRATIONS) {
    admitted[expected.key] = exactCameraGuardRegistration(
      registrations,
      expected,
      expected.label
    );
  }
  // public and private child mounts must retain their reviewed order
  if (
    admitted.apiMount.line >= admitted.apiAdminMount.line ||
    admitted.adminCache.line >= admitted.adminOwner.line ||
    admitted.adminOwner.line >= admitted.adminAi.line ||
    admitted.adminAi.line >= admitted.adminDebugger.line
  ) {
    throw new Error("camera route guard ancestor order changed");
  }

  const publicDeclarations = declarations.filter(
    (declaration) => declaration.surface === "api-debug-camera"
  );
  // the closed child catalog must stay reviewable rather than widening silently
  if (publicDeclarations.length !== 13) {
    throw new Error("camera route guard declaration count changed");
  }
  const blockedDeclarations = publicDeclarations
    .map((declaration) => {
      // reject topology drift before deriving a blocked capability
      if (
        declaration.environment !== "development" ||
        declaration.source !==
          "server/controllers/api/cameraDetectionDebugger.ts" ||
        declaration.functionName !== "createCameraDetectionDebuggerRouter" ||
        !declaration.path.startsWith("/api/debug/camera-detection/")
      ) {
        throw new Error("camera route guard declaration ownership changed");
      }
      return {
        method: declaration.method === "GET" ? "HEAD" : declaration.method,
        path: declaration.path,
      };
    })
    .sort(compareCameraGuardPair);
  const expectedBlocked = [...CAMERA_ROUTE_GUARD_BLOCKED_DECLARATIONS].sort(
    compareCameraGuardPair
  );
  // raw child declarations may change only through explicit guard review
  if (JSON.stringify(blockedDeclarations) !== JSON.stringify(expectedBlocked)) {
    throw new Error("camera route guard blocked declarations changed");
  }

  return {
    id: "guard.api-debug-camera.get-only",
    environment: "development",
    pathPrefix: "/api/debug/camera-detection",
    admittedMethods: ["GET"],
    rejection: {
      status: 404,
      body: "empty",
      stage: "before-child-router",
    },
    effectIds: [],
    source: {
      file: "server/controllers/api/debug.ts",
      receiver: "debugRouter",
      handlerExpressionsSha256: hashCanonical(
        admitted.guardMount.handlerExpressions
      ),
      apiMountHandlerExpressionsSha256: hashCanonical(
        admitted.apiMount.handlerExpressions
      ),
    },
    blockedDeclarations,
  };
};

// bind the complete static guard packet to one stable runtime-join input
const cameraRouteGuardSha256 = (guard) => hashCanonical(guard);

// build non-public admitted route metadata
const buildHttpOperations = (root, publicAuthority, declarations, guard) => {
  const publicKeys = new Set(
    publicAuthority.operations.map(
      (operation) => `${operation.method} ${operation.path}`
    )
  );
  const matchedPublicKeys = new Set();
  const reviewedEffectKeys = new Set();
  const operations = [];
  // classify every effective route declaration
  for (const declaration of declarations) {
    const key = `${declaration.method} ${declaration.path}`;
    // retain public authority by reference instead of copying it
    if (publicKeys.has(key)) {
      matchedPublicKeys.add(key);
      continue;
    }
    const publicGuarded = declaration.surface === "api-debug-camera";
    // keep blocked declarations in the guard and raw discovery, not the effect join
    if (publicGuarded && !guard.admittedMethods.includes(declaration.method)) continue;
    const explicitNativeHead =
      declaration.surface === "native-automatic-leaderboard" &&
      declaration.method === "HEAD";
    const nativeGetWithExplicitHead =
      declaration.surface === "native-automatic-leaderboard" &&
      declaration.method === "GET" &&
      declarations.some(
        (candidate) =>
          candidate.surface === declaration.surface &&
          candidate.method === "HEAD" &&
          candidate.path === declaration.path
      );
    const methods =
      declaration.method === "ALL"
        ? ["*"]
        : declaration.method === "GET" && !nativeGetWithExplicitHead && !publicGuarded
          ? ["GET", "HEAD"]
          : [declaration.method];
    const idSuffix = routeToken(declaration.path);
    const contextSuffix =
      declaration.surface === "browser" && declaration.path === "/index.html"
        ? ".shadowed"
        : "";
    const effectBinding = reviewedEffectsFor(root, declaration);
    reviewedEffectKeys.add(
      `${declaration.surface}|${declaration.method} ${declaration.path}`
    );
    const handlerChain = declaration.handlerExpressions.map(
      (expression) => `sha256:${sha256(expression)}`
    );
    const auth = authFor(declaration.surface, declaration.method, declaration.path);
    const body =
      declaration.surface === "revenuecat-webhook"
        ? "raw application/json bytes, 256 KiB limit"
        : declaration.surface === "native-automatic-leaderboard" &&
            declaration.method === "POST"
          ? "strict non-inflated application/json, 4,096 byte limit"
          : declaration.surface === "api-ads"
            ? "application/json, 2 KiB limit before common parser"
            : declaration.surface === "api-notifications" && declaration.method !== "GET"
              ? "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape"
              : declaration.surface === "ad-reports" &&
                declaration.method === "POST"
              ? "local application/json, 4 KiB limit"
              : ["GET", "HEAD"].includes(declaration.method)
                ? "no request body; registered handler owns path/query parsing"
                : "common application/json parser before registered handler validation";
    operations.push({
      auth,
      body,
      effectEvidence: effectBinding.effectEvidence,
      effectIds: effectBinding.effectIds,
      environment: declaration.environment,
      handlerChain,
      id: `http.${declaration.surface}.${declaration.method.toLowerCase()}.${idSuffix}${contextSuffix}`,
      implicitHead:
        declaration.method === "GET" &&
        !nativeGetWithExplicitHead &&
        !explicitNativeHead &&
        !publicGuarded,
      inputType: `${methods.join("|")} ${declaration.path}; auth=${auth}; parser=${body}; registered handler chain=${handlerChain.join(" -> ")}`,
      methods,
      order: Number(declaration.order.toFixed(4)),
      outputType: `status, headers, and body emitted by the registered ${declaration.surface} handler chain at ${declaration.source}:${declaration.line}`,
      path: declaration.path,
      policy: [
        ...policyFor(declaration.surface, declaration.method, declaration.path),
        ...(publicGuarded ? [guard.id] : []),
      ],
      source: `${declaration.source}:${declaration.functionName}@${declaration.line}`,
      status: "inventoried-current-node-behavior",
      surface: declaration.surface,
    });
  }
  // prove every public authority route has a current declaration
  for (const operation of publicAuthority.operations) {
    const key = `${operation.method} ${operation.path}`;
    // fail closed on authority/source drift
    if (!matchedPublicKeys.has(key)) {
      throw new Error(
        `public api authority does not match route discovery: ${operation.operationId} ${key}`
      );
    }
  }
  const expectedReviewedEffectKeys = Object.entries(
    REVIEWED_EFFECT_OPERATION_KEYS
  )
    .flatMap(([surface, keys]) => keys.map((key) => `${surface}|${key}`))
    .sort();
  const actualReviewedEffectKeys = [...reviewedEffectKeys].sort();
  // fail closed on removed or stale reviewed effect operations
  if (
    JSON.stringify(actualReviewedEffectKeys) !==
    JSON.stringify(expectedReviewedEffectKeys)
  ) {
    throw new Error(
      `reviewed effect operation coverage changed:\nsource=${JSON.stringify(actualReviewedEffectKeys)}\nreviewed=${JSON.stringify(expectedReviewedEffectKeys)}`
    );
  }
  // add policy-owned effective operations absent from leaf declarations
  operations.push(
    {
      auth: "native-boundary-policy",
      body: "no additional body parser",
      effectIds: [],
      environment: "all",
      id: "http.native-boundary.all.not-found",
      implicitHead: false,
      inputType: "unmatched strict native method/path",
      methods: ["*"],
      order: 399,
      outputType: "fixed native JSON 404",
      path: "/api/leaderboards/native/{*path}",
      policy: [
        "native-headers",
        "native-https-without-redirect",
        "native-origin",
        "identity-encoding",
        "query-free",
        "strict-terminal-not-found",
        "native-error-normalization",
      ],
      source:
        "server/controllers/api/leaderboardAutomaticNative.ts:createAutomaticLeaderboardNativeRouter:terminal middleware",
      status: "inventoried-current-node-behavior",
      surface: "native-boundary",
    },
    {
      auth: "cors-origin-policy",
      body: "no body parsed before preflight response",
      effectIds: [],
      environment: "all",
      id: "http.api.options.cors-preflight",
      implicitHead: false,
      inputType: "CORS preflight headers",
      methods: ["OPTIONS"],
      order: 400,
      outputType: "CORS preflight response",
      path: "/api/{*path}",
      policy: ["api-cors-before-ota-envelope-origin-and-general-limiter"],
      source:
        "server/controllers/api/index.ts:apiRouter.use(createApiCorsMiddleware)",
      status: "inventoried-current-node-behavior",
      surface: "api-boundary",
    },
    {
      auth: "route-class-policy",
      body: "common JSON parser errors normalized after the API mount",
      effectIds: [],
      environment: "all",
      id: "http.api-boundary.all.not-found-and-error",
      implicitHead: false,
      inputType: "unmatched API request or parser/application error",
      methods: ["*"],
      order: 900,
      outputType: "API-envelope JSON 404 or normalized error",
      path: "/api/{*path}",
      policy: [
        "api-cors",
        "ota-before-envelope",
        "wsf-envelope",
        "origin-policies",
        "route-class-rate-limit",
        "domain-mounts",
        "api-not-found",
        "api-error",
        "top-level-parser-error-after-api-router",
      ],
      source:
        "server/controllers/api/index.ts:apiNotFound/apiErrorHandler; server/server.ts:top-level apiErrorHandler",
      status: "inventoried-current-node-behavior",
      surface: "api-boundary",
    },
    {
      auth: "development-tooling",
      body: "Vite middleware-owned request parsing",
      effectIds: [EFFECT_IDS.devDiagnostics],
      environment: "development",
      id: "http.development-boundary.all.vite",
      implicitHead: false,
      inputType: "unmatched development asset or module request",
      methods: ["*"],
      order: 1150,
      outputType: "Vite response or fall through to static policy/browser SSR",
      path: "/{*path}",
      policy: [
        "development-public-policy-and-camera-pages-before-vite",
        "vite-middleware",
        "fallback-static-with-assets-disabled",
      ],
      source:
        "server/development.ts:startDevelopmentServer:createApp webMiddleware",
      status: "inventoried-current-node-behavior",
      surface: "development-boundary",
    },
    {
      auth: "public",
      body: "none",
      effectIds: [],
      environment: "production",
      id: "http.static.get.asset-wildcard",
      implicitHead: true,
      inputType: "static asset path",
      methods: ["GET", "HEAD"],
      order: 1300,
      outputType: "existing static file or fall through",
      path: "/{*assetPath}",
      policy: [
        "compression",
        "dynamic-discovery-before-static",
        "static-file-before-browser-quota",
        "immutable-assets-or-no-store-html-service-worker",
      ],
      source:
        "server/controllers/static/index.ts:createStaticRouter:express.static",
      status: "inventoried-current-node-behavior",
      surface: "static-assets",
    },
    {
      auth: "public",
      body: "none",
      effectIds: [EFFECT_IDS.applicationRead, EFFECT_IDS.cache],
      environment: "all",
      id: "http.browser.get.ssr-logical-routes",
      implicitHead: true,
      inputType: "PUBLIC_SSR_ROUTE_MANIFEST match plus canonical query policy",
      methods: ["GET", "HEAD"],
      order: 1401,
      outputType: "redirect, SSR HTML, marker fallback HTML, or HTML 404",
      path: "PUBLIC_SSR_ROUTE_MANIFEST",
      policy: [
        "reference-all-41-logical-policies-directly",
        "15-second-document-timeout",
        "canonical-redirect-and-private-noindex",
        "catch-all-html-404",
      ],
      source: "shared/lib/ssrRoutes.ts:PUBLIC_SSR_ROUTE_MANIFEST",
      status: "inventoried-current-node-behavior",
      surface: "browser-ssr-authority",
    }
  );
  const mergedOperations = new Map();
  // merge express layers that jointly implement one effective method and path
  for (const operation of operations) {
    const existing = mergedOperations.get(operation.id);
    // retain the first effective ordering and combine declared layers
    if (existing) {
      existing.effectIds = [
        ...new Set([...existing.effectIds, ...operation.effectIds]),
      ].sort();
      existing.effectEvidence = [
        ...new Set([
          ...(existing.effectEvidence ?? []),
          ...(operation.effectEvidence ?? []),
        ]),
      ].sort();
      existing.handlerChain = [
        ...new Set([
          ...(existing.handlerChain ?? []),
          ...(operation.handlerChain ?? []),
        ]),
      ];
      existing.policy = [...new Set([...existing.policy, ...operation.policy])];
      existing.source = `${existing.source}; ${operation.source}`;
      continue;
    }
    mergedOperations.set(operation.id, operation);
  }
  return [...mergedOperations.values()]
    .map((operation) => ({
      ...operation,
      effectScope:
        "domain handler effects only; shared middleware effects are inventoried separately",
    }))
    .sort(
      (left, right) =>
        left.order - right.order || left.id.localeCompare(right.id)
    );
};

// bind public authority identities to the separate effect ledger
const buildPublicApiEffectReferences = (root, publicAuthority, declarations) => {
  const bindingIds = Object.keys(PUBLIC_EFFECT_BINDINGS).sort();
  const authorityIds = publicAuthority.operations
    .map(({ operationId }) => operationId)
    .sort();
  // fail closed when a public operation lacks one exact reviewed binding
  if (JSON.stringify(bindingIds) !== JSON.stringify(authorityIds)) {
    throw new Error(
      `public effect binding coverage changed:\nauthority=${JSON.stringify(authorityIds)}\nbindings=${JSON.stringify(bindingIds)}`
    );
  }
  // project effects without copying method or path into canonical metadata
  return publicAuthority.operations.map((operation) => {
    const declaration = declarations.find(
      (candidate) =>
        candidate.method === operation.method &&
        candidate.path === operation.path
    );
    // fail closed when authority no longer resolves to source
    if (!declaration) {
      throw new Error(
        `public api effect reference does not resolve: ${operation.operationId}`
      );
    }
    const binding = validateEffectBinding(
      root,
      declaration,
      PUBLIC_EFFECT_BINDINGS[operation.operationId]
    );
    return {
      effectIds: binding.effectIds,
      operationId: operation.operationId,
    };
  });
};

// validate manual source evidence remains present
const validateManualEvidence = (root) => {
  const evidence = [
    ["server/server.ts", "initializeWsfSeed();"],
    [
      "server/server.ts",
      'deferStartupMaintenance("automatic leaderboard cleanup"',
    ],
    ["server/controllers/revenueCatWebhook.ts", "setImmediate(() =>"],
    ["server/lib/wsf/index.ts", "refreshEstimatesBestEffort(updatedSchedules)"],
    ["server/lib/wsf/index.ts", "refreshTideForecastsBestEffort()"],
    ["server/lib/wsf/index.ts", "refreshWeatherForecastsBestEffort()"],
    ["server/controllers/api/vessels.ts", "updateVesselStatus().finally"],
    ["server/controllers/api/terminals.ts", "refreshPublicBulletins()"],
    ["server/services/public/fares.ts", "warmFareCatalogInBackground"],
    ["server/services/public/fares.ts", "warmFareQuoteInBackground"],
    ["server/lib/serverLifecycle.ts", "APPLICATION_DRAIN_TIMEOUT_MS = 25_000"],
    ["server/lib/push.ts", "Math.min(250 * 2 ** attempt, expiresAt.getTime() - Date.now())"],
    ["server/lib/push.ts", 'queueTurn(work.kind === "intent", async () => {'],
    ["server/lib/push.ts", "await queued.run();"],
    ["server/services/notifications/delivery.ts", 'SELECT COALESCE((SELECT paused FROM "NotificationControls"'],
    ["server/lib/wsf/updateTerminals.ts", "capture.deliveries.push("],
    ["server/lib/admin/notificationSend.ts", "await sendPush(recipient)"],
    ["server/lib/admin/operations.ts", "runner.commitNotificationRefresh(capture)"],
    ["server/services/notifications/runner.ts", ".runAbortableTask(drainPhases)"],
    ["server/services/notifications/runner.ts", ".runAbortableTask((signal) => drainLegacyBatches(owner, signal))"],
    ["server/services/notifications/delivery.ts", "intent.expectedTokenRevision < device.tokenRevision"],
    [
      "server/controllers/api/admin/leaderboards.ts",
      'runAdminOperation("leaderboard-rebuild")',
    ],
    ["server/controllers/api/admin.ts", "adminRouter.use(requireOwnerAdmin);"],
    [
      "server/controllers/api/index.ts",
      'apiRouter.use("/supporter", requireAuth, supporterRouter);',
    ],
    [
      "server/controllers/api/index.ts",
      'apiRouter.use("/user", requireAuth, userRouter);',
    ],
    [
      "server/controllers/api/index.ts",
      'apiRouter.use("/notifications", notificationsRouter);'
    ],
    [
      "server/server.ts",
      'express.json({ inflate: false, limit: NOTIFICATION_MAX_BODY_BYTES })'
    ],
  ];
  // verify every current semantic anchor
  for (const [relativePath, marker] of evidence) {
    const source = fs.readFileSync(path.join(root, relativePath), "utf8");
    // fail closed on moved or changed semantics
    if (!source.includes(marker)) {
      throw new Error(
        `backend operation evidence changed: ${relativePath} ${marker}`
      );
    }
  }
};

// normalize one operation id for planned rust and fixture paths
const fileToken = (value) =>
  value
    .replace(/[^A-Za-z0-9]+/gu, "_")
    .replace(/^_+|_+$/gu, "")
    .toLowerCase();

// choose one concrete migration slice from current ownership
const coverageSlice = (kind, operation) => {
  // preserve the current http surface as the migration boundary
  if (kind === "http") {
    return fileToken(operation.surface);
  }
  // preserve the first job domain segment
  if (kind === "job") {
    return fileToken(operation.id.split(".").slice(1, 3).join("_"));
  }
  return fileToken(operation.operationId);
};

// build the complete keyed capability coverage companion
const buildOperationCoverageEntries = ({
  httpOperations,
  routeGuards,
  declarations,
  jobDefinitions,
  jobInvocations,
  publicAuthority,
  root,
}) => {
  const entries = {};
  // bind every imported public operation without copying its authority row
  for (const operation of publicAuthority.operations) {
    const declaration = declarations.find(
      (candidate) =>
        candidate.method === operation.method &&
        candidate.path === operation.path
    );
    // fail closed when the public implementation site moves out of discovery
    if (!declaration) {
      throw new Error(
        `public coverage source is missing: ${operation.operationId}`
      );
    }
    const binding = validateEffectBinding(
      root,
      declaration,
      PUBLIC_EFFECT_BINDINGS[operation.operationId]
    );
    const implicitHead = operation.method === "GET";
    const effectiveMethods = implicitHead
      ? [operation.method, "HEAD"]
      : [operation.method];
    const slice = coverageSlice("public-http", operation);
    const token = fileToken(operation.operationId);
    entries[operation.operationId] = {
      currentImplementation: {
        handlerChain: declaration.handlerExpressions,
        source: `${declaration.source}:${declaration.functionName}@${declaration.line}`,
      },
      currentOwner: "ferry-fyi-node-backend",
      currentStatus: "current-node-source-inventoried",
      currentTsEvidence: [declaration.source, ...binding.effectEvidence],
      differentialFixture: {
        path: `tests/fixtures/backend-operations/differential/${token}.json`,
        status: "planned-not-implemented",
      },
      effectIds: binding.effectIds,
      effectScope:
        "domain handler effects only; shared middleware effects are inventoried separately",
      id: operation.operationId,
      inputDescriptor: {
        auth: operation.auth,
        bodyParser:
          PUBLIC_EFFECT_BINDINGS[operation.operationId].bodyParser ??
          (operation.method === "GET"
            ? "no request body; handler-owned path and query parsing"
            : "common API JSON parser with handler-owned validation"),
        effectiveMethods,
        implicitHead,
        path: operation.path,
        rateClass: operation.rate,
      },
      kind: "public-http",
      outputDescriptor: {
        cacheClass: operation.cache,
        responseClass: operation.responseClass,
        summary: operation.summary,
      },
      plannedRustTest: {
        path: `rust/backend/tests/http/${token}_parity.rs`,
        status: "planned-not-implemented",
      },
      slice,
      targetOwner: "ferry-fyi-rust-backend",
      targetRustImplementationPath: `rust/backend/src/http/${slice}.rs`,
    };
  }
  // bind every non-public and boundary operation
  for (const operation of httpOperations) {
    const slice = coverageSlice("http", operation);
    const token = fileToken(operation.id);
    entries[operation.id] = {
      currentImplementation: {
        handlerChain: operation.handlerChain ?? [],
        source: operation.source,
      },
      currentOwner: "ferry-fyi-node-backend",
      currentStatus: "current-node-source-inventoried",
      currentTsEvidence: [
        operation.source,
        ...(operation.effectEvidence ?? []),
      ],
      differentialFixture: {
        path: `tests/fixtures/backend-operations/differential/${token}.json`,
        status: "planned-not-implemented",
      },
      effectIds: operation.effectIds,
      effectScope: operation.effectScope,
      id: operation.id,
      inputDescriptor: {
        auth: operation.auth,
        bodyParser: operation.body,
        effectiveMethods: operation.methods,
        environment: operation.environment,
        implicitHead: operation.implicitHead,
        path: operation.path,
        policy: operation.policy,
      },
      kind: "http",
      outputDescriptor: {
        boundary: operation.outputType,
        surface: operation.surface,
      },
      plannedRustTest: {
        path: `rust/backend/tests/http/${token}_parity.rs`,
        status: "planned-not-implemented",
      },
      slice,
      targetOwner: "ferry-fyi-rust-backend",
      targetRustImplementationPath: `rust/backend/src/http/${slice}.rs`,
    };
  }
  // keep parent rejection separate from domain leaf capabilities
  for (const guard of routeGuards) {
    const token = fileToken(guard.id);
    entries[guard.id] = {
      currentImplementation: { source: guard.source.file, handlerChain: [guard.source.handlerExpressionsSha256] },
      currentOwner: "ferry-fyi-node-backend",
      currentStatus: "current-node-source-inventoried",
      currentTsEvidence: [guard.source.file, "server/controllers/api/index.ts"],
      differentialFixture: { path: `tests/fixtures/backend-operations/differential/${token}.json`, status: "planned-not-implemented" },
      effectIds: guard.effectIds,
      effectScope: "mount method rejection only; upstream policy remains independent",
      id: guard.id,
      inputDescriptor: {
        pathPrefix: guard.pathPrefix,
        admittedMethods: guard.admittedMethods,
        blockedDeclarations: guard.blockedDeclarations,
        environment: guard.environment,
        applicability: "only requests that reach the mount after upstream policy",
      },
      kind: "route-guard",
      outputDescriptor: guard.rejection,
      plannedRustTest: { path: `rust/backend/tests/http/${token}_parity.rs`, status: "planned-not-implemented" },
      slice: "api_debug_camera",
      targetOwner: "ferry-fyi-rust-backend",
      targetRustImplementationPath: "rust/backend/src/http/api_debug_camera.rs",
    };
  }
  // bind every job definition and all of its invocation modes
  for (const operation of jobDefinitions) {
    const slice = coverageSlice("job", operation);
    const token = fileToken(operation.id);
    const invocations = jobInvocations.filter(
      ({ operationId }) => operationId === operation.id
    );
    entries[operation.id] = {
      currentImplementation: {
        invocations: invocations.map((invocation)=>({...invocation})),
        source: operation.source,
      },
      currentOwner: "ferry-fyi-node-backend",
      currentStatus: "current-node-source-inventoried",
      currentTsEvidence: [...new Set([operation.source,...invocations.flatMap(row=>row.startupSources??[])])],
      differentialFixture: {
        path: `tests/fixtures/backend-operations/differential/${token}.json`,
        status: "planned-not-implemented",
      },
      effectIds: operation.effectIds,
      effectScope:
        "job body effects plus explicitly bound scheduler and lease infrastructure effects",
      id: operation.id,
      inputDescriptor: {
        invocationCount: invocations.length,
        invocations: invocations.map(({id,source,...input})=>input),
        registryOperation: operation.registryOperation ?? null,
      },
      kind: "job",
      outputDescriptor: {
        lease: operation.lease,
        notifications: operation.notifications,
        retry: operation.retry,
        shutdown: operation.shutdown,
      },
      plannedRustTest: {
        path: `rust/backend/tests/jobs/${token}_parity.rs`,
        status: "planned-not-implemented",
      },
      slice,
      targetOwner: "ferry-fyi-rust-backend",
      targetRustImplementationPath: `rust/backend/src/jobs/${slice}.rs`,
    };
  }
  return entries;
};

// bind boot eligibility to the source-reviewed launch and scheduler guards
const BOOT_INVOCATION_KINDS = new Set(['startup','deferred-startup','scheduled']);
const BOOT_ELIGIBILITY_SOURCE_PINS = {
  "server/server.ts": "ff68eb336286d32ded30fd68f34d5a8a198cb9e6153bb524e61989a210ece517",
  "server/development.ts": "896824d9af005f6004bf006030a21e914b2ba4bd6c396dd99c3fe7be1b15de0b",
  "server/lib/serverRuntime.ts": "ceb21bfaa08eb8c01ab474f4fd8b9c3360571c19c77f5553a8ec1ac65923ab5f",
  "server/lib/openaiCameraSchedule.ts": "1bbec9021298392a6da86877aa63cee665088faa9f66b0eea057b9e2d1828046",
  "server/main.ts": "f55b67b17e0b97cf5117e74b37f21dbfe6754a76c8b58a3416c952316f81159e",
  "server/devServer.ts": "14cf245af80c35697c9e2bcec6d75239a73a7ec985670664e4684144c82d63af",
  "server/vite.config.ts": "d2022813c679cc441db3632b92856025ceff057967beaee8b84385ee898555d0",
  "package.json": "01692c1a4c063ecfa1d01d4d44a5ead6798516ac0e06ec8fa97e44254010c185"
};
const FROZEN_SSR_SCRIPTS =
  '    "test:e2e:ssr": "yarn build && yarn build:e2e:ssr && playwright test --config playwright.ssr.config.ts",\n' +
  '    "test:e2e:accessibility": "playwright test --config playwright.ssr.config.ts --grep @accessibility",\n';
const TELEMETRY_OFF_SSR_SCRIPTS =
  '    "test:e2e:ssr": "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts",\n' +
  '    "test:e2e:ssr:artifacts": "yarn build && yarn build:e2e:ssr && playwright test --config playwright.ssr.config.ts",\n' +
  '    "test:e2e:accessibility": "node scripts/run-telemetry-off.mjs -- playwright test --config playwright.ssr.config.ts --grep @accessibility",\n';
const BOOT_ELIGIBILITY_RULES = {
  "invoke.startup.initialize-wsf-seed": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none",
    "startupSources": [
      "server/server.ts:startServer:initializeWsfSeed",
      "server/development.ts:startDevelopmentServer:initializeWsfSeed"
    ]
  },
  "invoke.startup.wsf-notifying-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.startup.wsf-refresh-fallback": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.deferred.fare-catalog-active": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.deferred.fare-catalog-fallback": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.deferred.demand-events": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.deferred.camera-line-detection": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.deferred.automatic-leaderboard-cleanup": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "none",
    "cadenceDescription": "60,000 ms after production-entrypoint startup; timer unref'd"
  },
  "invoke.schedule.scheduleTodayFareCatalogWarmup.daily-fare-catalog-warmup": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.scheduleAdExposureCleanup.expired-ad-exposure-cleanup": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "none"
  },
  "invoke.schedule.scheduleSupporterMaintenance.supporter-reconciliation-recovery": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "none"
  },
  "invoke.schedule.scheduleSupporterMaintenance.supporter-action-window-cleanup": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "none"
  },
  "invoke.schedule.scheduleAutomaticLeaderboardCleanup.automatic-leaderboard-cleanup": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "none"
  },
  "invoke.schedule.startWsfCacheRefreshJobs.daily-wsf-schedule-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startWsfCacheRefreshJobs.long-wsf-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startWsfCacheRefreshJobs.short-wsf-cache-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startWsfCacheRefreshJobs.daily-in-memory-cache-purge": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.daily-wsf-route-vessel-inference": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.hourly-fare-catalog-cache-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.daily-wsf-schedule-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.long-wsf-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.short-wsf-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.camera-line-detection-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.openai-camera-pipeline": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.daily-in-memory-cache-purge": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.startScheduler.daily-demand-event-refresh": {
    "entrypointSelector": "all-web-entrypoints",
    "configurationSelector": "none"
  },
  "invoke.schedule.scheduleBoatMaintenance.capacity-observation-retention": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "none"
  },
  "invoke.schedule.scheduleBoatMaintenance.google-routes-usage-export": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "google-monitoring-all-three-truthy"
  },
  "invoke.schedule.scheduleBoatMaintenance.google-routes-billing-month-reset": {
    "entrypointSelector": "production-entrypoint",
    "configurationSelector": "google-monitoring-all-three-truthy"
  }
};
const BOOT_ELIGIBILITY_SELECTORS = {
  "configuration": {
    "none": [],
    "google-monitoring-all-three-truthy": [
      "GOOGLE_MONITORING_PROJECT_ID",
      "GOOGLE_WORKLOAD_IDENTITY_PROVIDER",
      "AWS_REGION"
    ]
  },
  "entrypoint": {
    "all-web-entrypoints": [
      "production",
      "development"
    ],
    "production-entrypoint": [
      "production"
    ]
  }
};

// accept only reviewed boot input changes
function matchesBootEvidence(name, bytes, expected) {
  // accept every unchanged source at its reviewed byte identity
  if (sha256(bytes) === expected) return true;
  // the exact account parser import and mount leave startup and schedules unchanged
  if (name === "server/server.ts") {
    return sha256(bytes) === "d6fa877916e130c4345f57866fe7d13571192e73c033ad545a0bcd2544e196fd";
  }
  // project only the package-specific reviewed changes
  if (name !== "package.json") return false;
  const source = bytes.toString("utf8");
  const suffix = " && NODE_ENV=production vite build --config server/vite.renderer.config.ts";
  const pushDependency = '    "@capacitor/push-notifications": "8.1.4",\n';
  // require one occurrence of each reviewed byte block
  if (
    source.split(suffix).length !== 2 ||
    source.split(TELEMETRY_OFF_SSR_SCRIPTS).length !== 2
  ) {
    return false;
  }
  const withoutRenderer = source.replace(suffix, "").replace(pushDependency, "");
  const projected = withoutRenderer.replace(
    TELEMETRY_OFF_SSR_SCRIPTS,
    FROZEN_SSR_SCRIPTS
  );
  // require the complete frozen byte identity after the narrow projection
  if (sha256(projected) !== expected) {
    return false;
  }
  const manifest = JSON.parse(source);
  // require the approved push addition in runtime dependencies
  if (source.includes(pushDependency) && manifest.dependencies?.["@capacitor/push-notifications"] !== "8.1.4") {
    return false;
  }
  const active = manifest.scripts;
  const original = JSON.parse(projected).scripts;
  const expectedScripts = {
    ...original,
    "build:server": original["build:server"] + suffix,
    "test:e2e:ssr":
      "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts",
    "test:e2e:ssr:artifacts": original["test:e2e:ssr"],
    "test:e2e:accessibility":
      "node scripts/run-telemetry-off.mjs -- " +
      original["test:e2e:accessibility"],
  };
  // compare the complete script map without relying on JSON property order
  return (
    Object.keys(active).length === Object.keys(expectedScripts).length &&
    Object.entries(expectedScripts).every(
      ([name, value]) => active[name] === value
    )
  );
}

// keep v3 population tied to the primary operation rows
function applyBootEligibility(root, rows) {
  // pin boot inputs until next reviewed source update
  for (const [name, expected] of Object.entries(BOOT_ELIGIBILITY_SOURCE_PINS)) {
    if (!matchesBootEvidence(name, fs.readFileSync(path.join(root,name)), expected)) {
      throw Error('job eligibility evidence drift: '+name);
    }
  }
  const seen = new Set();
  const result = rows.map((row)=>{
    // retain all admin, nested and request rows verbatim
    if (!BOOT_INVOCATION_KINDS.has(row.kind)) return row;
    const rule = BOOT_ELIGIBILITY_RULES[row.id];
    if (!Object.hasOwn(BOOT_ELIGIBILITY_RULES,row.id)||seen.has(row.id)) throw Error('job eligibility key mismatch: '+row.id);
    seen.add(row.id);
    const {cadenceDescription,...eligibility} = rule;
    // put the effective cadence on the canonical invocation rather than an override table
    return {...row,...eligibility,cadence:cadenceDescription??row.cadence};
  });
  if (seen.size !== Object.keys(BOOT_ELIGIBILITY_RULES).length) throw Error('missing job eligibility key');
  return result;
}
// discover operation semantics before reading case review evidence
export const discoverOperationFacts = (root) => {
  // reject unsupported source paths before any direct authority reads
  const compositionSources = discoverSemanticSourceEvidence(root);
  validateManualEvidence(root);
  const publicAuthority = readPublicApiAuthority(root);
  const ssrAuthority = readSsrAuthority(root);
  // preserve the approved 42-route logical authority, including ticket email erasure
  if (ssrAuthority.count !== 42) {
    throw new Error(
      `expected 42 logical SSR policies, found ${ssrAuthority.count}`
    );
  }
  const registryOperations = discoverRegistryOperations(root);
  const registryOperationNames = registryOperations.map(({ name }) => name);
  const definedRegistryOperations = JOB_DEFINITIONS.map(
    (definition) => definition.registryOperation
  )
    .filter(Boolean)
    .sort();
  // fail closed on any registry addition, removal, or rename
  if (
    JSON.stringify(registryOperationNames) !==
    JSON.stringify(definedRegistryOperations)
  ) {
    throw new Error(
      `admin operation registry coverage changed:\nsource=${JSON.stringify(registryOperationNames)}\nmetadata=${JSON.stringify(definedRegistryOperations)}`
    );
  }
  const scheduledInvocations = discoverScheduledInvocations(root);
  const scheduledOperationIds = new Set(
    scheduledInvocations.map(({ operationId }) => operationId)
  );
  const jobDefinitions = JOB_DEFINITIONS.map((definition) => ({
    ...definition,
    effectIds: [
      ...new Set([
        ...definition.effectIds,
        ...(definition.registryOperation ? [EFFECT_IDS.adminLease] : []),
        ...(scheduledOperationIds.has(definition.id)
          ? [EFFECT_IDS.scheduler]
          : []),
      ]),
    ],
  }));
  const jobIds = new Set(jobDefinitions.map((definition) => definition.id));
  const adminRegistryOperations = new Set(
    registryOperations
      .filter(({ adminAllowed }) => adminAllowed)
      .map(({ name }) => name)
  );
  const adminInvocations = jobDefinitions
    .filter(
      (definition) =>
        definition.registryOperation &&
        adminRegistryOperations.has(definition.registryOperation)
    )
    .map((definition) => ({
      cadence:
        "owner-admin request after bearer, owner, and operation-specific confirmation policy",
      environment: "all",
      id: `invoke.admin.${definition.registryOperation}`,
      kind: "admin-request",
      mode: "manual",
      operationId: definition.id,
      source:
        "server/controllers/api/admin/operations.ts:POST /{operation}/run",
      timezone: "request time",
    }));
  const invocations = applyBootEligibility(root, [
    ...MANUAL_INVOCATIONS,
    ...adminInvocations,
    {
      cadence: "owner-admin dedicated leaderboard rebuild request",
      environment: "all",
      id: "invoke.admin.leaderboard-rebuild-dedicated-route",
      kind: "admin-request",
      mode: "manual-dedicated-route",
      operationId: "job.leaderboard-rebuild",
      source: "server/controllers/api/admin/leaderboards.ts:POST /rebuild",
      timezone: "request time",
    },
    ...scheduledInvocations,
  ]);
  // validate every invocation target
  for (const invocation of invocations) {
    // fail closed on an unbound invocation
    if (!jobIds.has(invocation.operationId)) {
      throw new Error(
        `job invocation references an unknown operation: ${invocation.id}`
      );
    }
  }
  const rawRegistrations = discoverExpressRegistrations(root);
  const declarations = declarationsFromRegistrations(rawRegistrations);
  const guard = discoverCameraRouteGuard(root, declarations, rawRegistrations);
  const routeGuards = [guard];
  const httpOperations = buildHttpOperations(root, publicAuthority, declarations, guard);
  const publicApiEffectReferences = buildPublicApiEffectReferences(
    root,
    publicAuthority,
    declarations
  );
  const operationCoverageEntries = buildOperationCoverageEntries({
    httpOperations,
    routeGuards,
    declarations,
    jobDefinitions,
    jobInvocations: invocations,
    publicAuthority,
    root,
  });
  const expectedCoverageCount =
    publicAuthority.operations.length +
    httpOperations.length +
    routeGuards.length +
    jobDefinitions.length;
  // fail closed on duplicate or omitted operation coverage keys
  if (Object.keys(operationCoverageEntries).length !== expectedCoverageCount) {
    throw new Error(
      `operation coverage is incomplete: expected ${expectedCoverageCount}, found ${Object.keys(operationCoverageEntries).length}`
    );
  }
  const effectPolicyReceipt = readEffectPolicyProjection(root);
  const expressRegistrations = rawRegistrations.map(
    ({ handlerExpressions, ...registration }) => ({
      ...registration,
      handlerExpressionsSha256: hashCanonical(handlerExpressions),
    })
  );
  const semantic = {
    effectScopes: {
      domainOperations:
        "HTTP operation effectIds describe registered domain-handler work and do not duplicate shared middleware",
      sharedMiddleware: [
        {
          effectIds: [EFFECT_IDS.runtimeTelemetry],
          id: "middleware.http-telemetry",
          source:
            "server/server.ts:createApp@app.use(createHttpTelemetryMiddleware())",
        },
        {
          effectIds: [],
          id: "middleware.http-security-cache-auth-policy",
          source:
            "server/server.ts:createApp; server/controllers/api/index.ts:apiRouter composition",
        },
      ],
    },
    effectPolicyReceipt,
    httpOperations,
    routeGuards,
    jobDefinitions,
    jobInvocations: invocations,
    bootEligibilitySelectors: BOOT_ELIGIBILITY_SELECTORS,
    lifecycle: {
      backgroundRegistry:
        "jobs, timers, tracked promises, and cooperative abort controllers stop admitting work during drain",
      drainTimeoutMs: 25_000,
      honestGap:
        "setImmediate RevenueCat work, fired deferred-startup task promises, nested WSF best-effort promises, and request fare warms are not tracked by BackgroundRegistry",
      shutdownOrder:
        "mark draining; close HTTP admission; stop/cancel tracked background work; close development runtime when present; close DB; force remaining HTTP connections on deadline",
    },
    notificationBoundary: {
      acceptanceMeaning:
        "providerSubmission accepted means Firebase accepted submission, never recipient delivery",
      finalPolicy:
        "notification policy is read immediately before each provider submission; phase policy and authority share one current snapshot",
      permanentTokenHandling:
        "verified device rejection retires only the matching destination revision and setup proof rejection preserves existing installation authority",
      queue: "separate phase and ordered legacy producers share one serial queue for physical turns and logical-send capacity",
      retry:
        "account and proof retries release the physical turn during bounded exponential backoff and recheck custody; durable intents commit admission before submission, preserve valid unsubmitted work after verified rotation, and quarantine interrupted handoffs"
    },
    publicApiEffectReferences,
    p1Compatibility: {
      baselineFormatVersion: "ferry-fyi-p1-operation-inventory-v1",
      baselineManifestVersion: P1_MANIFEST_VERSION,
      differences: [
        "P1 remains unchanged and is a receipt-bound 244-row semantic discovery projection, not this effective ledger",
        "P1 route calls include 151 method declarations and 38 USE mounts rather than resolved effective methods, implicit HEAD, CORS OPTIONS, static wildcard, and SSR policy behavior",
        "P1 contains 19 registry rows and 21 schedule declarations but does not separate job definitions from startup, direct, deferred, request, and nested invocations",
        "P2 imports the current public API operations and PUBLIC_SSR_ROUTE_MANIFEST directly instead of copying or widening either authority",
        `The current publicApiOperations array has ${publicAuthority.operations.length} rows; the interface property is not an operation`,
      ],
      projection: {
        adminRegistryRows: 19,
        routeCallRows: 189,
        scenarioMappingRows: 15,
        scheduleDeclarationRows: 21,
        sourceHashRows: 41,
        totalSemanticRows: 244,
      },
    },
    publicApiAuthority: {
      count: publicAuthority.operations.length,
      source: "shared/contracts/publicApiOperations.ts:publicApiOperations",
      sourceSha256: publicAuthority.sha256,
    },
    sourceDiscovery: {
      asyncInitiators: discoverAsyncInitiators(root),
      compositionSources,
      expressRegistrations,
      routeBearingSources: [
        ...new Set(
          declarations.map(
            (declaration) => declaration.source
          )
        ),
      ].sort(),
      schedulerSource: "server/server.ts",
    },
    ssrAuthority: {
      count: ssrAuthority.count,
      source: "shared/lib/ssrRoutes.ts:PUBLIC_SSR_ROUTE_MANIFEST",
      sourceSha256: ssrAuthority.sha256,
    },
  };
  return { ...semantic, operationCoverage: { operations: operationCoverageEntries } };
};

// check exact reviewed test bytes before publishing the manifest
export const buildInventory = (root) => {
  const facts = discoverOperationFacts(root);
  const review = JSON.parse(fs.readFileSync(path.join(root, "tests/fixtures/backend-operations/node-case-reviews.json"), "utf8"));
  // allow only the admitted relative test names resolved inside the checkout
  const readSource = (file) => {
    const target = path.resolve(root, file);
    // reject indirection or unbounded test inputs
    if (fs.realpathSync(target) !== target || fs.statSync(target).size > 262_144) {
      throw new Error(`unexpected operation case source: ${file}`);
    }
    return fs.readFileSync(target);
  };
  return buildCaseBoundInventory(facts, review, readSource, hashCanonical);
};

// render one generated typescript contract
const renderTypeScript = async (inventory) =>
  await formatSource(
    `import { PUBLIC_SSR_ROUTE_MANIFEST } from "../lib/ssrRoutes";
import { publicApiOperations } from "./publicApiOperations";

export type BackendRuntimeEnvironment = "all" | "development" | "production" | "test";

export interface BackendHttpOperation {
  readonly auth: string;
  readonly body: string;
  readonly effectEvidence?: readonly string[];
  readonly effectIds: readonly string[];
  readonly effectScope: string;
  readonly environment: BackendRuntimeEnvironment;
  readonly handlerChain?: readonly string[];
  readonly id: string;
  readonly implicitHead: boolean;
  readonly inputType: string;
  readonly methods: readonly string[];
  readonly order: number;
  readonly outputType: string;
  readonly path: string;
  readonly policy: readonly string[];
  readonly source: string;
  readonly status: "inventoried-current-node-behavior";
  readonly surface: string;
}

export interface BackendJobDefinition {
  readonly effectIds: readonly string[];
  readonly id: string;
  readonly lease: string;
  readonly notifications: string;
  readonly registryOperation?: string;
  readonly retry: string;
  readonly shutdown: string;
  readonly source: string;
}

export type BackendJobEntrypointSelector = "all-web-entrypoints" | "production-entrypoint";
export type BackendJobConfigurationSelector = "none" | "google-monitoring-all-three-truthy";

export type BackendJobInvocation = {
  readonly cadence: string;
  readonly environment: BackendRuntimeEnvironment;
  readonly id: string;
  readonly mode: string;
  readonly operationId: string;
  readonly source: string;
  readonly timezone: string;
} & (
  | {
      readonly kind: "startup" | "deferred-startup" | "scheduled";
      readonly entrypointSelector: BackendJobEntrypointSelector;
      readonly configurationSelector: BackendJobConfigurationSelector;
      readonly startupSources?: readonly ["server/server.ts:startServer:initializeWsfSeed","server/development.ts:startDevelopmentServer:initializeWsfSeed"];
    }
  | {
      readonly kind: "admin-request" | "deferred-request" | "nested-best-effort" | "nested-notification" | "request" | "request-notification";
      readonly entrypointSelector?: never;
      readonly configurationSelector?: never;
      readonly startupSources?: never;
    }
);

export interface BackendPublicApiEffectReference {
  readonly effectIds: readonly string[];
  readonly operationId: string;
}

export const BACKEND_OPERATIONS_FORMAT_VERSION = ${JSON.stringify(inventory.formatVersion)};
export const BACKEND_OPERATIONS_SEMANTIC_HASH = ${JSON.stringify(inventory.semanticHash)};
export const BACKEND_OPERATIONS_MANIFEST_VERSION = ${JSON.stringify(inventory.manifestVersion)};

// retain the existing public api authority by identity
export const backendPublicApiOperations = publicApiOperations;

// bind public identities to effects without copying method or path authority
export const backendPublicApiEffectReferences = ${JSON.stringify(inventory.publicApiEffectReferences, null, 2)} as const satisfies readonly BackendPublicApiEffectReference[];

// retain all logical ssr policies by identity
export const backendPublicSsrRouteManifest = PUBLIC_SSR_ROUTE_MANIFEST;

// inventory non-public and boundary-owned http behavior
export const backendHttpOperations = ${JSON.stringify(inventory.httpOperations, null, 2)} as const satisfies readonly BackendHttpOperation[];

// preserve exact mount rejection policies apart from domain rows
export const backendRouteGuards = ${JSON.stringify(inventory.routeGuards, null, 2)} as const;

// separate executable job definitions from invocation modes
export const backendJobDefinitions = ${JSON.stringify(inventory.jobDefinitions, null, 2)} as const satisfies readonly BackendJobDefinition[];

// preserve literal startup, schedule, request, and nested initiation
export const backendJobInvocations = ${JSON.stringify(inventory.jobInvocations, null, 2)} as const satisfies readonly BackendJobInvocation[];

// define the closed boot applicability selectors
export const backendBootJobSelectors = ${JSON.stringify(inventory.bootEligibilitySelectors, null, 2)} as const;

// bind lifecycle and notification guarantees without strengthening them
export const backendRuntimeSemantics = ${JSON.stringify(
      {
        effectScopes: inventory.effectScopes,
        lifecycle: inventory.lifecycle,
        notificationBoundary: inventory.notificationBoundary,
      },
      null,
      2
    )} as const;

// retain the immutable p1 compatibility projection explicitly
export const backendP1Compatibility = ${JSON.stringify(inventory.p1Compatibility, null, 2)} as const;

// bind exhaustive discovery and imported authority fingerprints
export const backendOperationsDiscovery = ${JSON.stringify(
      {
        effectPolicyReceipt: inventory.effectPolicyReceipt,
        operationCoverageReceipt: inventory.operationCoverageReceipt,
        nodeCaseReviewReceipt: inventory.nodeCaseReviewReceipt,
        publicApiAuthority: inventory.publicApiAuthority,
        sourceDiscovery: inventory.sourceDiscovery,
        ssrAuthority: inventory.ssrAuthority,
      },
      null,
      2
    )} as const;
`,
    { parser: "typescript" }
  );

// render one concise generated operations document
const renderDocumentation = (inventory) => {
  const scheduled = inventory.jobInvocations.filter(
    (invocation) => invocation.kind === "scheduled"
  );
  const genericManual = inventory.jobInvocations.filter(
    (invocation) => invocation.mode === "manual"
  );
  return `# Backend operations inventory

This is the P2 effective Node-runtime inventory. The canonical data lives in \`shared/contracts/backendOperations.ts\`; this document is generated by \`scripts/inventory-backend-operations.mjs\`.

- Format: \`${inventory.formatVersion}\`
- Manifest: \`${inventory.manifestVersion}\`
- Public API authority: \`${inventory.publicApiAuthority.count}\` rows imported directly from \`publicApiOperations\`
- SSR authority: \`${inventory.ssrAuthority.count}\` logical policies imported directly from \`PUBLIC_SSR_ROUTE_MANIFEST\`
- Non-public/boundary HTTP rows: \`${inventory.httpOperations.length}\`
- Mount guard rows: \`${inventory.routeGuards.length}\`
- Job definitions: \`${inventory.jobDefinitions.length}\`
- Job invocations: \`${inventory.jobInvocations.length}\` (\`${scheduled.length}\` scheduler declarations)
- Capability coverage: \`${inventory.operationCoverageReceipt.count}\` keyed operations in \`operation-coverage.json\` (receipt \`${inventory.operationCoverageReceipt.sha256}\`)

The public authority counts array rows and excludes the interface declaration.

Every public HTTP, non-public/boundary HTTP, mount guard, and job definition has a keyed migration row with its current Node owner/source/effects/tests, exact current boundary descriptors, concrete planned Rust implementation/test paths, and a concrete planned differential-fixture path. Planned Rust and differential artifacts are explicitly \`planned-not-implemented\`; this inventory does not claim they pass or exist.

## Ordering and policy

The top-level order is telemetry → security → cache → health → production HTTPS (native passes to its own HTTPS rejection) → legacy report host → private ad reports → raw RevenueCat → native API → ads 2 KiB JSON → common JSON → ordinary API → optional development public/Vite middleware → index redirect → compression → discovery → static wildcard → browser quota → SSR/browser catch-all.

Ordinary API order is CORS → OTA → response envelope → sensitive-preflight origin → paid-provider origin → route-class limiter → domain mounts → admin/iOS/user/supporter → API 404/error. Native, raw webhook, ad-report, static/discovery, and SSR behavior remain separate rows because the common API stack does not describe them.

HTTP operation effects are domain-handler effects. Shared telemetry middleware is recorded once under \`backendRuntimeSemantics.effectScopes\`; security, cache-header, origin, rate, and authentication middleware stays in ordered policy metadata instead of being duplicated onto every domain row.

The development public camera debugger admits only GET at its mount. Requests that reach it with another method receive an empty 404 before the child router. Raw declarations remain in discovery; their blocked capabilities are listed under the guard, not as public domain operations. The owner camera mount and the separate development alert are unchanged.

## Jobs and shutdown

Definitions are separate from invocations. \`RUN_SCHEDULER=false\` selects fallback WSF startup and recurrence, without changing the startup entrypoint. The production entrypoint alone registers boat, ads, automatic cleanup and supporter work in both scheduler modes; its two Google Routes slots require all three monitoring/federation/region settings. Both entrypoints initialize the WSF seed. Registry work uses the current 15-minute lease and 7.5-minute heartbeat except the OpenAI fixed slot, which ends ten seconds before the next five-minute boundary and has no heartbeat. WSF registry operations share the \`wsf-refresh\` lease. None of these facts promises universal effect fencing or external exactly-once delivery.

The 19 registry definitions expose ${genericManual.length} generic owner-admin invocation paths because \`wsf-short-notifying-refresh\` and \`wsf-notifying-refresh\` declare \`adminAllowed: false\` and remain scheduler/startup-only. \`leaderboard-rebuild\` also has one dedicated confirmed admin route, so the ledger has ${genericManual.length + 1} manual invocation rows but only ${genericManual.length} distinct manually allowed registry operations.

The BackgroundRegistry drain budget is 25 seconds. RevenueCat \`setImmediate\` reconciliation, fired deferred-startup task promises, nested forecast/tide/weather promises, and request-initiated fare warms remain explicitly untracked. Firebase acceptance remains provider acceptance rather than recipient delivery; policy is checked before every send and retry.

## P1 compatibility

P1 remains unchanged at \`${P1_MANIFEST_VERSION}\`. Its 244 semantic rows are a baseline discovery projection (189 route calls, 19 registry rows, 21 schedules, and 15 scenario mappings) plus 41 source hashes, not an effective route/job ledger. P2 adds resolved policy/order/environment behavior, implicit HEAD, CORS OPTIONS, static and SSR behavior, and distinct job invocation modes without relabeling or modifying P1.

## Verification boundary

The manifest hashes every executable TypeScript file under \`server/\`, including leaf handlers, authentication composition, scheduler cadence, environment guards, and transitive effect sources. The only server TypeScript exclusion is generated \`server/contracts/backendEffects.ts\`; its effect definitions are still bound through \`backendOperationsDiscovery.effectPolicyReceipt\`, whose projection removes only reverse \`operationIds\` links so operation/effect regeneration cannot form an infinite hash loop. No executable handler or source file is excluded.

The inventory command is static and executes no application, provider, database, container, or server code. Runtime route discovery and disposable-DB query/effect verification remain later isolated validation requirements; they are not claimed by this static P2 artifact.

Each \`currentNodeCases\` entry binds a reviewed literal Vitest title and exact source hash, not a test execution or a parity result.
`;
};

// compare or update generated artifacts
const writeOrCheck = async (root, write) => {
  const inventory = buildInventory(root);
  const outputs = [
    [
      "shared/contracts/backendOperations.ts",
      await renderTypeScript(inventory),
    ],
    [
      "tests/fixtures/backend-operations/inventory.json",
      `${JSON.stringify(inventory, null, 2)}\n`,
    ],
    [
      "docs/backend-inventory/operation-coverage.json",
      `${JSON.stringify(inventory.operationCoverage, null, 2)}\n`,
    ],
    ["docs/backend-inventory/operations.md", renderDocumentation(inventory)],
  ];
  const differences = [];
  // process every generated output
  for (const [relativePath, expected] of outputs) {
    const filePath = path.join(root, relativePath);
    // update only on the explicit write path
    if (write) {
      fs.mkdirSync(path.dirname(filePath), { recursive: true });
      fs.writeFileSync(filePath, expected);
      continue;
    }
    const actual = fs.existsSync(filePath)
      ? fs.readFileSync(filePath, "utf8")
      : "";
    // report every stale output
    if (actual !== expected) {
      differences.push(relativePath);
    }
  }
  // fail closed on any stale artifact
  if (differences.length > 0) {
    throw new Error(
      `backend operations inventory is stale: ${differences.join(", ")}\nrun: node scripts/inventory-backend-operations.mjs --write`
    );
  }
  return inventory;
};

// run the command line entry point
const main = async () => {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const write = process.argv.includes("--write");
  const inventory = await writeOrCheck(root, write);
  process.stdout.write(
    `${write ? "wrote" : "verified"} ${inventory.manifestVersion}\n`
  );
};

// avoid running when imported by focused tests
if (pathToFileURL(process.argv[1] ?? "").href === import.meta.url) {
  await main();
}
