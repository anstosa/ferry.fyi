import { PUBLIC_SSR_ROUTE_MANIFEST } from "../lib/ssrRoutes";
import { publicApiOperations } from "./publicApiOperations";

export type BackendRuntimeEnvironment =
  "all" | "development" | "production" | "test";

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

export type BackendJobEntrypointSelector =
  "all-web-entrypoints" | "production-entrypoint";
export type BackendJobConfigurationSelector =
  "none" | "google-monitoring-all-three-truthy";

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
      readonly startupSources?: readonly [
        "server/server.ts:startServer:initializeWsfSeed",
        "server/development.ts:startDevelopmentServer:initializeWsfSeed",
      ];
    }
  | {
      readonly kind:
        | "admin-request"
        | "deferred-request"
        | "nested-best-effort"
        | "nested-notification"
        | "request"
        | "request-notification";
      readonly entrypointSelector?: never;
      readonly configurationSelector?: never;
      readonly startupSources?: never;
    }
);

export interface BackendPublicApiEffectReference {
  readonly effectIds: readonly string[];
  readonly operationId: string;
}

export const BACKEND_OPERATIONS_FORMAT_VERSION =
  "ferry-fyi-backend-operations-v5";
export const BACKEND_OPERATIONS_SEMANTIC_HASH =
  "f82677cc8089cd31079a62ec7cf86a2b59b6a14b7a788401376fc624b01b7c30";
export const BACKEND_OPERATIONS_MANIFEST_VERSION =
  "p2-f82677cc8089cd31079a62ec7cf86a2b59b6a14b7a788401376fc624b01b7c30";

// retain the existing public api authority by identity
export const backendPublicApiOperations = publicApiOperations;

// bind public identities to effects without copying method or path authority
export const backendPublicApiEffectReferences = [
  {
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.google-routes-usage-commit",
      "effect.provider.google-places-read",
    ],
    operationId: "suggestStartingAddress",
  },
  {
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.google-routes-usage-commit",
      "effect.provider.google-routes-call",
    ],
    operationId: "recommendSailing",
  },
  {
    effectIds: [],
    operationId: "getRouteWeatherAdvisories",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "listTerminals",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getTerminal",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getBulletinFreshness",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getCurrentSchedule",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getDatedSchedule",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "listVessels",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getVesselSnapshot",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getVessel",
  },
  {
    effectIds: [
      "effect.cache.runtime-memory",
      "effect.provider.wsdot-camera-read",
      "effect.timer.timeout-retry",
    ],
    operationId: "getCameraFrames",
  },
  {
    effectIds: ["effect.cache.runtime-memory"],
    operationId: "getCameraLineDetection",
  },
  {
    effectIds: [
      "effect.db.application-read",
      "effect.db.fare-cache-commit",
      "effect.provider.wsf-read",
    ],
    operationId: "getFareCatalog",
  },
  {
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.fare-cache-commit",
      "effect.provider.wsf-read",
    ],
    operationId: "quoteFare",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getCurrentUser",
  },
  {
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    operationId: "updateCurrentUser",
  },
  {
    effectIds: ["effect.provider.auth0-userinfo-read"],
    operationId: "getCurrentEmailVerification",
  },
  {
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.auth0-management-mutation",
      "effect.provider.auth0-userinfo-read",
    ],
    operationId: "resendCurrentEmailVerification",
  },
  {
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.auth0-management-mutation",
    ],
    operationId: "deleteCurrentUser",
  },
  {
    effectIds: [
      "effect.db.application-read",
      "effect.fs.ticket-temp",
      "effect.process.ticket-curl",
      "effect.provider.wsf-ticket-read",
    ],
    operationId: "getTicket",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getTerminalLeaderboard",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getVesselLeaderboard",
  },
  {
    effectIds: ["effect.db.application-read"],
    operationId: "getPublicFeatures",
  },
  {
    effectIds: [
      "effect.cache.runtime-memory",
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.wsf-refresh-commit",
      "effect.provider.wsf-read",
    ],
    operationId: "refreshVesselsInternal",
  },
] as const satisfies readonly BackendPublicApiEffectReference[];

// retain all logical ssr policies by identity
export const backendPublicSsrRouteManifest = PUBLIC_SSR_ROUTE_MANIFEST;

