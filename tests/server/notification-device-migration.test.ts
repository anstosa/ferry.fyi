import { randomUUID } from "node:crypto";
import { createRequire } from "node:module";

import { QueryTypes, type Sequelize } from "sequelize";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

import { NOTIFICATION_REGISTRATION_PROOF_TYPE } from "../../shared/contracts/notifications";
import { validateNotificationFixtureUrl } from "./notification-fixture-database";

const require = createRequire(import.meta.url);
const migration = require("../../server/migrations/20261228000100-create-notification-devices-and-trips.js");
const fenceMigration = require("../../server/migrations/20261228000300-fence-notification-admission.js");
const quarantineMigration = require("../../server/migrations/20261228000400-quarantine-rejected-notification-targets.js");
const fixtureUrl = process.env.NOTIFICATION_MIGRATION_FIXTURE_URL;
const legacySubject = "notification-fixture-legacy";
const priorSettings = {
  alertRules: [{ id: "saved-rule" }],
  fcmToken: "legacy-unproven-destination"
};

// run database assertions only against the disposable migration fixture
describe.skipIf(!fixtureUrl)(
  "notification device migration on PostgreSQL",
  () => {
    let database: Sequelize | undefined;
    let models: typeof import("../../server/models/Notifications");

    // require the explicitly marked loopback database
    beforeAll(async () => {
      vi.stubEnv("DATABASE_URL", await validateNotificationFixtureUrl(fixtureUrl!));
      const { db, dbInit } = await import("../../server/lib/db");
      database = db;
      await dbInit;
      await db.query(
        `INSERT INTO "UserSettings" (subject, "appMetadata", "createdAt", "updatedAt")
       VALUES ($1, $2::jsonb, now(), now())`,
        { bind: [legacySubject, JSON.stringify(priorSettings)] }
      );
      await migration.up(db.getQueryInterface());
      await fenceMigration.up(db.getQueryInterface());
      const previousId = randomUUID();
      await db.query(
        `INSERT INTO "NotificationInstallations"
        (id, "capabilityDigest", platform, "providerProject", "targetKind", target, "lastSeenAt", "expiresAt")
        VALUES ($1, repeat('e', 64), 'web', 'disposable', 'fcm-token', 'pre-quarantine-fixture',
          now(), now() + interval '1 hour')`,
        { bind: [previousId] }
      );
      await quarantineMigration.up(db.getQueryInterface());
      models = await import("../../server/models/Notifications");
      const previouslyVerified =
        await models.NotificationInstallation.findByPk(previousId);
      expect(previouslyVerified).toMatchObject({
        targetRejectedAt: null,
        tokenRevision: 1
      });
      await previouslyVerified!.destroy();
    });

    // close only this suite's resources
    afterAll(async () => {
      await database?.close();
      vi.unstubAllEnvs();
    });

    // create visible test targets and their private model attributes
    const installation = (suffix: string, subject: string | null = null) => {
      const now = new Date();
      return {
        capabilityDigest: suffix.repeat(64),
        expiresAt: new Date(now.getTime() + 60_000),
        lastSeenAt: now,
        platform: "web",
        providerProject: "disposable",
        subject,
        target: `synthetic-target-${suffix}`,
        targetKind: "fcm-token"
      };
    };

    // validate migration and model behavior for existing users
    it("preserves saved settings and permits independent verified destinations", async () => {
      const [row] = await database!.query<{
        appMetadata: typeof priorSettings;
      }>(`SELECT "appMetadata" FROM "UserSettings" WHERE subject = $1`, {
        bind: [legacySubject],
        type: QueryTypes.SELECT
      });
      expect(row.appMetadata).toEqual(priorSettings);
      const { NotificationInstallation } = models;
      expect(await NotificationInstallation.count()).toBe(0);

      const web = await NotificationInstallation.create(
        installation("a", legacySubject)
      );
      const native = await NotificationInstallation.create({
        ...installation("b", legacySubject),
        platform: "android"
      });
      expect(web.id).not.toBe(native.id);
      expect(web.tokenRevision).toBe(1);
      expect((await web.reload()).targetRejectedAt).toBeNull();
      expect(native.bindingRevision).toBe(1);
      expect(
        await NotificationInstallation.count({
          where: { subject: legacySubject }
        })
      ).toBe(2);
      await expect(
        NotificationInstallation.create({
          ...installation("c"),
          target: web.target
        })
      ).rejects.toMatchObject({ parent: { code: "23505" } });
      await expect(
        NotificationInstallation.create({
          ...installation("c"),
          subject: "unknown-subject"
        })
      ).rejects.toMatchObject({ parent: { code: "23503" } });
      const unbound = await NotificationInstallation.create(installation("c"));
      expect(unbound.subject).toBeNull();
    });

    // exercise proof expiry and concurrent candidate exclusivity
    it("reserves one pending proof for each capability and destination", async () => {
      const { NotificationRegistrationChallenge } = models;
      const createdAt = new Date();
      const expiresAt = new Date(createdAt.getTime() + 60_000);
      const pending = {
        ...installation("d"),
        createdAt,
        expiresAt,
        id: randomUUID(),
        nonceDigest: "e".repeat(64)
      };
      await NotificationRegistrationChallenge.create(pending);
      const otherAttempt = { ...pending, id: randomUUID() };
      await expect(
        NotificationRegistrationChallenge.create({
          ...otherAttempt,
          capabilityDigest: "f".repeat(64)
        })
      ).rejects.toMatchObject({ parent: { code: "23505" } });
      await expect(
        NotificationRegistrationChallenge.create({
          ...otherAttempt,
          target: "different-target"
        })
      ).rejects.toMatchObject({ parent: { code: "23505" } });
      await expect(
        NotificationRegistrationChallenge.update(
          { consumedAt: expiresAt },
          { where: { id: pending.id } }
        )
      ).rejects.toMatchObject({ parent: { code: "23514" } });
      await NotificationRegistrationChallenge.update(
        { consumedAt: createdAt },
        { where: { id: pending.id } }
      );
      await NotificationRegistrationChallenge.create(otherAttempt);
      await expect(
        NotificationRegistrationChallenge.create({
          ...otherAttempt,
          id: randomUUID(),
          target: "different-target",
          capabilityDigest: "f".repeat(64),
          expiresAt: new Date(createdAt.getTime() + 120_001)
        })
      ).rejects.toMatchObject({ parent: { code: "23514" } });
    });

    // prove scoped foreign keys and independent intent origins
    it("enforces one active trip and one delivery per device and phase", async () => {
      const {
        NotificationCurrentTrip,
        NotificationDuePhase,
        NotificationDeliveryIntent,
        NotificationDeliveryOrigin,
        NotificationFollowRuleRevision,
        NotificationInstallation,
        NotificationPhaseExpansion
      } = models;
      const device = await NotificationInstallation.findOne({
        where: { target: "synthetic-target-a" },
        rejectOnEmpty: true
      });
      const other = await NotificationInstallation.findOne({
        where: { target: "synthetic-target-b" },
        rejectOnEmpty: true
      });
      const departedAt = new Date("2026-12-27T18:00:00.000Z");
      const observedAt = new Date("2026-12-27T18:10:00.000Z");
      const expiresAt = new Date("2026-12-27T18:15:00.000Z");
      const crossing = {
        arrivalTerminalId: "5",
        crossingKey: "2026-12-27:7:5:1798394400",
        departedAt,
        departureTerminalId: "7",
        scheduledDepartureAt: departedAt,
        serviceDate: "2026-12-27",
        vesselId: "36"
      };
      const tripRecord = {
        ...crossing,
        installationId: device.id,
        lastUnderwaySourceAt: observedAt,
        expiresAt
      };
      const trip = await NotificationCurrentTrip.create(tripRecord);
      await expect(
        NotificationCurrentTrip.create({
          ...tripRecord,
          crossingKey: "later-trip"
        })
      ).rejects.toMatchObject({ parent: { code: "23505" } });
      const due = await NotificationDuePhase.create({
        ...crossing,
        phase: "arrived",
        automaticEligible: true,
        explicitEligible: true,
        observedAt,
        sourceObservedAt: observedAt,
        expiresAt
      });
      const intentRecord = {
        crossingKey: due.crossingKey,
        phase: due.phase,
        installationId: device.id,
        tripId: trip.id,
        expectedTokenRevision: device.tokenRevision,
        expiresAt
      };
      const intent = await NotificationDeliveryIntent.create(intentRecord);
      await expect(
        NotificationDeliveryIntent.create(intentRecord)
      ).rejects.toMatchObject({ parent: { code: "23505" } });
      await expect(
        NotificationDeliveryIntent.create({
          ...intentRecord,
          installationId: other.id
        })
      ).rejects.toMatchObject({ parent: { code: "23503" } });
      await NotificationDeliveryIntent.create({
        ...intentRecord,
        installationId: other.id,
        tripId: null
      });

      const follow = await NotificationFollowRuleRevision.create({
        subject: legacySubject,
        ruleIdDigest: "a".repeat(64)
      });
      const secondFollow = await NotificationFollowRuleRevision.create({
        subject: legacySubject,
        ruleIdDigest: "b".repeat(64)
      });
      // attach each overlapping follow to the same delivery claim
      for (const rule of [follow, secondFollow]) {
        await NotificationPhaseExpansion.create({
          crossingKey: due.crossingKey,
          phase: due.phase,
          ruleRevisionId: rule.id
        });
        await NotificationDeliveryOrigin.create({
          intentId: intent.id,
          ruleRevisionId: rule.id,
          bindingRevision: device.bindingRevision
        });
      }
      await follow.destroy();
      expect(
        await NotificationDeliveryOrigin.count({
          where: { intentId: intent.id }
        })
      ).toBe(1);
      expect(await NotificationPhaseExpansion.count()).toBe(1);
      await trip.destroy();
      expect((await intent.reload()).tripId).toBeNull();
      expect(intent.installationId).toBe(device.id);
      expect(await NotificationDeliveryIntent.count()).toBe(2);
      await expect(intent.update({ state: "claimed" })).rejects.toMatchObject({
        parent: { code: "23514" }
      });
      await device.destroy();
      expect(await NotificationDeliveryOrigin.count()).toBe(0);
      expect(await NotificationDeliveryIntent.count()).toBe(1);
    });

    // check that the proof budget does not relax other provider limits
    it("scopes the larger fixed-window limit and reverses only empty custody", async () => {
      const db = database!;
      // insert one synthetic provider-action window
      const bucket = (action: string, count: number) =>
        db.query(
          `INSERT INTO "ProviderActionWindows"
        (action, "principalKind", "principalKey", "fixedWindowStart", count, "createdAt", "updatedAt")
       VALUES ($1, 'account', 'global', now(), $2, now(), now())`,
          { bind: [action, count] }
        );
      await bucket(NOTIFICATION_REGISTRATION_PROOF_TYPE, 60);
      await bucket("fixture-existing-action", 20);
      await expect(
        bucket(NOTIFICATION_REGISTRATION_PROOF_TYPE, 61)
      ).rejects.toMatchObject({ parent: { code: "23514" } });
      await expect(bucket("fixture-existing-action", 21)).rejects.toMatchObject(
        { parent: { code: "23514" } }
      );
      await expect(migration.down(db.getQueryInterface())).rejects.toThrow(
        "cannot remove registered notification custody"
      );
      await db.query(`DELETE FROM "NotificationRegistrationChallenges"`);
      const rejected = await models.NotificationInstallation.create({
        ...installation("6"),
        targetRejectedAt: new Date()
      });
      const ready = await models.NotificationInstallation.create(installation("7"));
      await expect(
        quarantineMigration.down(db.getQueryInterface())
      ).rejects.toThrow(
        "cannot remove notification target quarantine with rejected targets"
      );
      expect((await rejected.reload()).targetRejectedAt).toEqual(expect.any(Date));
      expect((await ready.reload()).targetRejectedAt).toBeNull();
      await db.query(`DELETE FROM "NotificationInstallations"`);
      await quarantineMigration.down(db.getQueryInterface());
      await fenceMigration.down(db.getQueryInterface());
      await migration.down(db.getQueryInterface());
      const settings = await db.query<{ appMetadata: typeof priorSettings }>(
        `SELECT "appMetadata" FROM "UserSettings" WHERE subject = $1`,
        { bind: [legacySubject], type: QueryTypes.SELECT }
      );
      expect(settings).toEqual([{ appMetadata: priorSettings }]);
      expect(
        await db.query(`SELECT action FROM "ProviderActionWindows"`, {
          type: QueryTypes.SELECT
        })
      ).toEqual([{ action: "fixture-existing-action" }]);
      await expect(
        bucket(NOTIFICATION_REGISTRATION_PROOF_TYPE, 21)
      ).rejects.toMatchObject({ parent: { code: "23514" } });
    });
  }
);
