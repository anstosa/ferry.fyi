"use strict";

const assert = require("node:assert/strict");
const { randomBytes, randomUUID } = require("node:crypto");
const dns = require("node:dns");
const { once } = require("node:events");
const { setTimeout: wait } = require("node:timers/promises");

const project = "notification-fixture";
const subject = "auth0|https-fixture";
const data = { title: "Fixture title", body: "Fixture body", url: "/" };
const accepted = { providerSubmission: "accepted" };
const unknown = { providerSubmission: "unknown", reason: "unavailable" };
let stage = "proxy validation";

// prevent any unintended external resolution before loading the sender
async function verifyProxyIsolation() {
  assert.equal(process.env.NODE_USE_ENV_PROXY, "1");
  assert.match(process.env.HTTPS_PROXY, /^http:\/\/127\.0\.0\.1:\d+$/u);
  assert.equal(process.env.NO_PROXY, "");
  assert.notEqual(process.env.NODE_TLS_REJECT_UNAUTHORIZED, "0");
  const { lookup } = dns;
  let deniedLookups = 0;
  dns.lookup = (hostname, ...args) => {
    // permit only local fixture resolution
    if (hostname === "127.0.0.1" || hostname === "::1") {
      return lookup(hostname, ...args);
    }
    deniedLookups += 1;
    return queueMicrotask(() => args.at(-1)(new Error("non-loopback DNS denied")));
  };
  await assert.rejects(fetch("https://notification-denied.invalid/", {
    signal: AbortSignal.timeout(1500)
  }));
  return () => assert.equal(deniedLookups, 0, "all external authority attempts used CONNECT");
}

// authorize schema setup only on the owned disposable database
async function prepareDatabase() {
  const { Sequelize } = require("sequelize");
  const target = new URL(process.env.NOTIFICATION_API_FIXTURE_URL);
  assert.equal(target.protocol, "postgresql:");
  assert.equal(target.hostname, "127.0.0.1");
  assert.equal(target.pathname, "/fixture");
  assert.equal(target.search, "?sslmode=disable");
  assert.ok(target.port);
  const inspection = new Sequelize(target.href, { logging: false });
  // verify the database marker before importing its configured models
  try {
    const [[row]] = await inspection.query(
      "SELECT shobj_description(oid, 'pg_database') marker FROM pg_database WHERE datname = current_database()"
    );
    assert.equal(row.marker, "ferry-runtime-disposable-v1");
  } finally {
    await inspection.close();
  }
  process.env.DATABASE_URL = target.href;
  const { db, dbInit } = require("../../server/lib/db.ts");
  // release the pool if fixture migrations fail
  try {
    await dbInit;
    const migrations = [
      "20260701000100-create-user-settings.js",
      "20260714000100-add-user-settings-favorite-routes.js",
      "20260724000500-create-admin-session-revocations.js",
      "20260724000700-create-notification-controls.js",
      "20260724001000-create-notification-runtime-statuses.js"
    ];
    // use owning migrations for the notification boundary
    for (const filename of migrations) {
      await require(`../../server/migrations/${filename}`).up(db.getQueryInterface(), Sequelize);
    }
    const { ProviderActionWindow } = require("../../server/models/ProviderActionWindow.ts");
    await ProviderActionWindow.sync();
    await db.query('ALTER TABLE "ProviderActionWindows" ADD CONSTRAINT provider_action_count CHECK ("count" BETWEEN 0 AND 20)');
    await require("../../server/migrations/20261228000100-create-notification-devices-and-trips.js")
      .up(db.getQueryInterface());
    await require("../../server/migrations/20261228000300-fence-notification-admission.js")
      .up(db.getQueryInterface());
    await require("../../server/migrations/20261228000400-quarantine-rejected-notification-targets.js")
      .up(db.getQueryInterface());
    return db;
  } catch (error) {
    await db.close();
    throw error;
  }
}

