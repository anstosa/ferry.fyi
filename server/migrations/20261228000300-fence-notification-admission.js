"use strict";

module.exports = {
  // keep proof and public source admission facts durable
  async up(queryInterface) {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        ALTER TABLE "NotificationRegistrationChallenges"
          ADD COLUMN "confirmedInstallationId" uuid,
          ADD COLUMN failure varchar(16),
          ADD CONSTRAINT notification_challenge_disposition CHECK (
            (failure IS NULL OR (failure IN ('paused', 'unavailable') AND "consumedAt" IS NULL))
            AND ("confirmedInstallationId" IS NULL OR "consumedAt" IS NOT NULL)
          );
        ALTER TABLE "NotificationDeliveryIntents"
          DROP CONSTRAINT "NotificationDeliveryIntents_state_check",
          ADD CONSTRAINT "NotificationDeliveryIntents_state_check" CHECK (state IN (
            'pending', 'claimed', 'admitted', 'accepted', 'failed', 'paused',
            'unavailable', 'expired', 'cancelled', 'unknown', 'not_submitted'
          ));
        ALTER TABLE "NotificationDuePhases" ADD COLUMN "publicUnderwayAt" timestamptz;
        CREATE TABLE "NotificationTripSourceEvidence" (
          kind varchar(10) NOT NULL CHECK (kind IN ('cancelled', 'newer', 'underway')),
          key varchar(200) NOT NULL,
          "sourceAt" timestamptz NOT NULL,
          "expiresAt" timestamptz NOT NULL CHECK ("expiresAt" > "sourceAt"),
          PRIMARY KEY (kind, key)
        );
        CREATE INDEX notification_trip_source_evidence_expiry
          ON "NotificationTripSourceEvidence" ("expiresAt", kind, key);
      `,
        { transaction }
      );
    });
  },

  // preserve terminal safety when removing the new disposition
  async down(queryInterface) {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        DROP TABLE "NotificationTripSourceEvidence";
        ALTER TABLE "NotificationDuePhases" DROP COLUMN "publicUnderwayAt";
        UPDATE "NotificationDeliveryIntents" SET state = 'cancelled' WHERE state = 'not_submitted';
        ALTER TABLE "NotificationDeliveryIntents"
          DROP CONSTRAINT "NotificationDeliveryIntents_state_check",
          ADD CONSTRAINT "NotificationDeliveryIntents_state_check" CHECK (state IN (
            'pending', 'claimed', 'admitted', 'accepted', 'failed', 'paused',
            'unavailable', 'expired', 'cancelled', 'unknown'
          ));
        ALTER TABLE "NotificationRegistrationChallenges"
          DROP CONSTRAINT notification_challenge_disposition,
          DROP COLUMN failure,
          DROP COLUMN "confirmedInstallationId";
      `,
        { transaction }
      );
    });
  }
};
