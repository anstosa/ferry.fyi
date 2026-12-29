import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { build } from "esbuild";
import {
  NOTIFICATION_CAPABILITY_HEADER,
  NOTIFICATION_PATHS,
  NOTIFICATION_REGISTRATION_PROOF_TYPE,
} from "../../../shared/contracts/notifications.ts";
import { relayBrowserRequest, runLiveFlow } from "./live-flow.mjs";

assert.equal(
  process.env.FERRY_PUSH_FIXTURE_PRIVATE_DESKTOP,
  "1",
  "use the isolated run.sh launcher"
);

const root = new URL("../../../", import.meta.url);
const workerPath = new URL("client/service-worker.ts", root);
const workerRef = process.argv
  .find((argument) => argument.startsWith("--worker-ref="))
  ?.slice("--worker-ref=".length);
const workerSource = workerRef
  ? execFileSync("git", ["show", `${workerRef}:client/service-worker.ts`], {
      cwd: root,
    })
  : await readFile(workerPath);
const workerSourceHash = createHash("sha256")
  .update(workerSource)
  .digest("hex");
const baseline = process.argv.includes("--observe-baseline");
const liveFlow = process.argv.includes("--live-flow");
const bareProofResponse = process.argv.includes("--bare-proof-response");
const clickPath = "/seattle/bainbridge";
const foreignOrigin = "http://foreign-notification.invalid";
const viewport = { width: 800, height: 600 };
const title = "Ferry FYI fixture alert";
const body = "A synthetic browser notification was delivered.";
const proofTitle = "Set up Ferry FYI notifications";
const proofBody =
  "Ferry FYI is verifying that this device can receive notifications.";
const proof = {
  capability: randomBytes(32).toString("base64url"),
  attemptId: randomUUID(),
  nonce: randomBytes(32).toString("base64url"),
};
const confirmation = {
  requests: 0,
  accepted: 0,
  requestMatched: false,
};
// model the Rust HTTP envelope and the bare Express compatibility response
const proofResponse = (body) =>
  bareProofResponse ? body : { wsfStatus: { offline: false }, body };
// compile the actual browser sources with synthetic project configuration
const buildFixture = async (input) =>
  (
    await build({
      ...input,
      absWorkingDir: fileURLToPath(root),
      tsconfig: fileURLToPath(new URL("client/tsconfig.json", root)),
      bundle: true,
      format: "iife",
      platform: "browser",
      write: false,
      define: {
        "process.env.NODE_ENV": JSON.stringify("production"),
        "import.meta.env.VITE_FIREBASE_API_KEY": JSON.stringify("fixture-only"),
        "import.meta.env.VITE_FIREBASE_PROJECT_ID": JSON.stringify(
          "ferry-worker-fixture"
        ),
        "import.meta.env.VITE_FIREBASE_SENDER_ID":
          JSON.stringify("100000000000"),
        "import.meta.env.VITE_FIREBASE_APP_ID": JSON.stringify(
          "1:100000000000:web:fixture"
        ),
        "import.meta.env.VITE_FIREBASE_VAPID_KEY":
          JSON.stringify("fixture-only"),
      },
    })
  ).outputFiles[0].contents;
const worker = await buildFixture({
  stdin: {
    contents: workerSource.toString(),
    resolveDir: fileURLToPath(new URL("client/", root)),
    sourcefile: "service-worker.ts",
    loader: "ts",
  },
});
const fixturePage = baseline
  ? null
  : await buildFixture({
      entryPoints: [
        fileURLToPath(
          new URL(liveFlow ? "flow-page.tsx" : "page.ts", import.meta.url)
        ),
      ],
    });