// exercise account and durable delivery against the same real transport
async function verifyDelivery(db) {
  const { DateTime } = require("luxon");
  const { createOneTimeSailingAlertRule } = require("../../shared/lib/alertSubscriptions.ts");
  const {
    sendNotificationRegistrationProof, sendPush, sendStagedNotificationIntent
  } = require("../../server/lib/push.ts");
  const { setNotificationsPaused } = require("../../server/lib/admin/notificationPolicy.ts");
  const { NotificationRuntimeStatus } = require("../../server/models/NotificationRuntimeStatus.ts");
  const { UserSettings } = require("../../server/models/UserSettings.ts");
  const {
    NotificationCurrentTrip,
    NotificationDeliveryIntent,
    NotificationDeliveryOrigin,
    NotificationDuePhase,
    NotificationFollowRuleRevision,
    NotificationInstallation,
    NotificationRegistrationChallenge
  } = require("../../server/models/Notifications.ts");
  const { notificationDigest, withLockedInstallations } =
    require("../../server/services/notifications/installations.ts");
  const { readyAccountPushes } = require("../../server/services/notifications/recipients.ts");
  const { sweepNotificationDeliveries, configureCompatibilityNotificationRunner, reserveNotificationRefresh, commitNotificationRefresh } = require("../../server/services/notifications/runner.ts");
  const { BackgroundRegistry } = require("../../server/lib/serverLifecycle.ts");
  const { startNotificationRegistration, confirmNotificationRegistration } = require("../../server/services/notifications/registration.ts");
  const { stageTripSourceEvidence } = require("../../server/services/notifications/tripSourceEvidence.ts");
  const { lockSubjectAuthorization } = require("../../server/lib/admin/sessionRevocation.ts");
  const { stopNotificationTrip } = require("../../server/services/notifications/currentTrip.ts");
  const { updateNotificationFollowRuleRevisions } = require("../../server/services/notifications/followRules.ts");
  const { withTicketWalletSettingsWrite } = require("../../server/lib/ticketWallet.ts");

  // use the account-write boundary and revision service from the settings route
  const writeFollows = (change) => withTicketWalletSettingsWrite(
    subject,
    Math.floor(Date.now() / 1000),
    false,
    async (transaction) => {
      const settings = await UserSettings.findByPk(subject, { transaction });
      const before = settings.appMetadata.alertRules;
      const after = change(before);
      await updateNotificationFollowRuleRevisions(subject, before, after, transaction);
      await settings.update({
        appMetadata: { ...settings.appMetadata, alertRules: after }
      }, { transaction });
    }
  );

  // seed only synthetic previously verified destinations
  const createDevice = (scenario, owner = null) => NotificationInstallation.create({
    capabilityDigest: notificationDigest(randomUUID()),
    expiresAt: new Date(Date.now() + 45_000),
    lastSeenAt: new Date(),
    platform: "web",
    providerProject: project,
    targetKind: "fcm-token",
    target: `fixture-${scenario}`,
    subject: owner
  });

  // capture real recipient work from the account resolver
  const accountDevice = async (scenario) => {
    const device = await createDevice(scenario, subject);
    const candidates = readyAccountPushes({ data, expiresAt: new Date(Date.now() + 60_000), subject });
    // select the current synthetic device without looking up its raw target
    for await (const candidate of candidates) {
      // capture the exact resolver revisions for this case
      if (candidate.installationId === device.id) {
        return { device, candidate };
      }
    }
    throw new Error("fixture recipient absent");
  };

  // model one staged phase with the selected exact durable origins
  const stageTripIntent = async (scenario, lifetimeMs = 60_000, expandInRunner = false, options = {}) => {
    const { origin = "automatic", tripLifetimeMs = lifetimeMs } = options;
    const explicit = origin !== "automatic";
    const automatic = origin !== "explicit";
    const device = await createDevice(scenario, explicit ? subject : null);
    const now = new Date();
    const departedAt = new Date(now.getTime() - 60_000);
    const phase = await NotificationDuePhase.create({
      crossingKey: `fixture-crossing-${scenario}`,
      phase: "prepare-disembark",
      serviceDate: departedAt.toISOString().slice(0, 10),
      scheduledDepartureAt: departedAt,
      departedAt,
      departureTerminalId: "14",
      arrivalTerminalId: "5",
      vesselId: "7",
      automaticEligible: automatic,
      explicitEligible: explicit,
      observedAt: now,
      sourceObservedAt: now,
      expiresAt: new Date(now.getTime() + lifetimeMs)
    });
    const trip = automatic ? await NotificationCurrentTrip.create({
      ...phase.get({ plain: true }),
      installationId: device.id,
      lastUnderwaySourceAt: now,
      expiresAt: new Date(now.getTime() + tripLifetimeMs)
    }) : null;
    // let the real runner materialize the new source in the concurrency fixture
    const intent = expandInRunner ? null : await NotificationDeliveryIntent.create({
      installationId: device.id,
      crossingKey: phase.crossingKey,
      phase: phase.phase,
      tripId: trip?.id ?? null,
      expectedTokenRevision: device.tokenRevision,
      expiresAt: phase.expiresAt
    });
    // use the persisted revision and the same account binding as the sender
    if (explicit) {
      const follow = createOneTimeSailingAlertRule({
        id: scenario,
        routeKey: "14:5",
        sailingTime: DateTime.fromJSDate(phase.scheduledDepartureAt),
        terminalIds: ["14"]
      });
      await writeFollows((rules) => [...rules, follow]);
      const revision = await NotificationFollowRuleRevision.findOne({
        where: { subject, ruleIdDigest: notificationDigest(follow.id) },
        rejectOnEmpty: true
      });
      await NotificationDeliveryOrigin.create({
        intentId: intent.id,
        ruleRevisionId: revision.id,
        bindingRevision: device.bindingRevision
      });
    }
    return { device, intent, phase, trip };
  };

  // use the real queue for the durable intent reference
  const sendIntent = (intent) => sendStagedNotificationIntent(intent.id, () => true);
  const unavailable = { providerSubmission: "not-submitted", reason: "unavailable" };
  const failed = { providerSubmission: "not-submitted", reason: "failed" };

  stage = "verified account acceptance";
  await UserSettings.create({
    subject,
    favoriteRouteIds: [],
    appMetadata: {
      alertRules: [createOneTimeSailingAlertRule({
        id: "fixture-consent",
        routeKey: "14:5",
        sailingTime: DateTime.now(),
        terminalIds: ["14"]
      })]
    }
  });
  const first = await accountDevice("accepted");
  assert.deepEqual(await sendPush(first.candidate), accepted);
  console.log("  accepted one resolved account delivery");

  stage = "definite retry";
  const retry = await accountDevice("retry");
  assert.deepEqual(await sendPush(retry.candidate), accepted);
  console.log("  retried a definite HTTP 503 and received provider acceptance");

  stage = "global pause during first attempt";
  const paused = await accountDevice("paused");
  // commit the policy before the fixture releases the first 503
  const pauseCommit = once(process, "message").then(async ([command]) => {
    assert.equal(command, "pause");
    await setNotificationsPaused(true);
    process.send("paused");
  });
  const [pauseResult] = await Promise.all([sendPush(paused.candidate), pauseCommit]);
  assert.deepEqual(pauseResult, { providerSubmission: "not-submitted", reason: "paused" });
  await setNotificationsPaused(false);
  console.log("  global pause committed during a 503 suppressed the physical retry");

  stage = "current target veto after committed retry";
  const rotated = await stageTripIntent("rotate");
  assert.deepEqual(await sendIntent(rotated.intent), unavailable);
  await rotated.intent.reload();
  assert.equal(rotated.intent.state, "pending");
  assert.equal(rotated.intent.attemptCount, 1);
  await withLockedInstallations({ id: rotated.device.id }, async ([device], transaction) => {
    await device.update({ target: "fixture-new-revision", tokenRevision: 2 }, { transaction });
  });
  // cross the persisted retry deadline before testing the current target gate
  await wait(Math.max(0, rotated.intent.retryAt.getTime() - Date.now()));
  assert.deepEqual(await sendIntent(rotated.intent), unavailable);
  await rotated.intent.reload();
  assert.equal(rotated.intent.state, "not_submitted");
  assert.equal(rotated.intent.attemptCount, 1);
  assert.equal((await rotated.device.reload()).tokenRevision, 2);
  console.log("  durable 503 retry rejected the superseded destination revision");

  stage = "verified destination carries its definite 503 retry";
  const checked = await stageTripIntent("verified-rotate", 30_000);
  assert.deepEqual(await sendIntent(checked.intent), unavailable);
  await checked.intent.reload();
  const { retryAt, expiresAt } = checked.intent;
  assert.equal(checked.intent.attemptCount, 1);
  const proofReceipt = once(process, "message");
  const attemptId = randomUUID();
  const proof = await startNotificationRegistration(checked.device.capabilityDigest, {
    attemptId, expectedInstallationId: checked.device.id, expectedTokenRevision: 1,
    platform: "web", target: "fixture-rotate-new"
  }, "127.0.0.1");
  assert.deepEqual(proof, { attemptId, status: "pending" });
  const [receipt] = await proofReceipt;
  assert.equal(receipt.attemptId, attemptId);
  const readyRotation = await confirmNotificationRegistration(checked.device.capabilityDigest, receipt);
  assert.equal(readyRotation.installationId, checked.device.id);
  assert.equal(readyRotation.tokenRevision, 2);
  await checked.intent.reload();
  assert.equal(checked.intent.state, "pending");
  assert.equal(checked.intent.expectedTokenRevision, 2);
  assert.deepEqual(checked.intent.retryAt, retryAt);
  assert.deepEqual(checked.intent.expiresAt, expiresAt);
  assert.equal(checked.intent.attemptCount, 1);
  await wait(Math.max(0, retryAt.getTime() - Date.now()));
  assert.deepEqual(await sendIntent(checked.intent), accepted);
  assert.deepEqual(await sendIntent(checked.intent), unavailable);
  assert.equal((await checked.intent.reload()).attemptCount, 2);
  console.log("  a real proof confirmation moved the same definitive retry to the verified destination");

  stage = "hung real request recovery";
  const hung = await stageTripIntent("hung");
  const beforeHung = performance.now();
  assert.deepEqual(await sendIntent(hung.intent), unknown);
  const hungElapsed = performance.now() - beforeHung;
  assert.ok(hungElapsed >= 4500 && hungElapsed <= 6000);
  assert.equal((await hung.intent.reload()).state, "unknown");
  assert.deepEqual(await sendIntent(hung.intent), unavailable);
  assert.equal((await hung.intent.reload()).attemptCount, 1);
  console.log("  hung request settled unknown and was never replayed");

  stage = "malformed provider response";
  const malformed = await accountDevice("malformed");
  assert.deepEqual(await sendPush(malformed.candidate), failed);
  assert.equal((await malformed.device.reload()).tokenRevision, 1);
  console.log("  HTTP 400 INVALID_ARGUMENT preserved the verified installation");

  stage = "exact unregistered quarantine";
  const unregistered = await accountDevice("unregistered");
  assert.deepEqual(await sendPush(unregistered.candidate), failed);
  assert.ok((await unregistered.device.reload()).targetRejectedAt instanceof Date);
  assert.deepEqual(await sendPush(unregistered.candidate), unavailable);
  assert.ok(await NotificationInstallation.findByPk(malformed.device.id));
  assert.equal((await rotated.device.reload()).tokenRevision, 2);
  console.log("  explicit HTTP 404 UNREGISTERED quarantined only the rejected target");

  stage = "provider redirect and response budget";
  const redirected = await accountDevice("redirect");
  assert.deepEqual(await sendPush(redirected.candidate), failed);
  const oversized = await accountDevice("oversized");
  assert.deepEqual(await sendPush(oversized.candidate), unknown);
  assert.equal((await oversized.device.reload()).targetRejectedAt, null);
  console.log("  provider redirects were refused and an oversized receipt stayed unknown without quarantine");

  stage = "post-provider SQL rollback";
  const rollback = await stageTripIntent("rollback");
  await db.query(`
    CREATE FUNCTION fail_notification_fixture_acceptance() RETURNS trigger LANGUAGE plpgsql AS $$
    BEGIN IF NEW.state = 'accepted' THEN RAISE EXCEPTION 'fixture outcome failure'; END IF; RETURN NEW; END $$;
    CREATE TRIGGER fixture_fail_acceptance BEFORE UPDATE ON "NotificationDeliveryIntents"
      FOR EACH ROW EXECUTE FUNCTION fail_notification_fixture_acceptance()
  `);
  // inject failure only while settling the provider-accepted outcome
  try {
    assert.deepEqual(await sendIntent(rollback.intent), unknown);
    assert.equal((await rollback.intent.reload()).state, "admitted");
  } finally {
    await db.query('DROP TRIGGER fixture_fail_acceptance ON "NotificationDeliveryIntents"');
  }
  await rollback.intent.update({ admittedAt: new Date(Date.now() - 15_000) });
  await sweepNotificationDeliveries();
  assert.equal((await rollback.intent.reload()).state, "unknown");
  assert.deepEqual(await sendIntent(rollback.intent), unavailable);
  assert.equal((await rollback.intent.reload()).attemptCount, 1);
  console.log("  rollback after provider acceptance recovered as unknown without replay");

  stage = "fair proof retry handoff";
  await db.query(`
    CREATE TABLE "FixtureNotificationStatusDeltas" ("queuedDelta" int, "inFlightDelta" int);
    CREATE FUNCTION capture_fixture_notification_status() RETURNS trigger LANGUAGE plpgsql AS $$
    BEGIN
      INSERT INTO "FixtureNotificationStatusDeltas" VALUES (
        NEW."queuedCount" - OLD."queuedCount", NEW."inFlightCount" - OLD."inFlightCount"
      );
      RETURN NEW;
    END $$;
    CREATE TRIGGER fixture_capture_notification_status AFTER UPDATE ON "NotificationRuntimeStatuses"
      FOR EACH ROW EXECUTE FUNCTION capture_fixture_notification_status()
  `);
  const fair = await stageTripIntent("fair-phase", 30_000);
  const blockingProof = once(process, "message");
  const setup = startNotificationRegistration(notificationDigest(randomUUID()), {
    attemptId: randomUUID(), platform: "web", target: "fixture-proof-retry"
  }, "127.0.0.1").catch((error) => error.error);
  const [command] = await blockingProof;
  assert.equal(command, "proof-in-flight");
  let proofResolved = false;
  void setup.then(() => { proofResolved = true; });
  const delivering = sendIntent(fair.intent);
  const queueDeadline = Date.now() + 1000;
  // wait for the real status reservation before returning the proof's first 429
  while (Date.now() < queueDeadline && !(await NotificationRuntimeStatus.findByPk("push"))?.queuedCount) {
    await wait(10);
  }
  assert.ok((await NotificationRuntimeStatus.findByPk("push")).queuedCount > 0);
  process.send("phase-queued");
  assert.deepEqual(await delivering, accepted);
  assert.equal(proofResolved, false);
  assert.ok(new Date() < fair.intent.expiresAt);
  assert.equal(await setup, "unavailable");
  assert.equal((await fair.intent.reload()).attemptCount, 1);
  const [deltas] = await db.query(`
    SELECT "queuedDelta", "inFlightDelta", count(*)::int AS count
    FROM "FixtureNotificationStatusDeltas"
    GROUP BY "queuedDelta", "inFlightDelta" ORDER BY "queuedDelta", "inFlightDelta"
  `);
  assert.deepEqual(deltas, [
    { queuedDelta: -1, inFlightDelta: 1, count: 2 },
    { queuedDelta: 0, inFlightDelta: -1, count: 2 },
    { queuedDelta: 1, inFlightDelta: 0, count: 2 }
  ]);
  console.log("  ready disembark used the next physical turn while proof retries were pending");

  stage = "legacy retry while the real phase runner advances";
  const runner = new BackgroundRegistry();
  try {
    const legacy = await accountDevice("runner-legacy");
    const successor = await accountDevice("runner-successor");
    configureCompatibilityNotificationRunner(runner);
    const capture = reserveNotificationRefresh();
    assert.ok(capture?.batchAllowed);
    const legacyDone = Promise.withResolvers();
    let completed = false;
    capture.deliveries.push(async (expiresAt, stillOwned) => {
      const result = await sendPush({ ...legacy.candidate, expiresAt, stillOwned });
      completed = true;
      assert.deepEqual(result, accepted);
    });
    capture.deliveries.push(async (expiresAt, stillOwned) => {
      assert.equal(completed, true);
      legacyDone.resolve(await sendPush({ ...successor.candidate, expiresAt, stillOwned }));
    });
    const started = once(process, "message");
    commitNotificationRefresh(capture);
    const [legacyInFlight] = await started;
    assert.equal(legacyInFlight, "runner-legacy-in-flight");
    const due = await stageTripIntent("runner-phase", 30_000, true);
    const deadline = Date.now() + 3000;
    let ready;
    // hold the first legacy response until the phase is independently materialized
    while (Date.now() < deadline && !ready) {
      ready = await NotificationDeliveryIntent.findOne({ where: { installationId: due.device.id } });
      await wait(20);
    }
    assert.ok(ready);
    assert.equal(ready.expiresAt.getTime(), due.phase.expiresAt.getTime());
    assert.equal(completed, false);
    process.send("runner-phase-staged");
    assert.deepEqual(await legacyDone.promise, accepted);
    assert.equal((await ready.reload()).state, "accepted");
    assert.equal(ready.attemptCount, 1);
    console.log("  due phase used the next real runner turn before the active legacy batch settled");
  } finally {
    assert.equal(await runner.stop(Date.now() + 6000), true);
  }

  stage = "real runner shutdown while provider is holding the wire";
  const stoppingOwner = new BackgroundRegistry();
  const stoppingDestination = await accountDevice("runner-stop");
  configureCompatibilityNotificationRunner(stoppingOwner);
  const stoppedBatch = reserveNotificationRefresh();
  assert.ok(stoppedBatch?.batchAllowed);
  const stoppingResult = Promise.withResolvers();
  let successors = 0;
  stoppedBatch.deliveries.push(async (expiresAt, stillOwned) => {
    stoppingResult.resolve(await sendPush({ ...stoppingDestination.candidate, expiresAt, stillOwned }));
  }, async () => { successors += 1; });
  const startedStop = once(process, "message");
  commitNotificationRefresh(stoppedBatch);
  const [stopInFlight] = await startedStop;
  assert.equal(stopInFlight, "runner-stop-in-flight");
  // use all four reserved batch positions while the first is in transport
  for (let index = 0; index < 3; index += 1) {
    const next = reserveNotificationRefresh();
    assert.ok(next?.batchAllowed);
    next.deliveries.push(async () => { successors += 1; });
    commitNotificationRefresh(next);
  }
  const dueOnly = reserveNotificationRefresh();
  assert.equal(dueOnly?.batchAllowed, false);
  commitNotificationRefresh(dueOnly);
  let stopReturned = false;
  const stopping = stoppingOwner.stop(Date.now() + 6000).then((result) => {
    stopReturned = true;
    return result;
  });
  await wait(25);
  assert.equal(stopReturned, false);
  assert.equal(stoppingOwner.canStart(), false);
  process.send("runner-stopped-admission");
  assert.equal(await stopping, true);
  assert.deepEqual(await stoppingResult.promise, unavailable);
  assert.equal(successors, 0);
  console.log("  the four-slot runner closed admission and drained its held physical turn without successor work");

  // pause the final transport at a real client hello and count requests by case
  const afterHeldTls = async (name, submit, change, deadline) => {
    // bound each ipc exchange independently and report the synthetic case
    const message = (step) => {
      stage = `${name} ${step}`;
      return once(process, "message", { signal: AbortSignal.timeout(4500) });
    };
    const armed = message("arming");
    process.send({ step: "tls-arm", name, deadline });
    assert.deepEqual((await armed)[0], { step: "tls-armed", name });
    const handshake = message("waiting for client hello");
    const sending = submit();
    assert.deepEqual((await handshake)[0], { step: "tls-held", name });
    try {
      stage = `${name} changing authority`;
      await change();
    } finally {
      // always release the dedicated loopback connection
      process.send({ step: "tls-release", name });
    }
    const result = await sending;
    const counted = message("checking provider count");
    process.send({ step: "tls-settled", name });
    assert.deepEqual((await counted)[0], { step: "tls-counted", name });
    return result;
  };

  // commit public cancellation after durable admission and before tls completes
  for (const origin of ["automatic", "explicit", "mixed"]) {
    const scenario = `tls-cancel-${origin}`;
    const { intent, phase } = await stageTripIntent(scenario, 30_000, false, { origin });
    assert.deepEqual(await afterHeldTls(scenario, () => sendIntent(intent), async () => {
      assert.equal((await intent.reload()).state, "admitted");
      assert.equal(intent.attemptCount, 1);
      await db.transaction((transaction) => stageTripSourceEvidence(
        [{ kind: "cancelled", crossingKey: phase.crossingKey }],
        new Date(),
        transaction
      ));
    }), unavailable);
    assert.equal((await intent.reload()).state, "not_submitted");
    assert.equal(intent.attemptCount, 0);
  }
  console.log("  cancelled automatic, explicit and mixed phases produced zero HTTP attempts after held TLS");

  // construct platform lifetimes after tls from the shorter automatic trip expiry
  const delayed = await stageTripIntent("tls-fresh-ttl", 30_000, false, { tripLifetimeMs: 10_000 });
  const delayedDeadline = delayed.trip.expiresAt.getTime();
  assert.deepEqual(await afterHeldTls(
    "tls-fresh-ttl",
    () => sendIntent(delayed.intent),
    () => wait(2300),
    delayedDeadline
  ), accepted);
  assert.equal((await delayed.intent.reload()).attemptCount, 1);
  console.log("  delayed eligible phase sent once with its original effective deadline in three provider expiry fields");

  // commit private revocation while the admitted sender is still waiting for tls
  for (const [mutation, origin] of [
    ["stop", "automatic"], ["follow", "explicit"],
    ["stop", "mixed"], ["follow", "mixed"]
  ]) {
    const scenario = `tls-${mutation}-${origin}`;
    const { device, intent, phase, trip } = await stageTripIntent(
      scenario, 30_000, false, { origin, tripLifetimeMs: 12_000 }
    );
    const survives = origin === "mixed";
    const deadline = survives
      ? (mutation === "stop" ? phase.expiresAt : trip.expiresAt).getTime()
      : undefined;
    const result = await afterHeldTls(scenario, () => sendIntent(intent), async () => {
      assert.equal((await intent.reload()).state, "admitted");
      assert.equal(intent.attemptCount, 1);
      const change = mutation === "stop"
        ? stopNotificationTrip(device.capabilityDigest, { tripId: trip.id })
        : writeFollows((rules) => rules.filter(({ id }) => id !== scenario));
      // detect a mutation waiting behind the sender instead of committing
      const committed = await Promise.race([
        change.then(() => true),
        wait(1500, false, { ref: false })
      ]);
      assert.equal(committed, true, "phase mutation must commit before TLS release");
      // read committed storage while the provider still has no client hello
      if (mutation === "stop") {
        assert.equal(await NotificationCurrentTrip.findByPk(trip.id), null);
        assert.equal((await intent.reload()).tripId, null);
      } else {
        const settings = await UserSettings.findByPk(subject);
        assert.ok(!settings.appMetadata.alertRules.some(({ id }) => id === scenario));
        assert.equal(await NotificationDeliveryOrigin.count({ where: { intentId: intent.id } }), 0);
      }
    }, deadline);
    assert.deepEqual(result, survives ? accepted : unavailable);
    assert.equal((await intent.reload()).state, survives ? "accepted" : "not_submitted");
    assert.equal(intent.attemptCount, survives ? 1 : 0);
  }
  console.log("  Stop and exact follow removal committed during TLS, with one send only when an independent origin survived");

  // owner loss after admission can return known-unsent work to the queue
  const abandoned = await stageTripIntent("tls-owner-loss", 30_000);
  let owned = true;
  assert.deepEqual(await afterHeldTls(
    "tls-owner-loss",
    () => sendStagedNotificationIntent(abandoned.intent.id, () => owned),
    async () => { owned = false; }
  ), unavailable);
  assert.equal((await abandoned.intent.reload()).state, "pending");
  assert.equal(abandoned.intent.attemptCount, 0);

  // account consent can change after the original recipient snapshot
  const relayed = await accountDevice("tls-account-consent");
  assert.deepEqual(await afterHeldTls("tls-account-consent", () => sendPush(relayed.candidate), () =>
    db.transaction(async (transaction) => {
      await lockSubjectAuthorization(subject, transaction);
      await UserSettings.update({ appMetadata: { alertRules: [] } }, { where: { subject }, transaction });
    })
  ), unavailable);
  console.log("  lost phase ownership and revoked account consent made zero HTTP attempts after held TLS");

  // leave the pre-wire timeout last because its late tls socket may enter the pool
  for (const reason of ["consumed", "nonce", "revision", "paused", "stale-expiry", "expired"]) {
    const scenario = `tls-proof-${reason}`;
    const device = reason === "revision" ? await createDevice("proof-custody") : null;
    const now = Date.now();
    const proof = {
      attemptId: randomUUID(),
      capabilityDigest: device?.capabilityDigest ?? notificationDigest(randomUUID()),
      expiresAt: new Date(now + (reason === "expired" ? 1600 : 20_000)),
      nonce: randomBytes(32).toString("base64url"),
      providerProject: project,
      target: `fixture-${scenario}`
    };
    const challenge = await NotificationRegistrationChallenge.create({
      id: proof.attemptId,
      capabilityDigest: proof.capabilityDigest,
      expiresAt: proof.expiresAt,
      nonceDigest: notificationDigest(proof.nonce),
      platform: "web",
      providerProject: project,
      target: proof.target,
      targetKind: "fcm-token",
      installationId: device?.id ?? null,
      expectedTokenRevision: device?.tokenRevision ?? null
    });
    const blocked = await afterHeldTls(scenario, () => sendNotificationRegistrationProof(proof), async () => {
      // invalidate exactly the proof fact named by this case
      if (reason === "consumed") {
        await challenge.update({ consumedAt: new Date() });
      } else if (reason === "nonce") {
        await challenge.update({ nonceDigest: notificationDigest(randomUUID()) });
      } else if (reason === "revision") {
        await withLockedInstallations({ id: device.id }, ([locked], transaction) =>
          locked.update({ tokenRevision: 2 }, { transaction })
        );
      } else if (reason === "paused") {
        await setNotificationsPaused(true);
      } else if (reason === "stale-expiry") {
        await NotificationRegistrationChallenge.update({
          createdAt: new Date(now - 2000),
          expiresAt: new Date(now - 1000)
        }, { where: { id: challenge.id } });
        assert.ok((await challenge.reload()).expiresAt <= new Date());
      } else {
        await wait(Math.max(0, proof.expiresAt.getTime() - Date.now() + 25));
      }
    });
    assert.deepEqual(blocked, reason === "paused"
      ? { providerSubmission: "not-submitted", reason: "paused" }
      : unavailable);
    // reset the one global policy change before the remaining cases
    if (reason === "paused") {
      await setNotificationsPaused(false);
    }
  }
  console.log("  expired, consumed, superseded, rotated and paused proofs made zero HTTP attempts after held TLS");

  stage = "queue drain";
  const aggregate = await NotificationRuntimeStatus.findByPk("push");
  assert.ok(aggregate);
  assert.equal(aggregate.queuedCount, 0);
  assert.equal(aggregate.inFlightCount, 0);
  console.log("  aggregate queue and in-flight counts both drained to zero");
}

// run the serial checks and close only the owned fixture resources
async function check() {
  const verifyNoDirectDns = await verifyProxyIsolation();
  stage = "disposable PostgreSQL setup";
  const db = await prepareDatabase();
  // keep database and process shutdown bounded by the parent fixture
  try {
    await verifyDelivery(db);
    verifyNoDirectDns();
  } finally {
    await db.close();
  }
}

// keep raw subjects, credentials and data out of test output
check().catch((error) => {
  const location = error.stack?.match(/notification-provider-https-child\.cjs:\d+/u)?.[0];
  console.error(`TypeScript HTTPS child failed during ${stage} (${location ?? "fixture boundary"})`);
  process.exitCode = 1;
}).finally(() => {
  // allow the isolated ipc child to exit
  if (process.connected) {
    process.disconnect();
  }
});