// inventory non-public and boundary-owned http behavior
export const backendHttpOperations = [
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/lib/serverRuntime.ts"],
    effectIds: ["effect.telemetry.runtime"],
    environment: "all",
    handlerChain: [
      "sha256:24a1f34536da022ba02acec330bd9067c279dbe75936e5d1b5ef61c6b1585a38",
    ],
    id: "http.health.get.healthz",
    implicitHead: true,
    inputType:
      "GET|HEAD /healthz; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:24a1f34536da022ba02acec330bd9067c279dbe75936e5d1b5ef61c6b1585a38",
    methods: ["GET", "HEAD"],
    order: 100.0192,
    outputType:
      "status, headers, and body emitted by the registered health handler chain at server/lib/serverRuntime.ts:84",
    path: "/healthz",
    policy: ["telemetry", "security", "cache", "health-before-https"],
    source: "server/lib/serverRuntime.ts:createHealthRouter@84",
    status: "inventoried-current-node-behavior",
    surface: "health",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/lib/serverRuntime.ts"],
    effectIds: ["effect.telemetry.runtime"],
    environment: "all",
    handlerChain: [
      "sha256:558e9bc3e489ab3f5c6a159149e0e391140de5ede9589a17b546d8601c4fb132",
    ],
    id: "http.health.get.readyz",
    implicitHead: true,
    inputType:
      "GET|HEAD /readyz; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:558e9bc3e489ab3f5c6a159149e0e391140de5ede9589a17b546d8601c4fb132",
    methods: ["GET", "HEAD"],
    order: 100.0193,
    outputType:
      "status, headers, and body emitted by the registered health handler chain at server/lib/serverRuntime.ts:88",
    path: "/readyz",
    policy: ["telemetry", "security", "cache", "health-before-https"],
    source: "server/lib/serverRuntime.ts:createHealthRouter@88",
    status: "inventoried-current-node-behavior",
    surface: "health",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/adReports.ts"],
    effectIds: [],
    environment: "all",
    handlerChain: [
      "sha256:148242182ee223d22f959ef882dbba06a506dd2d5584b4b7ad5198c5fa1a1f4e",
    ],
    id: "http.legacy-ad-report-host.get.root",
    implicitHead: true,
    inputType:
      "GET|HEAD /; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:148242182ee223d22f959ef882dbba06a506dd2d5584b4b7ad5198c5fa1a1f4e",
    methods: ["GET", "HEAD"],
    order: 140.017,
    outputType:
      "status, headers, and body emitted by the registered legacy-ad-report-host handler chain at server/controllers/static/adReports.ts:356",
    path: "/",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "legacy-report-host-gate",
    ],
    source:
      "server/controllers/static/adReports.ts:createLegacyAdReportRedirectRouter@356",
    status: "inventoried-current-node-behavior",
    surface: "legacy-ad-report-host",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/adReports.ts"],
    effectIds: [],
    environment: "all",
    handlerChain: [
      "sha256:98bca35b5ad7e07a76c491b03f61e9bba046a8e6ec1a517ed7af1d7a48efa296",
    ],
    id: "http.legacy-ad-report-host.get.legacy-ad-report-redirect-js",
    implicitHead: true,
    inputType:
      "GET|HEAD /legacy-ad-report-redirect.js; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:98bca35b5ad7e07a76c491b03f61e9bba046a8e6ec1a517ed7af1d7a48efa296",
    methods: ["GET", "HEAD"],
    order: 140.0171,
    outputType:
      "status, headers, and body emitted by the registered legacy-ad-report-host handler chain at server/controllers/static/adReports.ts:360",
    path: "/legacy-ad-report-redirect.js",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "legacy-report-host-gate",
    ],
    source:
      "server/controllers/static/adReports.ts:createLegacyAdReportRedirectRouter@360",
    status: "inventoried-current-node-behavior",
    surface: "legacy-ad-report-host",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "report-share-token-for-data-and-export",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/adReports.ts"],
    effectIds: [],
    environment: "all",
    handlerChain: [
      "sha256:ee251175c052bbbe7cecd26b7add0e6ad5bbbfb32be0a14078b60fc9affd0c0f",
    ],
    id: "http.ad-reports.get.ad-reports",
    implicitHead: true,
    inputType:
      "GET|HEAD /ad-reports; auth=report-share-token-for-data-and-export; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:ee251175c052bbbe7cecd26b7add0e6ad5bbbfb32be0a14078b60fc9affd0c0f",
    methods: ["GET", "HEAD"],
    order: 150.0172,
    outputType:
      "status, headers, and body emitted by the registered ad-reports handler chain at server/controllers/static/adReports.ts:378",
    path: "/ad-reports",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "report-private-headers",
      "report-asset",
    ],
    source: "server/controllers/static/adReports.ts:createAdReportRouter@378",
    status: "inventoried-current-node-behavior",
    surface: "ad-reports",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "report-share-token-for-data-and-export",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/adReports.ts"],
    effectIds: [],
    environment: "all",
    handlerChain: [
      "sha256:bc4942c3ada9aef772686954ca05ae8f8fa4c5649bd2b23517902cfae744af92",
    ],
    id: "http.ad-reports.get.ad-reports-report-css",
    implicitHead: true,
    inputType:
      "GET|HEAD /ad-reports/report.css; auth=report-share-token-for-data-and-export; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:bc4942c3ada9aef772686954ca05ae8f8fa4c5649bd2b23517902cfae744af92",
    methods: ["GET", "HEAD"],
    order: 150.0173,
    outputType:
      "status, headers, and body emitted by the registered ad-reports handler chain at server/controllers/static/adReports.ts:382",
    path: "/ad-reports/report.css",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "report-private-headers",
      "report-asset",
    ],
    source: "server/controllers/static/adReports.ts:createAdReportRouter@382",
    status: "inventoried-current-node-behavior",
    surface: "ad-reports",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "report-share-token-for-data-and-export",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/adReports.ts"],
    effectIds: [],
    environment: "all",
    handlerChain: [
      "sha256:fc3448a0a88dce993dbb1ca071f504a4451336cdea8fc2f624ba7ec34fb9b04a",
    ],
    id: "http.ad-reports.get.ad-reports-report-js",
    implicitHead: true,
    inputType:
      "GET|HEAD /ad-reports/report.js; auth=report-share-token-for-data-and-export; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:fc3448a0a88dce993dbb1ca071f504a4451336cdea8fc2f624ba7ec34fb9b04a",
    methods: ["GET", "HEAD"],
    order: 150.0174,
    outputType:
      "status, headers, and body emitted by the registered ad-reports handler chain at server/controllers/static/adReports.ts:386",
    path: "/ad-reports/report.js",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "report-private-headers",
      "report-asset",
    ],
    source: "server/controllers/static/adReports.ts:createAdReportRouter@386",
    status: "inventoried-current-node-behavior",
    surface: "ad-reports",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "report-share-token-for-data-and-export",
    body: "local application/json, 4 KiB limit",
    effectEvidence: ["server/controllers/static/adReports.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:02bd175f329720378ce83dd56a1b6b1f5291a60182d6c54b5e0d1e8d248a267a",
      "sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889",
      "sha256:27071efa5e7a8231f6a464770d3c66fc9fa6f9ef73f1ab28622927ed85ee41b2",
    ],
    id: "http.ad-reports.post.ad-reports-report-data",
    implicitHead: false,
    inputType:
      "POST /ad-reports/report-data; auth=report-share-token-for-data-and-export; parser=local application/json, 4 KiB limit; registered handler chain=sha256:02bd175f329720378ce83dd56a1b6b1f5291a60182d6c54b5e0d1e8d248a267a -> sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889 -> sha256:27071efa5e7a8231f6a464770d3c66fc9fa6f9ef73f1ab28622927ed85ee41b2",
    methods: ["POST"],
    order: 150.0175,
    outputType:
      "status, headers, and body emitted by the registered ad-reports handler chain at server/controllers/static/adReports.ts:390",
    path: "/ad-reports/report-data",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "report-private-headers",
      "local-json-4kb-then-report-rate-limit",
    ],
    source: "server/controllers/static/adReports.ts:createAdReportRouter@390",
    status: "inventoried-current-node-behavior",
    surface: "ad-reports",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "report-share-token-for-data-and-export",
    body: "local application/json, 4 KiB limit",
    effectEvidence: ["server/controllers/static/adReports.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:02bd175f329720378ce83dd56a1b6b1f5291a60182d6c54b5e0d1e8d248a267a",
      "sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889",
      "sha256:d2174bb4a071ed2f9d3d4397be50c063d4684514d3fb73197655a0ac0aad2f55",
    ],
    id: "http.ad-reports.post.ad-reports-report-export",
    implicitHead: false,
    inputType:
      "POST /ad-reports/report-export; auth=report-share-token-for-data-and-export; parser=local application/json, 4 KiB limit; registered handler chain=sha256:02bd175f329720378ce83dd56a1b6b1f5291a60182d6c54b5e0d1e8d248a267a -> sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889 -> sha256:d2174bb4a071ed2f9d3d4397be50c063d4684514d3fb73197655a0ac0aad2f55",
    methods: ["POST"],
    order: 150.0176,
    outputType:
      "status, headers, and body emitted by the registered ad-reports handler chain at server/controllers/static/adReports.ts:405",
    path: "/ad-reports/report-export",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "report-private-headers",
      "local-json-4kb-then-report-rate-limit",
    ],
    source: "server/controllers/static/adReports.ts:createAdReportRouter@405",
    status: "inventoried-current-node-behavior",
    surface: "ad-reports",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "revenuecat-signature",
    body: "raw application/json bytes, 256 KiB limit",
    effectEvidence: ["server/controllers/revenueCatWebhook.ts"],
    effectIds: [
      "effect.db.application-write",
      "effect.db.revenuecat-webhook-commit",
      "effect.db.supporter-commit",
      "effect.db.supporter-local-write",
    ],
    environment: "all",
    handlerChain: [
      "sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889",
      "sha256:ad196b967ceb866fbab214a6491fd2265e691532ed8bea8b3df39df877abb2ed",
      "sha256:e3469c26fc40046f46023a714542eeb2e4fa5547b1b7c936a8d9d075944e616d",
    ],
    id: "http.revenuecat-webhook.post.api-supporter-revenuecat-webhook-production",
    implicitHead: false,
    inputType:
      "POST /api/supporter/revenuecat/webhook/production; auth=revenuecat-signature; parser=raw application/json bytes, 256 KiB limit; registered handler chain=sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889 -> sha256:ad196b967ceb866fbab214a6491fd2265e691532ed8bea8b3df39df877abb2ed -> sha256:e3469c26fc40046f46023a714542eeb2e4fa5547b1b7c936a8d9d075944e616d",
    methods: ["POST"],
    order: 200.0168,
    outputType:
      "status, headers, and body emitted by the registered revenuecat-webhook handler chain at server/controllers/revenueCatWebhook.ts:96",
    path: "/api/supporter/revenuecat/webhook/production",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "revenuecat-rate-limit",
      "raw-json-256kb",
      "signature-and-ingest",
    ],
    source:
      "server/controllers/revenueCatWebhook.ts:createRevenueCatWebhookRouter@96",
    status: "inventoried-current-node-behavior",
    surface: "revenuecat-webhook",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "revenuecat-signature",
    body: "raw application/json bytes, 256 KiB limit",
    effectEvidence: ["server/controllers/revenueCatWebhook.ts"],
    effectIds: [
      "effect.db.application-write",
      "effect.db.revenuecat-webhook-commit",
      "effect.db.supporter-commit",
      "effect.db.supporter-local-write",
    ],
    environment: "all",
    handlerChain: [
      "sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889",
      "sha256:ad196b967ceb866fbab214a6491fd2265e691532ed8bea8b3df39df877abb2ed",
      "sha256:e0999c7ff1489941adc6d6a4051734fe5f24a7fa76d3c5dd756848e9d2dd9cbe",
    ],
    id: "http.revenuecat-webhook.post.api-supporter-revenuecat-webhook-sandbox",
    implicitHead: false,
    inputType:
      "POST /api/supporter/revenuecat/webhook/sandbox; auth=revenuecat-signature; parser=raw application/json bytes, 256 KiB limit; registered handler chain=sha256:cc79c176b387b977d533e35726e0da5ee914180da6625f5915443ed67f5c3889 -> sha256:ad196b967ceb866fbab214a6491fd2265e691532ed8bea8b3df39df877abb2ed -> sha256:e0999c7ff1489941adc6d6a4051734fe5f24a7fa76d3c5dd756848e9d2dd9cbe",
    methods: ["POST"],
    order: 200.0169,
    outputType:
      "status, headers, and body emitted by the registered revenuecat-webhook handler chain at server/controllers/revenueCatWebhook.ts:97",
    path: "/api/supporter/revenuecat/webhook/sandbox",
    policy: [
      "telemetry",
      "security",
      "cache",
      "production-https",
      "revenuecat-rate-limit",
      "raw-json-256kb",
      "signature-and-ingest",
    ],
    source:
      "server/controllers/revenueCatWebhook.ts:createRevenueCatWebhookRouter@97",
    status: "inventoried-current-node-behavior",
    surface: "revenuecat-webhook",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "native-scoped-bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboardAutomaticNative.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:44ac74143d14a9ba2f2ec32bda13a6f7d7c7fe0b2c62f6c0c3afee682f8b47fc",
    ],
    id: "http.native-automatic-leaderboard.head.api-leaderboards-native-config",
    implicitHead: false,
    inputType:
      "HEAD /api/leaderboards/native/config; auth=native-scoped-bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:44ac74143d14a9ba2f2ec32bda13a6f7d7c7fe0b2c62f6c0c3afee682f8b47fc",
    methods: ["HEAD"],
    order: 300.0108,
    outputType:
      "status, headers, and body emitted by the registered native-automatic-leaderboard handler chain at server/controllers/api/leaderboardAutomaticNative.ts:626",
    path: "/api/leaderboards/native/config",
    policy: [
      "telemetry",
      "security",
      "cache",
      "native-https-without-redirect",
      "native-origin",
      "identity-encoding",
      "query-free",
      "strict-route",
      "route-specific-limits-auth-and-enrollment-gates",
    ],
    source:
      "server/controllers/api/leaderboardAutomaticNative.ts:createAutomaticLeaderboardNativeRouter@626",
    status: "inventoried-current-node-behavior",
    surface: "native-automatic-leaderboard",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "native-scoped-bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboardAutomaticNative.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:44ac74143d14a9ba2f2ec32bda13a6f7d7c7fe0b2c62f6c0c3afee682f8b47fc",
    ],
    id: "http.native-automatic-leaderboard.head.api-leaderboards-native-status",
    implicitHead: false,
    inputType:
      "HEAD /api/leaderboards/native/status; auth=native-scoped-bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:44ac74143d14a9ba2f2ec32bda13a6f7d7c7fe0b2c62f6c0c3afee682f8b47fc",
    methods: ["HEAD"],
    order: 300.0109,
    outputType:
      "status, headers, and body emitted by the registered native-automatic-leaderboard handler chain at server/controllers/api/leaderboardAutomaticNative.ts:630",
    path: "/api/leaderboards/native/status",
    policy: [
      "telemetry",
      "security",
      "cache",
      "native-https-without-redirect",
      "native-origin",
      "identity-encoding",
      "query-free",
      "strict-route",
      "route-specific-limits-auth-and-enrollment-gates",
    ],
    source:
      "server/controllers/api/leaderboardAutomaticNative.ts:createAutomaticLeaderboardNativeRouter@630",
    status: "inventoried-current-node-behavior",
    surface: "native-automatic-leaderboard",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "native-scoped-bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboardAutomaticNative.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55",
      "sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0",
      "sha256:bad5a098a39e1e6128084746cf1523dd7cf16bd90142f5e1cb060aaca4e8f43f",
      "sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d",
      "sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164",
      "sha256:d2fa4132549c9440968b620c1fef206d095ff39a197913734d5eaff5d5b80e34",
    ],
    id: "http.native-automatic-leaderboard.get.api-leaderboards-native-config",
    implicitHead: false,
    inputType:
      "GET /api/leaderboards/native/config; auth=native-scoped-bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55 -> sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0 -> sha256:bad5a098a39e1e6128084746cf1523dd7cf16bd90142f5e1cb060aaca4e8f43f -> sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d -> sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164 -> sha256:d2fa4132549c9440968b620c1fef206d095ff39a197913734d5eaff5d5b80e34",
    methods: ["GET"],
    order: 300.011,
    outputType:
      "status, headers, and body emitted by the registered native-automatic-leaderboard handler chain at server/controllers/api/leaderboardAutomaticNative.ts:634",
    path: "/api/leaderboards/native/config",
    policy: [
      "telemetry",
      "security",
      "cache",
      "native-https-without-redirect",
      "native-origin",
      "identity-encoding",
      "query-free",
      "strict-route",
      "route-specific-limits-auth-and-enrollment-gates",
    ],
    source:
      "server/controllers/api/leaderboardAutomaticNative.ts:createAutomaticLeaderboardNativeRouter@634",
    status: "inventoried-current-node-behavior",
    surface: "native-automatic-leaderboard",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "native-scoped-bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboardAutomaticNative.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55",
      "sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0",
      "sha256:dbbcadb00211da42a72e8f4e3abaa5a4be988122cb53a9248878b8dba90cae85",
      "sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d",
      "sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164",
      "sha256:62197bf2875ab2f8f7c7f1d4c44aab4d50273265af51dd6fcb435e8a8d93335b",
    ],
    id: "http.native-automatic-leaderboard.get.api-leaderboards-native-status",
    implicitHead: false,
    inputType:
      "GET /api/leaderboards/native/status; auth=native-scoped-bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55 -> sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0 -> sha256:dbbcadb00211da42a72e8f4e3abaa5a4be988122cb53a9248878b8dba90cae85 -> sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d -> sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164 -> sha256:62197bf2875ab2f8f7c7f1d4c44aab4d50273265af51dd6fcb435e8a8d93335b",
    methods: ["GET"],
    order: 300.0111,
    outputType:
      "status, headers, and body emitted by the registered native-automatic-leaderboard handler chain at server/controllers/api/leaderboardAutomaticNative.ts:643",
    path: "/api/leaderboards/native/status",
    policy: [
      "telemetry",
      "security",
      "cache",
      "native-https-without-redirect",
      "native-origin",
      "identity-encoding",
      "query-free",
      "strict-route",
      "route-specific-limits-auth-and-enrollment-gates",
    ],
    source:
      "server/controllers/api/leaderboardAutomaticNative.ts:createAutomaticLeaderboardNativeRouter@643",
    status: "inventoried-current-node-behavior",
    surface: "native-automatic-leaderboard",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "native-scoped-bearer",
    body: "strict non-inflated application/json, 4,096 byte limit",
    effectEvidence: ["server/controllers/api/leaderboardAutomaticNative.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:d74547e286e1c5770898c0b665e1aa1e30a843e056a533c8e2656be785ca6366",
      "sha256:b169bfe42d20931045f55eac5ed9f79305a32f94ac9e5511bfa8605c32e41861",
      "sha256:5be79463d7effbae7df0d9fa01e95fc92a5655d3dffcf088024212a255dc205c",
      "sha256:2eacac975c5cc34157fe64116d1d09145cd5c8c6bdbe6a8e2f0e769f6aaa0525",
      "sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55",
      "sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0",
      "sha256:035ed808c37e037bec5b729e6574e2c901642b565ef7f86c7ae71fad7362bfdd",
      "sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d",
      "sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164",
      "sha256:ffaa8e0de975ac3513c292c5879dc5d2407580648e65d1abd2b99e32e4e820a1",
    ],
    id: "http.native-automatic-leaderboard.post.api-leaderboards-native-candidates",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/native/candidates; auth=native-scoped-bearer; parser=strict non-inflated application/json, 4,096 byte limit; registered handler chain=sha256:d74547e286e1c5770898c0b665e1aa1e30a843e056a533c8e2656be785ca6366 -> sha256:b169bfe42d20931045f55eac5ed9f79305a32f94ac9e5511bfa8605c32e41861 -> sha256:5be79463d7effbae7df0d9fa01e95fc92a5655d3dffcf088024212a255dc205c -> sha256:2eacac975c5cc34157fe64116d1d09145cd5c8c6bdbe6a8e2f0e769f6aaa0525 -> sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55 -> sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0 -> sha256:035ed808c37e037bec5b729e6574e2c901642b565ef7f86c7ae71fad7362bfdd -> sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d -> sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164 -> sha256:ffaa8e0de975ac3513c292c5879dc5d2407580648e65d1abd2b99e32e4e820a1",
    methods: ["POST"],
    order: 300.0112,
    outputType:
      "status, headers, and body emitted by the registered native-automatic-leaderboard handler chain at server/controllers/api/leaderboardAutomaticNative.ts:652",
    path: "/api/leaderboards/native/candidates",
    policy: [
      "telemetry",
      "security",
      "cache",
      "native-https-without-redirect",
      "native-origin",
      "identity-encoding",
      "query-free",
      "strict-route",
      "route-specific-limits-auth-and-enrollment-gates",
    ],
    source:
      "server/controllers/api/leaderboardAutomaticNative.ts:createAutomaticLeaderboardNativeRouter@652",
    status: "inventoried-current-node-behavior",
    surface: "native-automatic-leaderboard",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "native-scoped-bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboardAutomaticNative.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55",
      "sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0",
      "sha256:71bf09891d220c682f80fef5ee7ada0b5fa1754b5b7abfd418598234c50f73fb",
      "sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d",
      "sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164",
      "sha256:777ac4ea0a6e6f4d1301fd1cf8aa9183f44f435be43c75a6615ba307c266e5a7",
    ],
    id: "http.native-automatic-leaderboard.delete.api-leaderboards-native-enrollment",
    implicitHead: false,
    inputType:
      "DELETE /api/leaderboards/native/enrollment; auth=native-scoped-bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:c0f2f549b0fb52358043447b90ea95f8bd45b4a2c19f688edc9238c98ea99b55 -> sha256:775127211b774be349a70bfb04a7f3de5d61f28aa8ea52e574cb2c8f33fb78e0 -> sha256:71bf09891d220c682f80fef5ee7ada0b5fa1754b5b7abfd418598234c50f73fb -> sha256:81f1949e0679b488f54ce0485ed1ccf672f8b32a19321653041efae149f8cc3d -> sha256:d21d2e7b97441a748cc55e6cd796d6ecdaef9775232778b8bd4c9bcf5b893164 -> sha256:777ac4ea0a6e6f4d1301fd1cf8aa9183f44f435be43c75a6615ba307c266e5a7",
    methods: ["DELETE"],
    order: 300.0113,
    outputType:
      "status, headers, and body emitted by the registered native-automatic-leaderboard handler chain at server/controllers/api/leaderboardAutomaticNative.ts:665",
    path: "/api/leaderboards/native/enrollment",
    policy: [
      "telemetry",
      "security",
      "cache",
      "native-https-without-redirect",
      "native-origin",
      "identity-encoding",
      "query-free",
      "strict-route",
      "route-specific-limits-auth-and-enrollment-gates",
    ],
    source:
      "server/controllers/api/leaderboardAutomaticNative.ts:createAutomaticLeaderboardNativeRouter@665",
    status: "inventoried-current-node-behavior",
    surface: "native-automatic-leaderboard",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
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
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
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
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/ota.ts"],
    effectIds: ["effect.provider.s3-ota-read"],
    environment: "all",
    handlerChain: [
      "sha256:33224034207fb2f5484d31a566bc55c95f889817133f0373768bc530d189f7dc",
    ],
    id: "http.api-ota.post.api-ota-manifest",
    implicitHead: false,
    inputType:
      "POST /api/ota/manifest; auth=public-or-route-specific; parser=common application/json parser before registered handler validation; registered handler chain=sha256:33224034207fb2f5484d31a566bc55c95f889817133f0373768bc530d189f7dc",
    methods: ["POST"],
    order: 410.014,
    outputType:
      "status, headers, and body emitted by the registered api-ota handler chain at server/controllers/api/ota.ts:8",
    path: "/api/ota/manifest",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "ota-before-envelope-origin-and-general-limiter",
    ],
    source: "server/controllers/api/ota.ts:<module>@8",
    status: "inventoried-current-node-behavior",
    surface: "api-ota",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "application/json, 2 KiB limit before common parser",
    effectEvidence: ["server/controllers/api/ads.ts"],
    effectIds: ["effect.db.ad-tracking-claim", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:99debdfca70a895de926c9c711116cd2c42c6356404e5f8e9a0d17ad0922fd48",
      "sha256:8f70643f2bb3e36d7ff5315eed2570d352811d4af518e1380601adfd76b6eb71",
    ],
    id: "http.api-ads.post.api-ads-exposures",
    implicitHead: false,
    inputType:
      "POST /api/ads/exposures; auth=public-or-route-specific; parser=application/json, 2 KiB limit before common parser; registered handler chain=sha256:99debdfca70a895de926c9c711116cd2c42c6356404e5f8e9a0d17ad0922fd48 -> sha256:8f70643f2bb3e36d7ff5315eed2570d352811d4af518e1380601adfd76b6eb71",
    methods: ["POST"],
    order: 520.0064,
    outputType:
      "status, headers, and body emitted by the registered api-ads handler chain at server/controllers/api/ads.ts:56",
    path: "/api/ads/exposures",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "ads-json-2kb-before-common-json",
    ],
    source: "server/controllers/api/ads.ts:<module>@56",
    status: "inventoried-current-node-behavior",
    surface: "api-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "application/json, 2 KiB limit before common parser",
    effectEvidence: ["server/controllers/api/ads.ts"],
    effectIds: ["effect.db.ad-tracking-claim", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:99debdfca70a895de926c9c711116cd2c42c6356404e5f8e9a0d17ad0922fd48",
      "sha256:5eb025e03f8c587771944764ccda28a8abadc492129fb56667b39f6a3b2471fc",
    ],
    id: "http.api-ads.post.api-ads-measure",
    implicitHead: false,
    inputType:
      "POST /api/ads/measure; auth=public-or-route-specific; parser=application/json, 2 KiB limit before common parser; registered handler chain=sha256:99debdfca70a895de926c9c711116cd2c42c6356404e5f8e9a0d17ad0922fd48 -> sha256:5eb025e03f8c587771944764ccda28a8abadc492129fb56667b39f6a3b2471fc",
    methods: ["POST"],
    order: 520.0065,
    outputType:
      "status, headers, and body emitted by the registered api-ads handler chain at server/controllers/api/ads.ts:76",
    path: "/api/ads/measure",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "ads-json-2kb-before-common-json",
    ],
    source: "server/controllers/api/ads.ts:<module>@76",
    status: "inventoried-current-node-behavior",
    surface: "api-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "application/json, 2 KiB limit before common parser",
    effectEvidence: ["server/controllers/api/ads.ts"],
    effectIds: ["effect.db.ad-tracking-claim", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:99debdfca70a895de926c9c711116cd2c42c6356404e5f8e9a0d17ad0922fd48",
      "sha256:204b1d55b880fa81976ec78b14e2f4e7973f05469d1e0619c0f151b5242190a0",
    ],
    id: "http.api-ads.post.api-ads-click",
    implicitHead: false,
    inputType:
      "POST /api/ads/click; auth=public-or-route-specific; parser=application/json, 2 KiB limit before common parser; registered handler chain=sha256:99debdfca70a895de926c9c711116cd2c42c6356404e5f8e9a0d17ad0922fd48 -> sha256:204b1d55b880fa81976ec78b14e2f4e7973f05469d1e0619c0f151b5242190a0",
    methods: ["POST"],
    order: 520.0066,
    outputType:
      "status, headers, and body emitted by the registered api-ads handler chain at server/controllers/api/ads.ts:103",
    path: "/api/ads/click",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "ads-json-2kb-before-common-json",
    ],
    source: "server/controllers/api/ads.ts:<module>@103",
    status: "inventoried-current-node-behavior",
    surface: "api-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/terminals.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.provider.wsf-read"],
    environment: "all",
    handlerChain: [
      "sha256:b2fb5e83ac92fcccb2f3ceaa32aa494e7019e78e8c10a1de8486e2d8de088eb8",
    ],
    id: "http.api-terminals.post.api-terminals-bulletins-refresh",
    implicitHead: false,
    inputType:
      "POST /api/terminals/bulletins/refresh; auth=public-or-route-specific; parser=common application/json parser before registered handler validation; registered handler chain=sha256:b2fb5e83ac92fcccb2f3ceaa32aa494e7019e78e8c10a1de8486e2d8de088eb8",
    methods: ["POST"],
    order: 580.0152,
    outputType:
      "status, headers, and body emitted by the registered api-terminals handler chain at server/controllers/api/terminals.ts:19",
    path: "/api/terminals/bulletins/refresh",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/terminals.ts:<module>@19",
    status: "inventoried-current-node-behavior",
    surface: "api-terminals",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/schedule.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:d884bac0041bc052eb21b4f90f76f129ef756024545470edf827409c05f14e2c",
    ],
    id: "http.api-schedule.post.api-schedule-departingid-arrivingid",
    implicitHead: false,
    inputType:
      "POST /api/schedule/{departingId}/{arrivingId}; auth=public-or-route-specific; parser=common application/json parser before registered handler validation; registered handler chain=sha256:d884bac0041bc052eb21b4f90f76f129ef756024545470edf827409c05f14e2c",
    methods: ["POST"],
    order: 590.0145,
    outputType:
      "status, headers, and body emitted by the registered api-schedule handler chain at server/controllers/api/schedule.ts:38",
    path: "/api/schedule/{departingId}/{arrivingId}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/schedule.ts:<module>@38",
    status: "inventoried-current-node-behavior",
    surface: "api-schedule",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/schedule.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:d884bac0041bc052eb21b4f90f76f129ef756024545470edf827409c05f14e2c",
    ],
    id: "http.api-schedule.post.api-schedule-departingid-arrivingid-date",
    implicitHead: false,
    inputType:
      "POST /api/schedule/{departingId}/{arrivingId}/{date}; auth=public-or-route-specific; parser=common application/json parser before registered handler validation; registered handler chain=sha256:d884bac0041bc052eb21b4f90f76f129ef756024545470edf827409c05f14e2c",
    methods: ["POST"],
    order: 590.0146,
    outputType:
      "status, headers, and body emitted by the registered api-schedule handler chain at server/controllers/api/schedule.ts:38",
    path: "/api/schedule/{departingId}/{arrivingId}/{date}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/schedule.ts:<module>@38",
    status: "inventoried-current-node-behavior",
    surface: "api-schedule",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/sailingRecommendations.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.google-routes-usage-commit",
      "effect.provider.google-routes-call",
    ],
    environment: "all",
    handlerChain: [
      "sha256:c4516a6f61bcf09a887635a480c474abb9e8489523984e88699c134ae9289062",
      "sha256:af926a40e9c074affa7b36a5b13536adf68ef0a7cb79393ab3bc73f25512c989",
    ],
    id: "http.api-sailing-recommendations.post.api-sailing-recommendations-v2",
    implicitHead: false,
    inputType:
      "POST /api/sailing-recommendations/v2; auth=public-or-route-specific; parser=common application/json parser before registered handler validation; registered handler chain=sha256:c4516a6f61bcf09a887635a480c474abb9e8489523984e88699c134ae9289062 -> sha256:af926a40e9c074affa7b36a5b13536adf68ef0a7cb79393ab3bc73f25512c989",
    methods: ["POST"],
    order: 620.0142,
    outputType:
      "status, headers, and body emitted by the registered api-sailing-recommendations handler chain at server/controllers/api/sailingRecommendations.ts:50",
    path: "/api/sailing-recommendations/v2",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "paid-provider-daily-limit",
    ],
    source:
      "server/controllers/api/sailingRecommendations.ts:createSailingRecommendationRouter@50",
    status: "inventoried-current-node-behavior",
    surface: "api-sailing-recommendations",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/features.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:31caf546d3f7e1cbe88c53dac0c80f76d8026692534bca1fa463722e5535e9ec",
      "sha256:a6ea4bf8532f82261cbfb929b5034f6bc1005fd36852bc2ae154a0a482de5d81",
    ],
    id: "http.api-features.get.api-features-me",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/features/me; auth=bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:31caf546d3f7e1cbe88c53dac0c80f76d8026692534bca1fa463722e5535e9ec -> sha256:a6ea4bf8532f82261cbfb929b5034f6bc1005fd36852bc2ae154a0a482de5d81",
    methods: ["GET", "HEAD"],
    order: 640.0104,
    outputType:
      "status, headers, and body emitted by the registered api-features handler chain at server/controllers/api/features.ts:18",
    path: "/api/features/me",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/features.ts:<module>@18",
    status: "inventoried-current-node-behavior",
    surface: "api-features",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/tickets.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:fd151a06d9d5299dfbee58b7e4a7afda9047a9708451f387630175bea2f5e3ba",
    ],
    id: "http.api-tickets.delete.api-tickets-ticketid",
    implicitHead: false,
    inputType:
      "DELETE /api/tickets/{ticketId}; auth=public-or-route-specific; parser=common application/json parser before registered handler validation; registered handler chain=sha256:fd151a06d9d5299dfbee58b7e4a7afda9047a9708451f387630175bea2f5e3ba",
    methods: ["DELETE"],
    order: 650.0156,
    outputType:
      "status, headers, and body emitted by the registered api-tickets handler chain at server/controllers/api/tickets.ts:33",
    path: "/api/tickets/{ticketId}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/tickets.ts:<module>@33",
    status: "inventoried-current-node-behavior",
    surface: "api-tickets",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:ff87092affd5a0d1c2b9ca44b6a027acc8a6f83ef45c69b633b29a43d69d2a18",
    ],
    id: "http.api-leaderboards.post.api-leaderboards-automatic-disable",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/automatic/disable; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:ff87092affd5a0d1c2b9ca44b6a027acc8a6f83ef45c69b633b29a43d69d2a18",
    methods: ["POST"],
    order: 660.0116,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:292",
    path: "/api/leaderboards/automatic/disable",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@292",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:5728e088d952ec17e1e7f2e0d2c50cfecf1c0674d2056ede8332ca605c5d962f",
    ],
    id: "http.api-leaderboards.post.api-leaderboards-automatic-enrollments",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/automatic/enrollments; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:5728e088d952ec17e1e7f2e0d2c50cfecf1c0674d2056ede8332ca605c5d962f",
    methods: ["POST"],
    order: 660.0117,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:351",
    path: "/api/leaderboards/automatic/enrollments",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@351",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:95f47f218ad9aa51a1173ade98333999783629fa758516f7542ac8b5d13a9faa",
    ],
    id: "http.api-leaderboards.get.api-leaderboards-automatic-enrollments",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/leaderboards/automatic/enrollments; auth=bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:95f47f218ad9aa51a1173ade98333999783629fa758516f7542ac8b5d13a9faa",
    methods: ["GET", "HEAD"],
    order: 660.0118,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:370",
    path: "/api/leaderboards/automatic/enrollments",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@370",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:9fa964448a0235538d9d21a8a21a0f955ad0c6b08ac14baaf416a94989c26a9d",
    ],
    id: "http.api-leaderboards.put.api-leaderboards-automatic-enrollments-enrollmentid-health",
    implicitHead: false,
    inputType:
      "PUT /api/leaderboards/automatic/enrollments/{enrollmentId}/health; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:9fa964448a0235538d9d21a8a21a0f955ad0c6b08ac14baaf416a94989c26a9d",
    methods: ["PUT"],
    order: 660.0119,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:383",
    path: "/api/leaderboards/automatic/enrollments/{enrollmentId}/health",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@383",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:090b1e302747ca931ffeb49bb81645f42e46f4d48b7d4795870bb56d2f0066db",
    ],
    id: "http.api-leaderboards.post.api-leaderboards-automatic-enrollments-enrollmentid-rotate",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/automatic/enrollments/{enrollmentId}/rotate; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:090b1e302747ca931ffeb49bb81645f42e46f4d48b7d4795870bb56d2f0066db",
    methods: ["POST"],
    order: 660.012,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:409",
    path: "/api/leaderboards/automatic/enrollments/{enrollmentId}/rotate",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@409",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:0ab6c2267333a822b506f2bd121a78deecd0a966a37aab5d04a8c08d91ba1c3b",
    ],
    id: "http.api-leaderboards.post.api-leaderboards-automatic-enrollments-enrollmentid-rotation-acknowledge",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/automatic/enrollments/{enrollmentId}/rotation/acknowledge; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:0ab6c2267333a822b506f2bd121a78deecd0a966a37aab5d04a8c08d91ba1c3b",
    methods: ["POST"],
    order: 660.0121,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:435",
    path: "/api/leaderboards/automatic/enrollments/{enrollmentId}/rotation/acknowledge",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@435",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:29653e04f61d846cda113ea41376f25562dd7a4fa54d302913d18680fc926c51",
    ],
    id: "http.api-leaderboards.delete.api-leaderboards-automatic-enrollments-enrollmentid",
    implicitHead: false,
    inputType:
      "DELETE /api/leaderboards/automatic/enrollments/{enrollmentId}; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:29653e04f61d846cda113ea41376f25562dd7a4fa54d302913d18680fc926c51",
    methods: ["DELETE"],
    order: 660.0122,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:461",
    path: "/api/leaderboards/automatic/enrollments/{enrollmentId}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@461",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:f5a3ed0ca98bbad6944e1cb01af1037932264f75fd85745dbe8a5f2e9cc4c52f",
    ],
    id: "http.api-leaderboards.delete.api-leaderboards-account",
    implicitHead: false,
    inputType:
      "DELETE /api/leaderboards/account; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:f5a3ed0ca98bbad6944e1cb01af1037932264f75fd85745dbe8a5f2e9cc4c52f",
    methods: ["DELETE"],
    order: 660.0123,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:478",
    path: "/api/leaderboards/account",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@478",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:f755a096d296bcd974eea6174f77791299dc5267945b3a28595769f1f7bb2de0",
    ],
    id: "http.api-leaderboards.get.api-leaderboards-checkins-terminals-terminalid-status",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/leaderboards/checkins/terminals/{terminalId}/status; auth=bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:f755a096d296bcd974eea6174f77791299dc5267945b3a28595769f1f7bb2de0",
    methods: ["GET", "HEAD"],
    order: 660.0124,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:485",
    path: "/api/leaderboards/checkins/terminals/{terminalId}/status",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@485",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:a4aded3a16958009467581e6d08831a13b5d92fa391112d01f1b70b64fe81734",
    ],
    id: "http.api-leaderboards.get.api-leaderboards-checkins-vessels-vesselid-status",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/leaderboards/checkins/vessels/{vesselId}/status; auth=bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:a4aded3a16958009467581e6d08831a13b5d92fa391112d01f1b70b64fe81734",
    methods: ["GET", "HEAD"],
    order: 660.0125,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:501",
    path: "/api/leaderboards/checkins/vessels/{vesselId}/status",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@501",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:c25aea8782e6df91f634353a32ccd90328e540bb22ea59e186c4fb65d61a890c",
    ],
    id: "http.api-leaderboards.post.api-leaderboards-checkins-vessels",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/checkins/vessels; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:c25aea8782e6df91f634353a32ccd90328e540bb22ea59e186c4fb65d61a890c",
    methods: ["POST"],
    order: 660.0126,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:521",
    path: "/api/leaderboards/checkins/vessels",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@521",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:6e98aecea5603f9dd231b937726e382873d9ad3084aca9c7e21d6185adb24a9c",
    ],
    id: "http.api-leaderboards.get.api-leaderboards-preferences",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/leaderboards/preferences; auth=bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:6e98aecea5603f9dd231b937726e382873d9ad3084aca9c7e21d6185adb24a9c",
    methods: ["GET", "HEAD"],
    order: 660.0127,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:615",
    path: "/api/leaderboards/preferences",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@615",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:f35f523a686aed429369a4ccf7034b91f6bb7c28c4efabdbc0d7bbe33520bef4",
    ],
    id: "http.api-leaderboards.put.api-leaderboards-preferences",
    implicitHead: false,
    inputType:
      "PUT /api/leaderboards/preferences; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:f35f523a686aed429369a4ccf7034b91f6bb7c28c4efabdbc0d7bbe33520bef4",
    methods: ["PUT"],
    order: 660.0128,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:622",
    path: "/api/leaderboards/preferences",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@622",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:2af39dd6e09b13ab638a456adc705feec7450db70d48877e8ef055a717a04871",
    ],
    id: "http.api-leaderboards.post.api-leaderboards-presence-terminals",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/presence/terminals; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:2af39dd6e09b13ab638a456adc705feec7450db70d48877e8ef055a717a04871",
    methods: ["POST"],
    order: 660.0129,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:719",
    path: "/api/leaderboards/presence/terminals",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@719",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:626d293603d4825b6b3b6abf3b8f5593c89025a8c15adba80c45926b98900339",
    ],
    id: "http.api-leaderboards.post.api-leaderboards-checkins-terminals",
    implicitHead: false,
    inputType:
      "POST /api/leaderboards/checkins/terminals; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:626d293603d4825b6b3b6abf3b8f5593c89025a8c15adba80c45926b98900339",
    methods: ["POST"],
    order: 660.013,
    outputType:
      "status, headers, and body emitted by the registered api-leaderboards handler chain at server/controllers/api/leaderboards.ts:816",
    path: "/api/leaderboards/checkins/terminals",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/leaderboards.ts:<module>@816",
    status: "inventoried-current-node-behavior",
    surface: "api-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:e4482f2abf824302d45ccbe584e0ccc7872df73efefb2c1c80e42c80f3f23912",
    ],
    id: "http.api-debug-camera.get.api-debug-camera-detection-camera-detection-areas-json",
    implicitHead: false,
    inputType:
      "GET /api/debug/camera-detection/camera-detection-areas.json; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:e4482f2abf824302d45ccbe584e0ccc7872df73efefb2c1c80e42c80f3f23912",
    methods: ["GET"],
    order: 750.0072,
    outputType:
      "status, headers, and body emitted by the registered api-debug-camera handler chain at server/controllers/api/cameraDetectionDebugger.ts:250",
    path: "/api/debug/camera-detection/camera-detection-areas.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "guard.api-debug-camera.get-only",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@250",
    status: "inventoried-current-node-behavior",
    surface: "api-debug-camera",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:e04565ceaabaaaeecea83133f2c05ac8f3dfdcdd6589f14638b27f783328302c",
    ],
    id: "http.api-debug-camera.get.api-debug-camera-detection-camera-display-overrides-json",
    implicitHead: false,
    inputType:
      "GET /api/debug/camera-detection/camera-display-overrides.json; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:e04565ceaabaaaeecea83133f2c05ac8f3dfdcdd6589f14638b27f783328302c",
    methods: ["GET"],
    order: 750.0074,
    outputType:
      "status, headers, and body emitted by the registered api-debug-camera handler chain at server/controllers/api/cameraDetectionDebugger.ts:255",
    path: "/api/debug/camera-detection/camera-display-overrides.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "guard.api-debug-camera.get-only",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@255",
    status: "inventoried-current-node-behavior",
    surface: "api-debug-camera",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:d825095a8150c3c681178711a96aa2ba110b32046756f2f6a2bb86be6ac0a46d",
    ],
    id: "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-json",
    implicitHead: false,
    inputType:
      "GET /api/debug/camera-detection/camera-benchmark.json; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:d825095a8150c3c681178711a96aa2ba110b32046756f2f6a2bb86be6ac0a46d",
    methods: ["GET"],
    order: 750.0078,
    outputType:
      "status, headers, and body emitted by the registered api-debug-camera handler chain at server/controllers/api/cameraDetectionDebugger.ts:280",
    path: "/api/debug/camera-detection/camera-benchmark.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "guard.api-debug-camera.get-only",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@280",
    status: "inventoried-current-node-behavior",
    surface: "api-debug-camera",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:a01f4026bcd115d87a19b5620e14cc8c5596a1aa6478343ad35a18a3896ee034",
    ],
    id: "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-labels-json",
    implicitHead: false,
    inputType:
      "GET /api/debug/camera-detection/camera-benchmark-labels.json; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:a01f4026bcd115d87a19b5620e14cc8c5596a1aa6478343ad35a18a3896ee034",
    methods: ["GET"],
    order: 750.008,
    outputType:
      "status, headers, and body emitted by the registered api-debug-camera handler chain at server/controllers/api/cameraDetectionDebugger.ts:287",
    path: "/api/debug/camera-detection/camera-benchmark-labels.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "guard.api-debug-camera.get-only",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@287",
    status: "inventoried-current-node-behavior",
    surface: "api-debug-camera",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.fs.dev-diagnostics",
      "effect.process.camera-recorder",
    ],
    environment: "development",
    handlerChain: [
      "sha256:5d5fd5fb41c5b0352b1dc70ffc32cdeab681bccadc775f4e4ec8a4295facd601",
    ],
    id: "http.api-debug-camera.get.api-debug-camera-detection-capture-runs",
    implicitHead: false,
    inputType:
      "GET /api/debug/camera-detection/capture-runs; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:5d5fd5fb41c5b0352b1dc70ffc32cdeab681bccadc775f4e4ec8a4295facd601",
    methods: ["GET"],
    order: 750.0082,
    outputType:
      "status, headers, and body emitted by the registered api-debug-camera handler chain at server/controllers/api/cameraDetectionDebugger.ts:294",
    path: "/api/debug/camera-detection/capture-runs",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "guard.api-debug-camera.get-only",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@294",
    status: "inventoried-current-node-behavior",
    surface: "api-debug-camera",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:e09064616619817d6865e70d27f3fddae454ca09cc3d21c4f062e10784513fce",
    ],
    id: "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-frame-filename",
    implicitHead: false,
    inputType:
      "GET /api/debug/camera-detection/camera-benchmark-frame/{filename}; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:e09064616619817d6865e70d27f3fddae454ca09cc3d21c4f062e10784513fce",
    methods: ["GET"],
    order: 750.0092,
    outputType:
      "status, headers, and body emitted by the registered api-debug-camera handler chain at server/controllers/api/cameraDetectionDebugger.ts:357",
    path: "/api/debug/camera-detection/camera-benchmark-frame/{filename}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "guard.api-debug-camera.get-only",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@357",
    status: "inventoried-current-node-behavior",
    surface: "api-debug-camera",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/debug.ts"],
    effectIds: ["effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:602c1ab9c7b91d995aa193f36da1f0a61c32a84148c14c9395e7bff7e22fa20f",
    ],
    id: "http.api-debug.post.api-debug-alert",
    implicitHead: false,
    inputType:
      "POST /api/debug/alert; auth=public-or-route-specific; parser=common application/json parser before registered handler validation; registered handler chain=sha256:602c1ab9c7b91d995aa193f36da1f0a61c32a84148c14c9395e7bff7e22fa20f",
    methods: ["POST"],
    order: 760.01,
    outputType:
      "status, headers, and body emitted by the registered api-debug handler chain at server/controllers/api/debug.ts:22",
    path: "/api/debug/alert",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
    ],
    source: "server/controllers/api/debug.ts:<module>@22",
    status: "inventoried-current-node-behavior",
    surface: "api-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:02b9ad7b52af0ac5bb9758fb7ff9428558a76d623cc0244203f553be93ffaa45",
    ],
    id: "http.api-admin.get.api-admin-features",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/features; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:02b9ad7b52af0ac5bb9758fb7ff9428558a76d623cc0244203f553be93ffaa45",
    methods: ["GET", "HEAD"],
    order: 800.0001,
    outputType:
      "status, headers, and body emitted by the registered api-admin handler chain at server/controllers/api/admin.ts:55",
    path: "/api/admin/features",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin.ts:<module>@55",
    status: "inventoried-current-node-behavior",
    surface: "api-admin",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:203031d2a0d1d448108e093243e653ab83c16c4e6cec6ad89480990d380281f7",
    ],
    id: "http.api-admin.put.api-admin-features",
    implicitHead: false,
    inputType:
      "PUT /api/admin/features; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:203031d2a0d1d448108e093243e653ab83c16c4e6cec6ad89480990d380281f7",
    methods: ["PUT"],
    order: 800.0002,
    outputType:
      "status, headers, and body emitted by the registered api-admin handler chain at server/controllers/api/admin.ts:60",
    path: "/api/admin/features",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin.ts:<module>@60",
    status: "inventoried-current-node-behavior",
    surface: "api-admin",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "test",
    handlerChain: [
      "sha256:ada1ae6886a0e445d757a1b7061f669a562877d3a0222810121ccc7f7ebdc455",
      "sha256:da20696ecb4c28896c1f687648ef2d99fb16d44f678dfb4c9c0aa38152334db3",
    ],
    id: "http.api-admin.post.api-admin-test-confirmed-safe-action",
    implicitHead: false,
    inputType:
      "POST /api/admin/__test/confirmed-safe-action; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:ada1ae6886a0e445d757a1b7061f669a562877d3a0222810121ccc7f7ebdc455 -> sha256:da20696ecb4c28896c1f687648ef2d99fb16d44f678dfb4c9c0aa38152334db3",
    methods: ["POST"],
    order: 800.0003,
    outputType:
      "status, headers, and body emitted by the registered api-admin handler chain at server/controllers/api/admin.ts:78",
    path: "/api/admin/__test/confirmed-safe-action",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin.ts:<module>@78",
    status: "inventoried-current-node-behavior",
    surface: "api-admin",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/users.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:2be87ff6ff1a540e2d2f0f96e3430cf405339e42edb4fd18b341dcded88069fd",
    ],
    id: "http.api-admin-users.get.api-admin-users",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/users; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:2be87ff6ff1a540e2d2f0f96e3430cf405339e42edb4fd18b341dcded88069fd",
    methods: ["GET", "HEAD"],
    order: 810.006,
    outputType:
      "status, headers, and body emitted by the registered api-admin-users handler chain at server/controllers/api/admin/users.ts:11",
    path: "/api/admin/users",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/users.ts:<module>@11",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-users",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/users.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:5514651d4c6195eccf4b7e11d7e4e4f468a407a2cacbe591df1105ebee892b76",
    ],
    id: "http.api-admin-users.get.api-admin-users-lookup",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/users/lookup; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:5514651d4c6195eccf4b7e11d7e4e4f468a407a2cacbe591df1105ebee892b76",
    methods: ["GET", "HEAD"],
    order: 810.0061,
    outputType:
      "status, headers, and body emitted by the registered api-admin-users handler chain at server/controllers/api/admin/users.ts:27",
    path: "/api/admin/users/lookup",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/users.ts:<module>@27",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-users",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/users.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.auth0-management-mutation",
    ],
    environment: "all",
    handlerChain: [
      "sha256:832246e7943f51d736257ad23ee08e86a919d73894699475cbbfe861fd8311f9",
      "sha256:b0e53635659c15375a344d4c48c8eb72160a0520d057907b0dd6a37280559a0a",
    ],
    id: "http.api-admin-users.delete.api-admin-users-subject",
    implicitHead: false,
    inputType:
      "DELETE /api/admin/users/{subject}; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:832246e7943f51d736257ad23ee08e86a919d73894699475cbbfe861fd8311f9 -> sha256:b0e53635659c15375a344d4c48c8eb72160a0520d057907b0dd6a37280559a0a",
    methods: ["DELETE"],
    order: 810.0062,
    outputType:
      "status, headers, and body emitted by the registered api-admin-users handler chain at server/controllers/api/admin/users.ts:58",
    path: "/api/admin/users/{subject}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/users.ts:<module>@58",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-users",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/users.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.auth0-management-mutation",
    ],
    environment: "all",
    handlerChain: [
      "sha256:0be219b61c814ec89458937883ecf9107c365f435056ff0fb119cac15f6d1f59",
      "sha256:dfd53089477b8d1e9c21a8ba59c261e37a1b102f300f2447dcb19bd67239f8ab",
    ],
    id: "http.api-admin-users.post.api-admin-users-subject-force-sign-out",
    implicitHead: false,
    inputType:
      "POST /api/admin/users/{subject}/force-sign-out; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:0be219b61c814ec89458937883ecf9107c365f435056ff0fb119cac15f6d1f59 -> sha256:dfd53089477b8d1e9c21a8ba59c261e37a1b102f300f2447dcb19bd67239f8ab",
    methods: ["POST"],
    order: 810.0063,
    outputType:
      "status, headers, and body emitted by the registered api-admin-users handler chain at server/controllers/api/admin/users.ts:73",
    path: "/api/admin/users/{subject}/force-sign-out",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/users.ts:<module>@73",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-users",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:de85eac2913f9157b10087e9d40700b7884ca57e473d5b2ad18acef263666554",
    ],
    id: "http.api-admin-ads.get.api-admin-ads",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/ads; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:de85eac2913f9157b10087e9d40700b7884ca57e473d5b2ad18acef263666554",
    methods: ["GET", "HEAD"],
    order: 811.0004,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:16",
    path: "/api/admin/ads",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@16",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:0ee2b0e88ab3fabe663a4ca02adf96e182a79bb2ea602a0feaba81d537e5c735",
      "sha256:c1b3eec3e518d6e91fe1a81f17d1ddc4db609b9f90eebd622db934b895aeb7dc",
    ],
    id: "http.api-admin-ads.put.api-admin-ads-global",
    implicitHead: false,
    inputType:
      "PUT /api/admin/ads/global; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:0ee2b0e88ab3fabe663a4ca02adf96e182a79bb2ea602a0feaba81d537e5c735 -> sha256:c1b3eec3e518d6e91fe1a81f17d1ddc4db609b9f90eebd622db934b895aeb7dc",
    methods: ["PUT"],
    order: 811.0005,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:21",
    path: "/api/admin/ads/global",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@21",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:2e2f81b37fc25d2a2d68a33188b9f9c71a6d42c87fcdb5dcdf7145ccbdab5337",
    ],
    id: "http.api-admin-ads.get.api-admin-ads-campaigns",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/ads/campaigns; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:2e2f81b37fc25d2a2d68a33188b9f9c71a6d42c87fcdb5dcdf7145ccbdab5337",
    methods: ["GET", "HEAD"],
    order: 811.0006,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:39",
    path: "/api/admin/ads/campaigns",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@39",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:3232247052835eb2d713fd66b9f3ab6c1c04d2a7046ea66964fdfa1764768bd8",
      "sha256:223735ac18436e9bde320159bd481ac4feec05d2114a220633d4efdefd9aceb6",
    ],
    id: "http.api-admin-ads.post.api-admin-ads-campaigns",
    implicitHead: false,
    inputType:
      "POST /api/admin/ads/campaigns; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:3232247052835eb2d713fd66b9f3ab6c1c04d2a7046ea66964fdfa1764768bd8 -> sha256:223735ac18436e9bde320159bd481ac4feec05d2114a220633d4efdefd9aceb6",
    methods: ["POST"],
    order: 811.0007,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:50",
    path: "/api/admin/ads/campaigns",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@50",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:c4b07518a57b80a02d30c3e9e77eac6f9076d64ddc7cbcc1d68a884df999ac8c",
      "sha256:c2e22f876d38db91c923bd1103703ebb33ac9251c60b5e58398459cd1595609c",
    ],
    id: "http.api-admin-ads.post.api-admin-ads-campaigns-id-end",
    implicitHead: false,
    inputType:
      "POST /api/admin/ads/campaigns/{id}/end; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:c4b07518a57b80a02d30c3e9e77eac6f9076d64ddc7cbcc1d68a884df999ac8c -> sha256:c2e22f876d38db91c923bd1103703ebb33ac9251c60b5e58398459cd1595609c",
    methods: ["POST"],
    order: 811.0008,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:72",
    path: "/api/admin/ads/campaigns/{id}/end",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@72",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:536e852e7944a7912c74d624684a3c70ebcd0b39f48241a3493d21a7751f0939",
    ],
    id: "http.api-admin-ads.get.api-admin-ads-reports-inventory",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/ads/reports/inventory; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:536e852e7944a7912c74d624684a3c70ebcd0b39f48241a3493d21a7751f0939",
    methods: ["GET", "HEAD"],
    order: 811.0009,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:93",
    path: "/api/admin/ads/reports/inventory",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@93",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:b7421948ec998ca1393b63317747ff88b951e376155e5aead4e5013378644342",
    ],
    id: "http.api-admin-ads.get.api-admin-ads-reports-campaigns-id-csv",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/ads/reports/campaigns/{id}.csv; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:b7421948ec998ca1393b63317747ff88b951e376155e5aead4e5013378644342",
    methods: ["GET", "HEAD"],
    order: 811.001,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:110",
    path: "/api/admin/ads/reports/campaigns/{id}.csv",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@110",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:07452c03b64bfbeb7d3d02719044217e85d60ab0493743063f75ae902ed1cb26",
    ],
    id: "http.api-admin-ads.get.api-admin-ads-reports-campaigns-id",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/ads/reports/campaigns/{id}; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:07452c03b64bfbeb7d3d02719044217e85d60ab0493743063f75ae902ed1cb26",
    methods: ["GET", "HEAD"],
    order: 811.0011,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:120",
    path: "/api/admin/ads/reports/campaigns/{id}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@120",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:2a89090f37f7914cfef28025b854b3a58dfa3062dcb885d669f95d14e22f728c",
    ],
    id: "http.api-admin-ads.get.api-admin-ads-campaigns-id-shares",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/ads/campaigns/{id}/shares; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:2a89090f37f7914cfef28025b854b3a58dfa3062dcb885d669f95d14e22f728c",
    methods: ["GET", "HEAD"],
    order: 811.0012,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:125",
    path: "/api/admin/ads/campaigns/{id}/shares",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@125",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:0363ebf57eecf26947da22e53d49bb501a59b7ac1db2d7dd6f5f83e282df32c8",
      "sha256:39559ce26945224d4b2b22cb27f7a666c172ef672a27dacb2dad3bfb327ee2c7",
    ],
    id: "http.api-admin-ads.post.api-admin-ads-campaigns-id-shares",
    implicitHead: false,
    inputType:
      "POST /api/admin/ads/campaigns/{id}/shares; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:0363ebf57eecf26947da22e53d49bb501a59b7ac1db2d7dd6f5f83e282df32c8 -> sha256:39559ce26945224d4b2b22cb27f7a666c172ef672a27dacb2dad3bfb327ee2c7",
    methods: ["POST"],
    order: 811.0013,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:130",
    path: "/api/admin/ads/campaigns/{id}/shares",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@130",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:7feabd12f86ad7ea9511ce3fb6e0d5f24e00e1923d59b131458bc6c4a3a5ae2e",
      "sha256:72ca322e4417e2faef9414b866fc9d8cdcb7f99236cd3de1b2e59296c64192f4",
    ],
    id: "http.api-admin-ads.post.api-admin-ads-shares-id-revoke",
    implicitHead: false,
    inputType:
      "POST /api/admin/ads/shares/{id}/revoke; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:7feabd12f86ad7ea9511ce3fb6e0d5f24e00e1923d59b131458bc6c4a3a5ae2e -> sha256:72ca322e4417e2faef9414b866fc9d8cdcb7f99236cd3de1b2e59296c64192f4",
    methods: ["POST"],
    order: 811.0014,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:151",
    path: "/api/admin/ads/shares/{id}/revoke",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@151",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/ads.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:821a63ba61ec1322cc2c0a5296d3a5d99cdf8e80b34ea03dc2ea15077dada805",
      "sha256:7d35c853abcea236fe943a9bdd23e11faad7ced7e4a6f7be4b8ceef391d65c43",
    ],
    id: "http.api-admin-ads.put.api-admin-ads-placements-key",
    implicitHead: false,
    inputType:
      "PUT /api/admin/ads/placements/{key}; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:821a63ba61ec1322cc2c0a5296d3a5d99cdf8e80b34ea03dc2ea15077dada805 -> sha256:7d35c853abcea236fe943a9bdd23e11faad7ced7e4a6f7be4b8ceef391d65c43",
    methods: ["PUT"],
    order: 811.0015,
    outputType:
      "status, headers, and body emitted by the registered api-admin-ads handler chain at server/controllers/api/admin/ads.ts:172",
    path: "/api/admin/ads/placements/{key}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/ads.ts:<module>@172",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-ads",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/leaderboards.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:c9fa81a31ec37e852a12a083c20fb32fbc7777c02b14a272a2567e7a7c9ec4fd",
    ],
    id: "http.api-admin-leaderboards.get.api-admin-leaderboards-metrics",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/leaderboards/metrics; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:c9fa81a31ec37e852a12a083c20fb32fbc7777c02b14a272a2567e7a7c9ec4fd",
    methods: ["GET", "HEAD"],
    order: 812.0037,
    outputType:
      "status, headers, and body emitted by the registered api-admin-leaderboards handler chain at server/controllers/api/admin/leaderboards.ts:16",
    path: "/api/admin/leaderboards/metrics",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/leaderboards.ts:<module>@16",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/leaderboards.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:dc3b2ef54720cfe956013c7f473dbfbe1343cb73d363bbcd416f937c0049f284",
    ],
    id: "http.api-admin-leaderboards.get.api-admin-leaderboards-subjects-subject",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/leaderboards/subjects/{subject}; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:dc3b2ef54720cfe956013c7f473dbfbe1343cb73d363bbcd416f937c0049f284",
    methods: ["GET", "HEAD"],
    order: 812.0038,
    outputType:
      "status, headers, and body emitted by the registered api-admin-leaderboards handler chain at server/controllers/api/admin/leaderboards.ts:22",
    path: "/api/admin/leaderboards/subjects/{subject}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/leaderboards.ts:<module>@22",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:29b2b5117e9b04507bec73708b6d77ee063ddc7b1f27edd0059fa97c56ffc07b",
      "sha256:e52ae618938925ed6307a6dba381db3da149e52bd0d49d2e6eed51b12d0e204c",
    ],
    id: "http.api-admin-leaderboards.delete.api-admin-leaderboards-checkins-id",
    implicitHead: false,
    inputType:
      "DELETE /api/admin/leaderboards/checkins/{id}; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:29b2b5117e9b04507bec73708b6d77ee063ddc7b1f27edd0059fa97c56ffc07b -> sha256:e52ae618938925ed6307a6dba381db3da149e52bd0d49d2e6eed51b12d0e204c",
    methods: ["DELETE"],
    order: 812.0039,
    outputType:
      "status, headers, and body emitted by the registered api-admin-leaderboards handler chain at server/controllers/api/admin/leaderboards.ts:43",
    path: "/api/admin/leaderboards/checkins/{id}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/leaderboards.ts:<module>@43",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:536e8a9e31e5efbccf459932f42c9a22e95eb09ea74e0c9d5ab940e1e81639bc",
      "sha256:77998142ea27c7bc7fc624c538dd2c8e7e5b6b8b1df48d1bd4c37bb26b36e345",
    ],
    id: "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-hide",
    implicitHead: false,
    inputType:
      "POST /api/admin/leaderboards/subjects/{subject}/hide; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:536e8a9e31e5efbccf459932f42c9a22e95eb09ea74e0c9d5ab940e1e81639bc -> sha256:77998142ea27c7bc7fc624c538dd2c8e7e5b6b8b1df48d1bd4c37bb26b36e345",
    methods: ["POST"],
    order: 812.004,
    outputType:
      "status, headers, and body emitted by the registered api-admin-leaderboards handler chain at server/controllers/api/admin/leaderboards.ts:56",
    path: "/api/admin/leaderboards/subjects/{subject}/hide",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/leaderboards.ts:<module>@56",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:cc311508715cb6ae0eeb3b1968878c7dec61053d6c06410ff316636f388eb39c",
      "sha256:77998142ea27c7bc7fc624c538dd2c8e7e5b6b8b1df48d1bd4c37bb26b36e345",
    ],
    id: "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-opt-out",
    implicitHead: false,
    inputType:
      "POST /api/admin/leaderboards/subjects/{subject}/opt-out; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:cc311508715cb6ae0eeb3b1968878c7dec61053d6c06410ff316636f388eb39c -> sha256:77998142ea27c7bc7fc624c538dd2c8e7e5b6b8b1df48d1bd4c37bb26b36e345",
    methods: ["POST"],
    order: 812.0041,
    outputType:
      "status, headers, and body emitted by the registered api-admin-leaderboards handler chain at server/controllers/api/admin/leaderboards.ts:74",
    path: "/api/admin/leaderboards/subjects/{subject}/opt-out",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/leaderboards.ts:<module>@74",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:7f59fb749963568a676d6d2906a092e12e6ed615921f9e9331edbd3dc393a81a",
      "sha256:0534ad7afd59de0fc0a9c33311047c023cf806696d16744fc9c033c4e98fcf93",
    ],
    id: "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-reset",
    implicitHead: false,
    inputType:
      "POST /api/admin/leaderboards/subjects/{subject}/reset; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:7f59fb749963568a676d6d2906a092e12e6ed615921f9e9331edbd3dc393a81a -> sha256:0534ad7afd59de0fc0a9c33311047c023cf806696d16744fc9c033c4e98fcf93",
    methods: ["POST"],
    order: 812.0042,
    outputType:
      "status, headers, and body emitted by the registered api-admin-leaderboards handler chain at server/controllers/api/admin/leaderboards.ts:92",
    path: "/api/admin/leaderboards/subjects/{subject}/reset",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/leaderboards.ts:<module>@92",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/leaderboards.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.leaderboard-automatic-commit",
    ],
    environment: "all",
    handlerChain: [
      "sha256:0ff6feed956196cbe80e955c74d874dab966d982bca5c6618f18153058d410ae",
      "sha256:64b5eafd7daaea4ac42d7c89901e323d1c05589e0996ed84b7b3e5e91e4ddbe5",
    ],
    id: "http.api-admin-leaderboards.post.api-admin-leaderboards-rebuild",
    implicitHead: false,
    inputType:
      "POST /api/admin/leaderboards/rebuild; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:0ff6feed956196cbe80e955c74d874dab966d982bca5c6618f18153058d410ae -> sha256:64b5eafd7daaea4ac42d7c89901e323d1c05589e0996ed84b7b3e5e91e4ddbe5",
    methods: ["POST"],
    order: 812.0043,
    outputType:
      "status, headers, and body emitted by the registered api-admin-leaderboards handler chain at server/controllers/api/admin/leaderboards.ts:108",
    path: "/api/admin/leaderboards/rebuild",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/leaderboards.ts:<module>@108",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-leaderboards",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/openaiCameras.ts"],
    effectIds: ["effect.cache.runtime-memory"],
    environment: "all",
    handlerChain: [
      "sha256:48d5a1082ef07f3df5f90ec197b00207b91caaea7684c2b50d135755b721b202",
    ],
    id: "http.api-admin-openai-cameras.get.api-admin-openai-cameras",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/openai-cameras; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:48d5a1082ef07f3df5f90ec197b00207b91caaea7684c2b50d135755b721b202",
    methods: ["GET", "HEAD"],
    order: 813.0053,
    outputType:
      "status, headers, and body emitted by the registered api-admin-openai-cameras handler chain at server/controllers/api/admin/openaiCameras.ts:6",
    path: "/api/admin/openai-cameras",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/openaiCameras.ts:<module>@6",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-openai-cameras",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/content.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:c0f2455a52502b41d93bf4ea362428b744a7ac1048df13b4815c59cb75ffc90b",
    ],
    id: "http.api-admin-content.get.api-admin-content",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/content; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:c0f2455a52502b41d93bf4ea362428b744a7ac1048df13b4815c59cb75ffc90b",
    methods: ["GET", "HEAD"],
    order: 814.0024,
    outputType:
      "status, headers, and body emitted by the registered api-admin-content handler chain at server/controllers/api/admin/content.ts:19",
    path: "/api/admin/content",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/content.ts:<module>@19",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-content",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/content.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:bebd79f48bd44814ee53e8763698efb8e993bb6e3bcba661b9ac2582d033bb84",
      "sha256:06f01b869c28ac08ed7e485386c65663580b8185388bfff6ab4d29cf92c8fab4",
    ],
    id: "http.api-admin-content.post.api-admin-content-announcements",
    implicitHead: false,
    inputType:
      "POST /api/admin/content/announcements; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:bebd79f48bd44814ee53e8763698efb8e993bb6e3bcba661b9ac2582d033bb84 -> sha256:06f01b869c28ac08ed7e485386c65663580b8185388bfff6ab4d29cf92c8fab4",
    methods: ["POST"],
    order: 814.0025,
    outputType:
      "status, headers, and body emitted by the registered api-admin-content handler chain at server/controllers/api/admin/content.ts:23",
    path: "/api/admin/content/announcements",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/content.ts:<module>@23",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-content",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/content.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:b579131a93a2df9561ce82d854aebdea5af0875b095b431c4cac7d03a05b3e44",
      "sha256:32099deb2c94c89dca352931d5624d7ce1872df28dad2ade2161e37ae7fd6f81",
    ],
    id: "http.api-admin-content.put.api-admin-content-announcements-id",
    implicitHead: false,
    inputType:
      "PUT /api/admin/content/announcements/{id}; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:b579131a93a2df9561ce82d854aebdea5af0875b095b431c4cac7d03a05b3e44 -> sha256:32099deb2c94c89dca352931d5624d7ce1872df28dad2ade2161e37ae7fd6f81",
    methods: ["PUT"],
    order: 814.0026,
    outputType:
      "status, headers, and body emitted by the registered api-admin-content handler chain at server/controllers/api/admin/content.ts:42",
    path: "/api/admin/content/announcements/{id}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/content.ts:<module>@42",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-content",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/content.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:e8d34259756554aaa9e43bb62f4f19b15f0b0bf2954d84064c879546a001a6e5",
      "sha256:790b97b8943543ea164962c6f18a9317784362db9dad0aeaa11755577a259dd9",
    ],
    id: "http.api-admin-content.put.api-admin-content-maintenance",
    implicitHead: false,
    inputType:
      "PUT /api/admin/content/maintenance; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:e8d34259756554aaa9e43bb62f4f19b15f0b0bf2954d84064c879546a001a6e5 -> sha256:790b97b8943543ea164962c6f18a9317784362db9dad0aeaa11755577a259dd9",
    methods: ["PUT"],
    order: 814.0027,
    outputType:
      "status, headers, and body emitted by the registered api-admin-content handler chain at server/controllers/api/admin/content.ts:63",
    path: "/api/admin/content/maintenance",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/content.ts:<module>@63",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-content",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/content.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:ff55722e1151a6f35ff237840d476b0c96111aa2842e9408bb9b70ef0d2a8f05",
      "sha256:52cfa47394cfef0b3d4c38a5244ce8f23aa29d365aef0f9357f31b4109fb0ba6",
    ],
    id: "http.api-admin-content.put.api-admin-content-settings",
    implicitHead: false,
    inputType:
      "PUT /api/admin/content/settings; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:ff55722e1151a6f35ff237840d476b0c96111aa2842e9408bb9b70ef0d2a8f05 -> sha256:52cfa47394cfef0b3d4c38a5244ce8f23aa29d365aef0f9357f31b4109fb0ba6",
    methods: ["PUT"],
    order: 814.0028,
    outputType:
      "status, headers, and body emitted by the registered api-admin-content handler chain at server/controllers/api/admin/content.ts:82",
    path: "/api/admin/content/settings",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/content.ts:<module>@82",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-content",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/content.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:90636bdc2c425163a037cb38c5a89975746b11294315df53c80caec566eebabc",
      "sha256:4fe59b5f6aab822f8b9a47fb3fdb4b9ba7661960aab6e38b69d89d5293f6fb9e",
    ],
    id: "http.api-admin-content.put.api-admin-content-crawler-policy",
    implicitHead: false,
    inputType:
      "PUT /api/admin/content/crawler-policy; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:90636bdc2c425163a037cb38c5a89975746b11294315df53c80caec566eebabc -> sha256:4fe59b5f6aab822f8b9a47fb3fdb4b9ba7661960aab6e38b69d89d5293f6fb9e",
    methods: ["PUT"],
    order: 814.0029,
    outputType:
      "status, headers, and body emitted by the registered api-admin-content handler chain at server/controllers/api/admin/content.ts:101",
    path: "/api/admin/content/crawler-policy",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/content.ts:<module>@101",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-content",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/content.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:217f07f4977c9122e96968d0c3b07c1a2dbb83a54e689aedee8b4293018dcff9",
      "sha256:1af6c82b61aa42385279a35cfbaa1dfff7070f802970bdf7c087e41d2b2624d9",
    ],
    id: "http.api-admin-content.put.api-admin-content-leaderboard-discovery",
    implicitHead: false,
    inputType:
      "PUT /api/admin/content/leaderboard-discovery; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:217f07f4977c9122e96968d0c3b07c1a2dbb83a54e689aedee8b4293018dcff9 -> sha256:1af6c82b61aa42385279a35cfbaa1dfff7070f802970bdf7c087e41d2b2624d9",
    methods: ["PUT"],
    order: 814.003,
    outputType:
      "status, headers, and body emitted by the registered api-admin-content handler chain at server/controllers/api/admin/content.ts:120",
    path: "/api/admin/content/leaderboard-discovery",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/content.ts:<module>@120",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-content",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:3f726909637d0a56e7365baa5fbd2fe5d30eecdb5c7c8317ea65fc4cac5a5323",
    ],
    id: "http.api-admin-notifications.get.api-admin-notifications",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/notifications; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:3f726909637d0a56e7365baa5fbd2fe5d30eecdb5c7c8317ea65fc4cac5a5323",
    methods: ["GET", "HEAD"],
    order: 815.0044,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:7",
    path: "/api/admin/notifications",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@7",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:df6b919cb9d5ea9a602875ce919b11ca46d2e0368d8455ac656ef09eb0a45dad",
      "sha256:4495f6ccb462845d615c046a13b43e9f9e0426e018117481f799d2eec67274e6",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-pause",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/pause; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:df6b919cb9d5ea9a602875ce919b11ca46d2e0368d8455ac656ef09eb0a45dad -> sha256:4495f6ccb462845d615c046a13b43e9f9e0426e018117481f799d2eec67274e6",
    methods: ["POST"],
    order: 815.0045,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:20",
    path: "/api/admin/notifications/pause",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@20",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:b1cef1927373909193fe52a06780e8b5c5b4d97b90624a6c4d54566917b3bf2f",
      "sha256:ee206e865060b4bcb2edb804542c90ba4915bd9727f8e92000145a9feef00bd5",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-resume",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/resume; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:b1cef1927373909193fe52a06780e8b5c5b4d97b90624a6c4d54566917b3bf2f -> sha256:ee206e865060b4bcb2edb804542c90ba4915bd9727f8e92000145a9feef00bd5",
    methods: ["POST"],
    order: 815.0046,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:33",
    path: "/api/admin/notifications/resume",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@33",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:9f2c28ef73744bb1e79d0aad24ad760e2b97e98120d08ecd485d556e5c5c207f",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-broadcast-preview",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/broadcast/preview; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:9f2c28ef73744bb1e79d0aad24ad760e2b97e98120d08ecd485d556e5c5c207f",
    methods: ["POST"],
    order: 815.0047,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:104",
    path: "/api/admin/notifications/broadcast/preview",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@104",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.provider.fcm-send"],
    environment: "all",
    handlerChain: [
      "sha256:be1d244a31235d6686e9816220d5231c49b4335287c4cb3ddc6657a8bf7b756a",
      "sha256:3ce80fc15e956f67f07fc66799565c7a0c07263ba7ce4b09c0b8c5f6cfa02e8e",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-broadcast-send",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/broadcast/send; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:be1d244a31235d6686e9816220d5231c49b4335287c4cb3ddc6657a8bf7b756a -> sha256:3ce80fc15e956f67f07fc66799565c7a0c07263ba7ce4b09c0b8c5f6cfa02e8e",
    methods: ["POST"],
    order: 815.0048,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:107",
    path: "/api/admin/notifications/broadcast/send",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@107",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:fedb4ed2126c9e2a11faad9c7e105a943782ae674dffce93934c77eb8526d77e",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-preview",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/targeted/{subject}/preview; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:fedb4ed2126c9e2a11faad9c7e105a943782ae674dffce93934c77eb8526d77e",
    methods: ["POST"],
    order: 815.0049,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:116",
    path: "/api/admin/notifications/targeted/{subject}/preview",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@116",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.provider.fcm-send"],
    environment: "all",
    handlerChain: [
      "sha256:5f20139ecc7ad7b2b6876b4816b16ce3adda9cd24c41baa0c584504618a5892b",
      "sha256:ed620c452060c99efdcfd9f925dffc56aa1e00fe1a9be6628b50cdd34d7081c7",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-send",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/targeted/{subject}/send; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:5f20139ecc7ad7b2b6876b4816b16ce3adda9cd24c41baa0c584504618a5892b -> sha256:ed620c452060c99efdcfd9f925dffc56aa1e00fe1a9be6628b50cdd34d7081c7",
    methods: ["POST"],
    order: 815.005,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:121",
    path: "/api/admin/notifications/targeted/{subject}/send",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@121",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:18c3f776a930cd77bd084d7201355b75efd40bf2ee4725aad5237193051117a7",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-test-preview",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/test/preview; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:18c3f776a930cd77bd084d7201355b75efd40bf2ee4725aad5237193051117a7",
    methods: ["POST"],
    order: 815.0051,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:134",
    path: "/api/admin/notifications/test/preview",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@134",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.provider.fcm-send"],
    environment: "all",
    handlerChain: [
      "sha256:a60b58761f60eefcb075a58ffc4c945222856985ac1e08bd7327e7930be0b99c",
      "sha256:8779a7e0624ddb86a94445fef0be43470daa63c93f109d4e6470c6937c960fa4",
    ],
    id: "http.api-admin-notifications.post.api-admin-notifications-test-send",
    implicitHead: false,
    inputType:
      "POST /api/admin/notifications/test/send; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:a60b58761f60eefcb075a58ffc4c945222856985ac1e08bd7327e7930be0b99c -> sha256:8779a7e0624ddb86a94445fef0be43470daa63c93f109d4e6470c6937c960fa4",
    methods: ["POST"],
    order: 815.0052,
    outputType:
      "status, headers, and body emitted by the registered api-admin-notifications handler chain at server/controllers/api/admin/notifications.ts:137",
    path: "/api/admin/notifications/test/send",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/notifications.ts:<module>@137",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/operations.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:a29b16c81d116dd8f444685fd399bb2412283644b40a2c5997d9cc35d0dd7840",
    ],
    id: "http.api-admin-operations.get.api-admin-operations",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/operations; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:a29b16c81d116dd8f444685fd399bb2412283644b40a2c5997d9cc35d0dd7840",
    methods: ["GET", "HEAD"],
    order: 816.0054,
    outputType:
      "status, headers, and body emitted by the registered api-admin-operations handler chain at server/controllers/api/admin/operations.ts:10",
    path: "/api/admin/operations",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/operations.ts:<module>@10",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-operations",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/operations.ts"],
    effectIds: [
      "effect.db.admin-operation-lease",
      "effect.db.application-read",
    ],
    environment: "all",
    handlerChain: [
      "sha256:e3fffe76fbe5950874c050584f475d68c2b9e9a7baa91edfa94a99c309478691",
      "sha256:56139a5ed316612b319276adc8ad24544236bfd3514503bf4793b11d32b410c7",
    ],
    id: "http.api-admin-operations.post.api-admin-operations-operation-run",
    implicitHead: false,
    inputType:
      "POST /api/admin/operations/{operation}/run; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:e3fffe76fbe5950874c050584f475d68c2b9e9a7baa91edfa94a99c309478691 -> sha256:56139a5ed316612b319276adc8ad24544236bfd3514503bf4793b11d32b410c7",
    methods: ["POST"],
    order: 816.0055,
    outputType:
      "status, headers, and body emitted by the registered api-admin-operations handler chain at server/controllers/api/admin/operations.ts:26",
    path: "/api/admin/operations/{operation}/run",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/operations.ts:<module>@26",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-operations",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/tickets.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:153f9500405c46079d7452ad2e4c81629982fda61ab1d140c2c2516420a0c921",
    ],
    id: "http.api-admin-tickets.get.api-admin-tickets",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/tickets; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:153f9500405c46079d7452ad2e4c81629982fda61ab1d140c2c2516420a0c921",
    methods: ["GET", "HEAD"],
    order: 817.0058,
    outputType:
      "status, headers, and body emitted by the registered api-admin-tickets handler chain at server/controllers/api/admin/tickets.ts:8",
    path: "/api/admin/tickets",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/tickets.ts:<module>@8",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-tickets",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/tickets.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:1a4e6cf4c42d155fcbe862fbf8218f07d6c621024095f706a9e4dd8af86d5568",
      "sha256:de6a89b3d2a95a91bf169c08d911e760578f6e41d8e76008927b1957b88f0bca",
    ],
    id: "http.api-admin-tickets.put.api-admin-tickets-settings",
    implicitHead: false,
    inputType:
      "PUT /api/admin/tickets/settings; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:1a4e6cf4c42d155fcbe862fbf8218f07d6c621024095f706a9e4dd8af86d5568 -> sha256:de6a89b3d2a95a91bf169c08d911e760578f6e41d8e76008927b1957b88f0bca",
    methods: ["PUT"],
    order: 817.0059,
    outputType:
      "status, headers, and body emitted by the registered api-admin-tickets handler chain at server/controllers/api/admin/tickets.ts:14",
    path: "/api/admin/tickets/settings",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/tickets.ts:<module>@14",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-tickets",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/terminalLocations.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:afc66bd81a34427ee52fd823fc391579d7e561ff6422514a58deef335392ddc2",
    ],
    id: "http.api-admin-terminal-locations.get.api-admin-terminal-locations",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/terminal-locations; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:afc66bd81a34427ee52fd823fc391579d7e561ff6422514a58deef335392ddc2",
    methods: ["GET", "HEAD"],
    order: 818.0056,
    outputType:
      "status, headers, and body emitted by the registered api-admin-terminal-locations handler chain at server/controllers/api/admin/terminalLocations.ts:13",
    path: "/api/admin/terminal-locations",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/terminalLocations.ts:<module>@13",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-terminal-locations",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/terminalLocations.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:6dd98c88bca3583e3c07719d13e7eaf3862b7a12057321a1d8e65e2a1584688b",
      "sha256:535f57938719add1f0af8ff3048f72dbf3beb299897174a7f8cd2f7d91bea2ef",
    ],
    id: "http.api-admin-terminal-locations.put.api-admin-terminal-locations-terminalid",
    implicitHead: false,
    inputType:
      "PUT /api/admin/terminal-locations/{terminalId}; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:6dd98c88bca3583e3c07719d13e7eaf3862b7a12057321a1d8e65e2a1584688b -> sha256:535f57938719add1f0af8ff3048f72dbf3beb299897174a7f8cd2f7d91bea2ef",
    methods: ["PUT"],
    order: 818.0057,
    outputType:
      "status, headers, and body emitted by the registered api-admin-terminal-locations handler chain at server/controllers/api/admin/terminalLocations.ts:22",
    path: "/api/admin/terminal-locations/{terminalId}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source: "server/controllers/api/admin/terminalLocations.ts:<module>@22",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-terminal-locations",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/features.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:dc2fd40073155ebbca97d7fad607109ea5a2fb723a7e500598dbc47266d65fd5",
    ],
    id: "http.api-admin-features.get.api-admin-features-leaderboards",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/features/leaderboards; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:dc2fd40073155ebbca97d7fad607109ea5a2fb723a7e500598dbc47266d65fd5",
    methods: ["GET", "HEAD"],
    order: 819.0031,
    outputType:
      "status, headers, and body emitted by the registered api-admin-features handler chain at server/controllers/api/admin/features.ts:25",
    path: "/api/admin/features/leaderboards",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/features.ts:registerFeatureFlagRoutes@25",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-features",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/features.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:dc2fd40073155ebbca97d7fad607109ea5a2fb723a7e500598dbc47266d65fd5",
    ],
    id: "http.api-admin-features.get.api-admin-features-automaticleaderboardcheckins",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/features/automaticLeaderboardCheckins; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:dc2fd40073155ebbca97d7fad607109ea5a2fb723a7e500598dbc47266d65fd5",
    methods: ["GET", "HEAD"],
    order: 819.0032,
    outputType:
      "status, headers, and body emitted by the registered api-admin-features handler chain at server/controllers/api/admin/features.ts:25",
    path: "/api/admin/features/automaticLeaderboardCheckins",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/features.ts:registerFeatureFlagRoutes@25",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-features",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/features.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:d4a6b4c4f6e6dc1977a68573b3ad2f76628a7858264568cc19a1f4c352818863",
    ],
    id: "http.api-admin-features.put.api-admin-features-leaderboards",
    implicitHead: false,
    inputType:
      "PUT /api/admin/features/leaderboards; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:d4a6b4c4f6e6dc1977a68573b3ad2f76628a7858264568cc19a1f4c352818863",
    methods: ["PUT"],
    order: 819.0033,
    outputType:
      "status, headers, and body emitted by the registered api-admin-features handler chain at server/controllers/api/admin/features.ts:34",
    path: "/api/admin/features/leaderboards",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/features.ts:registerFeatureFlagRoutes@34",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-features",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/features.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:d4a6b4c4f6e6dc1977a68573b3ad2f76628a7858264568cc19a1f4c352818863",
    ],
    id: "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins",
    implicitHead: false,
    inputType:
      "PUT /api/admin/features/automaticLeaderboardCheckins; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:d4a6b4c4f6e6dc1977a68573b3ad2f76628a7858264568cc19a1f4c352818863",
    methods: ["PUT"],
    order: 819.0034,
    outputType:
      "status, headers, and body emitted by the registered api-admin-features handler chain at server/controllers/api/admin/features.ts:34",
    path: "/api/admin/features/automaticLeaderboardCheckins",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/features.ts:registerFeatureFlagRoutes@34",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-features",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/features.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:44e971fdb8fda1abc72052b805b32030645761f575983757ad881a3b10e9d7e2",
      "sha256:ef9c5fbc2c5ed06113c433141e75f92e3c0f7f5a4865459f04a5230f1f606d63",
    ],
    id: "http.api-admin-features.put.api-admin-features-leaderboards-kill-switch",
    implicitHead: false,
    inputType:
      "PUT /api/admin/features/leaderboards/kill-switch; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:44e971fdb8fda1abc72052b805b32030645761f575983757ad881a3b10e9d7e2 -> sha256:ef9c5fbc2c5ed06113c433141e75f92e3c0f7f5a4865459f04a5230f1f606d63",
    methods: ["PUT"],
    order: 819.0035,
    outputType:
      "status, headers, and body emitted by the registered api-admin-features handler chain at server/controllers/api/admin/features.ts:58",
    path: "/api/admin/features/leaderboards/kill-switch",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/features.ts:registerFeatureFlagRoutes@58",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-features",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/features.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:44e971fdb8fda1abc72052b805b32030645761f575983757ad881a3b10e9d7e2",
      "sha256:ef9c5fbc2c5ed06113c433141e75f92e3c0f7f5a4865459f04a5230f1f606d63",
    ],
    id: "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins-kill-switch",
    implicitHead: false,
    inputType:
      "PUT /api/admin/features/automaticLeaderboardCheckins/kill-switch; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:44e971fdb8fda1abc72052b805b32030645761f575983757ad881a3b10e9d7e2 -> sha256:ef9c5fbc2c5ed06113c433141e75f92e3c0f7f5a4865459f04a5230f1f606d63",
    methods: ["PUT"],
    order: 819.0036,
    outputType:
      "status, headers, and body emitted by the registered api-admin-features handler chain at server/controllers/api/admin/features.ts:58",
    path: "/api/admin/features/automaticLeaderboardCheckins/kill-switch",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/features.ts:registerFeatureFlagRoutes@58",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-features",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/cameraDetectionAi.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.provider.detector-compute",
    ],
    environment: "development",
    handlerChain: [
      "sha256:382f07f74b69960a19eaab5a65da7e1634e3050bb2392623d80159c559beb0b5",
    ],
    id: "http.api-admin-camera-ai.post.api-admin-camera-detection-crop-preview",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/crop-preview; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:382f07f74b69960a19eaab5a65da7e1634e3050bb2392623d80159c559beb0b5",
    methods: ["POST"],
    order: 821.0016,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:107",
    path: "/api/admin/camera-detection/crop-preview",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@107",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: [
      "server/controllers/api/admin/cameraDetectionAi.ts",
      "server/lib/openaiCameraDiagnosticStore.ts#process.kill(current.pid, 0)",
    ],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.process.diagnostic-owner-probe",
    ],
    environment: "development",
    handlerChain: [
      "sha256:700e053cfbab611604ef5917939f71f6379350a3132d8db40fc5873855770514",
    ],
    id: "http.api-admin-camera-ai.get.api-admin-camera-detection-ai",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/ai; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:700e053cfbab611604ef5917939f71f6379350a3132d8db40fc5873855770514",
    methods: ["GET", "HEAD"],
    order: 821.0017,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:135",
    path: "/api/admin/camera-detection/ai",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@135",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: [
      "server/controllers/api/admin/cameraDetectionAi.ts",
      "server/lib/openaiCameraDiagnosticStore.ts#process.kill(current.pid, 0)",
    ],
    effectIds: [
      "effect.db.openai-camera-slot-commit",
      "effect.fs.camera-diagnostics",
      "effect.process.diagnostic-owner-probe",
      "effect.provider.openai-response",
    ],
    environment: "development",
    handlerChain: [
      "sha256:1a8957c3c23d57f34d804abf74222f00d11fe37c0d5de0eac2c86267c47bb19d",
    ],
    id: "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-runs",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/ai/runs; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:1a8957c3c23d57f34d804abf74222f00d11fe37c0d5de0eac2c86267c47bb19d",
    methods: ["POST"],
    order: 821.0018,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:165",
    path: "/api/admin/camera-detection/ai/runs",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@165",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: [
      "server/controllers/api/admin/cameraDetectionAi.ts",
      "server/lib/openaiCameraDiagnosticStore.ts#process.kill(current.pid, 0)",
      "server/lib/openaiCameraTrialPreparedDisplay.ts#prepare-review",
    ],
    effectIds: [
      "effect.cache.runtime-memory",
      "effect.fs.camera-diagnostics",
      "effect.process.diagnostic-owner-probe",
      "effect.provider.detector-compute",
    ],
    environment: "development",
    handlerChain: [
      "sha256:42b1aa9183cc689c82924da28c14da9d43bc4e0d30f680d819e0a2da6f372548",
    ],
    id: "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-runs-runid",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/ai/runs/{runId}; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:42b1aa9183cc689c82924da28c14da9d43bc4e0d30f680d819e0a2da6f372548",
    methods: ["GET", "HEAD"],
    order: 821.0019,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:179",
    path: "/api/admin/camera-detection/ai/runs/{runId}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@179",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: [
      "server/controllers/api/admin/cameraDetectionAi.ts",
      "server/lib/openaiCameraDiagnosticStore.ts#process.kill(current.pid, 0)",
    ],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.process.diagnostic-owner-probe",
    ],
    environment: "development",
    handlerChain: [
      "sha256:3bdd19e8b5c41d9d9c2e84bdfffb44039c6257d1f0eed0c60f8de43db0f3d6c2",
    ],
    id: "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-runs-runid-artifacts-artifactid",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/ai/runs/{runId}/artifacts/{artifactId}; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:3bdd19e8b5c41d9d9c2e84bdfffb44039c6257d1f0eed0c60f8de43db0f3d6c2",
    methods: ["GET", "HEAD"],
    order: 821.002,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:191",
    path: "/api/admin/camera-detection/ai/runs/{runId}/artifacts/{artifactId}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@191",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: [
      "server/controllers/api/admin/cameraDetectionAi.ts",
      "server/lib/openaiCameraDiagnosticStore.ts#process.kill(current.pid, 0)",
    ],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.process.diagnostic-owner-probe",
    ],
    environment: "development",
    handlerChain: [
      "sha256:666ca532c1b5d6de1f9e0bfdf99b5babd96778ef11d3f3adb33802a1130e9735",
      "sha256:cd19b961a10f7df38d69b8c85c0d5bc4c95e8b079e26824be2f950df1cc69caf",
    ],
    id: "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-reset",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/ai/reset; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:666ca532c1b5d6de1f9e0bfdf99b5babd96778ef11d3f3adb33802a1130e9735 -> sha256:cd19b961a10f7df38d69b8c85c0d5bc4c95e8b079e26824be2f950df1cc69caf",
    methods: ["POST"],
    order: 821.0021,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:212",
    path: "/api/admin/camera-detection/ai/reset",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@212",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/admin/cameraDetectionAi.ts"],
    effectIds: ["effect.fs.camera-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:a5656cae7b8fff706871e590a8d1cbe702a722a3333536ab2a2ce7128712d0bf",
    ],
    id: "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-trial-reviews",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/ai/trial-reviews; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:a5656cae7b8fff706871e590a8d1cbe702a722a3333536ab2a2ce7128712d0bf",
    methods: ["GET", "HEAD"],
    order: 821.0022,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:230",
    path: "/api/admin/camera-detection/ai/trial-reviews",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@230",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/admin/cameraDetectionAi.ts"],
    effectIds: ["effect.fs.camera-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:88f811f3a8b97f2d305ca28a3914d891d2e01defb335aea689df6a8c4509a387",
    ],
    id: "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-trial-reviews",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/ai/trial-reviews; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:88f811f3a8b97f2d305ca28a3914d891d2e01defb335aea689df6a8c4509a387",
    methods: ["POST"],
    order: 821.0023,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-ai handler chain at server/controllers/api/admin/cameraDetectionAi.ts:237",
    path: "/api/admin/camera-detection/ai/trial-reviews",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/admin/cameraDetectionAi.ts:createCameraDetectionAiRouter@237",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-ai",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:e4482f2abf824302d45ccbe584e0ccc7872df73efefb2c1c80e42c80f3f23912",
    ],
    id: "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-detection-areas-json",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/camera-detection-areas.json; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:e4482f2abf824302d45ccbe584e0ccc7872df73efefb2c1c80e42c80f3f23912",
    methods: ["GET", "HEAD"],
    order: 822.0073,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:250",
    path: "/api/admin/camera-detection/camera-detection-areas.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@250",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:e04565ceaabaaaeecea83133f2c05ac8f3dfdcdd6589f14638b27f783328302c",
    ],
    id: "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-display-overrides-json",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/camera-display-overrides.json; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:e04565ceaabaaaeecea83133f2c05ac8f3dfdcdd6589f14638b27f783328302c",
    methods: ["GET", "HEAD"],
    order: 822.0075,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:255",
    path: "/api/admin/camera-detection/camera-display-overrides.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@255",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:17c178621a6272ff0d072b2386f4b7d280f675dbe23bd86d6f443b7b2ed29c01",
    ],
    id: "http.api-admin-camera-debug.post.api-admin-camera-detection-save-annotations",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/save-annotations; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:17c178621a6272ff0d072b2386f4b7d280f675dbe23bd86d6f443b7b2ed29c01",
    methods: ["POST"],
    order: 822.0077,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:262",
    path: "/api/admin/camera-detection/save-annotations",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@262",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:d825095a8150c3c681178711a96aa2ba110b32046756f2f6a2bb86be6ac0a46d",
    ],
    id: "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-json",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/camera-benchmark.json; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:d825095a8150c3c681178711a96aa2ba110b32046756f2f6a2bb86be6ac0a46d",
    methods: ["GET", "HEAD"],
    order: 822.0079,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:280",
    path: "/api/admin/camera-detection/camera-benchmark.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@280",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:a01f4026bcd115d87a19b5620e14cc8c5596a1aa6478343ad35a18a3896ee034",
    ],
    id: "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-labels-json",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/camera-benchmark-labels.json; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:a01f4026bcd115d87a19b5620e14cc8c5596a1aa6478343ad35a18a3896ee034",
    methods: ["GET", "HEAD"],
    order: 822.0081,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:287",
    path: "/api/admin/camera-detection/camera-benchmark-labels.json",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@287",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.fs.dev-diagnostics",
      "effect.process.camera-recorder",
    ],
    environment: "development",
    handlerChain: [
      "sha256:5d5fd5fb41c5b0352b1dc70ffc32cdeab681bccadc775f4e4ec8a4295facd601",
    ],
    id: "http.api-admin-camera-debug.get.api-admin-camera-detection-capture-runs",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/capture-runs; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:5d5fd5fb41c5b0352b1dc70ffc32cdeab681bccadc775f4e4ec8a4295facd601",
    methods: ["GET", "HEAD"],
    order: 822.0083,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:294",
    path: "/api/admin/camera-detection/capture-runs",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@294",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.fs.dev-diagnostics",
      "effect.process.camera-recorder",
    ],
    environment: "development",
    handlerChain: [
      "sha256:e6531714fc8f40c0e488a627c644a8ad46b07a5afeca701faae7d9900de77086",
    ],
    id: "http.api-admin-camera-debug.post.api-admin-camera-detection-capture-runs",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/capture-runs; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:e6531714fc8f40c0e488a627c644a8ad46b07a5afeca701faae7d9900de77086",
    methods: ["POST"],
    order: 822.0085,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:299",
    path: "/api/admin/camera-detection/capture-runs",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@299",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.fs.dev-diagnostics",
      "effect.process.camera-recorder",
    ],
    environment: "development",
    handlerChain: [
      "sha256:ff79c39b510cf71ffa422743a74a64b272b3aa6df24d85f006230b02749b07a8",
    ],
    id: "http.api-admin-camera-debug.post.api-admin-camera-detection-capture-runs-sessionid-stop",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/capture-runs/{sessionId}/stop; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:ff79c39b510cf71ffa422743a74a64b272b3aa6df24d85f006230b02749b07a8",
    methods: ["POST"],
    order: 822.0087,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:318",
    path: "/api/admin/camera-detection/capture-runs/{sessionId}/stop",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@318",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.fs.dev-diagnostics",
      "effect.process.camera-recorder",
    ],
    environment: "development",
    handlerChain: [
      "sha256:bef66c751b6eca507c07c8f97d4343205898cf15bba979af82b140478ac50c87",
    ],
    id: "http.api-admin-camera-debug.post.api-admin-camera-detection-capture-runs-sessionid-import",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/capture-runs/{sessionId}/import; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:bef66c751b6eca507c07c8f97d4343205898cf15bba979af82b140478ac50c87",
    methods: ["POST"],
    order: 822.0089,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:330",
    path: "/api/admin/camera-detection/capture-runs/{sessionId}/import",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@330",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.fs.dev-diagnostics",
      "effect.process.camera-recorder",
    ],
    environment: "development",
    handlerChain: [
      "sha256:96d527f9b9cddda56ca877dfb345ea697b006b113ca8e5f3921a6f9e44b3f0c2",
    ],
    id: "http.api-admin-camera-debug.delete.api-admin-camera-detection-capture-runs-sessionid",
    implicitHead: false,
    inputType:
      "DELETE /api/admin/camera-detection/capture-runs/{sessionId}; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:96d527f9b9cddda56ca877dfb345ea697b006b113ca8e5f3921a6f9e44b3f0c2",
    methods: ["DELETE"],
    order: 822.0091,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:345",
    path: "/api/admin/camera-detection/capture-runs/{sessionId}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@345",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:e09064616619817d6865e70d27f3fddae454ca09cc3d21c4f062e10784513fce",
    ],
    id: "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-frame-filename",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/admin/camera-detection/camera-benchmark-frame/{filename}; auth=bearer-owner-admin; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:e09064616619817d6865e70d27f3fddae454ca09cc3d21c4f062e10784513fce",
    methods: ["GET", "HEAD"],
    order: 822.0093,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:357",
    path: "/api/admin/camera-detection/camera-benchmark-frame/{filename}",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@357",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.camera-diagnostics", "effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:b72c776e09b4a438975be071e64c4bed7c857d00b7fa6d7adf80eacbe558a966",
    ],
    id: "http.api-admin-camera-debug.post.api-admin-camera-detection-save-benchmark-labels",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/save-benchmark-labels; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:b72c776e09b4a438975be071e64c4bed7c857d00b7fa6d7adf80eacbe558a966",
    methods: ["POST"],
    order: 822.0095,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:374",
    path: "/api/admin/camera-detection/save-benchmark-labels",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@374",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-owner-admin",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: [
      "effect.fs.camera-diagnostics",
      "effect.fs.dev-diagnostics",
      "effect.provider.detector-compute",
    ],
    environment: "development",
    handlerChain: [
      "sha256:cf3958793f4d8be349f956ee443fc8779766e4af96c5d89c4a35467c45751a79",
    ],
    id: "http.api-admin-camera-debug.post.api-admin-camera-detection-detect-current-image",
    implicitHead: false,
    inputType:
      "POST /api/admin/camera-detection/detect-current-image; auth=bearer-owner-admin; parser=common application/json parser before registered handler validation; registered handler chain=sha256:cf3958793f4d8be349f956ee443fc8779766e4af96c5d89c4a35467c45751a79",
    methods: ["POST"],
    order: 822.0097,
    outputType:
      "status, headers, and body emitted by the registered api-admin-camera-debug handler chain at server/controllers/api/cameraDetectionDebugger.ts:398",
    path: "/api/admin/camera-detection/detect-current-image",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
      "owner-admin",
      "typed-confirmation-when-declared",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerRouter@398",
    status: "inventoried-current-node-behavior",
    surface: "api-admin-camera-debug",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/iosMigration.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:6e0fede13381c96902d6254a045874cd20058fe3d4d1f71b019cf1b41a572a09",
    ],
    id: "http.api-ios-migration.get.api-ios-migration-status",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/ios-migration/status; auth=bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:6e0fede13381c96902d6254a045874cd20058fe3d4d1f71b019cf1b41a572a09",
    methods: ["GET", "HEAD"],
    order: 830.0105,
    outputType:
      "status, headers, and body emitted by the registered api-ios-migration handler chain at server/controllers/api/iosMigration.ts:248",
    path: "/api/ios-migration/status",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source:
      "server/controllers/api/iosMigration.ts:createIosMigrationRouter@248",
    status: "inventoried-current-node-behavior",
    surface: "api-ios-migration",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/iosMigration.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.provider.auth0-management-mutation",
    ],
    environment: "all",
    handlerChain: [
      "sha256:6de7dc276d1ae458a8403d7015f1b570eaf2d2645900c5310c3b9f86f05bb73f",
      "sha256:7d234ee9ef16f5f4f2339854c9cc73817fd45f314e48b85d274559d81f822301",
    ],
    id: "http.api-ios-migration.post.api-ios-migration-verification-email",
    implicitHead: false,
    inputType:
      "POST /api/ios-migration/verification-email; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:6de7dc276d1ae458a8403d7015f1b570eaf2d2645900c5310c3b9f86f05bb73f -> sha256:7d234ee9ef16f5f4f2339854c9cc73817fd45f314e48b85d274559d81f822301",
    methods: ["POST"],
    order: 830.0106,
    outputType:
      "status, headers, and body emitted by the registered api-ios-migration handler chain at server/controllers/api/iosMigration.ts:249",
    path: "/api/ios-migration/verification-email",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source:
      "server/controllers/api/iosMigration.ts:createIosMigrationRouter@249",
    status: "inventoried-current-node-behavior",
    surface: "api-ios-migration",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/iosMigration.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.auth0-management-mutation",
      "effect.provider.auth0-userinfo-read",
    ],
    environment: "all",
    handlerChain: [
      "sha256:613bfc3fd5da985525ccac4fffef1ae45333f576a2b914e09183c63a4bf38eaa",
      "sha256:38953ff9ad112cd4b8e8c3d9e81040cedf46cb44de01012ceccfdbe74c4f9e27",
    ],
    id: "http.api-ios-migration.post.api-ios-migration-link",
    implicitHead: false,
    inputType:
      "POST /api/ios-migration/link; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:613bfc3fd5da985525ccac4fffef1ae45333f576a2b914e09183c63a4bf38eaa -> sha256:38953ff9ad112cd4b8e8c3d9e81040cedf46cb44de01012ceccfdbe74c4f9e27",
    methods: ["POST"],
    order: 830.0107,
    outputType:
      "status, headers, and body emitted by the registered api-ios-migration handler chain at server/controllers/api/iosMigration.ts:260",
    path: "/api/ios-migration/link",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source:
      "server/controllers/api/iosMigration.ts:createIosMigrationRouter@260",
    status: "inventoried-current-node-behavior",
    surface: "api-ios-migration",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: [
      "server/controllers/api/notifications.ts",
      "server/services/notifications/registration.ts#reserveRegistrationChallenge+sendNotificationRegistrationProof",
    ],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.fcm-send",
    ],
    environment: "all",
    handlerChain: [
      "sha256:99839a9f9ec880a5cb61a8a6980a4eec70352f47139cb4737d71b57d8ed99add",
    ],
    id: "http.api-notifications.post.api-notifications-registration-challenges",
    implicitHead: false,
    inputType:
      "POST /api/notifications/registration-challenges; auth=notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:99839a9f9ec880a5cb61a8a6980a4eec70352f47139cb4737d71b57d8ed99add",
    methods: ["POST"],
    order: 835.0131,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:101",
    path: "/api/notifications/registration-challenges",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@101",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: [
      "server/controllers/api/notifications.ts",
      'server/services/notifications/registration.ts#NotificationDeliveryIntent.update(+state: { [Op.in]: ["pending", "claimed"] }',
    ],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:50cedbc64e2f3f69db14428a610f4f2e87587e3ab96710ad4290f8a2fc40f485",
    ],
    id: "http.api-notifications.post.api-notifications-registration-challenges-confirm",
    implicitHead: false,
    inputType:
      "POST /api/notifications/registration-challenges/confirm; auth=notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:50cedbc64e2f3f69db14428a610f4f2e87587e3ab96710ad4290f8a2fc40f485",
    methods: ["POST"],
    order: 835.0132,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:116",
    path: "/api/notifications/registration-challenges/confirm",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@116",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/notifications.ts"],
    effectIds: ["effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:f0b33646f1d482eeabde97b02c6352c542826e74ed854c2df7446b16cf78ba32",
    ],
    id: "http.api-notifications.get.api-notifications-installation",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/notifications/installation; auth=notification-installation-capability; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:f0b33646f1d482eeabde97b02c6352c542826e74ed854c2df7446b16cf78ba32",
    methods: ["GET", "HEAD"],
    order: 835.0133,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:129",
    path: "/api/notifications/installation",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@129",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: ["server/controllers/api/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:79b8715b58b0d21f27e95a7b7e97ad4c489f5e3b967c807bca3580b56f386073",
    ],
    id: "http.api-notifications.put.api-notifications-installation",
    implicitHead: false,
    inputType:
      "PUT /api/notifications/installation; auth=notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:79b8715b58b0d21f27e95a7b7e97ad4c489f5e3b967c807bca3580b56f386073",
    methods: ["PUT"],
    order: 835.0134,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:137",
    path: "/api/notifications/installation",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@137",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: ["server/controllers/api/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:f16964f0fd7c8e40de4404dc3f496ea0115515a95c3043580617f36c3f105b97",
    ],
    id: "http.api-notifications.delete.api-notifications-installation",
    implicitHead: false,
    inputType:
      "DELETE /api/notifications/installation; auth=notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:f16964f0fd7c8e40de4404dc3f496ea0115515a95c3043580617f36c3f105b97",
    methods: ["DELETE"],
    order: 835.0135,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:150",
    path: "/api/notifications/installation",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@150",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer-and-notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: ["server/controllers/api/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:31caf546d3f7e1cbe88c53dac0c80f76d8026692534bca1fa463722e5535e9ec",
      "sha256:406b09f00142c85af7dd6f1bd36de357db348527c886d736e4cca0e4d86127d9",
    ],
    id: "http.api-notifications.put.api-notifications-account",
    implicitHead: false,
    inputType:
      "PUT /api/notifications/account; auth=bearer-and-notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:31caf546d3f7e1cbe88c53dac0c80f76d8026692534bca1fa463722e5535e9ec -> sha256:406b09f00142c85af7dd6f1bd36de357db348527c886d736e4cca0e4d86127d9",
    methods: ["PUT"],
    order: 835.0136,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:162",
    path: "/api/notifications/account",
    policy: [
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
      "bearer-auth",
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@162",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: ["server/controllers/api/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:2990f61d60cd4da702e48edc77d2acee90b9adc3c019616591c7f7242368301e",
    ],
    id: "http.api-notifications.delete.api-notifications-account",
    implicitHead: false,
    inputType:
      "DELETE /api/notifications/account; auth=notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:2990f61d60cd4da702e48edc77d2acee90b9adc3c019616591c7f7242368301e",
    methods: ["DELETE"],
    order: 835.0137,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:179",
    path: "/api/notifications/account",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@179",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: [
      "server/controllers/api/notifications.ts",
      "server/services/notifications/currentTrip.ts#Vessel.getByIndex+Schedule.getByIndex+preserveStagedArrival(installation, existing, transaction)",
      'server/services/notifications/expansion.ts#phase: "arrived"+materializeAutomaticTrip(phase, device, trip, transaction)',
    ],
    effectIds: [
      "effect.cache.runtime-memory",
      "effect.db.application-read",
      "effect.db.application-write",
    ],
    environment: "all",
    handlerChain: [
      "sha256:d3033f0e3d25344ec11b8575a1dfb1e63beee3b587aefe5ae6148141ca4b62b7",
    ],
    id: "http.api-notifications.put.api-notifications-current-trip",
    implicitHead: false,
    inputType:
      "PUT /api/notifications/current-trip; auth=notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:d3033f0e3d25344ec11b8575a1dfb1e63beee3b587aefe5ae6148141ca4b62b7",
    methods: ["PUT"],
    order: 835.0138,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:191",
    path: "/api/notifications/current-trip",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@191",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "notification-installation-capability",
    body: "strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape",
    effectEvidence: ["server/controllers/api/notifications.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:a2c899618443b4fb1f5c97aa943b1cae4e146556246e819faa85248340a80b66",
    ],
    id: "http.api-notifications.delete.api-notifications-current-trip",
    implicitHead: false,
    inputType:
      "DELETE /api/notifications/current-trip; auth=notification-installation-capability; parser=strict non-inflated application/json, 8,192 byte limit before common parser; closed request shape; registered handler chain=sha256:a2c899618443b4fb1f5c97aa943b1cae4e146556246e819faa85248340a80b66",
    methods: ["DELETE"],
    order: 835.0139,
    outputType:
      "status, headers, and body emitted by the registered api-notifications handler chain at server/controllers/api/notifications.ts:204",
    path: "/api/notifications/current-trip",
    policy: [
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
      "notification-installation-capability",
    ],
    source: "server/controllers/api/notifications.ts:<module>@204",
    status: "inventoried-current-node-behavior",
    surface: "api-notifications",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/user.ts"],
    effectIds: ["effect.db.application-read", "effect.db.application-write"],
    environment: "all",
    handlerChain: [
      "sha256:138492e436535017fb30103c7628f79d327ca84c59dc184c7472db64fff4d685",
    ],
    id: "http.api-user.post.api-user-tickets",
    implicitHead: false,
    inputType:
      "POST /api/user/tickets; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:138492e436535017fb30103c7628f79d327ca84c59dc184c7472db64fff4d685",
    methods: ["POST"],
    order: 840.016,
    outputType:
      "status, headers, and body emitted by the registered api-user handler chain at server/controllers/api/user.ts:310",
    path: "/api/user/tickets",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source: "server/controllers/api/user.ts:<module>@310",
    status: "inventoried-current-node-behavior",
    surface: "api-user",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: [
      "server/controllers/api/supporter.ts",
      "server/lib/supporter.ts#getOrCreateSupporterCustomer+loadRuntimeProjection",
    ],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.supporter-local-write",
    ],
    environment: "all",
    handlerChain: [
      "sha256:9f9c0d77bea0dc3ecc5387c834e1a9273e6d1220b3dbea136d11c98586f7c263",
    ],
    id: "http.api-supporter.get.api-supporter",
    implicitHead: true,
    inputType:
      "GET|HEAD /api/supporter; auth=bearer; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:9f9c0d77bea0dc3ecc5387c834e1a9273e6d1220b3dbea136d11c98586f7c263",
    methods: ["GET", "HEAD"],
    order: 850.0147,
    outputType:
      "status, headers, and body emitted by the registered api-supporter handler chain at server/controllers/api/supporter.ts:24",
    path: "/api/supporter",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source: "server/controllers/api/supporter.ts:<module>@24",
    status: "inventoried-current-node-behavior",
    surface: "api-supporter",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/supporter.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.supporter-commit",
      "effect.db.supporter-local-write",
      "effect.provider.revenuecat-read",
    ],
    environment: "all",
    handlerChain: [
      "sha256:6f1ce53012ce9d5517a112fc82986c94ea38d7d618a43526be1beebfe302cc50",
    ],
    id: "http.api-supporter.post.api-supporter-reconcile",
    implicitHead: false,
    inputType:
      "POST /api/supporter/reconcile; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:6f1ce53012ce9d5517a112fc82986c94ea38d7d618a43526be1beebfe302cc50",
    methods: ["POST"],
    order: 850.0148,
    outputType:
      "status, headers, and body emitted by the registered api-supporter handler chain at server/controllers/api/supporter.ts:44",
    path: "/api/supporter/reconcile",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source: "server/controllers/api/supporter.ts:<module>@44",
    status: "inventoried-current-node-behavior",
    surface: "api-supporter",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/supporter.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.supporter-local-write",
    ],
    environment: "all",
    handlerChain: [
      "sha256:4dab9ef9d05e79262d42123b1ae4872eb4e058779088c5ea53236402dd00e476",
    ],
    id: "http.api-supporter.put.api-supporter-preferences",
    implicitHead: false,
    inputType:
      "PUT /api/supporter/preferences; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:4dab9ef9d05e79262d42123b1ae4872eb4e058779088c5ea53236402dd00e476",
    methods: ["PUT"],
    order: 850.0149,
    outputType:
      "status, headers, and body emitted by the registered api-supporter handler chain at server/controllers/api/supporter.ts:72",
    path: "/api/supporter/preferences",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source: "server/controllers/api/supporter.ts:<module>@72",
    status: "inventoried-current-node-behavior",
    surface: "api-supporter",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "bearer",
    body: "common application/json parser before registered handler validation",
    effectEvidence: ["server/controllers/api/supporter.ts"],
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.supporter-local-write",
      "effect.provider.revenuecat-management-mutation",
    ],
    environment: "all",
    handlerChain: [
      "sha256:72878065bc8ae8de654f4a75f4bf866c4f26549b48aa2ddb50f13a04b7bab488",
    ],
    id: "http.api-supporter.post.api-supporter-management",
    implicitHead: false,
    inputType:
      "POST /api/supporter/management; auth=bearer; parser=common application/json parser before registered handler validation; registered handler chain=sha256:72878065bc8ae8de654f4a75f4bf866c4f26549b48aa2ddb50f13a04b7bab488",
    methods: ["POST"],
    order: 850.015,
    outputType:
      "status, headers, and body emitted by the registered api-supporter handler chain at server/controllers/api/supporter.ts:98",
    path: "/api/supporter/management",
    policy: [
      "telemetry",
      "security",
      "api-no-store",
      "production-https",
      "api-cors",
      "wsf-envelope",
      "sensitive-preflight-origin",
      "paid-provider-origin",
      "route-class-rate-limit",
      "common-json-default-limit",
      "bearer-auth",
    ],
    source: "server/controllers/api/supporter.ts:<module>@98",
    status: "inventoried-current-node-behavior",
    surface: "api-supporter",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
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
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    ],
    id: "http.development-camera-pages.get.dev-camera-detection",
    implicitHead: true,
    inputType:
      "GET|HEAD /dev/camera-detection; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    methods: ["GET", "HEAD"],
    order: 1110.0067,
    outputType:
      "status, headers, and body emitted by the registered development-camera-pages handler chain at server/controllers/api/cameraDetectionDebugger.ts:226",
    path: "/dev/camera-detection",
    policy: [
      "telemetry",
      "security",
      "cache",
      "development-public-before-vite",
      "no-store-page",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerPageRouter@226",
    status: "inventoried-current-node-behavior",
    surface: "development-camera-pages",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    ],
    id: "http.development-camera-pages.get.dev-camera-detection-editor",
    implicitHead: true,
    inputType:
      "GET|HEAD /dev/camera-detection/editor; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    methods: ["GET", "HEAD"],
    order: 1110.0068,
    outputType:
      "status, headers, and body emitted by the registered development-camera-pages handler chain at server/controllers/api/cameraDetectionDebugger.ts:226",
    path: "/dev/camera-detection/editor",
    policy: [
      "telemetry",
      "security",
      "cache",
      "development-public-before-vite",
      "no-store-page",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerPageRouter@226",
    status: "inventoried-current-node-behavior",
    surface: "development-camera-pages",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    ],
    id: "http.development-camera-pages.get.dev-camera-detection-ai",
    implicitHead: true,
    inputType:
      "GET|HEAD /dev/camera-detection/ai; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    methods: ["GET", "HEAD"],
    order: 1110.0069,
    outputType:
      "status, headers, and body emitted by the registered development-camera-pages handler chain at server/controllers/api/cameraDetectionDebugger.ts:226",
    path: "/dev/camera-detection/ai",
    policy: [
      "telemetry",
      "security",
      "cache",
      "development-public-before-vite",
      "no-store-page",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerPageRouter@226",
    status: "inventoried-current-node-behavior",
    surface: "development-camera-pages",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    ],
    id: "http.development-camera-pages.get.dev-camera-detection-benchmarks",
    implicitHead: true,
    inputType:
      "GET|HEAD /dev/camera-detection/benchmarks; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    methods: ["GET", "HEAD"],
    order: 1110.007,
    outputType:
      "status, headers, and body emitted by the registered development-camera-pages handler chain at server/controllers/api/cameraDetectionDebugger.ts:226",
    path: "/dev/camera-detection/benchmarks",
    policy: [
      "telemetry",
      "security",
      "cache",
      "development-public-before-vite",
      "no-store-page",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerPageRouter@226",
    status: "inventoried-current-node-behavior",
    surface: "development-camera-pages",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/api/cameraDetectionDebugger.ts"],
    effectIds: ["effect.fs.dev-diagnostics"],
    environment: "development",
    handlerChain: [
      "sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    ],
    id: "http.development-camera-pages.get.dev-camera-detection-capture",
    implicitHead: true,
    inputType:
      "GET|HEAD /dev/camera-detection/capture; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:f442db263d637661e351a961f33c4906058b8f0092cf7f223ac5a4deb37b823d",
    methods: ["GET", "HEAD"],
    order: 1110.0071,
    outputType:
      "status, headers, and body emitted by the registered development-camera-pages handler chain at server/controllers/api/cameraDetectionDebugger.ts:226",
    path: "/dev/camera-detection/capture",
    policy: [
      "telemetry",
      "security",
      "cache",
      "development-public-before-vite",
      "no-store-page",
    ],
    source:
      "server/controllers/api/cameraDetectionDebugger.ts:createCameraDetectionDebuggerPageRouter@226",
    status: "inventoried-current-node-behavior",
    surface: "development-camera-pages",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "development-tooling",
    body: "Vite middleware-owned request parsing",
    effectIds: ["effect.fs.dev-diagnostics"],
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
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/index.ts"],
    effectIds: [],
    environment: "all",
    handlerChain: [
      "sha256:b226e507aedc732f13301648fb7afdbfedf7c521c2f13f53079a1e70da6873e9",
    ],
    id: "http.static.get.index-html",
    implicitHead: true,
    inputType:
      "GET|HEAD /index.html; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:b226e507aedc732f13301648fb7afdbfedf7c521c2f13f53079a1e70da6873e9",
    methods: ["GET", "HEAD"],
    order: 1200.0191,
    outputType:
      "status, headers, and body emitted by the registered static handler chain at server/controllers/static/index.ts:146",
    path: "/index.html",
    policy: [
      "telemetry",
      "security",
      "route-owned-cache",
      "production-https",
      "index-redirect-before-compression",
    ],
    source: "server/controllers/static/index.ts:createStaticRouter@146",
    status: "inventoried-current-node-behavior",
    surface: "static",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/index.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
      "sha256:c2993ffcfa7d0ced7bd5bf6511fdd0e2844efcaacd4adcd6520150c56e51c1e8",
    ],
    id: "http.static-policy.get.robots-txt",
    implicitHead: true,
    inputType:
      "GET|HEAD /robots.txt; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
    methods: ["GET", "HEAD"],
    order: 1210.0179,
    outputType:
      "status, headers, and body emitted by the registered static-policy handler chain at server/controllers/static/index.ts:69",
    path: "/robots.txt",
    policy: [
      "telemetry",
      "security",
      "discovery-cache",
      "production-https",
      "compression",
      "discovery-rate-limit",
      "dynamic-discovery-before-static",
    ],
    source:
      "server/controllers/static/index.ts:createStaticPolicyRouter@69; server/controllers/static/index.ts:createStaticPolicyRouter@83",
    status: "inventoried-current-node-behavior",
    surface: "static-policy",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/index.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
      "sha256:63f815bc721246430d82cd464ad9df2246384e49c56c7fb24e85cbbc824c7210",
    ],
    id: "http.static-policy.get.sitemap-xml",
    implicitHead: true,
    inputType:
      "GET|HEAD /sitemap.xml; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
    methods: ["GET", "HEAD"],
    order: 1210.018,
    outputType:
      "status, headers, and body emitted by the registered static-policy handler chain at server/controllers/static/index.ts:69",
    path: "/sitemap.xml",
    policy: [
      "telemetry",
      "security",
      "discovery-cache",
      "production-https",
      "compression",
      "discovery-rate-limit",
      "dynamic-discovery-before-static",
    ],
    source:
      "server/controllers/static/index.ts:createStaticPolicyRouter@69; server/controllers/static/index.ts:createStaticPolicyRouter@91",
    status: "inventoried-current-node-behavior",
    surface: "static-policy",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/index.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
      "sha256:1f56c5fd118ace680177b0ec60318c7e3e5fe0c712174ac687aaf24e9d32a394",
    ],
    id: "http.static-policy.get.llms-txt",
    implicitHead: true,
    inputType:
      "GET|HEAD /llms.txt; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
    methods: ["GET", "HEAD"],
    order: 1210.0181,
    outputType:
      "status, headers, and body emitted by the registered static-policy handler chain at server/controllers/static/index.ts:69",
    path: "/llms.txt",
    policy: [
      "telemetry",
      "security",
      "discovery-cache",
      "production-https",
      "compression",
      "discovery-rate-limit",
      "dynamic-discovery-before-static",
    ],
    source:
      "server/controllers/static/index.ts:createStaticPolicyRouter@69; server/controllers/static/index.ts:createStaticPolicyRouter@96",
    status: "inventoried-current-node-behavior",
    surface: "static-policy",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/index.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
      "sha256:1362933ec825b583710a9725aa3c16579c417a71c34ff60820f43e25ab10a97f",
    ],
    id: "http.static-policy.get.openapi-json",
    implicitHead: true,
    inputType:
      "GET|HEAD /openapi.json; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
    methods: ["GET", "HEAD"],
    order: 1210.0182,
    outputType:
      "status, headers, and body emitted by the registered static-policy handler chain at server/controllers/static/index.ts:69",
    path: "/openapi.json",
    policy: [
      "telemetry",
      "security",
      "discovery-cache",
      "production-https",
      "compression",
      "discovery-rate-limit",
      "dynamic-discovery-before-static",
    ],
    source:
      "server/controllers/static/index.ts:createStaticPolicyRouter@69; server/controllers/static/index.ts:createStaticPolicyRouter@111",
    status: "inventoried-current-node-behavior",
    surface: "static-policy",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/index.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
      "sha256:74b77061a0af61e4acd6c3ade61613b9621f78f60868cd495bb77e3d150c0ae8",
    ],
    id: "http.static-policy.get.well-known-security-txt",
    implicitHead: true,
    inputType:
      "GET|HEAD /.well-known/security.txt; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
    methods: ["GET", "HEAD"],
    order: 1210.0183,
    outputType:
      "status, headers, and body emitted by the registered static-policy handler chain at server/controllers/static/index.ts:69",
    path: "/.well-known/security.txt",
    policy: [
      "telemetry",
      "security",
      "discovery-cache",
      "production-https",
      "compression",
      "discovery-rate-limit",
      "dynamic-discovery-before-static",
    ],
    source:
      "server/controllers/static/index.ts:createStaticPolicyRouter@69; server/controllers/static/index.ts:createStaticPolicyRouter@118",
    status: "inventoried-current-node-behavior",
    surface: "static-policy",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/index.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
      "sha256:7e48d9ce1a610e7b6306eef1b2cc9e2163cc95e995144d852634bdb708ba5fb8",
    ],
    id: "http.static-policy.get.well-known-assetlinks-json",
    implicitHead: true,
    inputType:
      "GET|HEAD /.well-known/assetlinks.json; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:ec39a08ec86fc0a90259775047dd8bfcd75c95cba25633402673fcf93861d479",
    methods: ["GET", "HEAD"],
    order: 1210.0184,
    outputType:
      "status, headers, and body emitted by the registered static-policy handler chain at server/controllers/static/index.ts:69",
    path: "/.well-known/assetlinks.json",
    policy: [
      "telemetry",
      "security",
      "route-owned-cache",
      "production-https",
      "compression",
      "discovery-rate-limit",
      "dynamic-discovery-before-static",
    ],
    source:
      "server/controllers/static/index.ts:createStaticPolicyRouter@69; server/controllers/static/index.ts:createStaticPolicyRouter@125",
    status: "inventoried-current-node-behavior",
    surface: "static-policy",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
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
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/browser.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:5f564ee6c3bf6a6575e6bdecf890103e525a517281ae0bd09492c159bbe2211a",
    ],
    id: "http.browser.get.index-html.shadowed",
    implicitHead: true,
    inputType:
      "GET|HEAD /index.html; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:5f564ee6c3bf6a6575e6bdecf890103e525a517281ae0bd09492c159bbe2211a",
    methods: ["GET", "HEAD"],
    order: 1400.0177,
    outputType:
      "status, headers, and body emitted by the registered browser handler chain at server/controllers/static/browser.ts:241",
    path: "/index.html",
    policy: [
      "telemetry",
      "security",
      "route-owned-cache",
      "production-https",
      "compression",
      "discovery",
      "static-file-wildcard",
      "browser-rate-limit",
      "ssr-browser-catch-all",
      "shadowed-by-static-index-redirect",
    ],
    source: "server/controllers/static/browser.ts:createBrowserRouter@241",
    status: "inventoried-current-node-behavior",
    surface: "browser",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public-or-route-specific",
    body: "no request body; registered handler owns path/query parsing",
    effectEvidence: ["server/controllers/static/browser.ts"],
    effectIds: ["effect.cache.runtime-memory", "effect.db.application-read"],
    environment: "all",
    handlerChain: [
      "sha256:43b3bca5e9bae5e11862712eda1ee27e2ba669cd6923eab18e0b654460a2147c",
    ],
    id: "http.browser.get.wildcard",
    implicitHead: true,
    inputType:
      "GET|HEAD /{*path}; auth=public-or-route-specific; parser=no request body; registered handler owns path/query parsing; registered handler chain=sha256:43b3bca5e9bae5e11862712eda1ee27e2ba669cd6923eab18e0b654460a2147c",
    methods: ["GET", "HEAD"],
    order: 1400.0178,
    outputType:
      "status, headers, and body emitted by the registered browser handler chain at server/controllers/static/browser.ts:251",
    path: "/{*path}",
    policy: [
      "telemetry",
      "security",
      "route-owned-cache",
      "production-https",
      "compression",
      "discovery",
      "static-file-wildcard",
      "browser-rate-limit",
      "ssr-browser-catch-all",
    ],
    source: "server/controllers/static/browser.ts:createBrowserRouter@251",
    status: "inventoried-current-node-behavior",
    surface: "browser",
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
  {
    auth: "public",
    body: "none",
    effectIds: ["effect.db.application-read", "effect.cache.runtime-memory"],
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
    effectScope:
      "domain handler effects only; shared middleware effects are inventoried separately",
  },
] as const satisfies readonly BackendHttpOperation[];