const png = await readFile(
  new URL("client/static/images/icon-192x192.png", root)
);
const routes = new Map([
  ["/", ["text/html", "<title>Push fixture</title><main>Push fixture</main>"]],
  [
    "/seattle/bainbridge",
    [
      "text/html",
      "<title>Schedule fixture</title><main>Schedule fixture</main>",
    ],
  ],
  [
    "/proof",
    [
      "text/html",
      '<title>Proof fixture</title><main>Proof fixture</main><script defer src="/fixture.js"></script>',
    ],
  ],
  [
    "/flow",
    [
      "text/html",
      '<title>Signed-out sailing fixture</title><main></main><script defer src="/fixture.js"></script>',
    ],
  ],
  ["/fixture.js", ["text/javascript", fixturePage]],
  ["/service-worker.js", ["text/javascript", worker]],
  ["/static/images/icon-192x192.png", ["image/png", png]],
  ["/static/images/notification-badge.png", ["image/png", png]],
  ["/favicon.ico", ["image/png", png]],
]);
let origin;
let blockedRequests = 0;
let forbiddenClickRequests = 0;
// match only the one synthetic capability and independently generated nonce
const confirmProof = async (request, response) => {
  confirmation.requests++;
  const chunks = [];
  let bytes = 0;
  // bound the local receipt body without recording its contents
  for await (const chunk of request) {
    bytes += chunk.length;
    if (bytes > 1024) throw new Error("Fixture proof exceeded its bound");
    chunks.push(chunk);
  }
  const payload = JSON.parse(Buffer.concat(chunks).toString("utf8"));
  const expected =
    request.headers[NOTIFICATION_CAPABILITY_HEADER] === proof.capability &&
    request.headers["cache-control"] === "no-store" &&
    !request.headers.authorization &&
    Object.keys(payload).length === 2 &&
    payload.attemptId === proof.attemptId &&
    payload.nonce === proof.nonce;
  confirmation.requestMatched ||= expected;
  // one fixture challenge can reach readiness exactly once
  if (!expected || confirmation.accepted) {
    response.writeHead(409, {
      "Content-Type": "application/json",
      "Cache-Control": "no-store",
    });
    response.end(JSON.stringify(proofResponse({ error: "conflict" })));
    return;
  }
  confirmation.accepted++;
  response.writeHead(200, {
    "Content-Type": "application/json",
    "Cache-Control": "no-store",
  });
  response.end(
    JSON.stringify(
      proofResponse({
        status: "ready",
        installationId: randomUUID(),
        accountBound: false,
        bindingRevision: 1,
        tokenRevision: 1,
        expiresAtMs: Date.now() + 60_000,
      })
    )
  );
};
// serve only fixture routes, including when called as a restrictive proxy
const server = createServer((request, response) => {
  const url = new URL(request.url, origin);
  const resource = routes.get(url.pathname);
  // relay only the actual backend routes in the integrated browser run
  if (
    liveFlow &&
    url.origin === origin &&
    relayBrowserRequest(url, request, response)
  )
    return;
  // receive the actual worker request without forwarding any transport
  if (
    !liveFlow &&
    url.origin === origin &&
    url.pathname === NOTIFICATION_PATHS.confirm &&
    request.method === "POST"
  ) {
    void confirmProof(request, response).catch(() =>
      response.writeHead(400).end()
    );
    return;
  }
  // never forward browser traffic
  if (
    url.origin !== origin ||
    request.method !== "GET" ||
    !resource ||
    !resource[1]
  ) {
    if (url.origin === foreignOrigin) forbiddenClickRequests++;
    blockedRequests++;
    response.writeHead(403).end();
    return;
  }
  const [contentType, content] = resource;
  response.writeHead(200, {
    "Content-Type": contentType,
    "Cache-Control": "no-store",
  });
  response.end(content);
});
// no TLS tunnel can escape the fixture
server.on("connect", (_request, socket) => {
  blockedRequests++;
  // Chromium may abandon a denied startup probe before reading the response
  socket.on("error", () => socket.destroy());
  socket.end("HTTP/1.1 403 Forbidden\r\n\r\n");
});

// poll CDP state without opening a same-origin document
const waitFor = async (test, description, timeout = 5000) => {
  const deadline = Date.now() + timeout;
  // check only fixture CDP or desktop observations
  while (Date.now() < deadline) {
    const result = await test();
    // stop polling when the condition succeeds
    if (result) return result;
    await delay(50);
  }
  throw new Error(description);
};

