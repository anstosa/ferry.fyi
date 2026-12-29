"use strict";

module.exports = {
  // retain installation custody without accepting the rejected target
  async up(queryInterface) {
    await queryInterface.sequelize.query(
      'ALTER TABLE "NotificationInstallations" ADD COLUMN "targetRejectedAt" timestamptz'
    );
  },

  // keep bounded custody and prevent restoring a rejected target during downgrade
  async down(queryInterface) {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        LOCK TABLE "NotificationInstallations" IN ACCESS EXCLUSIVE MODE;
        DO $$
        BEGIN
          IF EXISTS (SELECT 1 FROM "NotificationInstallations" WHERE "targetRejectedAt" IS NOT NULL) THEN
            RAISE EXCEPTION 'cannot remove notification target quarantine with rejected targets';
          END IF;
        END $$;
        ALTER TABLE "NotificationInstallations" DROP COLUMN "targetRejectedAt";
        `,
        { transaction }
      );
    });
  }
};
