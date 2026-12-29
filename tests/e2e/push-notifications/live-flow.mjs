import assert from "node:assert/strict";
import { request } from "node:http";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import {
  NOTIFICATION_CAPABILITY_HEADER,
  NOTIFICATION_PATHS,
} from "../../../shared/contracts/notifications.ts";

const methods = {
  "/api/vessels": "GET",
  "/api/terminals": "GET",
  [NOTIFICATION_PATHS.registrationChallenge]: "POST",
  [NOTIFICATION_PATHS.confirm]: "POST",
  [NOTIFICATION_PATHS.installation]: "GET",
  [NOTIFICATION_PATHS.currentTrip]: "PUT",
};
const socketPath = process.env.FERRY_NOTIFICATION_FLOW_SOCKET;

// send only fixture traffic over the private Unix relay
const exchange = (method, path, body, credential) =>
  new Promise((resolve, reject) => {
    const headers = body.length
      ? { "Content-Type": "application/json", "Content-Length": body.length }
      : {};
    if (credential) headers[NOTIFICATION_CAPABILITY_HEADER] = credential;
    const upstream = request(
      { socketPath, method, path, headers, timeout: 12_000 },
      (reply) => {
        const chunks = [];
        reply.on("data", (chunk) => chunks.push(chunk));
        reply.on("end", () =>
          resolve({ status: reply.statusCode, content: Buffer.concat(chunks) })
        );
        reply.on("error", reject);
      }
    );
    upstream.on("error", reject);
    upstream.on("timeout", () =>
      upstream.destroy(new Error("Private relay timeout"))
    );
    upstream.end(body);
  });

// avoid exposing the fixture control plane to Chromium
export const relayBrowserRequest = (url, incoming, response) => {
  if (url.search || methods[url.pathname] !== incoming.method) return false;
  void (async () => {
    const chunks = [];
    let bytes = 0;
    for await (const chunk of incoming) {
      bytes += chunk.length;
      if (bytes > 8192) throw new Error("Private relay body exceeded bound");
      chunks.push(chunk);
    }
    const result = await exchange(
      incoming.method,
      url.pathname,
      Buffer.concat(chunks),
      incoming.headers[NOTIFICATION_CAPABILITY_HEADER]
    );
    response.writeHead(result.status, {
      "Content-Type": "application/json",
      "Cache-Control": "no-store",
    });
    response.end(result.content);
  })().catch(() => response.writeHead(502).end());
  return true;
};

// keep fixture control outside all origin pages
const controlRequest = async (path, payload) => {
  const result = await exchange(
    payload ? "PUT" : "GET",
    path,
    Buffer.from(payload ? JSON.stringify(payload) : "")
  );
  assert.equal(
    result.status,
    payload ? 204 : 200,
    `private control ${path} failed`
  );
  return result.content.length ? JSON.parse(result.content) : undefined;
};