let context;
const profile = await mkdtemp(join(tmpdir(), "ferry-push-browser-"));
let desktopReady = false;
const desktopNotifications = [];
const desktop = spawn("/usr/bin/python3", [
  "-I",
  "-B",
  fileURLToPath(new URL("desktop.py", import.meta.url)),
]);
const desktopLines = createInterface({ input: desktop.stdout });
// parse only the daemon's bounded observations
desktopLines.on("line", (line) => {
  // latch the D-Bus registration before Chromium starts
  if (line === "ready") desktopReady = true;
  const [event, id, defaultAction] = line.split(" ");
  // retain opaque ids and default action support
  if (event === "notify")
    desktopNotifications.push({
      id: Number(id),
      defaultAction: defaultAction === "1",
    });
});
const versions = new Map();
const registrations = new Map();
const backgroundEvents = [];
const workerErrors = [];
const results = {
  workerSourceHash,
  workerBundleHash: createHash("sha256").update(worker).digest("hex"),
  workerRef: workerRef ?? null,
  viewport,
  proofEnvelope: bareProofResponse ? "bare" : "rust",
};
try {
  await waitFor(
    () => desktopReady,
    "isolated notification desktop did not start"
  );
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  origin = `http://127.0.0.1:${server.address().port}`;
  results.fixtureOrigin = origin;
  // keep both temporary profiles on the same allowlisted fixture proxy
  const launch = (directory) =>
    chromium.launchPersistentContext(directory, {
      channel: "chromium",
      headless: false,
      viewport,
      proxy: { server: origin, bypass: "<-loopback>" },
      args: [
        "--disable-quic",
        "--host-resolver-rules=MAP * ~NOTFOUND,EXCLUDE 127.0.0.1",
      ],
    });
  context = await launch(profile);
  // run the joined browser and physical backend fixture with independent profiles
  if (liveFlow) {
    const session = await context.newCDPSession(context.pages()[0]);
    results.chromiumVersion = (
      await session.send("Browser.getVersion")
    ).product;
    results.liveFlow = await runLiveFlow({
      origin,
      context,
      launch,
      waitFor,
      desktopNotifications,
    });
  } else {
    await context.grantPermissions(["notifications"], { origin });
    let pageErrors = 0;
    // count page exceptions without persisting content or stacks
    context.on("weberror", () => {
      pageErrors++;
    });
    // keep control outside the worker's origin for the entire cold receipt
    const control = context.pages()[0];
    const session = await context.newCDPSession(control);
    results.chromiumVersion = (
      await session.send("Browser.getVersion")
    ).product;
    const { targetInfo: controlTarget } = await session.send(
      "Target.getTargetInfo"
    );
    session.on("ServiceWorker.workerRegistrationUpdated", (event) => {
      // retain the most recent registration status
      for (const registration of event.registrations) {
        registrations.set(registration.registrationId, registration);
      }
    });
    session.on("ServiceWorker.workerVersionUpdated", (event) => {
      // retain the most recent lifecycle state for each version
      for (const version of event.versions)
        versions.set(version.versionId, version);
    });
    // retain event classifications only, since metadata can contain private content
    session.on(
      "BackgroundService.backgroundServiceEventReceived",
      ({ backgroundServiceEvent }) => {
        const {
          service,
          eventName,
          origin: eventOrigin,
        } = backgroundServiceEvent;
        if (eventOrigin === origin || eventOrigin === `${origin}/`) {
          backgroundEvents.push({ service, eventName });
        }
      }
    );
    // retain only a countable classification for worker protocol errors
    session.on("ServiceWorker.workerErrorReported", ({ errorMessage }) => {
      // classify a late handler separately without retaining error contents
      if (errorMessage.sourceURL.startsWith(`${origin}/`)) {
        workerErrors.push(
          /initial evaluation/.test(errorMessage.errorMessage)
            ? "late worker handler"
            : "fixture worker error"
        );
      }
    });
    await session.send("ServiceWorker.enable");
    for (const service of ["pushMessaging", "notifications"]) {
      await session.send("BackgroundService.startObserving", { service });
      await session.send("BackgroundService.setRecording", {
        service,
        shouldRecord: true,
      });
    }
    // open a fixture document only where an origin page is required
    const openFixture = async (pathname = "/") => {
      const page = await context.newPage();
      await page.goto(`${origin}${pathname}`);
      return page;
    };
    const registrationPage = await openFixture();
    results.registrationDocument = await registrationPage.evaluate(
      async () => ({
        origin: location.origin,
        secure: isSecureContext,
        permission: Notification.permission,
        queriedPermission: (
          await navigator.permissions.query({ name: "notifications" })
        ).state,
        fixture: document.title === "Push fixture",
      })
    );
    assert.equal(results.registrationDocument.permission, "granted");
    await registrationPage.evaluate(async () => {
      await navigator.serviceWorker.register("/service-worker.js");
      await navigator.serviceWorker.ready;
    });
    await registrationPage.waitForFunction(
      () => navigator.serviceWorker.controller
    );
    const registration = await waitFor(
      () =>
        [...registrations.values()].find(
          ({ scopeURL, isDeleted }) => scopeURL === `${origin}/` && !isDeleted
        ),
      "control session did not see the fixture registration"
    );
    const version = await waitFor(
      () =>
        [...versions.values()].find(
          ({ registrationId, status, runningStatus }) =>
            registrationId === registration.registrationId &&
            status === "activated" &&
            runningStatus === "running"
        ),
      "fixture service worker did not activate and run"
    );
    assert.equal(
      (
        await session.send("Target.getTargetInfo", {
          targetId: versions.get(version.versionId).controlledClients[0],
        })
      ).targetInfo.browserContextId,
      controlTarget.browserContextId,
      "registration and control must share the isolated browser context"
    );
    // verify all same-profile target types before delivering the first push
    const fixtureTargets = async () => {
      const { targetInfos } = await session.send("Target.getTargets");
      return targetInfos.filter(
        ({ browserContextId, url }) =>
          browserContextId === controlTarget.browserContextId &&
          url.startsWith(`${origin}/`)
      );
    };
    // distinguish a fully closed origin from a stopped worker with open pages
    const stopWorker = async (openPages = 0) => {
      await session.send("ServiceWorker.stopWorker", {
        versionId: version.versionId,
      });
      await waitFor(
        async () =>
          versions.get(version.versionId)?.runningStatus === "stopped" &&
          (openPages > 0 ||
            !versions.get(version.versionId)?.controlledClients?.length) &&
          (await fixtureTargets()).length === openPages,
        "fixture worker did not stop with the expected origin targets"
      );
      assert.equal(context.pages().length, openPages + 1);
      assert.equal(control.url(), "about:blank");
      const state = {
        runningStatus: versions.get(version.versionId).runningStatus,
        controlledClients:
          versions.get(version.versionId).controlledClients?.length ?? 0,
        originTargets: (await fixtureTargets()).length,
        onlyControlPage:
          context.pages().length === 1 && control.url() === "about:blank",
      };
      return state;
    };
    await registrationPage.close();
    results.beforeCold = await stopWorker();
    // emulate the FCM internal wire envelope consumed by the installed SDK
    const deliver = (overrides = {}) =>
      session.send("ServiceWorker.deliverPushMessage", {
        origin,
        registrationId: registration.registrationId,
        data: JSON.stringify({
          from: "100000000000",
          fcmMessageId: "fixture-notification",
          notification: { title, body },
          data: { title, body, url: clickPath },
          fcmOptions: { link: `${origin}${clickPath}` },
          ...overrides,
        }),
      });
    const countNotificationEvents = () =>
      backgroundEvents.filter(
        ({ eventName }) => eventName === "Notification displayed"
      ).length;
    const countCompletedPushes = () =>
      backgroundEvents.filter(
        ({ eventName }) => eventName === "Push event completed"
      ).length;
    // finish the dispatched push before exposing an origin page
    const awaitPush = async (payload) => {
      const completedBefore = countCompletedPushes();
      const recordedBefore = countNotificationEvents();
      const desktopBefore = desktopNotifications.length;
      await deliver(payload);
      await waitFor(
        () => countCompletedPushes() > completedBefore,
        "Chromium did not complete the fixture push"
      );
      const rendered = countNotificationEvents() - recordedBefore;
      // confirm native desktop observation for a positive Chrome display event
      if (rendered) {
        await waitFor(
          () => desktopNotifications.length - desktopBefore >= rendered,
          "recorded Chromium display did not reach the private desktop"
        );
      }
      return {
        recorded: rendered,
        desktop: desktopNotifications.length - desktopBefore,
      };
    };
    const coldDisplay = await awaitPush();
    results.cold = {
      pushCompletedBeforeOriginPage: countCompletedPushes(),
      recordedBeforeOriginPage: coldDisplay.recorded,
      desktopBeforeOriginPage: coldDisplay.desktop,
      sameOriginPagesBeforeInspect: (await fixtureTargets()).filter(
        ({ type }) => type === "page"
      ).length,
      workerStateAfterPush: versions.get(version.versionId).runningStatus,
    };
    assert.equal(results.cold.sameOriginPagesBeforeInspect, 0);

    const inspectionPage = await openFixture();
    // check Chromium's persistent notification, without consulting worker logs
    const inspect = (page) =>
      page.evaluate(async () => {
        const registration = await navigator.serviceWorker.ready;
        return (await registration.getNotifications()).map(
          ({ title, body }) => ({
            title,
            body,
          })
        );
      });
    const coldNotifications = await inspect(inspectionPage);
    results.cold.expectedStored = coldNotifications.filter(
      (entry) => entry.title === title && entry.body === body
    ).length;
    results.cold.totalStored = coldNotifications.length;
    let clickPage = inspectionPage;
    // retain a warm control for reproducing failures in the original worker
    if (baseline) {
      // keep the same event envelope and use an already-running worker as a control
      await inspectionPage.evaluate(async () => {
        const registration = await navigator.serviceWorker.ready;
        (await registration.getNotifications()).forEach((notification) =>
          notification.close()
        );
      });
      await session.send("ServiceWorker.startWorker", {
        scopeURL: `${origin}/`,
      });
      await waitFor(
        () => versions.get(version.versionId)?.runningStatus === "running",
        "warm control worker did not start"
      );
      await delay(300);
      await inspectionPage.close();
      await waitFor(
        () => !versions.get(version.versionId)?.controlledClients?.length,
        "warm control still has a foreground client"
      );
      const warmDisplay = await awaitPush();
      assert.deepEqual(
        warmDisplay,
        { recorded: 1, desktop: 1 },
        "warm control must display exactly once"
      );
      const warmPage = await openFixture();
      results.warmExpectedStored = (await inspect(warmPage)).filter(
        (entry) => entry.title === title && entry.body === body
      ).length;
      assert.equal(
        results.warmExpectedStored,
        1,
        "warm control must prove a valid fixture envelope"
      );
      clickPage = warmPage;
    } else {
      assert.equal(
        results.cold.recordedBeforeOriginPage,
        1,
        "cold push must record exactly one notification with no origin page"
      );
      assert.equal(
        results.cold.desktopBeforeOriginPage,
        1,
        "one notification must reach the private desktop before opening a page"
      );
      assert.equal(
        results.cold.expectedStored,
        1,
        "the cold push must materialize the expected notification"
      );
      assert.equal(
        results.cold.totalStored,
        1,
        "a single push must not produce duplicate notifications"
      );
    }

    // invoke Chromium's real default action with no origin page open
    const clickOnDesktop = async (pathname, text) => {
      assert.equal(
        context.pages().length,
        1,
        "close all origin clients before a desktop click"
      );
      const notification = desktopNotifications.at(-1);
      assert.equal(
        notification.defaultAction,
        true,
        "Chromium did not offer a default notification action"
      );
      const opened = context.waitForEvent("page", { timeout: 5000 });
      desktop.stdin.write(`${notification.id}\n`);
      const clicked = await opened;
      await clicked.waitForURL(`${origin}${pathname}`, { timeout: 5000 });
      await clicked.getByText(text).waitFor({ timeout: 5000 });
      return clicked;
    };
    await clickPage.close();
    const clicked = await clickOnDesktop(clickPath, "Schedule fixture");
    results.clicked = {
      path: clickPath,
      exactOrigin: new URL(clicked.url()).origin === origin,
    };

    // newer production handlers are required for safe routing and proof custody
    if (!baseline) {
      await clicked.close();
      await stopWorker();
      const unsafeDisplay = await awaitPush({
        fcmMessageId: "fixture-foreign-link",
        data: { title, body, url: `${foreignOrigin}/ignore` },
        fcmOptions: { link: `${foreignOrigin}/ignore` },
      });
      assert.deepEqual(unsafeDisplay, { recorded: 1, desktop: 1 });
      const fallback = await clickOnDesktop("/", "Push fixture");
      assert.equal(
        forbiddenClickRequests,
        0,
        "the foreign click must never become a request"
      );
      results.foreignClick = {
        sameOriginFallback: new URL(fallback.url()).origin === origin,
      };
      await fallback.close();

      const proofPage = await openFixture("/proof");
      await proofPage.waitForFunction(
        () => typeof window.saveFixtureAttempt === "function"
      );
      await proofPage.evaluate((state) => window.saveFixtureAttempt(state), {
        capability: proof.capability,
        attempt: {
          attemptId: proof.attemptId,
          expiresAtMs: Date.now() + 120_000,
          target: "notification-browser-fixture",
        },
      });
      await proofPage.close();
      const beforeProof = await stopWorker();
      // hold the fixed content constant across first receipt and stale proof
      const setupEnvelope = (fcmMessageId, attemptId) => ({
        fcmMessageId,
        notification: { title: proofTitle, body: proofBody },
        data: {
          title: proofTitle,
          body: proofBody,
          url: "/",
          type: NOTIFICATION_REGISTRATION_PROOF_TYPE,
          attemptId,
          nonce: proof.nonce,
        },
        fcmOptions: undefined,
      });
      const setup = setupEnvelope("fixture-setup-receipt", proof.attemptId);
      const proofDisplay = await awaitPush(setup);
      assert.deepEqual(proofDisplay, { recorded: 1, desktop: 1 });
      assert.deepEqual(await awaitPush(setup), { recorded: 0, desktop: 0 });
      assert.deepEqual(confirmation, {
        requests: 1,
        accepted: 1,
        requestMatched: true,
      });
      assert.equal(
        context.pages().length,
        1,
        "the cold receipt must confirm with no origin page"
      );
      const proofInspect = await openFixture("/proof");
      await proofInspect.waitForFunction(() => window.fixtureDeviceReady());
      const proofStored = await inspect(proofInspect);
      assert.deepEqual(proofStored, [{ title: proofTitle, body: proofBody }]);
      await proofInspect.close();
      const proofClick = await clickOnDesktop("/", "Push fixture");
      assert.equal(
        confirmation.requests,
        1,
        "tapping a confirmed proof must not re-confirm"
      );
      results.proof = {
        before: beforeProof,
        display: proofDisplay,
        stored: proofStored.length,
        confirmation,
      };
      await proofClick.close();

      // seed a physical legacy row without going through a sanitizing read
      const legacySeed = await openFixture("/proof");
      await legacySeed.waitForFunction(
        () => typeof window.seedFixtureLegacyNonce === "function"
      );
      assert.equal(
        await legacySeed.evaluate(
          (attemptId) => window.seedFixtureLegacyNonce(attemptId),
          randomUUID()
        ),
        true,
        "legacy fixture must persist the nonce before delivery"
      );
      await legacySeed.close();
      const beforeLegacy = await stopWorker();
      const recordedConfirmations = confirmation.requests;
      const staleProof = await awaitPush(
        setupEnvelope("fixture-stale-setup-receipt", proof.attemptId)
      );
      assert.deepEqual(staleProof, { recorded: 1, desktop: 1 });
      assert.equal(confirmation.requests, recordedConfirmations);
      const legacyInspection = await openFixture("/proof");
      await legacyInspection.waitForFunction(
        () => typeof window.verifyFixtureLegacyNonce === "function"
      );
      const legacyState = await legacyInspection.evaluate(() =>
        window.verifyFixtureLegacyNonce()
      );
      assert.deepEqual(legacyState, {
        nonceRemoved: true,
        remainingStatePreserved: true,
      });
      assert.equal(
        await legacyInspection.evaluate(() => window.fixtureDeviceReady()),
        true
      );
      assert.deepEqual(await inspect(legacyInspection), [
        { title: proofTitle, body: proofBody },
      ]);
      // close a visible notice before reusing the profile for the next case
      const clearNotifications = (page) =>
        page.evaluate(async () => {
          const registration = await navigator.serviceWorker.ready;
          (await registration.getNotifications()).forEach((item) =>
            item.close()
          );
        });
      await clearNotifications(legacyInspection);
      await legacyInspection.close();
      results.legacyProof = {
        before: beforeLegacy,
        differentAttempt: true,
        confirmRequests: confirmation.requests - recordedConfirmations,
        ...legacyState,
      };

      // observe raw SDK forwards without installing a page messaging receiver
      const openForeground = async (path) => {
        const page = await context.newPage();
        await page.addInitScript(() => {
          window.fixtureWindowReceipts = 0;
          window.fixtureConstructorCalls = 0;
          navigator.serviceWorker.addEventListener("message", ({ data }) => {
            if (
              data?.isFirebaseMessaging &&
              data.messageType === "push-received"
            ) {
              window.fixtureWindowReceipts++;
            }
          });
          window.Notification = new Proxy(window.Notification, {
            // simulate browsers that forbid the window notification constructor
            construct() {
              window.fixtureConstructorCalls++;
              throw new TypeError("Use the service worker notification API");
            },
          });
        });
        await page.goto(`${origin}${path}`);
        await page.waitForFunction(() => navigator.serviceWorker.controller);
        await page.bringToFront();
        await page.waitForFunction(
          () => document.visibilityState === "visible"
        );
        return page;
      };
      // retain only counts across the browser boundary
      const observedReceipts = (page) =>
        page.evaluate(() => ({
          windowReceipts: window.fixtureWindowReceipts,
          firebaseReceipts: window.fixtureForegroundReceipts?.() ?? null,
          constructorCalls: window.fixtureConstructorCalls,
        }));
      const foreground = await openForeground("/");
      const scriptsBefore = await foreground.evaluate(
        () => document.scripts.length
      );
      assert.equal(scriptsBefore, 0);
      const bareBefore = await stopWorker(1);
      const bareDisplay = await awaitPush({
        fcmMessageId: "fixture-visible-bare",
      });
      assert.deepEqual(bareDisplay, { recorded: 1, desktop: 1 });
      assert.deepEqual(await inspect(foreground), [{ title, body }]);
      results.visibleBare = {
        before: bareBefore,
        scripts: scriptsBefore,
        display: bareDisplay,
        stored: 1,
        receipts: await observedReceipts(foreground),
      };
      assert.deepEqual(results.visibleBare.receipts, {
        windowReceipts: 0,
        firebaseReceipts: null,
        constructorCalls: 0,
      });
      await clearNotifications(foreground);

      // start the actual page adapter and repeat with a fresh provider identity
      await foreground.addScriptTag({ url: `${origin}/fixture.js` });
      await foreground.evaluate(() => window.startFixtureReceiver());
      assert.equal(
        await foreground.evaluate(() => window.fixtureDeviceReady()),
        true
      );
      const initializedBefore = await stopWorker(1);
      const initializedDisplay = await awaitPush({
        fcmMessageId: "fixture-visible-initialized",
      });
      assert.deepEqual(initializedDisplay, { recorded: 1, desktop: 1 });
      assert.deepEqual(await inspect(foreground), [{ title, body }]);
      results.visibleInitialized = {
        before: initializedBefore,
        display: initializedDisplay,
        stored: 1,
        receipts: await observedReceipts(foreground),
      };
      const noPageReceipts = {
        windowReceipts: 0,
        firebaseReceipts: 0,
        constructorCalls: 0,
      };
      assert.deepEqual(results.visibleInitialized.receipts, noPageReceipts);
      await clearNotifications(foreground);

      // replay one message across two initialized tabs and a worker restart
      const secondTab = await openForeground("/proof");
      await secondTab.evaluate(() => window.startFixtureReceiver());
      const twoTabBefore = await stopWorker(2);
      const twoTabMessage = { fcmMessageId: "fixture-shared-foreground" };
      const twoTabDisplay = await awaitPush(twoTabMessage);
      assert.deepEqual(twoTabDisplay, { recorded: 1, desktop: 1 });
      await stopWorker(2);
      const replayDisplay = await awaitPush(twoTabMessage);
      assert.deepEqual(replayDisplay, { recorded: 0, desktop: 0 });
      assert.deepEqual(await inspect(foreground), [{ title, body }]);
      const tabReceipts = await Promise.all(
        [foreground, secondTab].map(observedReceipts)
      );
      assert.deepEqual(tabReceipts, [noPageReceipts, noPageReceipts]);
      results.foreground = {
        before: twoTabBefore,
        display: twoTabDisplay,
        replay: replayDisplay,
        stored: 1,
        tabReceipts,
      };
      assert.deepEqual(workerErrors, [], "fixed worker reported a CDP error");
      assert.equal(pageErrors, 0, "fixture page reported an exception");
    }
    results.pageErrors = pageErrors;
  }
} finally {
  // the integrated branch records its own distinct profile diagnostics
  if (!liveFlow) {
    results.backgroundEvents = backgroundEvents;
    results.workerErrors = workerErrors;
  }
  results.proxyDeniedRequests = blockedRequests;
  console.log(JSON.stringify(results, null, 2));
  await context?.close();
  await rm(profile, { recursive: true, force: true });
  desktop.stdin.end();
  desktopLines.close();
  await new Promise((resolve) => server.close(resolve));
}
