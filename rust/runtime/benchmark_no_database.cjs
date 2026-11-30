// guard the isolated cold and fixed-page benchmark processes
if (
  process.env.NODE_ENV !== "test" ||
  process.env.DATABASE_URL !== "postgres://fixture:fixture@127.0.0.1:1/fixture"
) {
  throw new Error("expected the database-free benchmark fixture");
}

const { Sequelize } = require("sequelize");

// keep real model registration but prevent any database connection
Sequelize.afterInit((database) => {
  // reject before the driver could open a socket
  database.beforeConnect(() => {
    throw new Error("database connection attempted in database-free benchmark");
  });
});

// skip only the eager authentication during model imports
Sequelize.prototype.authenticate = async function () {};