// preserve exact mount rejection policies apart from domain rows
export const backendRouteGuards = [
  {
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
      handlerExpressionsSha256:
        "c8b21debf80d4e731b3b4c195b04828e69afcb2c379d177da8463e0bc03f0284",
      apiMountHandlerExpressionsSha256:
        "a59c365a58a5b1d62304b273e7e4b0032398b85bea7acf6f070ee152fe0c8b66",
    },
    blockedDeclarations: [
      {
        method: "HEAD",
        path: "/api/debug/camera-detection/camera-benchmark-frame/{filename}",
      },
      {
        method: "HEAD",
        path: "/api/debug/camera-detection/camera-benchmark-labels.json",
      },
      {
        method: "HEAD",
        path: "/api/debug/camera-detection/camera-benchmark.json",
      },
      {
        method: "HEAD",
        path: "/api/debug/camera-detection/camera-detection-areas.json",
      },
      {
        method: "HEAD",
        path: "/api/debug/camera-detection/camera-display-overrides.json",
      },
      {
        method: "HEAD",
        path: "/api/debug/camera-detection/capture-runs",
      },
      {
        method: "POST",
        path: "/api/debug/camera-detection/capture-runs",
      },
      {
        method: "DELETE",
        path: "/api/debug/camera-detection/capture-runs/{sessionId}",
      },
      {
        method: "POST",
        path: "/api/debug/camera-detection/capture-runs/{sessionId}/import",
      },
      {
        method: "POST",
        path: "/api/debug/camera-detection/capture-runs/{sessionId}/stop",
      },
      {
        method: "POST",
        path: "/api/debug/camera-detection/detect-current-image",
      },
      {
        method: "POST",
        path: "/api/debug/camera-detection/save-annotations",
      },
      {
        method: "POST",
        path: "/api/debug/camera-detection/save-benchmark-labels",
      },
    ],
  },
] as const;

