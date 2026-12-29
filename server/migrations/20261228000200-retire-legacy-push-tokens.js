"use strict";

const index = "notification_active_trip_source";

module.exports = {
  // preserve settings and index active public crossing lookup
  async up(queryInterface) {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `UPDATE "UserSettings"
         SET "appMetadata" = "appMetadata" - 'fcmToken'
         WHERE jsonb_typeof("appMetadata") = 'object' AND "appMetadata" ? 'fcmToken'`,
        { transaction }
      );
      await queryInterface.addIndex(
        "NotificationCurrentTrips",
        ["vesselId", "departedAt", "expiresAt"],
        { name: index, where: { state: "active" }, transaction }
      );
    });
  },

  // remove only the index on rollback
  async down(queryInterface) {
    await queryInterface.removeIndex("NotificationCurrentTrips", index);
  }
};
