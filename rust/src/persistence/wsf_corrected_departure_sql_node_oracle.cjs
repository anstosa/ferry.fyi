"use strict";

const fs = require("node:fs");
const path = require("node:path");
const {
  DataTypes,
  Model,
  Sequelize,
} = require("../../../node_modules/sequelize");

const root = path.resolve(__dirname, "../../..");
const updateVesselsSource = fs.readFileSync(
  path.join(root, "server/lib/wsf/updateVessels.ts"),
  "utf8"
);
const crossingSource = fs.readFileSync(
  path.join(root, "server/models/Crossing.ts"),
  "utf8"
);

// execute the installed model and PostgreSQL query generator without opening a connection
async function main() {
  // require the physical source branch and nullable model column
  if (
    !updateVesselsSource.includes("correctedCrossing.update({") ||
    !updateVesselsSource.includes(
      "departureDelta: departedTime - departureTime"
    ) ||
    !crossingSource.includes("departureDelta: DataTypes.INTEGER")
  ) {
    throw new Error("corrected-departure source owner changed");
  }
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1/fixture",
    { dialect: "postgres", logging: false }
  );
  class Crossing extends Model {}
  Crossing.init(
    {
      arrivalId: DataTypes.INTEGER,
      departureDelta: DataTypes.INTEGER,
      departureId: DataTypes.INTEGER,
      departureTime: DataTypes.INTEGER,
      driveUpCapacity: DataTypes.INTEGER,
      capacityReportUpdatedAt: DataTypes.INTEGER,
      capacityReportingStartedAt: DataTypes.INTEGER,
      hasDriveUp: DataTypes.BOOLEAN,
      hasReservations: DataTypes.BOOLEAN,
      isCancelled: DataTypes.BOOLEAN,
      reservableCapacity: DataTypes.INTEGER,
      totalCapacity: DataTypes.INTEGER,
      vesselId: DataTypes.STRING,
      vesselName: DataTypes.STRING,
    },
    { sequelize, modelName: "Crossing" }
  );
  const calls = [];
  // intercept the physical query after the actual instance and generator paths run
  sequelize.query = async (sql, options) => {
    calls.push({
      binds: sql.bind,
      fields: options.fields,
      query: sql.query,
    });
    return [options.instance, 1];
  };
  const crossing = Crossing.build(
    {
      createdAt: new Date(0),
      departureDelta: null,
      id: 37,
      updatedAt: new Date(0),
    },
    { isNewRecord: false, raw: true }
  );
  crossing._previousDataValues = { ...crossing.dataValues };
  await crossing.update({ departureDelta: 60 });
  // changed instance updates issue one physical statement
  if (calls.length !== 1) {
    throw new Error("changed instance did not issue exactly one update");
  }
  const changed = calls[0];
  // validate actual generator order while normalizing only the sampled timestamp
  if (
    changed.query !==
      'UPDATE "Crossings" SET "departureDelta"=$1,"updatedAt"=$2 WHERE "id" = $3' ||
    changed.binds[0] !== 60 ||
    changed.binds[2] !== 37 ||
    !/^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3} \+00:00$/.test(changed.binds[1]) ||
    JSON.stringify(changed.fields) !==
      JSON.stringify(["departureDelta", "updatedAt"])
  ) {
    throw new Error(`unexpected generated update: ${JSON.stringify(changed)}`);
  }
  calls.length = 0;
  await crossing.update({ departureDelta: 60 });
  // unchanged instance updates stop before timestamp and query execution
  if (calls.length !== 0) {
    throw new Error("unchanged instance issued an update");
  }
  process.stdout.write(
    `TRACE ${JSON.stringify([
      "corrected-departure-sql",
      {
        binds: [changed.binds[0], "TIMESTAMP", changed.binds[2]],
        fields: changed.fields,
        query: changed.query,
        unchangedCalls: calls.length,
      },
    ])}\n`
  );
}

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
