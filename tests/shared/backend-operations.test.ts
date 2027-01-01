import { describe, expect, test } from "vitest";

import {
  BACKEND_OPERATIONS_FORMAT_VERSION,
  BACKEND_OPERATIONS_MANIFEST_VERSION,
  BACKEND_OPERATIONS_SEMANTIC_HASH,
  backendBootJobSelectors,
  backendHttpOperations,
  type BackendJobConfigurationSelector,
  backendJobDefinitions,
  type BackendJobEntrypointSelector,
  type BackendJobInvocation,
  backendJobInvocations,
  backendOperationsDiscovery,
  backendP1Compatibility,
  backendPublicApiEffectReferences,
  backendPublicApiOperations,
  backendPublicSsrRouteManifest,
  backendRouteGuards,
  backendRuntimeSemantics,
} from "../../shared/contracts/backendOperations";
import { publicApiOperations } from "../../shared/contracts/publicApiOperations";
import { PUBLIC_SSR_ROUTE_MANIFEST } from "../../shared/lib/ssrRoutes";

describe("backend operations metadata", () => {
  // preserve imported authorities
  test("retains public API and SSR authorities by identity", () => {
    expect(backendPublicApiOperations).toBe(publicApiOperations);
    expect(backendPublicSsrRouteManifest).toBe(PUBLIC_SSR_ROUTE_MANIFEST);
    expect(backendPublicApiOperations).toHaveLength(25);
    expect(backendPublicSsrRouteManifest).toHaveLength(42);
    expect(backendOperationsDiscovery.publicApiAuthority.count).toBe(25);
    expect(backendOperationsDiscovery.ssrAuthority.count).toBe(42);
    expect(
      backendPublicApiEffectReferences.map(({ operationId }) => operationId)
    ).toEqual(publicApiOperations.map(({ operationId }) => operationId));
    expect(backendPublicApiOperations).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          auth: "bearer",
          method: "GET",
          operationId: "getCurrentEmailVerification",
          path: "/api/user/email-verification",
        }),
        expect.objectContaining({
          auth: "bearer",
          method: "POST",
          operationId: "resendCurrentEmailVerification",
          path: "/api/user/email-verification",
        }),
      ])
    );
  });

  // verify content-addressed metadata
  test("binds the manifest version to its semantic hash", () => {
    expect(BACKEND_OPERATIONS_SEMANTIC_HASH).toMatch(/^[a-f0-9]{64}$/u);
    expect(BACKEND_OPERATIONS_MANIFEST_VERSION).toBe(
      `p2-${BACKEND_OPERATIONS_SEMANTIC_HASH}`
    );
    expect(backendP1Compatibility.baselineManifestVersion).toBe(
      "p1-7521915bfc771ee8a1383d53d456dc994cdf80a2336cd904e7dfcba529dbc7e1"
    );
  });

  // require stable unique definition identities
  test("keeps HTTP and job identities unique and invocation targets bound", () => {
    expect(new Set(backendHttpOperations.map(({ id }) => id)).size).toBe(
      backendHttpOperations.length
    );
    expect(new Set(backendJobDefinitions.map(({ id }) => id)).size).toBe(
      backendJobDefinitions.length
    );
    expect(new Set(backendJobInvocations.map(({ id }) => id)).size).toBe(
      backendJobInvocations.length
    );
    const jobIds = new Set(backendJobDefinitions.map(({ id }) => id));
    // validate each invocation target
    for (const invocation of backendJobInvocations) {
      expect(jobIds.has(invocation.operationId), invocation.id).toBe(true);
    }
  });

  // lock special HTTP ordering and policy
  test("preserves native, raw, API, static, and SSR boundaries", () => {
    const nativeConfigHead = backendHttpOperations.find(
      ({ id }) =>
        id ===
        "http.native-automatic-leaderboard.head.api-leaderboards-native-config"
    );
    const nativeCandidate = backendHttpOperations.find(
      ({ id }) =>
        id ===
        "http.native-automatic-leaderboard.post.api-leaderboards-native-candidates"
    );
    const rawWebhook = backendHttpOperations.find(
      ({ id }) =>
        id ===
        "http.revenuecat-webhook.post.api-supporter-revenuecat-webhook-production"
    );
    const cors = backendHttpOperations.find(
      ({ id }) => id === "http.api.options.cors-preflight"
    );
    const staticWildcard = backendHttpOperations.find(
      ({ id }) => id === "http.static.get.asset-wildcard"
    );
    const apiTerminal = backendHttpOperations.find(
      ({ id }) => id === "http.api-boundary.all.not-found-and-error"
    );
    const nativeTerminal = backendHttpOperations.find(
      ({ id }) => id === "http.native-boundary.all.not-found"
    );
    const developmentVite = backendHttpOperations.find(
      ({ id }) => id === "http.development-boundary.all.vite"
    );
    const ssr = backendHttpOperations.find(
      ({ id }) => id === "http.browser.get.ssr-logical-routes"
    );

    expect(nativeConfigHead?.methods).toEqual(["HEAD"]);
    expect(nativeConfigHead?.implicitHead).toBe(false);
    expect(nativeCandidate?.body).toContain("4,096 byte");
    expect(nativeCandidate?.policy).toContain("query-free");
    expect(rawWebhook?.body).toContain("raw application/json bytes, 256 KiB");
    expect(nativeCandidate?.order).toBeLessThan(cors?.order ?? Infinity);
    expect(staticWildcard?.policy).toContain(
      "static-file-before-browser-quota"
    );
    expect(nativeTerminal?.order).toBeLessThan(cors?.order ?? Infinity);
    expect(apiTerminal?.policy).toContain(
      "top-level-parser-error-after-api-router"
    );
    expect(developmentVite?.environment).toBe("development");
    expect(developmentVite?.policy).toContain(
      "fallback-static-with-assets-disabled"
    );
    expect(ssr?.path).toBe("PUBLIC_SSR_ROUTE_MANIFEST");
    expect(ssr?.policy).toContain("15-second-document-timeout");
  });

  // lock dynamic declarations and environments
  test("expands dynamic feature, debugger, discovery, and test-only routes", () => {
    const featureRows = backendHttpOperations.filter(({ id }) =>
      id.startsWith("http.api-admin-features.")
    );
    const debuggerPages = backendHttpOperations.filter(
      ({ surface }) => surface === "development-camera-pages"
    );
    const discoveryPaths = new Set(
      backendHttpOperations
        .filter(({ surface }) => surface === "static-policy")
        .map(({ path }) => path)
    );
    const testRoute = backendHttpOperations.find(({ path }) =>
      path.endsWith("/__test/confirmed-safe-action")
    );

    expect(featureRows).toHaveLength(6);
    expect(debuggerPages).toHaveLength(5);
    expect(discoveryPaths).toEqual(
      new Set([
        "/.well-known/assetlinks.json",
        "/.well-known/security.txt",
        "/llms.txt",
        "/openapi.json",
        "/robots.txt",
        "/sitemap.xml",
      ])
    );
    expect(testRoute?.environment).toBe("test");
    expect(
      backendOperationsDiscovery.sourceDiscovery.compositionSources
    ).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ path: "server/server.ts" }),
        expect.objectContaining({ path: "server/controllers/api/index.ts" }),
        expect.objectContaining({ path: "server/development.ts" }),
      ])
    );
  });

  // gate primary boot eligibility without importing the server
  test("binds complete boot selectors and source-backed startup metadata", () => {
    expect(BACKEND_OPERATIONS_FORMAT_VERSION).toBe(
      "ferry-fyi-backend-operations-v5"
    );
    const configuration: BackendJobConfigurationSelector =
      "google-monitoring-all-three-truthy";
    const allWeb: BackendJobEntrypointSelector = "all-web-entrypoints";
    const production: BackendJobEntrypointSelector = "production-entrypoint";
    expect(backendBootJobSelectors.entrypoint[allWeb]).toEqual([
      "production",
      "development",
    ]);
    expect(backendBootJobSelectors.entrypoint[production]).toEqual([
      "production",
    ]);
    expect(backendBootJobSelectors.configuration[configuration]).toEqual([
      "GOOGLE_MONITORING_PROJECT_ID",
      "GOOGLE_WORKLOAD_IDENTITY_PROVIDER",
      "AWS_REGION",
    ]);
    expect(backendBootJobSelectors.configuration.none).toEqual([]);

    const rows: readonly BackendJobInvocation[] = backendJobInvocations;
    const boot = rows.filter(
      (row) =>
        row.kind === "startup" ||
        row.kind === "deferred-startup" ||
        row.kind === "scheduled"
    );
    const nonBoot = rows.filter(
      (row) =>
        row.kind !== "startup" &&
        row.kind !== "deferred-startup" &&
        row.kind !== "scheduled"
    );
    expect(boot).toHaveLength(29);
    expect(boot.filter((row) => row.kind === "scheduled")).toHaveLength(21);
    expect(nonBoot).toHaveLength(31);
    expect(
      nonBoot.every(
        (row) =>
          !Object.prototype.hasOwnProperty.call(row, "entrypointSelector") &&
          !Object.prototype.hasOwnProperty.call(row, "configurationSelector")
      )
    ).toBe(true);
    expect(
      boot.filter((row) => row.entrypointSelector === production)
    ).toHaveLength(8);
    expect(
      boot.filter((row) => row.configurationSelector === configuration)
    ).toHaveLength(2);
    expect(
      boot.find((row) => row.id === "invoke.startup.initialize-wsf-seed")
    ).toMatchObject({
      entrypointSelector: allWeb,
      startupSources: [
        "server/server.ts:startServer:initializeWsfSeed",
        "server/development.ts:startDevelopmentServer:initializeWsfSeed",
      ],
    });
    expect(
      boot.find(
        (row) => row.id === "invoke.deferred.automatic-leaderboard-cleanup"
      )
    ).toMatchObject({
      entrypointSelector: production,
      cadence: "60,000 ms after production-entrypoint startup; timer unref'd",
    });
  });

  // bind public method rejection separately from registered child routes
  test("preserves the GET-only public camera guard and owner camera surface", () => {
    expect(backendRouteGuards).toHaveLength(1);
    const [guard] = backendRouteGuards;
    expect(guard).toMatchObject({
      id: "guard.api-debug-camera.get-only",
      environment: "development",
      pathPrefix: "/api/debug/camera-detection",
      admittedMethods: ["GET"],
      rejection: { status: 404, body: "empty", stage: "before-child-router" },
      effectIds: [],
    });
    expect(guard.blockedDeclarations).toHaveLength(13);
    expect(
      Object.fromEntries(
        ["DELETE", "HEAD", "POST"].map((method) => [
          method,
          guard.blockedDeclarations.filter((row) => row.method === method)
            .length,
        ])
      )
    ).toEqual({ DELETE: 1, HEAD: 6, POST: 6 });
    expect(
      [...new Set(guard.blockedDeclarations.map(({ method }) => method))].sort()
    ).toEqual(["DELETE", "HEAD", "POST"]);

    const publicCamera = backendHttpOperations.filter(
      ({ surface }) => surface === "api-debug-camera"
    );
    expect(publicCamera).toHaveLength(6);
    expect(
      publicCamera.every(
        ({ implicitHead, methods, policy }) =>
          implicitHead === false &&
          JSON.stringify(methods) === JSON.stringify(["GET"]) &&
          (policy as readonly string[]).includes(guard.id)
      )
    ).toBe(true);
    expect(
      backendHttpOperations.find(
        ({ id }) =>
          id ===
          "http.api-admin-camera-debug.post.api-admin-camera-detection-save-annotations"
      )
    ).toMatchObject({
      methods: ["POST"],
      environment: "development",
      auth: "bearer-owner-admin",
    });
    expect(
      backendHttpOperations.find(
        ({ id }) =>
          id === "http.api-admin-camera-ai.get.api-admin-camera-detection-ai"
      )
    ).toMatchObject({
      methods: ["GET", "HEAD"],
      implicitHead: true,
      environment: "development",
      auth: "bearer-owner-admin",
    });
  });

  // lock all initiation modes
  test("separates registry definitions from exact invocation modes", () => {
    const registryDefinitions = backendJobDefinitions.filter(
      (row) => "registryOperation" in row && row.registryOperation !== undefined
    );
    const scheduled = backendJobInvocations.filter(
      ({ kind }) => kind === "scheduled"
    );
    const manual = backendJobInvocations.filter(
      ({ kind }) => kind === "admin-request"
    );
    const genericManual = manual.filter(({ mode }) => mode === "manual");

    expect(registryDefinitions).toHaveLength(19);
    expect(scheduled).toHaveLength(21);
    expect(manual).toHaveLength(18);
    expect(genericManual).toHaveLength(17);
    expect(genericManual.map(({ operationId }) => operationId)).not.toEqual(
      expect.arrayContaining([
        "job.wsf-notifying-refresh",
        "job.wsf-short-notifying-refresh",
      ])
    );
    expect(manual).toContainEqual(
      expect.objectContaining({
        id: "invoke.admin.leaderboard-rebuild-dedicated-route",
        mode: "manual-dedicated-route",
        operationId: "job.leaderboard-rebuild",
      })
    );
    expect(backendJobInvocations).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          id: "invoke.startup.wsf-refresh-fallback",
          mode: "scheduler-fallback",
        }),
        expect.objectContaining({
          id: "invoke.deferred.revenuecat-event-reconciliation",
          kind: "deferred-request",
        }),
        expect.objectContaining({
          id: "invoke.request.fare-quote-warm",
          kind: "request",
        }),
        expect.objectContaining({
          id: "invoke.nested.tide-forecast-refresh",
          kind: "nested-best-effort",
        }),
      ])
    );
  });

  // lock lease notification and drain limits
  test("states current lease, notification, and shutdown guarantees without widening", () => {
    const openai = backendJobDefinitions.find(
      ({ id }) => id === "job.openai-camera-line-detection-refresh"
    );
    const wsf = backendJobDefinitions.find(
      ({ id }) => id === "job.wsf-short-notifying-refresh"
    );
    const push = backendJobDefinitions.find(
      ({ id }) => id === "job.push-queue-submit"
    );
    const allClaims = JSON.stringify({
      backendJobDefinitions,
      backendRuntimeSemantics,
    });

    expect(openai?.lease).toContain("no heartbeat");
    expect(openai?.lease).toContain("not generally fenced");
    expect(wsf?.lease).toContain("shared WSF registry lease");
    expect(push?.retry).toContain("retry known temporary rejections");
    expect(backendRuntimeSemantics.notificationBoundary.retry).toContain(
      "durable intents commit admission before submission"
    );
    expect(push?.notifications).toContain("provider acceptance only");
    expect(backendRuntimeSemantics.lifecycle.drainTimeoutMs).toBe(25_000);
    expect(backendRuntimeSemantics.lifecycle.honestGap).toContain(
      "not tracked"
    );
    expect(allClaims.toLowerCase()).not.toContain("exactly-once");
  });

  // lock reviewed read-through, policy, provider, and read-only post effects
  test("uses source-backed effects instead of method heuristics", () => {
    const publicEffects = new Map(
      backendPublicApiEffectReferences.map(({ effectIds, operationId }) => [
        operationId,
        effectIds,
      ])
    );
    const httpEffects = new Map(
      backendHttpOperations.map(({ effectIds, id }) => [id, effectIds])
    );

    expect(publicEffects.get("getCameraFrames")).toEqual([
      "effect.cache.runtime-memory",
      "effect.provider.wsdot-camera-read",
      "effect.timer.timeout-retry",
    ]);
    expect(publicEffects.get("getCameraFrames")).not.toContain(
      "effect.fs.camera-diagnostics"
    );
    expect(publicEffects.get("getCameraLineDetection")).toEqual([
      "effect.cache.runtime-memory",
    ]);
    expect(
      httpEffects.get(
        "http.api-admin-notifications.post.api-admin-notifications-pause"
      )
    ).not.toContain("effect.provider.fcm-send");
    expect(
      httpEffects.get(
        "http.api-admin-notifications.post.api-admin-notifications-broadcast-preview"
      )
    ).toEqual(["effect.db.application-read"]);
    expect(
      httpEffects.get(
        "http.api-admin-notifications.post.api-admin-notifications-broadcast-send"
      )
    ).toContain("effect.provider.fcm-send");
    const supporterStatus = httpEffects.get(
      "http.api-supporter.get.api-supporter"
    );
    expect(supporterStatus).toContain("effect.db.supporter-local-write");
    expect(supporterStatus).not.toContain("effect.db.supporter-commit");
    expect(supporterStatus).not.toContain("effect.provider.revenuecat-read");
    expect(supporterStatus).not.toContain(
      "effect.provider.revenuecat-management-mutation"
    );
    const supporterReconcile = httpEffects.get(
      "http.api-supporter.post.api-supporter-reconcile"
    );
    expect(supporterReconcile).toContain("effect.db.supporter-local-write");
    expect(supporterReconcile).toContain("effect.db.supporter-commit");
    expect(supporterReconcile).toContain("effect.provider.revenuecat-read");
    expect(
      httpEffects.get(
        "http.api-schedule.post.api-schedule-departingid-arrivingid"
      )
    ).toEqual(["effect.db.application-read"]);
    const diagnosticProbeOperations = [
      "http.api-admin-camera-ai.get.api-admin-camera-detection-ai",
      "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-runs",
      "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-runs-runid",
      "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-runs-runid-artifacts-artifactid",
      "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-reset",
    ] as const;
    // retain the reachable ownership probe on exactly five diagnostics routes
    for (const operationId of diagnosticProbeOperations) {
      expect(httpEffects.get(operationId)).toContain(
        "effect.process.diagnostic-owner-probe"
      );
    }
    expect(
      httpEffects.get(
        "http.api-admin-camera-ai.post.api-admin-camera-detection-crop-preview"
      )
    ).not.toContain("effect.process.diagnostic-owner-probe");
  });
});