// model one isolated Chrome profile while keeping control off the worker's origin
const observeProfile = async (context, origin, waitFor) => {
  const control = context.pages()[0];
  const session = await context.newCDPSession(control);
  const { targetInfo } = await session.send("Target.getTargetInfo");
  const events = [];
  const errors = { worker: 0, page: 0 };
  // count renderer and worker exceptions without persisting their contents
  context.on("weberror", () => {
    errors.page++;
  });
  session.on("ServiceWorker.workerErrorReported", ({ errorMessage }) => {
    if (errorMessage.sourceURL.startsWith(origin)) errors.worker++;
  });
  let registration;
  let version;
  session.on("ServiceWorker.workerRegistrationUpdated", ({ registrations }) => {
    registration =
      registrations.find(
        ({ scopeURL, isDeleted }) => scopeURL === `${origin}/` && !isDeleted
      ) ?? registration;
  });
  session.on("ServiceWorker.workerVersionUpdated", ({ versions }) => {
    version =
      versions.find(
        ({ scriptURL, status }) =>
          scriptURL === `${origin}/service-worker.js` && status === "activated"
      ) ?? version;
  });
  session.on(
    "BackgroundService.backgroundServiceEventReceived",
    ({ backgroundServiceEvent }) => {
      if (backgroundServiceEvent.origin.replace(/\/$/, "") === origin)
        events.push(backgroundServiceEvent.eventName);
    }
  );
  await session.send("ServiceWorker.enable");
  for (const service of ["notifications", "pushMessaging"]) {
    await session.send("BackgroundService.startObserving", { service });
    await session.send("BackgroundService.setRecording", {
      service,
      shouldRecord: true,
    });
  }
  const count = (event) =>
    events.filter((observed) => observed === event).length;
  return {
    errors,
    displays: () => count("Notification displayed"),
    // apply stopped and no-target checks immediately before a cold delivery
    stop: async () => {
      await waitFor(
        () => version,
        "fixture profile did not activate its worker"
      );
      await session.send("ServiceWorker.stopWorker", {
        versionId: version.versionId,
      });
      const observed = await waitFor(async () => {
        const { targetInfos } = await session.send("Target.getTargets");
        const state = {
          runningStatus: version.runningStatus,
          controlledClients: version.controlledClients?.length ?? 0,
          originTargets: targetInfos.filter(
            (target) =>
              target.browserContextId === targetInfo.browserContextId &&
              target.url.startsWith(`${origin}/`)
          ).length,
        };
        return (
          state.runningStatus === "stopped" &&
          !state.controlledClients &&
          !state.originTargets &&
          state
        );
      }, "fixture profile did not stop with zero origin targets");
      assert.equal(context.pages().length, 1);
      assert.equal(control.url(), "about:blank");
      return observed;
    },
    // pass the captured FCM envelope to the installed Firebase worker
    deliver: async (envelope) => {
      await waitFor(
        () => registration && version,
        "fixture profile has no service worker"
      );
      const before = count("Push event completed");
      await session.send("ServiceWorker.deliverPushMessage", {
        origin,
        registrationId: registration.registrationId,
        data: JSON.stringify(envelope),
      });
      await waitFor(
        () => count("Push event completed") > before,
        "captured provider push did not finish"
      );
    },
  };
};

// measure and clear persistent notification contents without logging the envelope
const readNotifications = (page) =>
  page.evaluate(async () => {
    const registration = await navigator.serviceWorker.ready;
    const active = await registration.getNotifications();
    return active.map((item) => {
      item.close();
      return { title: item.title, body: item.body };
    });
  });