// separate executable job definitions from invocation modes
export const backendJobDefinitions = [
  {
    effectIds: [
      "effect.db.capacity-observation-commit",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
    effectIds: [
      "effect.provider.google-monitoring-read",
      "effect.db.google-routes-usage-commit",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
    effectIds: [
      "effect.provider.wsdot-camera-read",
      "effect.provider.detector-compute",
      "effect.cache.runtime-memory",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
      "effect.provider.wsdot-camera-read",
      "effect.provider.detector-compute",
      "effect.provider.openai-response",
      "effect.db.openai-camera-slot-commit",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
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
    effectIds: [
      "effect.cache.runtime-memory",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
    effectIds: [
      "effect.provider.weather-tide-demand-read",
      "effect.db.weather-tide-demand-commit",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
    effectIds: [
      "effect.provider.wsf-read",
      "effect.db.fare-cache-commit",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.admin-operation-lease",
    ],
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
    effectIds: [
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.cache.runtime-memory",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
      "effect.provider.revenuecat-read",
      "effect.db.supporter-commit",
      "effect.db.supporter-local-write",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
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
    effectIds: [
      "effect.db.supporter-local-write",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
    effectIds: [
      "effect.provider.weather-tide-demand-read",
      "effect.db.weather-tide-demand-commit",
      "effect.db.admin-operation-lease",
    ],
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
    effectIds: [
      "effect.provider.weather-tide-demand-read",
      "effect.db.weather-tide-demand-commit",
      "effect.db.admin-operation-lease",
    ],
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
    effectIds: [
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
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
    effectIds: [
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.cache.runtime-memory",
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.fcm-send",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
    ],
    id: "job.wsf-long-refresh",
    lease: "shared WSF registry lease plus process-local overlap guard",
    notifications:
      "captures bulletin candidates for post-settlement delivery by the notification owner",
    registryOperation: "wsf-long-refresh",
    retry: "no automatic retry",
    shutdown:
      "tracked only when invoked through the server background registry",
    source: "server/lib/admin/operations.ts:operationRegistry.wsf-long-refresh",
  },
  {
    effectIds: [
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.cache.runtime-memory",
      "effect.process.forecast-worker",
      "effect.provider.weather-tide-demand-read",
      "effect.db.weather-tide-demand-commit",
      "effect.db.admin-operation-lease",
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
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.cache.runtime-memory",
      "effect.process.forecast-worker",
      "effect.provider.weather-tide-demand-read",
      "effect.db.weather-tide-demand-commit",
      "effect.provider.fcm-send",
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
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
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.cache.runtime-memory",
      "effect.process.forecast-worker",
      "effect.provider.weather-tide-demand-read",
      "effect.db.weather-tide-demand-commit",
      "effect.db.admin-operation-lease",
      "effect.timer.scheduler",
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
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.cache.runtime-memory",
      "effect.process.forecast-worker",
      "effect.provider.weather-tide-demand-read",
      "effect.db.weather-tide-demand-commit",
      "effect.provider.fcm-send",
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.db.admin-operation-lease",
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
    effectIds: ["effect.db.application-write", "effect.timer.scheduler"],
    id: "job.ad-exposure-cleanup",
    lease: "no universal registry lease",
    notifications: "none",
    retry:
      "up to twenty sequential batches of 5,000 per hourly callback; callback failures are logged, not retried",
    shutdown: "tracked by BackgroundRegistry",
    source: "server/server.ts:scheduleAdExposureCleanup",
  },
  {
    effectIds: [
      "effect.db.leaderboard-automatic-commit",
      "effect.timer.scheduler",
    ],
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
      "effect.db.revenuecat-webhook-commit",
      "effect.db.supporter-commit",
      "effect.db.supporter-local-write",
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
    effectIds: [
      "effect.process.forecast-worker",
      "effect.db.application-write",
    ],
    id: "job.forecast-estimate-refresh",
    lease: "process-local overlap guard and five-minute start-rate guard",
    notifications: "none",
    retry: "best effort; failure logged without retry",
    shutdown: "promise is untracked by BackgroundRegistry",
    source: "server/lib/wsf/index.ts:refreshEstimatesBestEffort",
  },
  {
    effectIds: [
      "effect.provider.wsf-read",
      "effect.db.wsf-refresh-commit",
      "effect.cache.runtime-memory",
    ],
    id: "job.request-vessel-refresh",
    lease: "process-local promise coalescing only",
    notifications: "none",
    retry: "no automatic retry",
    shutdown:
      "awaited by its HTTP request; not registered separately in BackgroundRegistry",
    source: "server/controllers/api/vessels.ts:POST /refresh",
  },
  {
    effectIds: ["effect.provider.wsf-read", "effect.cache.runtime-memory"],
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
    effectIds: ["effect.provider.wsf-read", "effect.db.fare-cache-commit"],
    id: "job.request-fare-catalog-warm",
    lease: "process-local key coalescing",
    notifications: "none",
    retry: "best effort; failure swallowed while cached data remains usable",
    shutdown: "untracked fire-and-forget promise",
    source: "server/services/public/fares.ts:getCatalog",
  },
  {
    effectIds: ["effect.provider.wsf-read", "effect.db.fare-cache-commit"],
    id: "job.request-fare-quote-warm",
    lease: "process-local key coalescing",
    notifications: "none",
    retry: "best effort; failure swallowed while cached data remains usable",
    shutdown: "untracked fire-and-forget promise",
    source: "server/services/public/fares.ts:getQuote",
  },
  {
    effectIds: ["effect.cache.runtime-memory"],
    id: "job.initialize-wsf-seed",
    lease: "none",
    notifications: "none",
    retry: "no automatic retry",
    shutdown: "synchronous startup work before listen readiness",
    source: "server/server.ts:startServer",
  },
  {
    effectIds: [
      "effect.db.application-read",
      "effect.db.application-write",
      "effect.provider.fcm-send",
      "effect.timer.timeout-retry",
    ],
    id: "job.push-queue-submit",
    lease:
      "one process-local serial turn per physical attempt; no durable queue lease",
    notifications:
      "final shared policy is checked before every Firebase submission; accepted means provider acceptance only",
    retry:
      "retry known temporary rejections within the current custody and expiry bounds; verified rotation preserves live unsubmitted phase work; backoff releases the sender turn and keeps one logical receipt; interrupted provider handoffs remain unknown",
    shutdown:
      "BackgroundRegistry tracks separate bounded phase and ordered legacy drains sharing the sender; admitted provider requests finish within their bounded transport timeout",
    source:
      "server/lib/push.ts:sendPush/sendNotificationRegistrationProof/sendStagedNotificationIntent/enqueuePush/queueTurn/trySend/submitPush",
  },
] as const satisfies readonly BackendJobDefinition[];

// preserve literal startup, schedule, request, and nested initiation
export const backendJobInvocations = [
  {
    cadence: "once after dbInit on every production or development web process",
    environment: "all",
    id: "invoke.startup.initialize-wsf-seed",
    kind: "startup",
    mode: "always",
    operationId: "job.initialize-wsf-seed",
    source: "server/server.ts:startServer:initializeWsfSeed",
    timezone: "process startup",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
    startupSources: [
      "server/server.ts:startServer:initializeWsfSeed",
      "server/development.ts:startDevelopmentServer:initializeWsfSeed",
    ],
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
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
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
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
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
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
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
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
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
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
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
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "60,000 ms after production-entrypoint startup; timer unref'd",
    environment: "all",
    id: "invoke.deferred.automatic-leaderboard-cleanup",
    kind: "deferred-startup",
    mode: "always",
    operationId: "job.automatic-leaderboard-cleanup",
    source:
      "server/server.ts:scheduleAutomaticLeaderboardCleanup:deferStartupMaintenance",
    timezone: "relative monotonic delay",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "none",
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
    source:
      "server/lib/wsf/updateTerminals.ts:updateTerminals; server/services/notifications/runner.ts:drainLegacyBatches",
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
    source:
      "server/lib/admin/operations.ts:settleNotificationOperation; server/services/notifications/runner.ts:drainPhases/drainLegacyBatches",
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
    source:
      "server/services/notifications/registration.ts:startNotificationRegistration",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.capacity-observation-retention",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.capacity-observation-retention",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.google-routes-usage-export",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.google-routes-usage-export",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.camera-line-detection-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.camera-line-detection-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.openai-camera-line-detection-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.openai-camera-line-detection-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.clear-wsf-memory-cache",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.clear-wsf-memory-cache",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.demand-events-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.demand-events-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.fare-catalog-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.fare-catalog-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.leaderboard-rebuild",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.leaderboard-rebuild",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.schedule-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.schedule-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.supporter-entitlement-reconcile",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.supporter-entitlement-reconcile",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.supporter-provider-action-window-cleanup",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.supporter-provider-action-window-cleanup",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.tide-forecast-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.tide-forecast-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.weather-forecast-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.weather-forecast-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.wsf-daily-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.wsf-daily-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.wsf-long-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.wsf-long-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.wsf-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.wsf-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
  {
    cadence:
      "owner-admin request after bearer, owner, and operation-specific confirmation policy",
    environment: "all",
    id: "invoke.admin.wsf-short-refresh",
    kind: "admin-request",
    mode: "manual",
    operationId: "job.wsf-short-refresh",
    source: "server/controllers/api/admin/operations.ts:POST /{operation}/run",
    timezone: "request time",
  },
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
  {
    cadence: '{ hour: 0, minute: 5, second: 0, tz: "America/Los_Angeles" }',
    environment: "all",
    id: "invoke.schedule.scheduleTodayFareCatalogWarmup.daily-fare-catalog-warmup",
    kind: "scheduled",
    mode: "always",
    operationId: "job.fare-catalog-refresh",
    source: "server/server.ts:scheduleTodayFareCatalogWarmup:scheduleJob@234",
    timezone: "America/Los_Angeles",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ minute: 45, second: 0 }",
    environment: "all",
    id: "invoke.schedule.scheduleAdExposureCleanup.expired-ad-exposure-cleanup",
    kind: "scheduled",
    mode: "always",
    operationId: "job.ad-exposure-cleanup",
    source: "server/server.ts:scheduleAdExposureCleanup:scheduleJob@243",
    timezone: "server local time",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "none",
  },
  {
    cadence: "{ second: 20 }",
    environment: "all",
    id: "invoke.schedule.scheduleSupporterMaintenance.supporter-reconciliation-recovery",
    kind: "scheduled",
    mode: "always",
    operationId: "job.supporter-entitlement-reconcile",
    source: "server/server.ts:scheduleSupporterMaintenance:scheduleJob@262",
    timezone: "server local time",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "none",
  },
  {
    cadence: "{ minute: 35, second: 30 }",
    environment: "all",
    id: "invoke.schedule.scheduleSupporterMaintenance.supporter-action-window-cleanup",
    kind: "scheduled",
    mode: "always",
    operationId: "job.supporter-provider-action-window-cleanup",
    source: "server/server.ts:scheduleSupporterMaintenance:scheduleJob@268",
    timezone: "server local time",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "none",
  },
  {
    cadence: "{ hour: 3, minute: 30, second: 0 }",
    environment: "all",
    id: "invoke.schedule.scheduleAutomaticLeaderboardCleanup.automatic-leaderboard-cleanup",
    kind: "scheduled",
    mode: "always",
    operationId: "job.automatic-leaderboard-cleanup",
    source:
      "server/server.ts:scheduleAutomaticLeaderboardCleanup:scheduleJob@300",
    timezone: "server local time",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "none",
  },
  {
    cadence: "{ hour: 4, minute: 5, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startWsfCacheRefreshJobs.daily-wsf-schedule-refresh",
    kind: "scheduled",
    mode: "scheduler-fallback",
    operationId: "job.schedule-refresh",
    source: "server/server.ts:startWsfCacheRefreshJobs:scheduleJob@318",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence:
      "{ minute: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55], second: 0 }",
    environment: "all",
    id: "invoke.schedule.startWsfCacheRefreshJobs.long-wsf-refresh",
    kind: "scheduled",
    mode: "scheduler-fallback",
    operationId: "job.wsf-long-refresh",
    source: "server/server.ts:startWsfCacheRefreshJobs:scheduleJob@325",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ second: 0 }",
    environment: "all",
    id: "invoke.schedule.startWsfCacheRefreshJobs.short-wsf-cache-refresh",
    kind: "scheduled",
    mode: "scheduler-fallback",
    operationId: "job.wsf-short-refresh",
    source: "server/server.ts:startWsfCacheRefreshJobs:scheduleJob@332",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ hour: 4, minute: 0, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startWsfCacheRefreshJobs.daily-in-memory-cache-purge",
    kind: "scheduled",
    mode: "scheduler-fallback",
    operationId: "job.clear-wsf-memory-cache",
    source: "server/server.ts:startWsfCacheRefreshJobs:scheduleJob@339",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ hour: 4, minute: 10, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.daily-wsf-route-vessel-inference",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.wsf-daily-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@370",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ minute: 15, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.hourly-fare-catalog-cache-refresh",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.fare-catalog-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@377",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ hour: 4, minute: 5, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.daily-wsf-schedule-refresh",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.schedule-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@384",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence:
      "{ minute: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55], second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.long-wsf-refresh",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.wsf-long-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@391",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.short-wsf-refresh",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.wsf-short-notifying-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@398",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ second: 30 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.camera-line-detection-refresh",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.camera-line-detection-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@405",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ minute: OPENAI_CAMERA_SCHEDULE_MINUTES, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.openai-camera-pipeline",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.openai-camera-line-detection-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@412",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ hour: 4, minute: 0, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.daily-in-memory-cache-purge",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.clear-wsf-memory-cache",
    source: "server/server.ts:startScheduler:scheduleJob@419",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: "{ hour: 4, minute: 20, second: 0 }",
    environment: "all",
    id: "invoke.schedule.startScheduler.daily-demand-event-refresh",
    kind: "scheduled",
    mode: "scheduler-active",
    operationId: "job.demand-events-refresh",
    source: "server/server.ts:startScheduler:scheduleJob@426",
    timezone: "server local time",
    entrypointSelector: "all-web-entrypoints",
    configurationSelector: "none",
  },
  {
    cadence: '{ hour: 4, minute: 35, second: 0, tz: "America/Los_Angeles" }',
    environment: "all",
    id: "invoke.schedule.scheduleBoatMaintenance.capacity-observation-retention",
    kind: "scheduled",
    mode: "always",
    operationId: "job.capacity-observation-retention",
    source: "server/server.ts:scheduleBoatMaintenance:scheduleJob@441",
    timezone: "America/Los_Angeles",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "none",
  },
  {
    cadence:
      "{ minute: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55], second: 15 }",
    environment: "all",
    id: "invoke.schedule.scheduleBoatMaintenance.google-routes-usage-export",
    kind: "scheduled",
    mode: "always",
    operationId: "job.google-routes-usage-export",
    source: "server/server.ts:scheduleBoatMaintenance:scheduleJob@455",
    timezone: "server local time",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "google-monitoring-all-three-truthy",
  },
  {
    cadence: '{ hour: 0, minute: 0, second: 0, tz: "America/Los_Angeles" }',
    environment: "all",
    id: "invoke.schedule.scheduleBoatMaintenance.google-routes-billing-month-reset",
    kind: "scheduled",
    mode: "always",
    operationId: "job.google-routes-usage-export",
    source: "server/server.ts:scheduleBoatMaintenance:scheduleJob@461",
    timezone: "America/Los_Angeles",
    entrypointSelector: "production-entrypoint",
    configurationSelector: "google-monitoring-all-three-truthy",
  },
] as const satisfies readonly BackendJobInvocation[];

// define the closed boot applicability selectors
export const backendBootJobSelectors = {
  configuration: {
    none: [],
    "google-monitoring-all-three-truthy": [
      "GOOGLE_MONITORING_PROJECT_ID",
      "GOOGLE_WORKLOAD_IDENTITY_PROVIDER",
      "AWS_REGION",
    ],
  },
  entrypoint: {
    "all-web-entrypoints": ["production", "development"],
    "production-entrypoint": ["production"],
  },
} as const;

// bind lifecycle and notification guarantees without strengthening them
export const backendRuntimeSemantics = {
  effectScopes: {
    domainOperations:
      "HTTP operation effectIds describe registered domain-handler work and do not duplicate shared middleware",
    sharedMiddleware: [
      {
        effectIds: ["effect.telemetry.runtime"],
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
  lifecycle: {
    backgroundRegistry:
      "jobs, timers, tracked promises, and cooperative abort controllers stop admitting work during drain",
    drainTimeoutMs: 25000,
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
    queue:
      "separate phase and ordered legacy producers share one serial queue for physical turns and logical-send capacity",
    retry:
      "account and proof retries release the physical turn during bounded exponential backoff and recheck custody; durable intents commit admission before submission, preserve valid unsubmitted work after verified rotation, and quarantine interrupted handoffs",
  },
} as const;

// retain the immutable p1 compatibility projection explicitly
export const backendP1Compatibility = {
  baselineFormatVersion: "ferry-fyi-p1-operation-inventory-v1",
  baselineManifestVersion:
    "p1-7521915bfc771ee8a1383d53d456dc994cdf80a2336cd904e7dfcba529dbc7e1",
  differences: [
    "P1 remains unchanged and is a receipt-bound 244-row semantic discovery projection, not this effective ledger",
    "P1 route calls include 151 method declarations and 38 USE mounts rather than resolved effective methods, implicit HEAD, CORS OPTIONS, static wildcard, and SSR policy behavior",
    "P1 contains 19 registry rows and 21 schedule declarations but does not separate job definitions from startup, direct, deferred, request, and nested invocations",
    "P2 imports the current public API operations and PUBLIC_SSR_ROUTE_MANIFEST directly instead of copying or widening either authority",
    "The current publicApiOperations array has 25 rows; the interface property is not an operation",
  ],
  projection: {
    adminRegistryRows: 19,
    routeCallRows: 189,
    scenarioMappingRows: 15,
    scheduleDeclarationRows: 21,
    sourceHashRows: 41,
    totalSemanticRows: 244,
  },
} as const;

// bind exhaustive discovery and imported authority fingerprints
export const backendOperationsDiscovery = {
  effectPolicyReceipt: {
    effectCount: 43,
    exclusionCount: 2,
    sha256: "1d4d77ac68708f51be544affa2ca57a42d6e2081805e126d2ac41c687bb158ad",
    source:
      "server/contracts/backendEffects.ts:backendEffectInventory excluding operationIds",
  },
  operationCoverageReceipt: {
    count: 217,
    sha256: "7194d6f8f4c23061b5a7ef28df338b0168ea79a13e4441ed4a1adafbd4ff46b0",
    source: "docs/backend-inventory/operation-coverage.json",
  },
  nodeCaseReviewReceipt: {
    operationProjectionSha256:
      "48c5fe951fdd53f5ac89084417dbcc6b4b06c499cf42b0e9fbdfd15574b2015a",
    operationCount: 217,
    referenceCount: 264,
    status: "source-reviewed-not-execution",
  },
  publicApiAuthority: {
    count: 25,
    source: "shared/contracts/publicApiOperations.ts:publicApiOperations",
    sourceSha256:
      "18ab922a6fed4233ccf72c62f53042b4800e2e41c843a8f740197e8bb8a828ef",
  },
  sourceDiscovery: {
    asyncInitiators: [
      {
        callee: "setImmediate",
        functionName: "handleWebhook",
        line: 63,
        source: "server/controllers/revenueCatWebhook.ts",
      },
      {
        callee: "sendPush",
        functionName: "sendAdminNotification",
        line: 75,
        source: "server/lib/admin/notificationSend.ts",
      },
      {
        callee: "sendPush",
        functionName: "sendCancellationNotifications",
        line: 354,
        source: "server/lib/cancellationNotifications.ts",
      },
      {
        callee: "sendPush",
        functionName: "sendDelayNotifications",
        line: 421,
        source: "server/lib/delayNotifications.ts",
      },
      {
        callee: "warmFareCatalogInBackground",
        functionName: "warmDueFareCatalogs",
        line: 128,
        source: "server/lib/fareCache.ts",
      },
      {
        callee: "sendPush",
        functionName: "sendSailingLifecycleNotifications",
        line: 725,
        source: "server/lib/sailingLifecycleNotifications.ts",
      },
      {
        callee: "refreshEstimatesBestEffort",
        functionName: "runShortRefresh",
        line: 256,
        source: "server/lib/wsf/index.ts",
      },
      {
        callee: "refreshTideForecastsBestEffort",
        functionName: "runShortRefresh",
        line: 263,
        source: "server/lib/wsf/index.ts",
      },
      {
        callee: "refreshWeatherForecastsBestEffort",
        functionName: "runShortRefresh",
        line: 265,
        source: "server/lib/wsf/index.ts",
      },
      {
        callee: "sendPush",
        functionName: "updateTerminals",
        line: 223,
        source: "server/lib/wsf/updateTerminals.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleTodayFareCatalogWarmup",
        line: 234,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleAdExposureCleanup",
        line: 243,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleSupporterMaintenance",
        line: 262,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleSupporterMaintenance",
        line: 268,
        source: "server/server.ts",
      },
      {
        callee: "deferStartupMaintenance",
        functionName: "scheduleAutomaticLeaderboardCleanup",
        line: 296,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleAutomaticLeaderboardCleanup",
        line: 300,
        source: "server/server.ts",
      },
      {
        callee: "beginOperationInBackground",
        functionName: "startWsfCacheRefreshJobs",
        line: 312,
        source: "server/server.ts",
      },
      {
        callee: "deferStartupMaintenance",
        functionName: "startWsfCacheRefreshJobs",
        line: 313,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startWsfCacheRefreshJobs",
        line: 318,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startWsfCacheRefreshJobs",
        line: 325,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startWsfCacheRefreshJobs",
        line: 332,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startWsfCacheRefreshJobs",
        line: 339,
        source: "server/server.ts",
      },
      {
        callee: "beginOperationInBackground",
        functionName: "startScheduler",
        line: 356,
        source: "server/server.ts",
      },
      {
        callee: "deferStartupMaintenance",
        functionName: "startScheduler",
        line: 357,
        source: "server/server.ts",
      },
      {
        callee: "deferStartupMaintenance",
        functionName: "startScheduler",
        line: 362,
        source: "server/server.ts",
      },
      {
        callee: "deferStartupMaintenance",
        functionName: "startScheduler",
        line: 366,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 370,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 377,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 384,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 391,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 398,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 405,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 412,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 419,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "startScheduler",
        line: 426,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleBoatMaintenance",
        line: 441,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleBoatMaintenance",
        line: 455,
        source: "server/server.ts",
      },
      {
        callee: "scheduleJob",
        functionName: "scheduleBoatMaintenance",
        line: 461,
        source: "server/server.ts",
      },
      {
        callee: "sendNotificationRegistrationProof",
        functionName: "startNotificationRegistration",
        line: 301,
        source: "server/services/notifications/registration.ts",
      },
      {
        callee: "sendStagedNotificationIntent",
        functionName: "sendIntentPage",
        line: 223,
        source: "server/services/notifications/runner.ts",
      },
      {
        callee: "warmFareCatalogInBackground",
        functionName: "getCatalog",
        line: 243,
        source: "server/services/public/fares.ts",
      },
      {
        callee: "warmFareQuoteInBackground",
        functionName: "getQuote",
        line: 286,
        source: "server/services/public/fares.ts",
      },
    ],
    compositionSources: [
      {
        path: "server/controllers/api/addressSuggestions.ts",
        sha256:
          "94c9600e1964479e6a28287bb1a4216b7344ff89cc7d7b6d64a50104275a27e1",
      },
      {
        path: "server/controllers/api/admin/ads.ts",
        sha256:
          "99a0b42796fd15eeaa7e91cc1c65df2c079a0983002e1d96f51827314263275b",
      },
      {
        path: "server/controllers/api/admin/authorization.ts",
        sha256:
          "05b8904611ce3bcbd82d7edac045162e1d77e355328204f3f33c5747205e4093",
      },
      {
        path: "server/controllers/api/admin/cameraDetectionAi.ts",
        sha256:
          "a1514067c8bdf3bf83940ce43847864721f7277f1c0ecf540c38fc9926d1c25c",
      },
      {
        path: "server/controllers/api/admin/confirmation.ts",
        sha256:
          "9b0a2ea367e81d9cc22b2e02ddb26deb0f997971bfca9dba7787fbb0c55239b0",
      },
      {
        path: "server/controllers/api/admin/content.ts",
        sha256:
          "31dac0baa349dc0aa991f880a0eeeed1c9bd26523de46c61d96e64cad511f394",
      },
      {
        path: "server/controllers/api/admin/features.ts",
        sha256:
          "a2dc15d32e0fdf22018e3ca76fd5e8ec401840aa3cd8bf47db499d51292e496b",
      },
      {
        path: "server/controllers/api/admin/leaderboards.ts",
        sha256:
          "e82efa51563eb6b8ea557c89df3b29892e634824bcdb81eb4efa75a93693973b",
      },
      {
        path: "server/controllers/api/admin/notifications.ts",
        sha256:
          "379f7a16fa14a9633be83029d22ebe778624fc2f541c510b15b70f3002439408",
      },
      {
        path: "server/controllers/api/admin/openaiCameras.ts",
        sha256:
          "7766f2293c76eccd65b1e8b82219de03ed091f040c9d9f3b20b7f356515acfa6",
      },
      {
        path: "server/controllers/api/admin/operations.ts",
        sha256:
          "ccf512ff0c96c3f23a5951d0557954b9d19bb263f03ff75015e3fe0ad363d740",
      },
      {
        path: "server/controllers/api/admin/terminalLocations.ts",
        sha256:
          "b2394529672407edad3364d8f8cc0c7c43a829dfc1d256016eefb8e0bf8cace7",
      },
      {
        path: "server/controllers/api/admin/tickets.ts",
        sha256:
          "7522ac5878d54848b7356e47467ee147b3897e555f893d6be054f0e39b5e7d29",
      },
      {
        path: "server/controllers/api/admin/users.ts",
        sha256:
          "4375c591e771add0e3f2bb3299b99d80e285c849f754a1123e40819e7b622c57",
      },
      {
        path: "server/controllers/api/admin.ts",
        sha256:
          "ba2326057dc2f15352c4b79836760d8445c5517928793c2a10018a1a7cb8b248",
      },
      {
        path: "server/controllers/api/ads.ts",
        sha256:
          "076d940007df7f0d74ec185a4d29755f49dee270ba1078cefa806b25021ad25b",
      },
      {
        path: "server/controllers/api/auth.ts",
        sha256:
          "eff4c45c13d78dd91403b867fe9e95efd8cc3082a5522b02e4f663ad7246c006",
      },
      {
        path: "server/controllers/api/cameraDetectionDebugger.ts",
        sha256:
          "83ae40846c5bb4843585bbd93c49b438ceaa43bb4579140db338886f185670fd",
      },
      {
        path: "server/controllers/api/cameras.ts",
        sha256:
          "4a3b3f04dd6b17b82d848181b883819aebd9a76312159c7879a21c96d0d40dd4",
      },
      {
        path: "server/controllers/api/debug.ts",
        sha256:
          "0f072fa1bd0f8889c75154bbaaaeeb482062f8943dfcdeced0ad1531a739c49e",
      },
      {
        path: "server/controllers/api/fares.ts",
        sha256:
          "3744e0df9a7d10fa8705a1553d33d1ad07813c901b55a6a4300e1b4f44c69910",
      },
      {
        path: "server/controllers/api/features.ts",
        sha256:
          "f9a14f3e2f50088c8b8ce2383484376db5383f23ff46d7134ec080884d325e76",
      },
      {
        path: "server/controllers/api/index.ts",
        sha256:
          "4873c9f8e5ee3675d220ae6ce4bbef638ac90b3cd5a403ca293910481adf9a84",
      },
      {
        path: "server/controllers/api/iosMigration.ts",
        sha256:
          "4a9e0a9aa046bf88578c66c4d9409b84c46d68202c382f4f10d3607fb18cfa1f",
      },
      {
        path: "server/controllers/api/leaderboardAutomaticNative.ts",
        sha256:
          "9b866c51f5270495077c6692562ad4617bc9523f38c99620c71636eabc722124",
      },
      {
        path: "server/controllers/api/leaderboards.ts",
        sha256:
          "b496157fcd2824d59b57491b1165da0ad9be560008adc3a03c15f8d5310be216",
      },
      {
        path: "server/controllers/api/notifications.ts",
        sha256:
          "7f5e49744437d3a00e49da914b4ff23536e0281240a1edd5e3a511557adfe08e",
      },
      {
        path: "server/controllers/api/ota.ts",
        sha256:
          "4f1f78e034248a8dde979621b9e25821b118415976fffa8f594cb41a162b9b6b",
      },
      {
        path: "server/controllers/api/sailingRecommendations.ts",
        sha256:
          "b7dbf571effb272868665c25f4361a56badd060f26d4e7d0985d14cfcda264ad",
      },
      {
        path: "server/controllers/api/schedule.ts",
        sha256:
          "8b74506fad1204612b2cc86b372189661ac6c76abaccfda4a005317bbac5b129",
      },
      {
        path: "server/controllers/api/supporter.ts",
        sha256:
          "dee0219a9ec8b48f18ab4af1e095dda590b33edaacdedacb49248a8ca200fdcb",
      },
      {
        path: "server/controllers/api/terminals.ts",
        sha256:
          "3c1e01142dd42ec39a1dd2d339821a7948f9f486e8141e6c72ce09437d20ad8c",
      },
      {
        path: "server/controllers/api/tickets.ts",
        sha256:
          "ba517abdf38c7252175b8fef563d89a7348c48a993bf67fe3eda4a8a541891ca",
      },
      {
        path: "server/controllers/api/user.ts",
        sha256:
          "900de8f13399769ffac39c0b989df6db8267bf9c8c1a5485cce80bf145b4743a",
      },
      {
        path: "server/controllers/api/vessels.ts",
        sha256:
          "2ae226d07f8de5b0df57112b32d5dea9b6c32887f2477c9cde771ff3c6880b31",
      },
      {
        path: "server/controllers/api/weatherAdvisories.ts",
        sha256:
          "f57bec44205cd0fabd0529161e3c1d2e6bc4809ddc942847fa4a4dcb56f50923",
      },
      {
        path: "server/controllers/revenueCatWebhook.ts",
        sha256:
          "a1e269d5dd08e9e975952e521bf350e1f6da88bdeeb2432154d6ce85e1875800",
      },
      {
        path: "server/controllers/static/adReports.ts",
        sha256:
          "1ff3c7a9c893dc6e7821f2c365d042b7e4f1d7789e3db7f3a369320d068ff46d",
      },
      {
        path: "server/controllers/static/browser.ts",
        sha256:
          "573f9a4acaacdbeb1deb85d28fa48d13bcbdc3e48618897a027634dcd87c9965",
      },
      {
        path: "server/controllers/static/index.ts",
        sha256:
          "c06e1aece7c4518cd0af50014c05302349a9634a8c19894daa2e6f4e18acf93e",
      },
      {
        path: "server/development.ts",
        sha256:
          "896824d9af005f6004bf006030a21e914b2ba4bd6c396dd99c3fe7be1b15de0b",
      },
      {
        path: "server/devServer.ts",
        sha256:
          "14cf245af80c35697c9e2bcec6d75239a73a7ec985670664e4684144c82d63af",
      },
      {
        path: "server/forecastWorkerEntry.ts",
        sha256:
          "6e9a42cdfe9726ae8c54cb05cb6591385652c6d56f554d23527c4de12413c4cd",
      },
      {
        path: "server/getSitemap.ts",
        sha256:
          "513f0b9fba5afb431a427e0167e1a08a0528fdbb5795b836d2853c870de9add7",
      },
      {
        path: "server/lib/accountDeletion.ts",
        sha256:
          "ac78a9267ec9528ca318385a0ef596c3b01e67f44b6ce4e1bce992e70ae794b5",
      },
      {
        path: "server/lib/accountEmailVerificationCommand.ts",
        sha256:
          "b193d28419648b8807f42817087baea6e8a6b0d70648ca2b83cc01461d76b272",
      },
      {
        path: "server/lib/admin/adCampaigns.ts",
        sha256:
          "8d11603aeeb726c96288d97037bf69ddd980351fddec4105951903c8d9f52d0f",
      },
      {
        path: "server/lib/admin/ads.ts",
        sha256:
          "5cbd8cba0c41d1966a8a04c8661ea0994970fb141147ef7108f967ca5635a8b1",
      },
      {
        path: "server/lib/admin/content.ts",
        sha256:
          "51c4ef4d4a92f698bd99227a0c979ed10b0f8901dc20a3eb8ddf1efdf3e6cee2",
      },
      {
        path: "server/lib/admin/leaderboardModeration.ts",
        sha256:
          "415ec5088ce716e6a7624a8592fb8194bf128e1a057ce74d1a7d658d8deb4524",
      },
      {
        path: "server/lib/admin/notificationPolicy.ts",
        sha256:
          "fc0e3d24babae68e58e70b0056496832f7cdaf27cf7587023d83eb05babcc9e3",
      },
      {
        path: "server/lib/admin/notificationSend.ts",
        sha256:
          "2df258d0ac48d279f412cc9646b136e08642995031d5b40b1f6b5c29dbf8ffaf",
      },
      {
        path: "server/lib/admin/notificationStatus.ts",
        sha256:
          "2b94c5eb713f5598b64905f2ce90245c09463b89c932b068e8d5f6b3496854ff",
      },
      {
        path: "server/lib/admin/operations.ts",
        sha256:
          "75c54a02b85b57d3498a7ed7ff51463aa44fb7e031a657d0e9bc2ef26e718d15",
      },
      {
        path: "server/lib/admin/sessionRevocation.ts",
        sha256:
          "d3c50581ab3d1dac86db96469309c2519c71367896d9af8a764576e311c1a5f8",
      },
      {
        path: "server/lib/admin/users.ts",
        sha256:
          "c83cc29cef8803a427207563881cb6ad7509e76f230b49ae7d597bd7c6e224cc",
      },
      {
        path: "server/lib/adOrigin.ts",
        sha256:
          "75d5d64c9790dc3e55ca79548c7bdc0b1f7c46f3deb326a33ae96522b4aa6366",
      },
      {
        path: "server/lib/alertMetadata.ts",
        sha256:
          "80908b03d60c0af6d07d6f2c3dd61c1d091d27a16ac2a20221791c9e53ead8c7",
      },
      {
        path: "server/lib/api.ts",
        sha256:
          "7511a9bc5cc7d765a942c09d5c42090ddb75af449431a727b7017898cc34e332",
      },
      {
        path: "server/lib/auth0Admin.ts",
        sha256:
          "52178d3526d434b0094dbdc981737da95295611c9c45f7a6d32d21b5dddef03e",
      },
      {
        path: "server/lib/auth0Config.ts",
        sha256:
          "218a4a3fe546219ab1d403f87f3d0741a471e742afe0eb65803cccae1f2b3785",
      },
      {
        path: "server/lib/cameraDetectionCaptureRuns.ts",
        sha256:
          "e1e557aa2050fa22fdb185b098eb94444029221bf59efd9cd7f6f8c52753ae8e",
      },
      {
        path: "server/lib/cameraFrames.ts",
        sha256:
          "219e61ef32676ef642c76dcc926e34ba48dd72f8022315a44892ea0b39a08242",
      },
      {
        path: "server/lib/cameraLineDetection.ts",
        sha256:
          "6eae835d62cda73ef408fb21a359083be4258a88320b36fbdf56050a9a7f5d1f",
      },
      {
        path: "server/lib/cancellationNotifications.ts",
        sha256:
          "54561e344c7eb569ac1762b8349e9b57e725f02981adab2cdb880a5125cd77dd",
      },
      {
        path: "server/lib/capacityObservations.ts",
        sha256:
          "f85e0b99111f4417c7bc89e628980c485befc19ae87b0ace9ecf113226dfa8ab",
      },
      {
        path: "server/lib/capacityObservationsEvaluation.ts",
        sha256:
          "b435ba74141b65b02d9c7cd9656349c9df1fadf3a3c7eba488f195b329a08e78",
      },
      {
        path: "server/lib/db.ts",
        sha256:
          "535fe249f34445ec447f4ba9e98153550b97178ff3020ebbdf7c534ef80e853b",
      },
      {
        path: "server/lib/delayNotifications.ts",
        sha256:
          "d3b18688399565e1e5ef9a8c50e001337fa5138582f99d4d4e2e485aaa75b794",
      },
      {
        path: "server/lib/demandCalendar.ts",
        sha256:
          "a94c36a7901cfb3852326b4123a0671d4acc10a2dde94fac76cfff9c649316ec",
      },
      {
        path: "server/lib/demandEvents/persistDemandEvents.ts",
        sha256:
          "d62169a112f59f3ce70eda3b09c25f1c0c9bbe71d7433c50294b25c696e610ff",
      },
      {
        path: "server/lib/demandEvents/updateMajorSportsEvents.ts",
        sha256:
          "c1c6b6f303ae730ca10fe6287a0943e1ba6ff900d6e0d171538798dbc6dc14c7",
      },
      {
        path: "server/lib/demandEvents/updateSchoolBreakEvents.ts",
        sha256:
          "e370215a3fd449b7347de48279a8053d152121f04faf5e9aa85d7cef851f4819",
      },
      {
        path: "server/lib/errors.ts",
        sha256:
          "009eb9360b822aea6afc4e75a1fa597d119cfb3d0244b35a83cc582a3eb56b1f",
      },
      {
        path: "server/lib/fareCache.ts",
        sha256:
          "9fc1a57f546aaaa1073f4d822c5546c27c632a1dd6499fa4c82345d9a8547ad7",
      },
      {
        path: "server/lib/fares.ts",
        sha256:
          "6b21f5707904197558c335c72ec5acb53018d79b9d45aa4a0156a4c27df7f751",
      },
      {
        path: "server/lib/fillTiming.ts",
        sha256:
          "671ad23239a565171383de61c71a156537919e7fa967850836ff97997ffcb992",
      },
      {
        path: "server/lib/firebase.ts",
        sha256:
          "165dcc18359978e98f004bfaac537116379aa7d1b45c2c280298a8656fb6db98",
      },
      {
        path: "server/lib/firebaseTransport.ts",
        sha256:
          "d51daf272a7954500c54289791b5aacb457233cd93f7cc0a378764d377aa4336",
      },
      {
        path: "server/lib/forecast.ts",
        sha256:
          "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
      },
      {
        path: "server/lib/forecastBacktest.ts",
        sha256:
          "1e486de601b36fca040e6baeebec586b8e3922e3f044d6412c9feb6ab901bd7e",
      },
      {
        path: "server/lib/forecastDaypart.ts",
        sha256:
          "70e7a1e9a6ac5ade6f92baf91fa31496a694c15db0ce4581dc291924212f1aca",
      },
      {
        path: "server/lib/forecastDemandShock.ts",
        sha256:
          "a7d89d65abf2630ed5c348b07a684f023fc2aae94c4365f042b34c72ee77599f",
      },
      {
        path: "server/lib/forecastIsolation.ts",
        sha256:
          "074684c7919c5a86ad382dac1512b63b5648a778ca4969cc11fb58454d6b8cab",
      },
      {
        path: "server/lib/forecastRegressionThresholds.ts",
        sha256:
          "c90bdab9d9f2f0de30ad73f6c5f7d1bb114575744faadb0cd454f62b9b6719ed",
      },
      {
        path: "server/lib/googleCloud/awsWif.ts",
        sha256:
          "e3e678ba4257d0723b62f13472605bc27d60455331d79d9e5d5d8cbb7f5c11ae",
      },
      {
        path: "server/lib/googleCloud/googleRoutesMonitoring.ts",
        sha256:
          "c4cc9c170c56630d46f5b685ebc4df5656d372b524b63bd5bf94cf39dbf88df4",
      },
      {
        path: "server/lib/googleCloud/monitoring.ts",
        sha256:
          "723b9e67693e7417192ed3414bedf0693b50cf66360bd2ea3fb358339ee5b2b1",
      },
      {
        path: "server/lib/googleCloud/requestTimeout.ts",
        sha256:
          "0ee48ccf41bb76acd253d33522b0d72ed2bb72555d6eccccd12780b9b36acf0e",
      },
      {
        path: "server/lib/googlePlaces.ts",
        sha256:
          "4474d5464c44dcd4852042b95944511b599c81b07d1b12f1382d3e89083f08b7",
      },
      {
        path: "server/lib/googleRoutes.ts",
        sha256:
          "842f32ef9673db9f4b1ee78d64da3becdfa092f67e7a001fe51be79cee432545",
      },
      {
        path: "server/lib/googleRoutesUsage.ts",
        sha256:
          "415ff79eba90a724d9b5cc5b2fe59a8baac93d68c7f4c0185d18e97e28d9802b",
      },
      {
        path: "server/lib/holidays.ts",
        sha256:
          "71d491c77ee19b5b4a19e81d1bb4f2c0dd25c82bfbebc90a545570df63df466f",
      },
      {
        path: "server/lib/httpApiPolicy.ts",
        sha256:
          "167b637743f7325be39a39a1fae178c3cf5080ce7eb180166c53a72d38fd04e7",
      },
      {
        path: "server/lib/httpCachePolicy.ts",
        sha256:
          "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
      },
      {
        path: "server/lib/httpSecurity.ts",
        sha256:
          "b0faebe8b9ba721878e02424f30c3f97e6874c191ee8556d495b5a24279686e0",
      },
      {
        path: "server/lib/httpTelemetry.ts",
        sha256:
          "f426c5c3cfba6c85ec08fef4467dc21da16d1554a7aba40a2e82f06cc9de72f6",
      },
      {
        path: "server/lib/leaderboardAutomaticPolicy.ts",
        sha256:
          "87cf5a82900d7d119a60cb1edbb8a17c2018c539634309904855a7c02b2333ee",
      },
      {
        path: "server/lib/leaderboardFlags.ts",
        sha256:
          "cccb6c73c2dfa1a956b8d4b745eb8e83e13447733298f5d5d87d91971374bf9d",
      },
      {
        path: "server/lib/leaderboardPrivacy.ts",
        sha256:
          "9fdefee24c703c58391a09d7a5d72e947ae7361f5f090e071c1c063f067f64ff",
      },
      {
        path: "server/lib/leaderboards.ts",
        sha256:
          "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
      },
      {
        path: "server/lib/leaderboardSeo.ts",
        sha256:
          "b88d381eb1c7c8c360f0811ae0d4ed9b85e15a790d7fc7551cee1c7746997e10",
      },
      {
        path: "server/lib/logger.ts",
        sha256:
          "a8aa8ac40e6df3e153bb14eb97dedc06f14a41f5561381c27d20e103b86b1158",
      },
      {
        path: "server/lib/logging.ts",
        sha256:
          "0649a91ca5858d1e2befe57dea0a5c43080ce8ca361236863c1625631a7bd02c",
      },
      {
        path: "server/lib/noaaCoastline.ts",
        sha256:
          "8279e88b8612ccbe27fc6bddc6f1130b56836462a9fbf41169c4c9f7a1cd8c0e",
      },
      {
        path: "server/lib/openaiCameraConfiguration.ts",
        sha256:
          "9002346d2db13f4362bb51e5ed4075bebc6c89c1885e1f9a291997d97db09f04",
      },
      {
        path: "server/lib/openaiCameraDiagnosticRuntime.ts",
        sha256:
          "b838120030aa61a61a09edd1d1a5d40e9c2a810caac63856ee6a967d878921f4",
      },
      {
        path: "server/lib/openaiCameraDiagnostics.ts",
        sha256:
          "1dadc312d91002c9e5207fd7cc1043e32ae6e9a49e4271e46f0b5aa488752bf4",
      },
      {
        path: "server/lib/openaiCameraDiagnosticStore.ts",
        sha256:
          "3a1a066b05f53989a1fec65c4fd2b5c97f650986c3b263bab7852661ccc93ce5",
      },
      {
        path: "server/lib/openaiCameraImages.ts",
        sha256:
          "8f15a6bdf411963049b26440fb3e5fbe399e403f128e7873ba302f4c94f07cee",
      },
      {
        path: "server/lib/openaiCameraPipeline.ts",
        sha256:
          "658201820258d104950128c01bb1cbd8983ba70bd42af7fa76a5495fd6905be2",
      },
      {
        path: "server/lib/openaiCameraPlanning.ts",
        sha256:
          "6cd14fe0b919057584f4614f7738e5f4b882201189d497f3fdc5122981a2bfbc",
      },
      {
        path: "server/lib/openaiCameraPrompt.ts",
        sha256:
          "d765b9d1aa4fce88c76ce88639ea5f3e6c8ecd25e6819ebfbbc073edbaa6b6bd",
      },
      {
        path: "server/lib/openaiCameraProvider.ts",
        sha256:
          "ae4bd21ebe1ef796de85989d1c8648989176c810e3ebb3c78e3e37d124be864d",
      },
      {
        path: "server/lib/openaiCameraRoundEngine.ts",
        sha256:
          "0651fcea7a72f2a89984f728bad121aca53f73bc78165466d14a83a03b1ef0bd",
      },
      {
        path: "server/lib/openaiCameraRuntime.ts",
        sha256:
          "002de8da50ecdc78614d65cdac64437c541cd1deee60f6d78b63dabad9e15490",
      },
      {
        path: "server/lib/openaiCameraSchedule.ts",
        sha256:
          "1bbec9021298392a6da86877aa63cee665088faa9f66b0eea057b9e2d1828046",
      },
      {
        path: "server/lib/openaiCameraStore.ts",
        sha256:
          "17c936afe6c68082c1d34ee7d29e7cdb42de1a8e1e34b1509a220af8c9e3cd87",
      },
      {
        path: "server/lib/openaiCameraTrialArchive.ts",
        sha256:
          "28a84c8a5717f2ddd4f68a063eda1d9b15996d780282c520610f898d9f433310",
      },
      {
        path: "server/lib/openaiCameraTrialPreparedDisplay.ts",
        sha256:
          "c2f3a72b5e7f0bcd6288872bee6d00ba66bfc3176113352ca3abb5a1b2f26aec",
      },
      {
        path: "server/lib/openaiCameraTypes.ts",
        sha256:
          "41cc2852eb6d26cc16a113d966b897dd1feb16a0b6d57e1a2db1b7848128fd9c",
      },
      {
        path: "server/lib/operationTelemetry.ts",
        sha256:
          "2298d8e722dbe7e3d70cc3ef3e391ee40afda939dafe008810a7ed356fd54468",
      },
      {
        path: "server/lib/ota.ts",
        sha256:
          "817b59c3cbb41cbf87adb647be8a93d957b2114d7f5613e75b87877f63019d38",
      },
      {
        path: "server/lib/publicScheduleProjection.ts",
        sha256:
          "9a6e3700862de42312a2f52f45502c4b3a411bffe481545c351f0829b8079a38",
      },
      {
        path: "server/lib/push.ts",
        sha256:
          "444de839591d73b834b02d2173471b3f95b9bc1fd21d05c4f2b1ea23dc27b748",
      },
      {
        path: "server/lib/pushMessage.ts",
        sha256:
          "401baf565f6362bf139ade3cf76aedec74ca18f293350c941e73427b51220250",
      },
      {
        path: "server/lib/pushSubscriptions.ts",
        sha256:
          "675a624a88befb149253ab35aa589ee472efde3da35eb0897dd01a97f94931f3",
      },
      {
        path: "server/lib/revenueCat.ts",
        sha256:
          "42dc6745d26572594d8a98fbd5678749270d748f32d6cbb8241d1f1087f61bdc",
      },
      {
        path: "server/lib/safeScheduledJob.ts",
        sha256:
          "eb87c0f7aac195fd1d8bffad49bc2f7c747b90f4343420222116c3c906486ef9",
      },
      {
        path: "server/lib/sailingChance.ts",
        sha256:
          "c70e4a2f2425af26afc5f377b50bef1ee3674216a434f8df5ee1b21f4f748bf7",
      },
      {
        path: "server/lib/sailingLifecycleNotifications.ts",
        sha256:
          "4bed3da79e6a4021b1e94d228d6af81e3ba49d16f76f7540fac1b77cd79df29f",
      },
      {
        path: "server/lib/sailingRecommendations.ts",
        sha256:
          "45c4ee230a713aa0556441ee7fd7583e54d977abed6723423b50b3a1bd1b69cd",
      },
      {
        path: "server/lib/serverLifecycle.ts",
        sha256:
          "7ccc648ed207c0b4c25940e2853cdfa4a2cb1fc40ac4e36216f36b2053ebf23d",
      },
      {
        path: "server/lib/serverRuntime.ts",
        sha256:
          "ceb21bfaa08eb8c01ab474f4fd8b9c3360571c19c77f5553a8ec1ac65923ab5f",
      },
      {
        path: "server/lib/supporter.ts",
        sha256:
          "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
      },
      {
        path: "server/lib/terminalLocations.ts",
        sha256:
          "bf319f25b69c4854a5b54c7cbb12aaf9be381dcd8e42ba12f1e949f06cca3f94",
      },
      {
        path: "server/lib/ticketWallet.ts",
        sha256:
          "e23919afbf49c90d696a5bd84fe06f6ea87f03eae2a9c89983de059d37c239ab",
      },
      {
        path: "server/lib/tides/backfill.ts",
        sha256:
          "e57fa15c120bb68560cf52c01d7ee9e0f7b33c3fa2fe3033473b6ca25e87013f",
      },
      {
        path: "server/lib/tides/context.ts",
        sha256:
          "777714b06f9d0a579ef46ac61bca8e8c96d93ba1e1eab2340b5fc425d1f570e5",
      },
      {
        path: "server/lib/tides/noaa.ts",
        sha256:
          "3afbb06f10646d79244412b5e361320f01d78fa3ebbe6f630775b5189faabb1b",
      },
      {
        path: "server/lib/tides/stations.ts",
        sha256:
          "a89d196f709d0c69c64a24a017c33fb1d4a4cd0f41559441893f5eb464d047eb",
      },
      {
        path: "server/lib/tides/updateForecasts.ts",
        sha256:
          "d703b8595971cd86a504661c546a53075208091eab372f6650b841331ab2613c",
      },
      {
        path: "server/lib/time.ts",
        sha256:
          "054611badaea601aec6061fcb89d357a786dffe669d573a0af23ceb120ea9d61",
      },
      {
        path: "server/lib/weather/backfill.ts",
        sha256:
          "021cd703b78ebba144e22e3c81549a9c5f76e975f5763082ff5a6d9dbf55280e",
      },
      {
        path: "server/lib/weather/calculateCapacityAdjustments.ts",
        sha256:
          "8800d332611e3b9a22e4597a566d00a81612e7f7d940f53460632eeaa1b572e4",
      },
      {
        path: "server/lib/weather/capacityAdjustment.ts",
        sha256:
          "4382cdb494921d25d129e74dad9533a9cf98da57279112503a104c7d2e998371",
      },
      {
        path: "server/lib/weather/dates.ts",
        sha256:
          "1d6e59c3ddde0f2c73973a651920b1da12564ae6db4517f1752040f00e00d848",
      },
      {
        path: "server/lib/weather/openMeteo.ts",
        sha256:
          "4e5ffca4906fe2b3bca76b14cbf932441ce5a1ae70de0678bf285e860a3caee8",
      },
      {
        path: "server/lib/weather/updateForecasts.ts",
        sha256:
          "b54004f2ae3974f16a1f987c3031426ab3e1a57c69c6bcf8b84afdd50975a13e",
      },
      {
        path: "server/lib/wsf/api.ts",
        sha256:
          "f40000c50906a1e70a027c58e23987defd25a9336bf5ef9fd5e3eab630c4da6f",
      },
      {
        path: "server/lib/wsf/date.ts",
        sha256:
          "03707fff99e881d9fe5810011acbd6f4c203e7b4d7cfe209bb9b096b74ed9dda",
      },
      {
        path: "server/lib/wsf/fares.ts",
        sha256:
          "613447e77d1a81b2ad67155ea8dece0da7fee4e07d0bf3d2436b89a5d75e13ca",
      },
      {
        path: "server/lib/wsf/gpsDelay.ts",
        sha256:
          "a2b2d8fb15342dc2a7046a52f12ffd09a4511cd9feb51f8c4fafb2271291cd38",
      },
      {
        path: "server/lib/wsf/index.ts",
        sha256:
          "a9ec197ae59f0a57a94786096bfefc4d77edeb6f5e55685015ab462f5bcf2d22",
      },
      {
        path: "server/lib/wsf/removedTerminals.ts",
        sha256:
          "4dd6d58fb4493f9a6f9a25798c0a5510661531d2ab7bbbd7595c18d95a044e4e",
      },
      {
        path: "server/lib/wsf/seed.ts",
        sha256:
          "e3898963c746ac0ef9febebab3c3b0105f9caf0df2cc77a0c9f8705d1010125a",
      },
      {
        path: "server/lib/wsf/ticket.ts",
        sha256:
          "b4aa796f03cb9f13c86110469fd6adbc3404659cc6c5ee787b3a4f6374275c6c",
      },
      {
        path: "server/lib/wsf/ticketLookup.ts",
        sha256:
          "eae13674cb4347ae2fa40c41820d54bf48b5ca70ff99873bc012980a6adaae1e",
      },
      {
        path: "server/lib/wsf/ticketSettings.ts",
        sha256:
          "628f8358f47394d4183cb2ea81c342ad6dfb1ef9ad26c697bae71791a7821600",
      },
      {
        path: "server/lib/wsf/tidalCancellations.ts",
        sha256:
          "f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112",
      },
      {
        path: "server/lib/wsf/updateCameras.ts",
        sha256:
          "ad5d5161fc8750320b5a7a73aea440a47893fbabe2230925c33cc08e5621f9e4",
      },
      {
        path: "server/lib/wsf/updateCapacity.ts",
        sha256:
          "6470594f93866f78a03bf81274bfb4e83a55348233b20ae69c02a5de330f5fe8",
      },
      {
        path: "server/lib/wsf/updateNormalRouteVessels.ts",
        sha256:
          "c282903387095ed26a9a97b8ca146e7d19339574b36fde69be41237c395eb5bf",
      },
      {
        path: "server/lib/wsf/updateRoutes.ts",
        sha256:
          "85dfb1a344dbf542302eba35dccf94e20903b08de8156cc02ecfefff4996a7d1",
      },
      {
        path: "server/lib/wsf/updateSchedules.ts",
        sha256:
          "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2",
      },
      {
        path: "server/lib/wsf/updateTerminals.ts",
        sha256:
          "b4d07c365cc805143fa0bf185e2a92204494b2ab88f5924a2f10083ca8fbdfbd",
      },
      {
        path: "server/lib/wsf/updateVessels.ts",
        sha256:
          "61f59037a2ff9fb7448499f524570235c5acc12b6bdbca1cca42b9bbdb73d325",
      },
      {
        path: "server/lib/wsf/userTicketCache.ts",
        sha256:
          "44cebeedcdd72c4e8198d90fcb5e32f0d5e4d453f827a8607ecf75368f37608e",
      },
      {
        path: "server/main.ts",
        sha256:
          "f55b67b17e0b97cf5117e74b37f21dbfe6754a76c8b58a3416c952316f81159e",
      },
      {
        path: "server/models/AdCampaign.ts",
        sha256:
          "f4dc3012ccf736e991be28be25eddd17653e83e9370c253be390504c44f30799",
      },
      {
        path: "server/models/AdCampaignDailyMetric.ts",
        sha256:
          "58c62fd702d34f9c2482b9b397348f2693edcd1d0fddcf676862cc0565b7bc84",
      },
      {
        path: "server/models/AdMeasurementExposure.ts",
        sha256:
          "3459219c09aab02976432e58aa537cb6ee42aff4cd7c4b14faf83588808b875e",
      },
      {
        path: "server/models/AdminOperationStatus.ts",
        sha256:
          "2aed0806a24f331df07fc23079a921c8afb7766af1701c05652af1fcc7b47678",
      },
      {
        path: "server/models/AdminSessionRevocation.ts",
        sha256:
          "5137d744f838853b1b5a914ba98637ebae0abed401b4a7b41e7690bb6af0f5d8",
      },
      {
        path: "server/models/AdPlacement.ts",
        sha256:
          "74cd56f2fe4292110993d5dabc82ff68db97f11cc66a7a71e8e5a9cefa9d2f96",
      },
      {
        path: "server/models/AdPlacementDailyMetric.ts",
        sha256:
          "e8b5e857dd3470d7bb029d00cf44fed94ebcacddc1887930c11cf4f6773ab958",
      },
      {
        path: "server/models/AdPlacementHourlyMetric.ts",
        sha256:
          "f6ae4655d9b8934df33def7621e32c5877ce0928111a21ce7ae6b799c03d7f73",
      },
      {
        path: "server/models/AdReportShare.ts",
        sha256:
          "c43ddab27e02a50f762b3d94b099563473f582be268d7dcf667f09833e54e114",
      },
      {
        path: "server/models/Announcement.ts",
        sha256:
          "c0b040f6596e0d1c58b2f8a67b0a43a337cccbda6695b71a1ba3d15d46e0cab2",
      },
      {
        path: "server/models/Bulletin.ts",
        sha256:
          "be7f2e60ac6789527bfda95aaf30cf0c5d1b25f15119171fd3b09a250aa14e05",
      },
      {
        path: "server/models/CacheableModel.ts",
        sha256:
          "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
      },
      {
        path: "server/models/Camera.ts",
        sha256:
          "41cb64d5ece723d1c261fa71274682a094d22652c7c0610d5245fc0eba1fdba3",
      },
      {
        path: "server/models/CapacityObservation.ts",
        sha256:
          "6c16e5e867e40899385e81e2dc6686e8201ed4b2fc34a32cc998175d451f7afb",
      },
      {
        path: "server/models/Crossing.ts",
        sha256:
          "990666b3cc643c3ab70c7831e68ccf75968b34b1313a97d20d3a556ae0a402d1",
      },
      {
        path: "server/models/DemandEvent.ts",
        sha256:
          "c1a54a7df616adaa9229264d722eea7969bddd1baf14428c474955c0f77ba798",
      },
      {
        path: "server/models/FeatureFlag.ts",
        sha256:
          "e808077aafe2fca8c4f8e173a1a3b8cb6207a873498670f36f5677fc9dec78ae",
      },
      {
        path: "server/models/FeatureFlagAllowlist.ts",
        sha256:
          "6af5c2e3843889fbe832a38178ec2b46e13542070d45bf881a48c28c472a792b",
      },
      {
        path: "server/models/ForecastCalibration.ts",
        sha256:
          "76c27833ccb099f6fb36e9131cdb77891d1f882d30a418bfc72ec0661fb17d07",
      },
      {
        path: "server/models/GoogleRoutesUsageMonth.ts",
        sha256:
          "66e5ba565c28d4504cb962cd6596be748a5eae9037f2cce1700816e42dd6aae9",
      },
      {
        path: "server/models/LeaderboardAutomaticCandidateReceipt.ts",
        sha256:
          "7ff0b04759ec8db383b013a0d7d5dd55d14d6a2e9c5e40c1c500df0dac1e7dcd",
      },
      {
        path: "server/models/LeaderboardAutomaticEnrollment.ts",
        sha256:
          "a81966cd8e9d058c43553e179def1d88ae82a38b994f9321154c1b6e0f399813",
      },
      {
        path: "server/models/LeaderboardAutomaticTerminalConfig.ts",
        sha256:
          "88ad284508a887808b887af0458ecd6c2d50d245c2df5660602306330a8fbac7",
      },
      {
        path: "server/models/LeaderboardCheckin.ts",
        sha256:
          "c4b448763a5245aea897a7993413598fee8d78ba552c98643ac5350964801f06",
      },
      {
        path: "server/models/LeaderboardProfile.ts",
        sha256:
          "21e41f0bb216d81a7178f14d32a62b0fdda344fe433b774b43b7677fea6fa683",
      },
      {
        path: "server/models/LeaderboardTerminalPresence.ts",
        sha256:
          "eaf873ce74a3bc5c03dde99a660f9ceede10fac9a1d194ca62d2ab29c5424556",
      },
      {
        path: "server/models/LeaderboardVesselVerificationSnapshot.ts",
        sha256:
          "2523ac29704708b90f2b09ef9ae5caa6b4f4b6a0d493a84ff99b368c896a67f2",
      },
      {
        path: "server/models/NormalRouteVessel.ts",
        sha256:
          "2d66cef45a1c3cd119aa78dfbfd7382323c4ad17cc9dd02c0eeb92b03d5b28e6",
      },
      {
        path: "server/models/NotificationControl.ts",
        sha256:
          "edf8d37720eeff3ecbb4031c574678af5fa9ddbc017197173f77d46db57af61e",
      },
      {
        path: "server/models/NotificationRuntimeStatus.ts",
        sha256:
          "1e265324bafee1c5ce917f425f98def1edf8a068b1af7abce1a2030eb6dce113",
      },
      {
        path: "server/models/Notifications.ts",
        sha256:
          "d69e5b48c726f72a8ea2dff569150de56855c22bb897fe045480d7b161134363",
      },
      {
        path: "server/models/OpenaiCameraPipelineState.ts",
        sha256:
          "f71b9002dbe5e783a6b93bbb991bd1c64438343facde1f64b78839a4b5f24016",
      },
      {
        path: "server/models/PersistedBulletin.ts",
        sha256:
          "8c12f909cbd75cd6c8880fbef887d00593c2ede0b79cbe642ac803e61fba6edb",
      },
      {
        path: "server/models/PersistedFareCatalog.ts",
        sha256:
          "87f9bc7e9ff109e41ec34602daf2539bb5a7c883d4d04058393e7c3ab2199e5b",
      },
      {
        path: "server/models/PersistedFareQuote.ts",
        sha256:
          "e9cbf75ac79f60c7e838a1961603f443ae589a6e72dcd7c1c3e66c21a6581b0f",
      },
      {
        path: "server/models/ProviderActionWindow.ts",
        sha256:
          "5191b4a9aae8713c888065018c94921c2098e4218a5c47f8cf7a9be8927a2cac",
      },
      {
        path: "server/models/RevenueCatWebhookEvent.ts",
        sha256:
          "f58c3f4e8c196cafc17842611b0ee0b4e03e7206432e8fa720cba36ca1bbde66",
      },
      {
        path: "server/models/RevenueCatWebhookEventTarget.ts",
        sha256:
          "08ce2a42a105c7b3deeb09e19d4534293341f16efe57ce6965432d3977b9e379",
      },
      {
        path: "server/models/Route.ts",
        sha256:
          "d0f191f5d9077535489c559bf17e64ba4361afd5c688dda98911308082ba4a62",
      },
      {
        path: "server/models/Schedule.ts",
        sha256:
          "614897613aeb9f9268ec47b862764f194b20fba763b34f145c19cdab5bfa45ac",
      },
      {
        path: "server/models/SiteControl.ts",
        sha256:
          "88c74d172e9eff25bdc77a6edcd4493cdcf451998b4395575cc3495b1e705df1",
      },
      {
        path: "server/models/SupporterAuthorityPolicy.ts",
        sha256:
          "311cc264c8719497778bd684bdac38f343ceb0a26f29f0152215c4dfce68b97a",
      },
      {
        path: "server/models/SupporterCustomer.ts",
        sha256:
          "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
      },
      {
        path: "server/models/SupporterEntitlement.ts",
        sha256:
          "a07c779b6e4598283a0c6745218bf1efd4d00c8dae6e7c068514308320186275",
      },
      {
        path: "server/models/SupporterReconcileWork.ts",
        sha256:
          "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
      },
      {
        path: "server/models/SupporterSubscription.ts",
        sha256:
          "11c919ae551fdb178abbcd30694f4a837aff547cc59b7f3c951c8a342fb684c0",
      },
      {
        path: "server/models/Terminal.ts",
        sha256:
          "a6a216a920ffb460d022d0ce151a8cb71b688d4f36048c49afd04d42d4cc5219",
      },
      {
        path: "server/models/TerminalLocationSetting.ts",
        sha256:
          "c76bf08a41bc856dd2e946a77e381e4524240106120eee2b7eaf7a3e94176abd",
      },
      {
        path: "server/models/TicketLookupControl.ts",
        sha256:
          "36ad11db427b0c38c03e4b99c69bd774090152b2acce0bf74f488b1f5f07f4ff",
      },
      {
        path: "server/models/TicketPdfDocument.ts",
        sha256:
          "7f6e37edd5b295e0dbd4a7259f0cb1ab73ca94f1938aebf585b7d9219f8e5962",
      },
      {
        path: "server/models/TicketPdfPage.ts",
        sha256:
          "14f4b66ba47f4f18c8dd68e99dc9cecf509c0acf90bc98f048b8254f06ffab14",
      },
      {
        path: "server/models/TideForecast.ts",
        sha256:
          "e3f96fd41e1e83de304621be175b65107f748ea38886c58e4c249fbe88fda646",
      },
      {
        path: "server/models/TideObservation.ts",
        sha256:
          "1896b65a28d340e4343489719d650dc1716b6757e06b67ed26217c630832f394",
      },
      {
        path: "server/models/UserSettings.ts",
        sha256:
          "7209240569f608e3470d13ca2d65a13586773e174d97c5a47550a80b95c7c800",
      },
      {
        path: "server/models/UserTicket.ts",
        sha256:
          "81461f563f8c05984f78066cc89ad48d8bbf5671afbdc0188384caa78fa4fe3c",
      },
      {
        path: "server/models/Vessel.ts",
        sha256:
          "604055df999ee4c9bd70f03666b111dadbd5739ad63dbb0b1cbaf93d629c7f74",
      },
      {
        path: "server/models/WeatherCapacityAdjustment.ts",
        sha256:
          "7234a3e7ba145a4e5a5a310713e493f42f19cee2485ea603191b5ff46ebb8789",
      },
      {
        path: "server/models/WeatherForecast.ts",
        sha256:
          "c4c6d3bad2f16b654acdf83181375a4b7d5db063e7c61eafa5fba4383fa411e3",
      },
      {
        path: "server/models/WeatherObservation.ts",
        sha256:
          "0d065c673dae66a124b380c4dc8c4856bddb2f4dd6bf930a00997c9fa2f323aa",
      },
      {
        path: "server/scripts/backfillTides.ts",
        sha256:
          "117f7bb14e584359a8aa7a368ed5c483e65b24b559c4b41a02957314cae7a528",
      },
      {
        path: "server/scripts/backfillWeather.ts",
        sha256:
          "708ed360fef78414cc9676d47ef75307a2ed477ae49bfe63129d67439eddd409",
      },
      {
        path: "server/scripts/backtestFillTiming.ts",
        sha256:
          "b711f73bfacb83905503d5709516b63756d4c0141a58bf103ee2609d5e15e135",
      },
      {
        path: "server/scripts/backtestForecasts.ts",
        sha256:
          "cd844fbf5bd60033a19d665266e7437c8fd3d55a9eb84cab8001d4e2dd4b47a7",
      },
      {
        path: "server/scripts/calculateWeatherAdjustments.ts",
        sha256:
          "3fa2a59ad8ecace6d861bbccbc45e9c6433dc421d8078b1198e67d1fdd96ab26",
      },
      {
        path: "server/scripts/generatePublicApiContract.ts",
        sha256:
          "506e5fe2aea0ec3948c8b417d9dc411c78ac18d5a259295a542f1d3f74d8b46c",
      },
      {
        path: "server/scripts/migrateAuth0UserSettings.ts",
        sha256:
          "7f3f9ea34cfbb399eee8b7198f1c82d35d513c342d25bc400b2c2c3848a5eee9",
      },
      {
        path: "server/scripts/prepareOtaRelease.ts",
        sha256:
          "e989d7ed45c4fb1d5e4e1678f7080e0899de269332853d98d9001d7a9da0945c",
      },
      {
        path: "server/scripts/publishedAppVersion.ts",
        sha256:
          "d27502ff56f313f2e1f4afcdbb81c1841f02fe5747ba5000053c145f9100ed02",
      },
      {
        path: "server/scripts/updateMajorSportsEvents.ts",
        sha256:
          "c3f455069c95bd1a796989532c61426c394b13e41f37f46ff4e9b9d63d3ad47b",
      },
      {
        path: "server/scripts/updateSchoolBreakEvents.ts",
        sha256:
          "502571a98fdeaee4a8e9f005b9a4f491169599adb3b972585e079e3524bd8054",
      },
      {
        path: "server/scripts/updateTideForecasts.ts",
        sha256:
          "287ca0f485aa1091afc4dacf45b66188a91642b0cc20f764f99bf8bffd5b908f",
      },
      {
        path: "server/server.ts",
        sha256:
          "d6fa877916e130c4345f57866fe7d13571192e73c033ad545a0bcd2544e196fd",
      },
      {
        path: "server/services/leaderboardAutomaticCandidateReceipts.ts",
        sha256:
          "87510b02a9bae847d412577ffe3af2ce743bb13f35db63c50812853428860a86",
      },
      {
        path: "server/services/leaderboardAutomaticEnrollment.ts",
        sha256:
          "2ec197a69a1e72a8eeac41ac17ac8b8aeb580d1f88aa1eb4c2f93bd96749a6e6",
      },
      {
        path: "server/services/leaderboardAutomaticNativeConfig.ts",
        sha256:
          "cc25b01b46d7dcc0cb3f3b0bcbf4cb30764149cbc9a634d14236856ca171293a",
      },
      {
        path: "server/services/leaderboardAutomaticTerminalProof.ts",
        sha256:
          "971e31332bad18ab4b547222a53566f89ebec9f735ac44cbf8a8ee1500683a72",
      },
      {
        path: "server/services/leaderboardVesselSnapshotIngestion.ts",
        sha256:
          "ee2431b6bf66855b4f83cd1dc708775fa6c3c30175d054a1ad82eb3cafb0cb86",
      },
      {
        path: "server/services/notifications/currentTrip.ts",
        sha256:
          "f59710f8fb54989ff929790b245cb8fe16f382cf90070385278a9c926f1338e6",
      },
      {
        path: "server/services/notifications/delivery.ts",
        sha256:
          "6d04cc7a8e37b177bdbebdd6d7034811c9593ac8a28e6d36e5047bbfe7944286",
      },
      {
        path: "server/services/notifications/errors.ts",
        sha256:
          "72b333772dcef9eed7f90e14b0f80ed6dab413f8ba78396b785b5f43a76a8ca7",
      },
      {
        path: "server/services/notifications/expansion.ts",
        sha256:
          "d9d4ef1cd2197d7e4d7f51d9e4e05d9588f230794089b699f7a5cdd0bf69c2b7",
      },
      {
        path: "server/services/notifications/followRules.ts",
        sha256:
          "5980245e06b845fc9ce8faeb6f9b0d11e0ca75d4e43877d744f91a67d736c192",
      },
      {
        path: "server/services/notifications/installations.ts",
        sha256:
          "f53859518be5243c73b0a8150ea7a575fa79519d753c596ceb10d4f8cd61e52b",
      },
      {
        path: "server/services/notifications/phaseObservation.ts",
        sha256:
          "6763f127e54084188bc6114a7abd86f44c338a46ba865974fe7fb7fc9fc42d5e",
      },
      {
        path: "server/services/notifications/providerAuthorization.ts",
        sha256:
          "e9d76eb25f81cb74fd31988abaf028bb28c9859157551ca11fdb9a10b35f08f5",
      },
      {
        path: "server/services/notifications/recipients.ts",
        sha256:
          "26e1e7898b8d47c54a2a0300e2e1390ca300b195ac02e86d535ca5f9bb47706d",
      },
      {
        path: "server/services/notifications/registration.ts",
        sha256:
          "f060a2e5ba7708626410c636c8b1eb510db38d912025abd3f3b05628dae94151",
      },
      {
        path: "server/services/notifications/runner.ts",
        sha256:
          "78b4583a9b31744dbe900a88052fc9c0883109660612d91d10b8d65e555d3af0",
      },
      {
        path: "server/services/notifications/tripSourceEvidence.ts",
        sha256:
          "401e5e69b2494e31afdab0b337e85d256c1f66e428a7bc9f6f1acf0e6c6911f2",
      },
      {
        path: "server/services/public/adTracking.ts",
        sha256:
          "889470730c366ffabc727e5d1664465ad70041cd3befaa916265e899f9079c2b",
      },
      {
        path: "server/services/public/bulletins.ts",
        sha256:
          "633c946778540083d13381e63f36626331baeb8f02a07ab0b6337f4f34a10122",
      },
      {
        path: "server/services/public/cameras.ts",
        sha256:
          "ea6703787d94efec14dbb3f5a97c9ff5daea63ed8f3917673e4b770c6c48eb8d",
      },
      {
        path: "server/services/public/content.ts",
        sha256:
          "f899b9f20e58592b0991a1a68ea65c60ba42a410315cf041b1f1dc133d063865",
      },
      {
        path: "server/services/public/fares.ts",
        sha256:
          "b43b8ad6a08cace1d15fa6d65260002ee1b7a6551a83da6dc2a51680aadba086",
      },
      {
        path: "server/services/public/leaderboards.ts",
        sha256:
          "e39eade110adf70e68b70cd1b5ccf0809781eecf519bd84164712253b3ab4048",
      },
      {
        path: "server/services/public/sailingRecommendations.ts",
        sha256:
          "c010dfdd56c20693de55b62c5f6869f2e36519fb65d2cf2056ccbc41d6878ad1",
      },
      {
        path: "server/services/public/schedules.ts",
        sha256:
          "28cec284a63cb2032d4c9685e794ee851744237ce50ea9b8f879183b1cefeeeb",
      },
      {
        path: "server/services/public/terminals.ts",
        sha256:
          "b83d761bb616f835e3aa42e893dd67e6c404879f961c230db4be832d7d4edc0d",
      },
      {
        path: "server/services/public/vessels.ts",
        sha256:
          "792aef37b15142e514d33bc554b065e33af86eb2728757ab2d625976271feffb",
      },
      {
        path: "server/ssr/artifacts.ts",
        sha256:
          "2e8cf4543b222760220293fe977757d34ed562757fe766829cb2ba0e106e58c2",
      },
      {
        path: "server/ssr/artifactSmokeEntry.ts",
        sha256:
          "18fdde5fa64b042607c96363f7204f808f92b952d9cda54cee85650bc044e06e",
      },
      {
        path: "server/ssr/composition.ts",
        sha256:
          "52e73477ee921e56e2ae98d144237653b7b7f998b92bfcd9fbbbb37c12d07cf7",
      },
      {
        path: "server/ssr/config.ts",
        sha256:
          "c19862f05a69b8d82f5c6cb622c62e0faa4588f55ac0b35e3e9f7d0a04edfc06",
      },
      {
        path: "server/ssr/document.ts",
        sha256:
          "d77df87941cb2a7afcaa4dbcf86e3f2133779fd164559146b822e13a1861e785",
      },
      {
        path: "server/ssr/documentCache.ts",
        sha256:
          "1440269c66eb065ebf5f7f92f64b558dbf0f4e92ccd0d578111786ef082a9ab6",
      },
      {
        path: "server/ssr/documentRuntime.ts",
        sha256:
          "2b8ae25f1a6db8734116359830c6a2985042b1c50a51e305f929206360ea9354",
      },
      {
        path: "server/ssr/publicSnapshot.ts",
        sha256:
          "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
      },
      {
        path: "server/ssr/renderer/process.ts",
        sha256:
          "84f522577c877eb72b9fe2c72ec93cbf9f8f1c300c13eea952dd57f2521f14e3",
      },
      {
        path: "server/ssr/renderer/protocol.ts",
        sha256:
          "ca67751dfa2161c38ddd6d47d9ae7046cd460c20f5a4b6aa38b903c23d6567ac",
      },
      {
        path: "server/ssr/renderer/rendererProcess.test.ts",
        sha256:
          "d924b92cffa8d4cee29da48420810aaf3b2eee997c532beb2a79dd53e58af0ab",
      },
      {
        path: "server/ssr/renderer/rendererProcess.ts",
        sha256:
          "98847b45239021966a69729f3fb02861bc27b320881d83297d3d38e276fc2395",
      },
      {
        path: "server/ssr/renderer/testProcessEntry.ts",
        sha256:
          "7331215bacbacd801867eec46b6cd755f8a6145e94289ba69d26f1a41184104e",
      },
      {
        path: "server/ssr/renderer/testRendererArtifact.ts",
        sha256:
          "0edd7b95edaaa06b05c0cb1bf3d59bce9c98d129145c231c88936a98e5ff53de",
      },
      {
        path: "server/ssr/telemetry.ts",
        sha256:
          "32000694029356fa766f3ddc88862a0d4d21525b41d568c6dd3b4e8d3296b26b",
      },
      {
        path: "server/typings/wsf.ts",
        sha256:
          "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
      },
      {
        path: "server/vite.config.ts",
        sha256:
          "d2022813c679cc441db3632b92856025ceff057967beaee8b84385ee898555d0",
      },
      {
        path: "server/vite.renderer.config.ts",
        sha256:
          "3bdfce792293f65bad7d02c6f8f0b1795dbf177e7e11c1bd210fb5128d13477d",
      },
      {
        path: "shared/contracts/notifications.ts",
        sha256:
          "7fde413b25cb345003b67591262e4b84973144126c2aba87e805bcd6c33e7329",
      },
      {
        path: "shared/contracts/publicApiOperations.ts",
        sha256:
          "18ab922a6fed4233ccf72c62f53042b4800e2e41c843a8f740197e8bb8a828ef",
      },
      {
        path: "shared/lib/notificationContracts.ts",
        sha256:
          "d49e8e32ac5947bee0067f489ed57700db45e790fa3a690490dc2efe699559bf",
      },
      {
        path: "shared/lib/ssrRoutes.ts",
        sha256:
          "b07f5f037d5745dfbc23a2dd9e2bc144032987b0abdb139415d6485589c7aec8",
      },
    ],
    expressRegistrations: [
      {
        chained: false,
        environment: "all",
        functionName: "createAddressSuggestionRouter",
        line: 26,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/addressSuggestions.ts",
        handlerExpressionsSha256:
          "2aba88f835330972264aebdd0ecd2ced8b0a1a29c6c3df04b57ad7a9f6f4777a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAddressSuggestionRouter",
        line: 33,
        method: "POST",
        paths: ["/"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/addressSuggestions.ts",
        handlerExpressionsSha256:
          "befe8d650182a510bb345ad08c6b15be0ce08e8db2dbfb7f3ef4396a6f7337b4",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 35,
        method: "USE",
        paths: [null],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "60943042199307416ef146d3f41eb9ffda727d38828024d55bab644a6efa8423",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 36,
        method: "USE",
        paths: [null],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "56da32d2b8887914b645580e96c0f568128493eb05c2e5d3b013152244428da8",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 38,
        method: "USE",
        paths: ["/users"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "8d5aae0d7981e4236fa76f40240d841dfc7609524e9e4d68051880b835d2243d",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 39,
        method: "USE",
        paths: ["/ads"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "0b5caba24e8d3278f3fd735cbdd71bdf2975f43ffb2eb0b7e1247fdd03509e08",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 40,
        method: "USE",
        paths: ["/leaderboards"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "729959400c0203efddd78535a215869f8a99909e1c3da3911e467bf9639e97b7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 41,
        method: "USE",
        paths: ["/operations"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "78e311eac5df38a8400292fc7f456bd9f926370d2c5e0fadd08b7bcd37406673",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 42,
        method: "USE",
        paths: ["/openai-cameras"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "be58ad27613059f569c30e7c35e7b6d92af21db6350c6031089b00482a0ab23a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 43,
        method: "USE",
        paths: ["/notifications"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "d497b3036f10ff1d895bdc03a8deeaeed11a22cb14da1f84c290cc931b895f93",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 44,
        method: "USE",
        paths: ["/content"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "15a67ddc9d474ba13ad92e222e2457911a2485e85179a89cd26edf388a758da1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 45,
        method: "USE",
        paths: ["/tickets"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "68e1752d70e70b2538c96868be1dbf7d9888f5657c02014b0e2bee948b7be24a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 46,
        method: "USE",
        paths: ["/terminal-locations"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "bf9b524983b5bac56166d0871a9fc72fac20fdc06a01c13a5e2f7c7acada3c3f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 47,
        method: "USE",
        paths: ["/features"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "7d9800553d410b59e2099db6b1ca6dca5a09d927cf8ca3e164fabd4706609ca2",
      },
      {
        chained: false,
        environment: "development",
        functionName: "<module>",
        line: 50,
        method: "USE",
        paths: ["/camera-detection"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "f95de93764969e4f1f8e087da233ce25dcde7e6390921f18a3eb06bd4c439162",
      },
      {
        chained: false,
        environment: "development",
        functionName: "<module>",
        line: 51,
        method: "USE",
        paths: ["/camera-detection"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "290ac344a2836d731e85161e62b64e0c343d1c819122259ce021a6ae66a42ac5",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 55,
        method: "GET",
        paths: ["/features"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "3f9776fbe18ec7e1454f263238fe9bcdf005bee256fa7541d0ed71c099f7cf54",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 60,
        method: "PUT",
        paths: ["/features"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "c3b3d7253880e489f9ebdec40095640e6fc977cf26a962a7e6eae7794c9e8b45",
      },
      {
        chained: false,
        environment: "test",
        functionName: "<module>",
        line: 78,
        method: "POST",
        paths: ["/__test/confirmed-safe-action"],
        receiver: "adminRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin.ts",
        handlerExpressionsSha256:
          "e8bca88183705ddfc6ae115f5dcf72793569ee068e74e336d873572b2d48b1ed",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 16,
        method: "GET",
        paths: ["/"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "6d5b4fb62ebee90dd67ae2e9a27fcabf0d263347b2e66c79145f3070dd606bf4",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 21,
        method: "PUT",
        paths: ["/global"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "51f636357785ef9af411d8e117a59d65b8d735e503ce13718751d3711bd05f53",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 39,
        method: "GET",
        paths: ["/campaigns"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "7fcff0db782abd7199850acd9b8bf99e6df43811f73ecff4c87e91c95abcdf30",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 50,
        method: "POST",
        paths: ["/campaigns"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "835ea542c11ee1872f8f251b2512b082dfc44ba77e3122eed43fa3c09ed40fb1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 72,
        method: "POST",
        paths: ["/campaigns/:id/end"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "45ad79166cbaf79878c372ad16aa65450b5917d47fc4fc6f0ab8d9b4968260ff",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 93,
        method: "GET",
        paths: ["/reports/inventory"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "5f282d48b5df9d31014b8036bf35a189719ae9a462b85b24c3c519b2fd2c2af9",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 110,
        method: "GET",
        paths: ["/reports/campaigns/:id.csv"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "61371173e81c6ae1ca06f774a55bc56cba32842d6b4916810b499d02da4e45bd",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 120,
        method: "GET",
        paths: ["/reports/campaigns/:id"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "753cce585b5e9e2fc8bd8bdfe618242863eef60dceb2dc6759e2726e2b4da4db",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 125,
        method: "GET",
        paths: ["/campaigns/:id/shares"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "2545455e4de67085339ad119f40e9769b772596c8655cdf192b4a9d2db8c39d1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 130,
        method: "POST",
        paths: ["/campaigns/:id/shares"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "c627651874afd4252bf98506ce7fcab94f2ef065b1c47030af67a867a3df1860",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 151,
        method: "POST",
        paths: ["/shares/:id/revoke"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "e78cdc513c1484ddcfe503578bb2fde06d43e97c2167398afbac893ba678003a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 172,
        method: "PUT",
        paths: ["/placements/:key"],
        receiver: "adminAdsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/ads.ts",
        handlerExpressionsSha256:
          "1bf05aa8dc43583e69da5f0e14bc51ace2446c8aea43a1cf1e63f3e8a4640811",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 70,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "383aef8f8265d7ae35afc0e12ff5a2faab840dd12db7c91f46f2bfe1e9644eae",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 74,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "6e7200071bd43d461a91b8c3bb2c2d2feed9e19ba3afcff70253a65c6d1572cb",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 107,
        method: "POST",
        paths: ["/crop-preview"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "df7bdc36b6c3c465a79b12c9b3b8f93ebb6f7f543084e1ddd819996472d73210",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 135,
        method: "GET",
        paths: ["/ai"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "134cce59559f6670e695eb16b0ae632cfdc89184ba4ac01bc1c43f9dab2e5a70",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 165,
        method: "POST",
        paths: ["/ai/runs"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "8e10bf349a02204274acce1b967070f70e19a3b8d162e1c26793ec024201a858",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 179,
        method: "GET",
        paths: ["/ai/runs/:runId"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "18f404678702bfae0a771a03beaac10f90499aa977371979b459e29e66a8bac1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 191,
        method: "GET",
        paths: ["/ai/runs/:runId/artifacts/:artifactId"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "e7fc2c9b8d37576f1c4f22374953eaa2fac1472c4d9f6dbbb530aba58893e3cf",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 212,
        method: "POST",
        paths: ["/ai/reset"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "f9abc9efa1b8d6d8b19f91555066cab8218ea565edadcc129de33b13529c723b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 230,
        method: "GET",
        paths: ["/ai/trial-reviews"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "d59477e307f8219aec433c8d66b734c58f25f1ba5531cc89809c4143de5751d6",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionAiRouter",
        line: 237,
        method: "POST",
        paths: ["/ai/trial-reviews"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/admin/cameraDetectionAi.ts",
        handlerExpressionsSha256:
          "210a4ff35aed6452db770ed941d30094114a038d95431620582680ece950439a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 19,
        method: "GET",
        paths: ["/"],
        receiver: "adminContentRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/content.ts",
        handlerExpressionsSha256:
          "6ada0641fc3d691bacbcff3b316b63f9390f5609c28d3d5d3795ac9b1d5aaa24",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 23,
        method: "POST",
        paths: ["/announcements"],
        receiver: "adminContentRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/content.ts",
        handlerExpressionsSha256:
          "bf928232f1dedfb83b158ca7eed4c47b3873e85240d40f8010230aae4e62cb89",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 42,
        method: "PUT",
        paths: ["/announcements/:id"],
        receiver: "adminContentRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/content.ts",
        handlerExpressionsSha256:
          "eabeef44e99bf96f1952d0e9dd3abd6fdb52fc7e095886728e91db6629d0c47f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 63,
        method: "PUT",
        paths: ["/maintenance"],
        receiver: "adminContentRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/content.ts",
        handlerExpressionsSha256:
          "b962458ef6517467a528fa1d1ca6e0db618f75cbd6bb02dcc64732954f6ee98e",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 82,
        method: "PUT",
        paths: ["/settings"],
        receiver: "adminContentRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/content.ts",
        handlerExpressionsSha256:
          "da53811d5876a699f4fecca6a8a01cd3a6f8e87bbdff11de2db0ebbf653f1b61",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 101,
        method: "PUT",
        paths: ["/crawler-policy"],
        receiver: "adminContentRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/content.ts",
        handlerExpressionsSha256:
          "02ad29bef66c55cf6e57b7a3953e7bcdb6d83c5d6939b2cb3f71776d10646108",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 120,
        method: "PUT",
        paths: ["/leaderboard-discovery"],
        receiver: "adminContentRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/content.ts",
        handlerExpressionsSha256:
          "252499f21f5605026952e0711e7853ea870b12b413fc2217a29eb088d1d1ab3f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "registerFeatureFlagRoutes",
        line: 25,
        method: "GET",
        paths: ["/leaderboards", "/automaticLeaderboardCheckins"],
        receiver: "adminFeaturesRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/features.ts",
        handlerExpressionsSha256:
          "1dfd23db32fa5ad91c5268013e7dd50409578bc48d317035623ab2d8bf6e4e3b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "registerFeatureFlagRoutes",
        line: 34,
        method: "PUT",
        paths: ["/leaderboards", "/automaticLeaderboardCheckins"],
        receiver: "adminFeaturesRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/features.ts",
        handlerExpressionsSha256:
          "1a97f2c2185819b49bf87c364484ff463a0e5e8871901df44b054f75843f4013",
      },
      {
        chained: false,
        environment: "all",
        functionName: "registerFeatureFlagRoutes",
        line: 58,
        method: "PUT",
        paths: [
          "/leaderboards/kill-switch",
          "/automaticLeaderboardCheckins/kill-switch",
        ],
        receiver: "adminFeaturesRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/features.ts",
        handlerExpressionsSha256:
          "d4d51260a8ec70375c8d6f82c4ffc12e1e5a6dbca1ff8a10b6de38fdd5e43d7b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 16,
        method: "GET",
        paths: ["/metrics"],
        receiver: "adminLeaderboardsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/leaderboards.ts",
        handlerExpressionsSha256:
          "0aa32fa9598e13e86863ec36b119afd0bdb2ee99b8a1ad19d31c4f85b858eb35",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 22,
        method: "GET",
        paths: ["/subjects/:subject"],
        receiver: "adminLeaderboardsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/leaderboards.ts",
        handlerExpressionsSha256:
          "da053f88e33f6ba41cd6d1c8f35b7ed6ac5b6b3a7145721ee5cd3f0fb4feb5f5",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 43,
        method: "DELETE",
        paths: ["/checkins/:id"],
        receiver: "adminLeaderboardsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/leaderboards.ts",
        handlerExpressionsSha256:
          "e16001bc2f60b0c3e2569000fb7eb092ed0aa06db8a45aaca98f4f420cf91782",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 56,
        method: "POST",
        paths: ["/subjects/:subject/hide"],
        receiver: "adminLeaderboardsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/leaderboards.ts",
        handlerExpressionsSha256:
          "4841fc234555d1aff136659f07a0c0d3be243796e185208281f6cf28783a343a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 74,
        method: "POST",
        paths: ["/subjects/:subject/opt-out"],
        receiver: "adminLeaderboardsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/leaderboards.ts",
        handlerExpressionsSha256:
          "8c0d35efd775b2062ff3d422d255df2249845113f743c8f4220f4ce42a44e3f7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 92,
        method: "POST",
        paths: ["/subjects/:subject/reset"],
        receiver: "adminLeaderboardsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/leaderboards.ts",
        handlerExpressionsSha256:
          "eb99fa2be2c852a4eb5036dc85f801ece2caaf87f527ad9956028c37a6a481ea",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 108,
        method: "POST",
        paths: ["/rebuild"],
        receiver: "adminLeaderboardsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/leaderboards.ts",
        handlerExpressionsSha256:
          "ae7a5c7749a616f49b9f1c56c7d3ae5e260e0b9d7b663f13b0655f9fd822bceb",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 7,
        method: "GET",
        paths: ["/"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "31dbe970dafadf9c0615fc9dac77bd6896a149b0a313fda5ec6123b1951ea220",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 20,
        method: "POST",
        paths: ["/pause"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "e32200163c0e20ab48a984f37796baa33d5eaeaa2efed34cdd0807bc5d4af125",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 33,
        method: "POST",
        paths: ["/resume"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "c89dbc0617892b0838b14a71897f8514cee5cd3c09f93bb0c5bd711b8b5c0156",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 104,
        method: "POST",
        paths: ["/broadcast/preview"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "6782cc763ff04e8f92420a132e682691805d94857eb9973c47ab160b9ae6accb",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 107,
        method: "POST",
        paths: ["/broadcast/send"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "31327a9b816dbf8aa902f55b9515bd512c59b81bdedbd6eca820b3ecaf4c3591",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 116,
        method: "POST",
        paths: ["/targeted/:subject/preview"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "c78542cae348262943e41ee88e7e6f4c6b6e3e9a17873f94aba0031603a4ea77",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 121,
        method: "POST",
        paths: ["/targeted/:subject/send"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "ab4065d2d6e0ad37c5c3119267ba82597e62614fb8f16077648fd0d9836154d0",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 134,
        method: "POST",
        paths: ["/test/preview"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "1f3250d7520254e3323f60fecc7a3893b23d40a6e0943d02a2935061c96c264c",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 137,
        method: "POST",
        paths: ["/test/send"],
        receiver: "adminNotificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/notifications.ts",
        handlerExpressionsSha256:
          "23309eff4cf3365e4610097d0df7c295677f1f5c5703ae44a5dc5f8d5325c154",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 6,
        method: "GET",
        paths: ["/"],
        receiver: "adminOpenaiCamerasRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/openaiCameras.ts",
        handlerExpressionsSha256:
          "b1111592a78734a5c931e4b7dcfc2069a774d319163272be140418f2a7f46da4",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 10,
        method: "GET",
        paths: ["/"],
        receiver: "adminOperationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/operations.ts",
        handlerExpressionsSha256:
          "0d76f3db22f0e75a08ade2fa35d1589ac7004b901442fec8182b6ec39f15a47e",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 26,
        method: "POST",
        paths: ["/:operation/run"],
        receiver: "adminOperationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/operations.ts",
        handlerExpressionsSha256:
          "0a8e355773525767f9204ee4aec7e25b8bda682f1c7f97292ecd0077a6f59d8b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 13,
        method: "GET",
        paths: ["/"],
        receiver: "adminTerminalLocationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/terminalLocations.ts",
        handlerExpressionsSha256:
          "4ce459ac112229bfdd556f622ed4940e1d8ba9044fbe6e1505e31388412b6feb",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 22,
        method: "PUT",
        paths: ["/:terminalId"],
        receiver: "adminTerminalLocationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/terminalLocations.ts",
        handlerExpressionsSha256:
          "f6261617d53a25840c74abcada82f5b3995f90d04ea069786781077697ae9355",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 8,
        method: "GET",
        paths: ["/"],
        receiver: "adminTicketsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/tickets.ts",
        handlerExpressionsSha256:
          "4b560d54abcddf1fd6ee5c656c79367a204b0741e8483fb55fb391852a5f59c3",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 14,
        method: "PUT",
        paths: ["/settings"],
        receiver: "adminTicketsRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/tickets.ts",
        handlerExpressionsSha256:
          "8bbb79aeb443e8aaf0c1d43446ada9d0950aa781607a14d77813201845a77442",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 11,
        method: "GET",
        paths: ["/"],
        receiver: "adminUsersRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/users.ts",
        handlerExpressionsSha256:
          "c867631c3d886c150d4c19acb90d6451098f00a03e693bd9e7ddb78f5609adb3",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 27,
        method: "GET",
        paths: ["/lookup"],
        receiver: "adminUsersRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/users.ts",
        handlerExpressionsSha256:
          "21f6ee7ecd952f7d8e2279268abec4ee45c1df9b2bd7f5a652d49a670383b1cf",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 58,
        method: "DELETE",
        paths: ["/:subject"],
        receiver: "adminUsersRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/users.ts",
        handlerExpressionsSha256:
          "cddac1b4441fa3c6c9eccbfab32ce86359643804af9e778fe8aab8ab1b92c1af",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 73,
        method: "POST",
        paths: ["/:subject/force-sign-out"],
        receiver: "adminUsersRouter",
        receiverKind: "router",
        source: "server/controllers/api/admin/users.ts",
        handlerExpressionsSha256:
          "da071a9d675510fe8b1b27f4338bc3d19fa2162815797d8e4f4a3bc86ba182a8",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 30,
        method: "USE",
        paths: [null],
        receiver: "adsRouter",
        receiverKind: "router",
        source: "server/controllers/api/ads.ts",
        handlerExpressionsSha256:
          "7a896244b7e66fe4aaddae0cdf6cce759c43bf7b3251941a6f5ab21d26b9ea26",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 56,
        method: "POST",
        paths: ["/exposures"],
        receiver: "adsRouter",
        receiverKind: "router",
        source: "server/controllers/api/ads.ts",
        handlerExpressionsSha256:
          "d80a4d61b8d764810e3fe5f343edddbfbad9f10d02f960216a401b307d1f69db",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 76,
        method: "POST",
        paths: ["/measure"],
        receiver: "adsRouter",
        receiverKind: "router",
        source: "server/controllers/api/ads.ts",
        handlerExpressionsSha256:
          "4164d4efa1d854029ad7381ce36690cf2c791e9e2caec3ac209ac621eca5c49a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 103,
        method: "POST",
        paths: ["/click"],
        receiver: "adsRouter",
        receiverKind: "router",
        source: "server/controllers/api/ads.ts",
        handlerExpressionsSha256:
          "92bc97180fffff674e2ac8914bad0c0a725de776532fbbe024a4f55cb599c61e",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerPageRouter",
        line: 226,
        method: "GET",
        paths: ["/", "/editor", "/ai", "/benchmarks", "/capture"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "efc95fc8f3810a439adfd034faa27c4e8341de49a2fc5d6fcce7d2ff3d53fac9",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 247,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "e5b3237e4b083561e5d17a542d0f69cbdff092719c18646a7175f48e187031d7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 250,
        method: "GET",
        paths: ["/camera-detection-areas.json"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "811ee4e253970977fb5a6c86c53df7ea37ec3090cfc1f37b9506a48ef972d64a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 255,
        method: "GET",
        paths: ["/camera-display-overrides.json"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "3089112e7f6d3aeebbb754498a7e9235d00515efb44bb84a9b26aa5acfada1dc",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 262,
        method: "POST",
        paths: ["/save-annotations"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "388e2355d181b080e868b0089da8296bbd16e82272c9d2896ed47c9835924319",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 280,
        method: "GET",
        paths: ["/camera-benchmark.json"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "eeaaaf723be03513cc6bd50a2d6ecb88cbf93faeef3d1c384f9ee49bf6f4f122",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 287,
        method: "GET",
        paths: ["/camera-benchmark-labels.json"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "111120677e3dc5ec440a1ad517082a2681150850a7a5085aa8904050f83adef3",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 294,
        method: "GET",
        paths: ["/capture-runs"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "b46fab024ff40528d8374f8c206985c5ae05f7768ba2f8b5fe563675a0f3f0f0",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 299,
        method: "POST",
        paths: ["/capture-runs"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "ede4dc988ca89409cb3e5fb559597e94ea0e1bb873ea97487c68bd44f7d285da",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 318,
        method: "POST",
        paths: ["/capture-runs/:sessionId/stop"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "faf4a519506d2c033a7788fe8a6acf2c22a4d0830d8552fc785846ba36c99527",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 330,
        method: "POST",
        paths: ["/capture-runs/:sessionId/import"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "c072d2bf2b1b88d7fd5f398d6faaa4bce0bc4c1fa93456c413d219e106d0db88",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 345,
        method: "DELETE",
        paths: ["/capture-runs/:sessionId"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "0d88ba288ef34ba6a4d1337379011207b10f1598517956334b0c0f46c2c4fdee",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 357,
        method: "GET",
        paths: ["/camera-benchmark-frame/:filename"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "07139395932e7263f2e0e77f35e83ea846843ee1dc943851e30ccb19b787c8b7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 374,
        method: "POST",
        paths: ["/save-benchmark-labels"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "33b22935873c7410fb62bd92fd1be43d46a251bc00b444fd86d34a53d4373b5b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createCameraDetectionDebuggerRouter",
        line: 398,
        method: "POST",
        paths: ["/detect-current-image"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/cameraDetectionDebugger.ts",
        handlerExpressionsSha256:
          "4da7246512d633a2f6c7d0915a32acbe886db635aa5544cb7c6d8a7e6662d5b0",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 19,
        method: "GET",
        paths: ["/line-detection"],
        receiver: "cameraRouter",
        receiverKind: "router",
        source: "server/controllers/api/cameras.ts",
        handlerExpressionsSha256:
          "c1b89fafb55a162fea9b615265d48d74d7c559c8164d5de994e7519c46cfc81f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 35,
        method: "GET",
        paths: ["/frames"],
        receiver: "cameraRouter",
        receiverKind: "router",
        source: "server/controllers/api/cameras.ts",
        handlerExpressionsSha256:
          "80e7d3c13a93f3ccb3ba790d171e1c2fa795d59da6d0894b70dee6a673435b9b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 9,
        method: "USE",
        paths: ["/camera-detection"],
        receiver: "debugRouter",
        receiverKind: "router",
        source: "server/controllers/api/debug.ts",
        handlerExpressionsSha256:
          "c8b21debf80d4e731b3b4c195b04828e69afcb2c379d177da8463e0bc03f0284",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 22,
        method: "POST",
        paths: ["/alert"],
        receiver: "debugRouter",
        receiverKind: "router",
        source: "server/controllers/api/debug.ts",
        handlerExpressionsSha256:
          "1b28dc29fc3005871eb0fd31b62939a512a03c0452aa1b85556bd56159c458a3",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createFareRouter",
        line: 158,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/fares.ts",
        handlerExpressionsSha256:
          "501008f021dc29a98e4e3cfad3220b3c055e2827aa1ad6826e3322c534ae0cf2",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createFareRouter",
        line: 159,
        method: "GET",
        paths: ["/catalog"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/fares.ts",
        handlerExpressionsSha256:
          "f1aff93e9ab76a975b42be98d2977f52e0c08f1b80f15ab109da7c23034bde43",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createFareRouter",
        line: 177,
        method: "POST",
        paths: ["/quote"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/fares.ts",
        handlerExpressionsSha256:
          "935ce75128c05747f63b26a7fe65685b2dad06deb476627f09e6b311dfe960cf",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 13,
        method: "GET",
        paths: ["/"],
        receiver: "featureRouter",
        receiverKind: "router",
        source: "server/controllers/api/features.ts",
        handlerExpressionsSha256:
          "9b169efa67173d170e25b0670ba5a6bccac50c32c281a0d39110aa6ee78763bd",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 18,
        method: "GET",
        paths: ["/me"],
        receiver: "featureRouter",
        receiverKind: "router",
        source: "server/controllers/api/features.ts",
        handlerExpressionsSha256:
          "0e80ff28506c27ce435d571b66dc2f9341d9c28830c80f34833dc0d4f66fb786",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 39,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "20f04cc218ab1ad0c861feaf978624ed2f4e73304904a230af8d9d1140b4055f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 40,
        method: "USE",
        paths: ["/ota"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "4caa3fb89ec309ea89ef2028fbcf6c95100ae5861214023bcea83ca2bb2416b1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 43,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "9cabeb307a8943674b62d4bd6f609d68fbcfb03895f56eb260a5e9fe08f98bae",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 44,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "d1665d3dd516003e6ab2facdc16e309fe8c8cc64de04c515a8e54abc81641035",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 45,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "c70945702b4167ac6f059bef725f53c1af36e3611efdb01f6435e15119dbdd3a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 46,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "a5131eaa46e9cf867047f35f2eddd697c3d2096c61e4489682ba511e9164db89",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 47,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "ecf34af54c8d115a535dcc78a0a0e4d14fd1d6464fb5c934236f7557dba7f6d7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 49,
        method: "USE",
        paths: ["/cameras"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "bff554627dc8701794a87fb73686879d2cca1d74a4285ec4487a5dbe7c267071",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 50,
        method: "USE",
        paths: ["/ads"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "4cf86ef7f325f82667c48edd9351bb0c6f4a2e988a4f7de01c0a69377deee105",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 51,
        method: "USE",
        paths: ["/vessels"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "6078238bcc1404fabe14be4807860163e45dce32f1d5a36baf6831ab939737e1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 52,
        method: "USE",
        paths: ["/terminals"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "588dbfc4d3c80b9821e99a437083c4a7876d64ed42867e03fed6a2a26881aadd",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 53,
        method: "USE",
        paths: ["/schedule"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "5bc6f1f33765bc7a64442edf1a6430cdce3cdb5fa303d641ae5f141d35bcc70f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 54,
        method: "USE",
        paths: ["/weather-advisories"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "fb2d92bf1fc86c5edae76c8d98d8d200a94a66fa2005ff2e2e914c04fe82a4e5",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 55,
        method: "USE",
        paths: ["/sailing-recommendations/address-suggestions"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "19bf31385eac3b619ec040921dbd04d2224ac86d6eb2235c9d5b0f4df9df74ef",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 59,
        method: "USE",
        paths: ["/sailing-recommendations"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "b1f810864efeb97d9a44a57792381566f119409cb393cec5a1f66a19d8ed30a8",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 60,
        method: "USE",
        paths: ["/fares"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "c2bb3e1519975e61a7b7e7673bfb5fcff52477b769027511b6d24814b99314fb",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 61,
        method: "USE",
        paths: ["/features"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "d998e9bebb22bd4c16bba751a539f6fbfc41fe385897a1d3e1b4fa57ba8e7a13",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 62,
        method: "USE",
        paths: ["/tickets"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "66764db91b203771f4695f623ce4174b65124a94107eee0c987c0e4f22241b30",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 63,
        method: "USE",
        paths: ["/leaderboards"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "90d494c665b37e4e9d5f50a419e5798f5bab9fcc2df8438b58376927b4168af6",
      },
      {
        chained: false,
        environment: "development",
        functionName: "<module>",
        line: 65,
        method: "USE",
        paths: ["/debug"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "a59c365a58a5b1d62304b273e7e4b0032398b85bea7acf6f070ee152fe0c8b66",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 68,
        method: "USE",
        paths: ["/admin"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "04e20f51a1cf5eedf6955bd94598bf6ad91b03e08849346caa0d3843df7b573c",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 69,
        method: "USE",
        paths: ["/ios-migration"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "c0a8459af44b1864aa25ab083db217f77837a7c74c6d08e4d523821826ec6bae",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 71,
        method: "USE",
        paths: ["/notifications"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "baf35058f74e2077371d58578e183c3c89715a4dbcd0287814f5b32be01cd477",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 72,
        method: "USE",
        paths: ["/user"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "8372f9e5efee8f085af89abbb08bf830690bbd9111451d2519895cdc4ca64e53",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 73,
        method: "USE",
        paths: ["/supporter"],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "d4f8e9849d718bd594e54741b04fe7ad2a3d31ae9f8bcd933c4f0c83da4a15cc",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 75,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "758760be23b1c43f0fca9c721c2ead50dc2f23fbbde44c277df57fced6405210",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 76,
        method: "USE",
        paths: [null],
        receiver: "apiRouter",
        receiverKind: "router",
        source: "server/controllers/api/index.ts",
        handlerExpressionsSha256:
          "3665df762953b128fd8945c16a9473dbe34613523157c24890e772d3bd63ec59",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createIosMigrationRouter",
        line: 247,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/iosMigration.ts",
        handlerExpressionsSha256:
          "25019b9be3a822daac5f56e3c1925d50736efd5aa232667d3ffb472d237f7660",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createIosMigrationRouter",
        line: 248,
        method: "GET",
        paths: ["/status"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/iosMigration.ts",
        handlerExpressionsSha256:
          "9be327b2390e27a31a34b29133998154c42cac2a1c1d945e81cef1f6ee90dd51",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createIosMigrationRouter",
        line: 249,
        method: "POST",
        paths: ["/verification-email"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/iosMigration.ts",
        handlerExpressionsSha256:
          "acb3ed297c003f674e1b3bb2e1f4b3f00c44458fbf51975a1842d5d99e696686",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createIosMigrationRouter",
        line: 260,
        method: "POST",
        paths: ["/link"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/iosMigration.ts",
        handlerExpressionsSha256:
          "ce14f23cecaa6f98169d85c8b4b78b3a19c405ea3e26cae7814287f7041cc4ad",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 361,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "5ee75610364c02f90ecfb3d3618d4225e7dc6d9b68dd052d4da3e5897377a4b4",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 367,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "d72e141add7eb64fdf015f2628ae38b0060f68cd60b8708dd9db2a7a7725a452",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 389,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "20ed7a080cf529dc9a940228f95988aa8725c6f4688b031a68d537d6a814e1e8",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 400,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "d17198686048d34bc94430dc3a913ddf7c56ac4c3edb97578b1ffe8d594dd9c8",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 626,
        method: "HEAD",
        paths: ["/config"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "8fd8e90dd373ccbb8b876db3bd3d806b3d1a66a3da04b34caa011fd6cd73dda7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 630,
        method: "HEAD",
        paths: ["/status"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "8fd8e90dd373ccbb8b876db3bd3d806b3d1a66a3da04b34caa011fd6cd73dda7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 634,
        method: "GET",
        paths: ["/config"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "b312b3ee3f252e44bc88f280838ef2256c24d2ac199c454e6ff4444259187c1d",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 643,
        method: "GET",
        paths: ["/status"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "3106fdd6fe959f2632c33af8270adc9b1f48b461d81d498f53377941e6475816",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 652,
        method: "POST",
        paths: ["/candidates"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "b2d122a4854c8fe814d471618e1c5a7a8d384d9122ae8a4331085f36232b388b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 665,
        method: "DELETE",
        paths: ["/enrollment"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "8f343d059b155626ed99b4734e761411ca7f897a0c4a491119f3346328cacc2a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 676,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "40839ea4bfb52343a9a47a79a5adb6d4f73b48916952984afe0bdb32d09fe3b3",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAutomaticLeaderboardNativeRouter",
        line: 714,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/leaderboardAutomaticNative.ts",
        handlerExpressionsSha256:
          "0a8eb0302b1653322998acfedf2f63be59e20480fc8123060bcf4c30c4995fdf",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 246,
        method: "GET",
        paths: ["/terminals/:terminalId"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "4eadf95f8c83f9f5f54bd98aa92c509a64e27567456f264b73e8dad3fc6535ab",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 264,
        method: "GET",
        paths: ["/vessels/:vesselId"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "0f372cca1fe3e28f2967708a2c5d3158f564e7b63579213340dffa1dff30c241",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 283,
        method: "USE",
        paths: [null],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "923a4e153811360019e9ef5cbd5fae713d953792698375e54c13614cb474f79d",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 286,
        method: "USE",
        paths: [null],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "383aef8f8265d7ae35afc0e12ff5a2faab840dd12db7c91f46f2bfe1e9644eae",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 292,
        method: "POST",
        paths: ["/automatic/disable"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "378c65a3b96da23c2357a3fb0e0a9f1e670333ac1d7b52466348e088eb5f5e0f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 315,
        method: "USE",
        paths: [null],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "2aada7b973b3294277241df897fe259c21d1bc9dbc4b1cb466ffb9bd462ffa24",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 325,
        method: "USE",
        paths: ["/automatic"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "e35317c95235566f22596f283d60d21c942e49abf9595a9493790e7e112a13cc",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 351,
        method: "POST",
        paths: ["/automatic/enrollments"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "7df60f7060707e7cd83b130f8a416baf20d5f916afe3d232bb2c3f049034836f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 370,
        method: "GET",
        paths: ["/automatic/enrollments"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "3787be2cdeb1e81ba313ce74851e9f43d3972020db0750233c0af6c9b4979a8f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 383,
        method: "PUT",
        paths: ["/automatic/enrollments/:enrollmentId/health"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "b558ec0d0fd221999ede7cc50b44305b4700cc0d2c467d9b390f05c2e62821fd",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 409,
        method: "POST",
        paths: ["/automatic/enrollments/:enrollmentId/rotate"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "17e94120e8ca5e2f2282171a4fbe63059082e570033164e906638a19afde5ed2",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 435,
        method: "POST",
        paths: ["/automatic/enrollments/:enrollmentId/rotation/acknowledge"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "598e26344d94b83ff08210ef827f40417d625196ba5c807635e1a27f38a77357",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 461,
        method: "DELETE",
        paths: ["/automatic/enrollments/:enrollmentId"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "9329d5f80307c0ad54f3fac49eed7143b30e18a404077a0a3e467ac006ee31d7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 478,
        method: "DELETE",
        paths: ["/account"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "1cd7996fd910325ab28930537a5eec3747d743de49820b00cb8c05037f525d0c",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 485,
        method: "GET",
        paths: ["/checkins/terminals/:terminalId/status"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "f4fd8930bf5b9f13ca9ac9631cee2be6f1680d64232957e09c1da8289cc90e7b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 501,
        method: "GET",
        paths: ["/checkins/vessels/:vesselId/status"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "dea706f3d7594fdfceff3432c3359b937f51c8f7c88a57b69504a0f1f7a67a13",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 521,
        method: "POST",
        paths: ["/checkins/vessels"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "c824dcf73987d8532702fb4c8bb72d1ac6844b7ceb016850934e43f32c47a051",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 615,
        method: "GET",
        paths: ["/preferences"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "df48b3d2757b08bdf3efb85975935bafeb6390b98fd27b7137aceb6814ad3c90",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 622,
        method: "PUT",
        paths: ["/preferences"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "06e92372bf9817a9af1f3a891cf1ece7b4912a05aa59a56d27b9d5e4e8a38e47",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 719,
        method: "POST",
        paths: ["/presence/terminals"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "5438a90da510c9f46fd19ed1eebef6064d85d6a363a2fdf2d730b894dfe11aca",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 816,
        method: "POST",
        paths: ["/checkins/terminals"],
        receiver: "leaderboardRouter",
        receiverKind: "router",
        source: "server/controllers/api/leaderboards.ts",
        handlerExpressionsSha256:
          "20a990a239946667d5775da9d65f15efcf75b84b14d6ed918d7b84fe6ac82c85",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 47,
        method: "USE",
        paths: [null],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "2b581f1086440b5746ba38b865af35cbe92f1d6f23cab1c3ef7402b42d6cfc84",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 101,
        method: "POST",
        paths: ["/registration-challenges"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "fdc844de89d01e1e8e212dfb90f0302ca4024226f3e8a3176988e5eda78f5fd9",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 116,
        method: "POST",
        paths: ["/registration-challenges/confirm"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "0790c5930e03a9c721959080f08ec038f72b9738a9eaba047299af2b72cd2f21",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 129,
        method: "GET",
        paths: ["/installation"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "d61b6e70c3235bba089af667e754ffc62ac63b96055e6062778d6fb258c77a9c",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 137,
        method: "PUT",
        paths: ["/installation"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "f76f16b51b3342a58537e4b902bf8e8314064cca672b466e79c567bf5b478d57",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 150,
        method: "DELETE",
        paths: ["/installation"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "84a9da86c5c21972b80d7479fdd29640da1a4dd07c933a8d660016218094ff1e",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 162,
        method: "PUT",
        paths: ["/account"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "b4b6eb2e22c6b087a2251710b7eb73ad53dfd7f21979198856b5266e98abf4fd",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 179,
        method: "DELETE",
        paths: ["/account"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "9fdd789970b2bc2a036f6eda751a601b2f8ab50f99eb405bb3a1a2e824dc4ed7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 191,
        method: "PUT",
        paths: ["/current-trip"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "9f488c4e02992e520e05d790054b7e3fab60164903a80254428df0355fcc3e93",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 204,
        method: "DELETE",
        paths: ["/current-trip"],
        receiver: "notificationsRouter",
        receiverKind: "router",
        source: "server/controllers/api/notifications.ts",
        handlerExpressionsSha256:
          "6321d556c6ac6812dfafe51a3c30c07b0ab61f1cfc3e029f6bc3fcc04dfb724b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 8,
        method: "POST",
        paths: ["/manifest"],
        receiver: "otaRouter",
        receiverKind: "router",
        source: "server/controllers/api/ota.ts",
        handlerExpressionsSha256:
          "63ad433b967cd9303fb8be84025bbfc2438e8f41d5760cbf142f00158743cb65",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createSailingRecommendationRouter",
        line: 50,
        method: "POST",
        paths: ["/", "/v2"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/api/sailingRecommendations.ts",
        handlerExpressionsSha256:
          "216d06eae7ad4fa263474aff34b83ebcaa5945fd41b3293b11160fb4464007d2",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 20,
        method: "GET",
        paths: ["/:departingId/:arrivingId", "/:departingId/:arrivingId/:date"],
        receiver: "scheduleRouter",
        receiverKind: "router",
        source: "server/controllers/api/schedule.ts",
        handlerExpressionsSha256:
          "c1032af285b998b985fc0f93141c0c7885dab5d128e7fe0d1d78da2b5a3cdf4b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 38,
        method: "POST",
        paths: ["/:departingId/:arrivingId", "/:departingId/:arrivingId/:date"],
        receiver: "scheduleRouter",
        receiverKind: "router",
        source: "server/controllers/api/schedule.ts",
        handlerExpressionsSha256:
          "81a5ebfa0beb51693302eafc553f2a9daa60fa47da110eac3d9751c8326d5b7a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 15,
        method: "USE",
        paths: [null],
        receiver: "supporterRouter",
        receiverKind: "router",
        source: "server/controllers/api/supporter.ts",
        handlerExpressionsSha256:
          "7a896244b7e66fe4aaddae0cdf6cce759c43bf7b3251941a6f5ab21d26b9ea26",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 24,
        method: "GET",
        paths: ["/"],
        receiver: "supporterRouter",
        receiverKind: "router",
        source: "server/controllers/api/supporter.ts",
        handlerExpressionsSha256:
          "65b9d45a5b33711b4097bc4612d9893e30710b6e7593146de5a5902e81d4d9f1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 44,
        method: "POST",
        paths: ["/reconcile"],
        receiver: "supporterRouter",
        receiverKind: "router",
        source: "server/controllers/api/supporter.ts",
        handlerExpressionsSha256:
          "0901000b42285431e8483950cb8a1cd44c20872dd368819b35e8f1062893029d",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 72,
        method: "PUT",
        paths: ["/preferences"],
        receiver: "supporterRouter",
        receiverKind: "router",
        source: "server/controllers/api/supporter.ts",
        handlerExpressionsSha256:
          "f746aea6ad1980dc932f2b80c2375274b153d3a29ecf01087ad52d0d61d3e9be",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 98,
        method: "POST",
        paths: ["/management"],
        receiver: "supporterRouter",
        receiverKind: "router",
        source: "server/controllers/api/supporter.ts",
        handlerExpressionsSha256:
          "0d121057b77f52fb1f9ea022d730b0860caaaafb879af0bd527ebe9a65af80c4",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 15,
        method: "GET",
        paths: ["/bulletins/freshness"],
        receiver: "terminalRouter",
        receiverKind: "router",
        source: "server/controllers/api/terminals.ts",
        handlerExpressionsSha256:
          "d9592bd2c1c80e269c93923208a900bb586aaf7a60c8175b4299acd8d7d6ac8a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 19,
        method: "POST",
        paths: ["/bulletins/refresh"],
        receiver: "terminalRouter",
        receiverKind: "router",
        source: "server/controllers/api/terminals.ts",
        handlerExpressionsSha256:
          "5a4d1ac0f3e31bfd29ae6f429111edf71a0fc4cfb2a017d53cee90c3d4ee7730",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 41,
        method: "GET",
        paths: ["/"],
        receiver: "terminalRouter",
        receiverKind: "router",
        source: "server/controllers/api/terminals.ts",
        handlerExpressionsSha256:
          "48b04fefe44b5a09d38680705667f9beb825a805494a4c94b3cedf84cc63e648",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 45,
        method: "GET",
        paths: ["/:terminalId"],
        receiver: "terminalRouter",
        receiverKind: "router",
        source: "server/controllers/api/terminals.ts",
        handlerExpressionsSha256:
          "1583fdc3bfc525f6331e7c07419755772b8d2d985779476b70ff5790eac8387a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 8,
        method: "GET",
        paths: ["/:ticketId"],
        receiver: "ticketRouter",
        receiverKind: "router",
        source: "server/controllers/api/tickets.ts",
        handlerExpressionsSha256:
          "7bfabcfd27def73e65c8c8ae82ce2c7155c0b228392586784ea5347b0e78cf97",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 33,
        method: "DELETE",
        paths: ["/:ticketId"],
        receiver: "ticketRouter",
        receiverKind: "router",
        source: "server/controllers/api/tickets.ts",
        handlerExpressionsSha256:
          "44a0bf4c5f46cfe32aac6b1ce8c534b718fe7f3b4620af9d99ec1b35a6f44d9b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 160,
        method: "GET",
        paths: ["/email-verification"],
        receiver: "userRouter",
        receiverKind: "router",
        source: "server/controllers/api/user.ts",
        handlerExpressionsSha256:
          "78dd19fd6f1050df9e7c68d2b43c9e10cb03e39e8bc34638808c9e13d4687142",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 161,
        method: "POST",
        paths: ["/email-verification"],
        receiver: "userRouter",
        receiverKind: "router",
        source: "server/controllers/api/user.ts",
        handlerExpressionsSha256:
          "2780f17890a58ae6023d1703ee59240fa8c795614b702e8fe228c96c7df7551c",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 279,
        method: "GET",
        paths: ["/"],
        receiver: "userRouter",
        receiverKind: "router",
        source: "server/controllers/api/user.ts",
        handlerExpressionsSha256:
          "36b86ec98a075e0fe3ffc3de0caedb700df71040a077f35d20f2899bc5dbbb64",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 310,
        method: "POST",
        paths: ["/tickets"],
        receiver: "userRouter",
        receiverKind: "router",
        source: "server/controllers/api/user.ts",
        handlerExpressionsSha256:
          "48da3974ce45dbb6d7bb94eb7314e44686b602a6f9cb7c5887daca9619d91457",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 346,
        method: "POST",
        paths: ["/"],
        receiver: "userRouter",
        receiverKind: "router",
        source: "server/controllers/api/user.ts",
        handlerExpressionsSha256:
          "12fd66f11c349ae8300960e26edcbe19816673465308d11ae0c11d1b5d642691",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 418,
        method: "DELETE",
        paths: ["/"],
        receiver: "userRouter",
        receiverKind: "router",
        source: "server/controllers/api/user.ts",
        handlerExpressionsSha256:
          "a99498c8d2b5fe74a789b9114dd070059437875b53523c1a20bd227bb6895219",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 13,
        method: "POST",
        paths: ["/refresh"],
        receiver: "vesselRouter",
        receiverKind: "router",
        source: "server/controllers/api/vessels.ts",
        handlerExpressionsSha256:
          "1ff3e21542174732112afe0c843b394aeecc5853be5094b496147bde63f07a13",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 29,
        method: "GET",
        paths: ["/snapshot"],
        receiver: "vesselRouter",
        receiverKind: "router",
        source: "server/controllers/api/vessels.ts",
        handlerExpressionsSha256:
          "5359e19781f1586a9f1863b5a120698e7098e33f65ed283b72529e41c7f2a606",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 33,
        method: "GET",
        paths: ["/"],
        receiver: "vesselRouter",
        receiverKind: "router",
        source: "server/controllers/api/vessels.ts",
        handlerExpressionsSha256:
          "f5d50eaff2735e3d1e5e901ff72f1f74553c6bcd25a3d656a14472f9ce8eb483",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 37,
        method: "GET",
        paths: ["/:vesselId"],
        receiver: "vesselRouter",
        receiverKind: "router",
        source: "server/controllers/api/vessels.ts",
        handlerExpressionsSha256:
          "50de956a381f656b56a02404c24ef6f29aa6ca79f76a7c17e252b4d958fd7181",
      },
      {
        chained: false,
        environment: "all",
        functionName: "<module>",
        line: 37,
        method: "GET",
        paths: ["/:departingId/:arrivingId"],
        receiver: "weatherAdvisoriesRouter",
        receiverKind: "router",
        source: "server/controllers/api/weatherAdvisories.ts",
        handlerExpressionsSha256:
          "fee75224122019a83bb4d4e21036435158a2f7e38530077c58e77e63f33a794a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createRevenueCatWebhookRouter",
        line: 96,
        method: "POST",
        paths: ["/production"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/revenueCatWebhook.ts",
        handlerExpressionsSha256:
          "e76ab5e09a6da4df79767c6baca4db481f5e04e3fcb4c24cf9915f407a764a2a",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createRevenueCatWebhookRouter",
        line: 97,
        method: "POST",
        paths: ["/sandbox"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/revenueCatWebhook.ts",
        handlerExpressionsSha256:
          "3e656387d97f448f28264cc034d0b8ee021fe51e578b226a6015892ea6950fb7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createLegacyAdReportRedirectRouter",
        line: 348,
        method: "USE",
        paths: [null],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "d2b6fc57e48281bff081d30a9f137b579828ed658f36024341ed5476559b292f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createLegacyAdReportRedirectRouter",
        line: 356,
        method: "GET",
        paths: ["/"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "01ac086396a9cd7343a02f70f629b48348dba1e98a987b7284a45e5bd590ba1f",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createLegacyAdReportRedirectRouter",
        line: 360,
        method: "GET",
        paths: ["/legacy-ad-report-redirect.js"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "07f6397aceecfcff8ad3ee6e10463fcf06cea6c8b50c4bae2411316304e8d221",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAdReportRouter",
        line: 378,
        method: "GET",
        paths: ["/"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "c54c87d4793a6981b36b6eacf8bcb65b68e656f565f49157ae8ed04251e6d0a7",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAdReportRouter",
        line: 382,
        method: "GET",
        paths: ["/report.css"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "9554cf7ca983674b5521b4c2d0dc9a47cb8f71c6a70071ad0b4ca98005ef0597",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAdReportRouter",
        line: 386,
        method: "GET",
        paths: ["/report.js"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "909c541cea313939d726c18b036f001f6b5c7dd2bb33132e1e047cbda93e5e19",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAdReportRouter",
        line: 390,
        method: "POST",
        paths: ["/report-data"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "12fcddb05eeaa962cb3d84b60375e30ad2bee582d9101feff8b5e415a2b2c1ee",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createAdReportRouter",
        line: 405,
        method: "POST",
        paths: ["/report-export"],
        receiver: "router",
        receiverKind: "router",
        source: "server/controllers/static/adReports.ts",
        handlerExpressionsSha256:
          "96596bd2b07a6ec695155b5fa0ae5c337cadbc1c0da358f91545722dcc233748",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createBrowserRouter",
        line: 241,
        method: "GET",
        paths: ["/index.html"],
        receiver: "browserRouter",
        receiverKind: "router",
        source: "server/controllers/static/browser.ts",
        handlerExpressionsSha256:
          "258bb4d811aabb38d43474366b4d5337295db7a1dda7b22640dc4265b6389574",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createBrowserRouter",
        line: 251,
        method: "GET",
        paths: ["{*path}"],
        receiver: "browserRouter",
        receiverKind: "router",
        source: "server/controllers/static/browser.ts",
        handlerExpressionsSha256:
          "4e03f4c1b99db064cc99960b3c541002ef675923da5b1fe4d858c28765d4e3b4",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticPolicyRouter",
        line: 69,
        method: "GET",
        paths: [
          "/robots.txt",
          "/sitemap.xml",
          "/llms.txt",
          "/openapi.json",
          "/.well-known/security.txt",
          "/.well-known/assetlinks.json",
        ],
        receiver: "policyRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "ea1793726ca2b4e68785de9fa1a82cca96b22d9871426b13d067324b0c107553",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticPolicyRouter",
        line: 83,
        method: "GET",
        paths: ["/robots.txt"],
        receiver: "policyRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "1fe857aa8b8be62a33a42ac1321d9b0c9c94a1ca8df2ae9e3962dfa4dd7f5543",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticPolicyRouter",
        line: 91,
        method: "GET",
        paths: ["/sitemap.xml"],
        receiver: "policyRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "ab92c129e13534c276a46c3e323d5410e52e02929cc4eb5d3589b6419f5efa71",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticPolicyRouter",
        line: 96,
        method: "GET",
        paths: ["/llms.txt"],
        receiver: "policyRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "5c3cbb803a6d238db2b793cc2058427370df11a1baabec6d30e3f2af142a3488",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticPolicyRouter",
        line: 111,
        method: "GET",
        paths: ["/openapi.json"],
        receiver: "policyRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "b01c5ccfb03e42bdcdfde2a61164ba1f168f04b0ce016f1e8ce274d394aa91e1",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticPolicyRouter",
        line: 118,
        method: "GET",
        paths: ["/.well-known/security.txt"],
        receiver: "policyRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "148cbd186046e0182cba47e59f294ccde363b9b5039b11167d812f190b6b8c25",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticPolicyRouter",
        line: 125,
        method: "GET",
        paths: ["/.well-known/assetlinks.json"],
        receiver: "policyRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "82b70c6d029a52652c30f49ac285a85a5cefa01d4e930a28ab408b788f8d71ae",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticRouter",
        line: 146,
        method: "GET",
        paths: ["/index.html"],
        receiver: "staticRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "fb4c85507a41c04fe59b651e247cd22805b4f05ed0ab6b2cf2fe2c5927d75177",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticRouter",
        line: 155,
        method: "USE",
        paths: [null],
        receiver: "staticRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "4e3ea6453bd89ba709854271e9c8f478dd472378a4d78739cd175dd27fb26be3",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticRouter",
        line: 159,
        method: "USE",
        paths: [null],
        receiver: "staticRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "91c2e85edf319be8c41c1ce3504ff81e99d0a2b0fb79938eee18e03d9744e048",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticRouter",
        line: 166,
        method: "USE",
        paths: [null],
        receiver: "staticRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "c246caebf1545841be8ea2ea165cc0036c365f1225ac1bdf24928097026c7e29",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticRouter",
        line: 189,
        method: "USE",
        paths: [null],
        receiver: "staticRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "c3f2f3b75dffa0887d76a550b991c34b0ad97606e15847b35a10447fff175942",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createStaticRouter",
        line: 190,
        method: "USE",
        paths: [null],
        receiver: "staticRouter",
        receiverKind: "router",
        source: "server/controllers/static/index.ts",
        handlerExpressionsSha256:
          "e9d325be46fd405efbf6ad1ca131f8c4e5442b95300f82884e12be79874d6c35",
      },
      {
        chained: false,
        environment: "all",
        functionName: "startDevelopmentServer",
        line: 79,
        method: "USE",
        paths: [null],
        receiver: "publicRouter",
        receiverKind: "router",
        source: "server/development.ts",
        handlerExpressionsSha256:
          "03792563649cffbb0ea5f125d795a7e6ae6b2934a4ab54657dc3bf32bdfcef34",
      },
      {
        chained: false,
        environment: "all",
        functionName: "startDevelopmentServer",
        line: 84,
        method: "USE",
        paths: ["/dev/camera-detection"],
        receiver: "publicRouter",
        receiverKind: "router",
        source: "server/development.ts",
        handlerExpressionsSha256:
          "d3f8a6dc584259aaecb0314206f7dd7b9f9f3ead4fbb589b2dfc6e5b10bb563e",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createHealthRouter",
        line: 84,
        method: "GET",
        paths: ["/healthz"],
        receiver: "router",
        receiverKind: "router",
        source: "server/lib/serverRuntime.ts",
        handlerExpressionsSha256:
          "7f5eea5d80aed3f48161605832e726bc643e0638c4d85a4ea39b58e911c61388",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createHealthRouter",
        line: 88,
        method: "GET",
        paths: ["/readyz"],
        receiver: "router",
        receiverKind: "router",
        source: "server/lib/serverRuntime.ts",
        handlerExpressionsSha256:
          "fa4203840eb5366b36c3a1b43aae66e562bca2cb0185d2bca37d8c6506dce351",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 149,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "fdbc933f620be611f7100d354981aa60b7e8beed13ef55f46f1e9fd987f86a4d",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 150,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "df785996ebfe0d386cd729236f8fa9031397f642f01be24a5f661e837c90b623",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 151,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "15186b505fae7fa36d2129ecb051bb9625c86c4e6222df3641676f95c894ec79",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 152,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "ddf84b926b919435580346817ab5ca1c7d1ea6c079f406aea00271bd02984ba8",
      },
      {
        chained: false,
        environment: "production",
        functionName: "createApp",
        line: 155,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "722d2cf023eb13b425b6edb535a65b6ccf973dc171864124fc0137b77cdaf2b3",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 168,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "bb2bc90c3400a4ff4aeaa7d3e06e5f5e66411fedeb754bcd94794977697b412b",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 170,
        method: "USE",
        paths: ["/ad-reports"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "5e20bf5eba7cb286edada8d1d4be84d507a8b54c3b3454fb7691a43cf0834638",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 172,
        method: "USE",
        paths: ["/api/supporter/revenuecat/webhook"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "135d14bef85c3003e7e69784a1c87feb007f4ae3c68207ae66e8f2a0c871740c",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 174,
        method: "USE",
        paths: ["/api/leaderboards/native"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "df208935eb1b9d2e6c50f11cc448f6db006a4c355cf26f58e0e0bc23a76482e9",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 175,
        method: "USE",
        paths: ["/api/ads"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "50c49cf706d8c43ef2215beb178371dd8241501668306d98f267d3ae38fc7b13",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 177,
        method: "USE",
        paths: ["/api/notifications"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "458ec3ad22c23c7618748e3356c8c1840d40cb0e985c374cf50deda54d4da443",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 182,
        method: "USE",
        paths: ["/api/user/email-verification"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "b0da9caf3ade267fa23f72dc30f1694c7e5e682a7c5289b85853daf022b4b4f0",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 183,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "6e6a9f6c385b97330e9ae84c1d504f3833f17996c71e0e390584e20bc2601699",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 185,
        method: "USE",
        paths: ["/api"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "b4f0557cb3e0907f5a9636633a023d2dbb456d05f9c8266560752a71cf3c50e8",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 188,
        method: "USE",
        paths: ["/api"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "3665df762953b128fd8945c16a9473dbe34613523157c24890e772d3bd63ec59",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 191,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "3c58081e4d50086c5e38f1d69d32aed37eb21f05a0df6cab20a7ac3d908a231c",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 195,
        method: "USE",
        paths: [null],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "3abdc7254160421df6ae6afa7cf7db8101c01070572bb9a9a4d6a6f58e8b25cb",
      },
      {
        chained: false,
        environment: "all",
        functionName: "createApp",
        line: 197,
        method: "USE",
        paths: ["/"],
        receiver: "app",
        receiverKind: "application",
        source: "server/server.ts",
        handlerExpressionsSha256:
          "de946e7849ac06f3ed82406e9a5cc508b659f47f0757e7489a2ddba7162d3605",
      },
    ],
    routeBearingSources: [
      "server/controllers/api/addressSuggestions.ts",
      "server/controllers/api/admin.ts",
      "server/controllers/api/admin/ads.ts",
      "server/controllers/api/admin/cameraDetectionAi.ts",
      "server/controllers/api/admin/content.ts",
      "server/controllers/api/admin/features.ts",
      "server/controllers/api/admin/leaderboards.ts",
      "server/controllers/api/admin/notifications.ts",
      "server/controllers/api/admin/openaiCameras.ts",
      "server/controllers/api/admin/operations.ts",
      "server/controllers/api/admin/terminalLocations.ts",
      "server/controllers/api/admin/tickets.ts",
      "server/controllers/api/admin/users.ts",
      "server/controllers/api/ads.ts",
      "server/controllers/api/cameraDetectionDebugger.ts",
      "server/controllers/api/cameras.ts",
      "server/controllers/api/debug.ts",
      "server/controllers/api/fares.ts",
      "server/controllers/api/features.ts",
      "server/controllers/api/iosMigration.ts",
      "server/controllers/api/leaderboardAutomaticNative.ts",
      "server/controllers/api/leaderboards.ts",
      "server/controllers/api/notifications.ts",
      "server/controllers/api/ota.ts",
      "server/controllers/api/sailingRecommendations.ts",
      "server/controllers/api/schedule.ts",
      "server/controllers/api/supporter.ts",
      "server/controllers/api/terminals.ts",
      "server/controllers/api/tickets.ts",
      "server/controllers/api/user.ts",
      "server/controllers/api/vessels.ts",
      "server/controllers/api/weatherAdvisories.ts",
      "server/controllers/revenueCatWebhook.ts",
      "server/controllers/static/adReports.ts",
      "server/controllers/static/browser.ts",
      "server/controllers/static/index.ts",
      "server/lib/serverRuntime.ts",
    ],
    schedulerSource: "server/server.ts",
  },
  ssrAuthority: {
    count: 42,
    source: "shared/lib/ssrRoutes.ts:PUBLIC_SSR_ROUTE_MANIFEST",
    sourceSha256:
      "b07f5f037d5745dfbc23a2dd9e2bc144032987b0abdb139415d6485589c7aec8",
  },
} as const;
