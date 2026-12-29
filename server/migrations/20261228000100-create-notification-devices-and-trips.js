"use strict";

module.exports = {
  // add verified destinations and expiring trip state together
  up: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        CREATE TABLE "NotificationInstallations" (
          id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
          "capabilityDigest" varchar(64) NOT NULL UNIQUE
            CHECK ("capabilityDigest" ~ '^[0-9a-f]{64}$'),
          platform varchar(16) NOT NULL CHECK (platform IN ('web', 'android', 'ios')),
          "providerProject" varchar(128) NOT NULL CHECK ("providerProject" <> ''),
          "targetKind" varchar(16) NOT NULL CHECK ("targetKind" = 'fcm-token'),
          target varchar(2048) COLLATE "C" NOT NULL CHECK (target ~ '^[!-~]+$'),
          subject varchar(255) REFERENCES "UserSettings" (subject) ON DELETE CASCADE,
          "tokenRevision" integer NOT NULL DEFAULT 1 CHECK ("tokenRevision" > 0),
          "bindingRevision" integer NOT NULL DEFAULT 1 CHECK ("bindingRevision" > 0),
          "lastSeenAt" timestamptz NOT NULL,
          "expiresAt" timestamptz NOT NULL,
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          "updatedAt" timestamptz NOT NULL DEFAULT now(),
          CONSTRAINT notification_installation_target
            UNIQUE ("providerProject", "targetKind", target),
          CONSTRAINT notification_installation_expiry CHECK (
            "lastSeenAt" < "expiresAt"
            AND "expiresAt" <= "lastSeenAt" + CASE
              WHEN subject IS NULL THEN INTERVAL '24 hours'
              ELSE INTERVAL '2160 hours'
            END
          )
        );
        CREATE INDEX notification_installation_account
          ON "NotificationInstallations" (subject, "expiresAt", id)
          WHERE subject IS NOT NULL;
        CREATE INDEX notification_installation_expiry_idx
          ON "NotificationInstallations" ("expiresAt", id);

        CREATE TABLE "NotificationRegistrationChallenges" (
          id uuid PRIMARY KEY,
          "capabilityDigest" varchar(64) NOT NULL
            CHECK ("capabilityDigest" ~ '^[0-9a-f]{64}$'),
          "nonceDigest" varchar(64) NOT NULL
            CHECK ("nonceDigest" ~ '^[0-9a-f]{64}$'),
          platform varchar(16) NOT NULL CHECK (platform IN ('web', 'android', 'ios')),
          "providerProject" varchar(128) NOT NULL CHECK ("providerProject" <> ''),
          "targetKind" varchar(16) NOT NULL CHECK ("targetKind" = 'fcm-token'),
          target varchar(2048) COLLATE "C" NOT NULL CHECK (target ~ '^[!-~]+$'),
          "installationId" uuid REFERENCES "NotificationInstallations" (id)
            ON DELETE CASCADE,
          "expectedTokenRevision" integer CHECK ("expectedTokenRevision" > 0),
          "consumedAt" timestamptz,
          "expiresAt" timestamptz NOT NULL,
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          "updatedAt" timestamptz NOT NULL DEFAULT now(),
          CONSTRAINT notification_challenge_rotation CHECK (
            ("installationId" IS NULL) = ("expectedTokenRevision" IS NULL)
          ),
          CONSTRAINT notification_challenge_expiry CHECK (
            "createdAt" < "expiresAt"
            AND "expiresAt" <= "createdAt" + INTERVAL '2 minutes'
            AND (
              "consumedAt" IS NULL
              OR ("createdAt" <= "consumedAt" AND "consumedAt" < "expiresAt")
            )
          )
        );
        CREATE UNIQUE INDEX notification_challenge_pending_target
          ON "NotificationRegistrationChallenges" ("providerProject", "targetKind", target)
          WHERE "consumedAt" IS NULL;
        CREATE UNIQUE INDEX notification_challenge_pending_capability
          ON "NotificationRegistrationChallenges" ("capabilityDigest")
          WHERE "consumedAt" IS NULL;
        CREATE INDEX notification_challenge_installation
          ON "NotificationRegistrationChallenges" ("installationId")
          WHERE "installationId" IS NOT NULL;
        CREATE INDEX notification_challenge_expiry_idx
          ON "NotificationRegistrationChallenges" ("expiresAt", id);

        CREATE TABLE "NotificationCurrentTrips" (
          id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
          "installationId" uuid NOT NULL REFERENCES "NotificationInstallations" (id)
            ON DELETE CASCADE,
          "crossingKey" varchar(160) NOT NULL CHECK ("crossingKey" <> ''),
          "serviceDate" date NOT NULL,
          "scheduledDepartureAt" timestamptz NOT NULL,
          "vesselId" varchar(10) NOT NULL CHECK ("vesselId" ~ '^[1-9][0-9]{0,9}$'),
          "departureTerminalId" varchar(10) NOT NULL
            CHECK ("departureTerminalId" ~ '^[1-9][0-9]{0,9}$'),
          "arrivalTerminalId" varchar(10) NOT NULL
            CHECK ("arrivalTerminalId" ~ '^[1-9][0-9]{0,9}$'),
          "departedAt" timestamptz NOT NULL,
          "lastUnderwaySourceAt" timestamptz NOT NULL,
          state varchar(16) NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'arrived')),
          "expiresAt" timestamptz NOT NULL,
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          "updatedAt" timestamptz NOT NULL DEFAULT now(),
          UNIQUE (id, "installationId", "crossingKey"),
          CONSTRAINT notification_trip_direction CHECK (
            "departureTerminalId" <> "arrivalTerminalId"
          ),
          CONSTRAINT notification_trip_expiry CHECK (
            "departedAt" <= "lastUnderwaySourceAt"
            AND "lastUnderwaySourceAt" < "expiresAt"
            AND "expiresAt" <= "departedAt" + INTERVAL '4 hours'
          )
        );
        CREATE UNIQUE INDEX notification_trip_active_installation
          ON "NotificationCurrentTrips" ("installationId") WHERE state = 'active';
        CREATE INDEX notification_trip_installation
          ON "NotificationCurrentTrips" ("installationId");
        CREATE INDEX notification_trip_crossing
          ON "NotificationCurrentTrips" ("crossingKey", "expiresAt", id);
        CREATE INDEX notification_trip_expiry_idx
          ON "NotificationCurrentTrips" ("expiresAt", id);

        CREATE TABLE "NotificationFollowRuleRevisions" (
          id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
          subject varchar(255) NOT NULL REFERENCES "UserSettings" (subject) ON DELETE CASCADE,
          "ruleIdDigest" varchar(64) NOT NULL CHECK ("ruleIdDigest" ~ '^[0-9a-f]{64}$'),
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          UNIQUE (subject, "ruleIdDigest")
        );

        CREATE TABLE "NotificationDuePhases" (
          "crossingKey" varchar(160) NOT NULL CHECK ("crossingKey" <> ''),
          phase varchar(24) NOT NULL CHECK (phase IN ('prepare-disembark', 'arrived')),
          "serviceDate" date NOT NULL,
          "scheduledDepartureAt" timestamptz NOT NULL,
          "vesselId" varchar(10) NOT NULL CHECK ("vesselId" ~ '^[1-9][0-9]{0,9}$'),
          "departureTerminalId" varchar(10) NOT NULL
            CHECK ("departureTerminalId" ~ '^[1-9][0-9]{0,9}$'),
          "arrivalTerminalId" varchar(10) NOT NULL
            CHECK ("arrivalTerminalId" ~ '^[1-9][0-9]{0,9}$'),
          "departedAt" timestamptz,
          "estimatedArrivalAt" timestamptz,
          "observedAt" timestamptz NOT NULL,
          "sourceObservedAt" timestamptz,
          "explicitEligible" boolean NOT NULL DEFAULT false,
          "automaticEligible" boolean NOT NULL DEFAULT false,
          "ruleCursor" uuid,
          "tripCursor" uuid,
          "expiresAt" timestamptz NOT NULL,
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          "updatedAt" timestamptz NOT NULL DEFAULT now(),
          PRIMARY KEY ("crossingKey", phase),
          CONSTRAINT notification_due_phase_source CHECK (
            "departureTerminalId" <> "arrivalTerminalId"
            AND "observedAt" < "expiresAt"
            AND ("explicitEligible" OR "automaticEligible")
            AND (NOT "automaticEligible" OR (
              "departedAt" IS NOT NULL AND "sourceObservedAt" IS NOT NULL
            ))
          )
        );
        CREATE INDEX notification_due_phase_expiry_idx
          ON "NotificationDuePhases" ("expiresAt", "crossingKey", phase);

        CREATE TABLE "NotificationPhaseExpansions" (
          "crossingKey" varchar(160) NOT NULL,
          phase varchar(24) NOT NULL,
          "ruleRevisionId" uuid NOT NULL REFERENCES "NotificationFollowRuleRevisions" (id)
            ON DELETE CASCADE,
          "deviceCursor" uuid,
          state varchar(16) NOT NULL DEFAULT 'pending'
            CHECK (state IN ('pending', 'complete', 'expired')),
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          "updatedAt" timestamptz NOT NULL DEFAULT now(),
          PRIMARY KEY ("crossingKey", phase, "ruleRevisionId"),
          FOREIGN KEY ("crossingKey", phase)
            REFERENCES "NotificationDuePhases" ("crossingKey", phase) ON DELETE CASCADE
        );
        CREATE INDEX notification_phase_expansion_rule
          ON "NotificationPhaseExpansions" ("ruleRevisionId", state);

        CREATE TABLE "NotificationDeliveryIntents" (
          id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
          "installationId" uuid NOT NULL REFERENCES "NotificationInstallations" (id)
            ON DELETE CASCADE,
          "crossingKey" varchar(160) NOT NULL,
          phase varchar(24) NOT NULL,
          "tripId" uuid,
          "expectedTokenRevision" integer NOT NULL CHECK ("expectedTokenRevision" > 0),
          state varchar(16) NOT NULL DEFAULT 'pending' CHECK (state IN (
            'pending', 'claimed', 'admitted', 'accepted', 'failed',
            'paused', 'unavailable', 'expired', 'cancelled', 'unknown'
          )),
          "claimId" uuid,
          "claimExpiresAt" timestamptz,
          "admittedAt" timestamptz,
          "attemptCount" integer NOT NULL DEFAULT 0 CHECK ("attemptCount" >= 0),
          "retryAt" timestamptz NOT NULL DEFAULT now(),
          "expiresAt" timestamptz NOT NULL,
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          "updatedAt" timestamptz NOT NULL DEFAULT now(),
          UNIQUE ("installationId", "crossingKey", phase),
          FOREIGN KEY ("crossingKey", phase)
            REFERENCES "NotificationDuePhases" ("crossingKey", phase) ON DELETE CASCADE,
          FOREIGN KEY ("tripId", "installationId", "crossingKey")
            REFERENCES "NotificationCurrentTrips" (id, "installationId", "crossingKey")
            ON DELETE SET NULL ("tripId"),
          CONSTRAINT notification_delivery_claim CHECK (
            (state = 'claimed' AND "claimId" IS NOT NULL AND "claimExpiresAt" IS NOT NULL)
            OR (state <> 'claimed' AND "claimId" IS NULL AND "claimExpiresAt" IS NULL)
          ),
          CONSTRAINT notification_delivery_admitted CHECK (
            state <> 'admitted' OR "admittedAt" IS NOT NULL
          )
        );
        CREATE INDEX notification_delivery_phase
          ON "NotificationDeliveryIntents" ("crossingKey", phase, id);
        CREATE INDEX notification_delivery_trip
          ON "NotificationDeliveryIntents" ("tripId") WHERE "tripId" IS NOT NULL;
        CREATE INDEX notification_delivery_ready
          ON "NotificationDeliveryIntents" ("retryAt", "expiresAt", id) WHERE state = 'pending';
        CREATE INDEX notification_delivery_claimed
          ON "NotificationDeliveryIntents" ("claimExpiresAt", id) WHERE state = 'claimed';

        CREATE TABLE "NotificationDeliveryOrigins" (
          "intentId" uuid NOT NULL REFERENCES "NotificationDeliveryIntents" (id)
            ON DELETE CASCADE,
          "ruleRevisionId" uuid NOT NULL REFERENCES "NotificationFollowRuleRevisions" (id)
            ON DELETE CASCADE,
          "bindingRevision" integer NOT NULL CHECK ("bindingRevision" > 0),
          "createdAt" timestamptz NOT NULL DEFAULT now(),
          PRIMARY KEY ("intentId", "ruleRevisionId")
        );
        CREATE INDEX notification_delivery_origin_rule
          ON "NotificationDeliveryOrigins" ("ruleRevisionId", "intentId");

        ALTER TABLE "ProviderActionWindows"
          DROP CONSTRAINT provider_action_count,
          ADD CONSTRAINT provider_action_count CHECK (
            "count" >= 0 AND "count" <= CASE
              WHEN action = 'notification-registration-proof' THEN 60 ELSE 20
            END
          );
        `,
        { transaction }
      );
    });
  },

  // preserve committed destinations during code rollback
  down: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        LOCK TABLE "NotificationInstallations", "NotificationRegistrationChallenges"
          IN ACCESS EXCLUSIVE MODE;
        DO $$
        BEGIN
          IF EXISTS (SELECT 1 FROM "NotificationInstallations")
             OR EXISTS (SELECT 1 FROM "NotificationRegistrationChallenges")
          THEN
            RAISE EXCEPTION 'cannot remove registered notification custody';
          END IF;
        END;
        $$;

        DROP TABLE "NotificationDeliveryOrigins", "NotificationDeliveryIntents",
          "NotificationPhaseExpansions", "NotificationDuePhases",
          "NotificationFollowRuleRevisions", "NotificationCurrentTrips",
          "NotificationRegistrationChallenges", "NotificationInstallations";

        DELETE FROM "ProviderActionWindows" WHERE action = 'notification-registration-proof';
        ALTER TABLE "ProviderActionWindows"
          DROP CONSTRAINT provider_action_count,
          ADD CONSTRAINT provider_action_count CHECK ("count" >= 0 AND "count" <= 20);
        `,
        { transaction }
      );
    });
  }
};