// qualify signed-out enrollment and two fresh WSF phases through their real boundaries
export const runLiveFlow = async ({
  origin,
  context,
  launch,
  waitFor,
  desktopNotifications,
}) => {
  assert.equal(
    typeof socketPath,
    "string",
    "private Rust fixture socket is required"
  );
  const { latitude, longitude, targets } =
    await controlRequest("/fixture/scenario");
  // wait for the HTTP-owned actor to publish the genuine underway crossing
  await waitFor(
    async () => {
      const reply = await exchange("GET", "/api/vessels", Buffer.alloc(0));
      const vessel =
        reply.status === 200 && JSON.parse(reply.content).body?.["74"];
      return vessel?.departedTime && vessel.isAtDock === false;
    },
    "WSF did not publish the underway vessel",
    15_000
  );
  const directory = await mkdtemp(join(tmpdir(), "ferry-other-profile-"));
  let otherContext;
  const geolocationCalls = { detector: 0, other: 0 };
  try {
    otherContext = await launch(directory);
    const monitors = {
      detector: await observeProfile(context, origin, waitFor),
      other: await observeProfile(otherContext, origin, waitFor),
    };
    // observe real page geolocation calls while supplying a bounded CDP position
    await context.setGeolocation({ latitude, longitude, accuracy: 5 });
    await context.grantPermissions(["geolocation"], { origin });
    for (const [profile, browserContext] of Object.entries({
      detector: context,
      other: otherContext,
    })) {
      await browserContext.exposeBinding("countFixturePosition", () => {
        geolocationCalls[profile]++;
      });
      await browserContext.addInitScript(() => {
        // count single fixes and watches through the browser's actual APIs
        for (const method of ["getCurrentPosition", "watchPosition"]) {
          const readPosition = navigator.geolocation[method].bind(
            navigator.geolocation
          );
          navigator.geolocation[method] = (...args) => {
            void window.countFixturePosition();
            return readPosition(...args);
          };
        }
      });
    }
    // read a captured envelope without printing any of its data
    const findReceipt = async (profile, kind, phase) => {
      const result = await waitFor(
        async () => {
          const { receipts } = await controlRequest("/fixture/receipts");
          return receipts.find(
            (item) =>
              item.profile === profile &&
              item.envelope.data.type === kind &&
              (!phase || item.envelope.data.phase === phase)
          );
        },
        "expected provider receipt did not arrive",
        12_000
      );
      return result.envelope;
    };
    // verify two independent anonymous devices through the actual setup API
    const verifyDevice = async (browserContext, profile) => {
      const page = await browserContext.newPage();
      await page.goto(`${origin}/flow`);
      await page.bringToFront();
      await page.evaluate((config) => window.mountFixtureFlow(config), {
        detector: profile === "detector",
        target: targets[profile],
      });
      if (profile === "detector") {
        await page
          .getByRole("button", { name: "Use foreground location" })
          .click();
        await page
          .getByText("Detected underway", { exact: true })
          .waitFor({ timeout: 4000 })
          .catch(async () => {
            const status = await page
              .getByTestId("detection")
              .evaluate((element) => ({ ...element.dataset }));
            throw new Error(
              `Foreground detection unavailable ${JSON.stringify({ ...status, geolocationCalls })}`
            );
          });
      }
      // grant synthetic browser permission before the foreground enable gesture
      await browserContext.grantPermissions(
        profile === "detector"
          ? ["geolocation", "notifications"]
          : ["notifications"],
        { origin }
      );
      await page
        .getByRole("button", { name: "Enable current-sailing notifications" })
        .click();
      const proof = await findReceipt(
        profile,
        "notification-registration-proof"
      );
      await monitors[profile].deliver(proof);
      await page
        .getByText("ready", { exact: true })
        .waitFor({ timeout: 12_000 });
      await waitFor(
        () => monitors[profile].displays() === 1,
        "fixed setup display did not materialize"
      );
      const setup = await readNotifications(page);
      assert.equal(setup.length, 1);
      return page;
    };
    const otherPage = await verifyDevice(otherContext, "other");
    await otherPage.close();
    const detectorPage = await verifyDevice(context, "detector");
    await detectorPage
      .getByText("Trip active", { exact: true })
      .waitFor({ timeout: 8000 });
    await detectorPage.close();
    assert.deepEqual(
      geolocationCalls,
      { detector: 1, other: 0 },
      "only one foreground position should be sampled"
    );
    const phases = [];
    // advance only after committed enrollment and the previous observed receipt
    for (const [state, phase] of [
      ["near", "prepare-disembark"],
      ["dock", "arrived"],
    ]) {
      await monitors.detector.stop();
      await monitors.other.stop();
      await controlRequest("/fixture/advance", { state });
      const captured = await findReceipt(
        "detector",
        "sailing-lifecycle",
        phase
      );
      const before = {
        detector: monitors.detector.displays(),
        other: monitors.other.displays(),
        desktop: desktopNotifications.length,
      };
      const cold = {
        detector: await monitors.detector.stop(),
        other: await monitors.other.stop(),
      };
      await monitors.detector.deliver(captured);
      await waitFor(
        () => desktopNotifications.length > before.desktop,
        "phase display did not reach the private desktop"
      );
      assert.equal(desktopNotifications.length - before.desktop, 1);
      assert.equal(monitors.detector.displays() - before.detector, 1);
      assert.equal(monitors.other.displays() - before.other, 0);
      const page = await context.newPage();
      await page.goto(origin);
      const stored = await readNotifications(page);
      assert.ok(
        stored.length === 1 &&
          stored[0].title === captured.notification.title &&
          stored[0].body === captured.notification.body
      );
      phases.push({
        phase,
        detector: stored.length,
        other: 0,
        cold,
      });
      await page.close();
      assert.deepEqual(
        geolocationCalls,
        { detector: 1, other: 0 },
        "delivery must not sample position after the app closes"
      );
    }
    // allow repeated WSF observations to expose any provider duplication
    await delay(900);
    const { receipts } = await controlRequest("/fixture/receipts");
    const emitted = receipts.filter(
      (item) => item.envelope.data.type === "sailing-lifecycle"
    );
    assert.deepEqual(
      emitted.map((item) => [item.profile, item.envelope.data.phase]),
      [
        ["detector", "prepare-disembark"],
        ["detector", "arrived"],
      ]
    );
    const otherInspection = await otherContext.newPage();
    await otherInspection.goto(origin);
    assert.equal((await readNotifications(otherInspection)).length, 0);
    const errors = {
      detector: monitors.detector.errors,
      other: monitors.other.errors,
    };
    assert.deepEqual(errors, {
      detector: { worker: 0, page: 0 },
      other: { worker: 0, page: 0 },
    });
    return {
      verifiedDevices: 2,
      enrollment: "active",
      geolocationCalls,
      phases,
      errors,
    };
  } finally {
    await otherContext?.close();
    await rm(directory, { recursive: true, force: true });
  }
};
