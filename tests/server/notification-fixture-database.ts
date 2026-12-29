import { QueryTypes, Sequelize } from "sequelize";

// restrict fixture setup to one explicitly marked loopback database
export const validateNotificationFixtureUrl = async (
  value: string
): Promise<string> => {
  const target = new URL(value);
  // reject application database addresses before opening a connection
  if (
    target.protocol !== "postgresql:" ||
    target.hostname !== "127.0.0.1" ||
    !target.port ||
    target.pathname !== "/fixture" ||
    target.search !== "?sslmode=disable"
  ) {
    throw new Error("notification tests require a disposable PostgreSQL fixture");
  }
  const inspection = new Sequelize(target.href, { logging: false });
  try {
    const [row] = await inspection.query<{ marker: string }>(
      "SELECT shobj_description(oid, 'pg_database') marker FROM pg_database WHERE datname = current_database()",
      { type: QueryTypes.SELECT }
    );
    // fail closed before importing the application database or writing its schema
    if (row?.marker !== "ferry-runtime-disposable-v1") {
      throw new Error("disposable notification database marker missing");
    }
  } finally {
    await inspection.close();
  }
  return target.href;
};
