// execute the same production node calculation against fixed disposable inputs
const { performance } = require("node:perf_hooks");
const { createInterface } = require("node:readline");
const { Client } = require("pg");

const AS_OF = 1794859200;
const FIRST_SAILING = 1794920400;
const ROUTES = [[5, 14], [14, 5], [1, 10], [10, 1]];

// build the exact same fresh route schedules as the rust fixture
function schedules() {
  return ROUTES.map(([from, to], route) => ({
    date: "2026-11-17",
    key: `${from}-${to}`,
    mateId: String(to),
    sourceUpdatedAt: AS_OF,
    slots: Array.from({ length: 12 }, (_, index) => {
      const time = FIRST_SAILING + index * 5400 + route * 600;
      return {
        allowsPassengers: true,
        allowsVehicles: true,
        crossing: {
          departureId: from,
          arrivalId: to,
          departureTime: time,
          departureDelta: null,
          driveUpCapacity: 50,
          reservableCapacity: 20,
          totalCapacity: 100,
          capacityReportUpdatedAt: AS_OF - 600,
          capacityReportingStartedAt: AS_OF - 7200,
          hasDriveUp: true,
          hasReservations: true,
          isCancelled: false,
        },
        hasPassed: false,
        mateId: String(to),
        time,
        vessel: { name: "Fixture", vehicleCapacity: 130, tallVehicleCapacity: 30 },
        wuid: `${route}-${index}`,
      };
    }),
    terminalId: String(from),
    validRange: null,
  }));
}

// refuse to import production models until both endpoint and database marker are proven
async function checkFixture() {
  const target = new URL(process.env.DATABASE_URL);
  if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1" ||
      target.pathname !== "/fixture" || target.search !== "?sslmode=disable" || !target.port) {
    throw new Error("not a disposable forecast database");
  }
  const client = new Client({ connectionString: target.href });
  await client.connect();
  try {
    const result = await client.query(
      "select shobj_description(oid, 'pg_database') as mark from pg_database where datname = current_database()"
    );
    if (result.rows[0]?.mark !== "ferry-runtime-disposable-v1") {
      throw new Error("forecast database marker missing");
    }
  } finally {
    await client.end();
  }
}

// use the source holiday parser and cache with the same inert payload as the rust tls fixture
globalThis.fetch = async (request) => {
  if (!/^https:\/\/date\.nager\.at\/api\/v3\/PublicHolidays\/20\d\d\/US$/.test(String(request))) {
    throw new Error("unexpected forecast provider target");
  }
  return Response.json([]);
};
Date.now = () => AS_OF * 1000;

// run the actual forecast worker body without charging per-process startup or stdout
async function main() {
  await checkFixture();
  const { db, dbInit } = require("../../server/lib/db");
  const { hydrateWsfSeed } = require("../../server/lib/wsf/seed");
  const { updateEstimates } = require("../../server/lib/forecast");
  try {
    await dbInit;
    hydrateWsfSeed();
    process.stdout.write("ready\n");
    let count = 0;
    const requests = createInterface({ input: process.stdin });
    // serialize fixture commands so calls cannot warm each other's database work
    for await (const request of requests) {
      if (request !== "run" || ++count > 128) {
        throw new Error("invalid forecast benchmark request");
      }
      const batch = schedules();
      const start = performance.now();
      await updateEstimates(batch);
      const ms = performance.now() - start;
      const forecasts = batch.map((schedule) => schedule.slots.map(({ time, estimate }) => {
        if (!estimate) {
          throw new Error("fixture estimate missing");
        }
        const { confidence, driveUpCapacity, reservableCapacity, fullProbability, fullRisk, routeClass, sampleSize, source, factors } = estimate;
        return { time, confidence, driveUpCapacity, reservableCapacity, fullProbability, fullRisk, routeClass, sampleSize, source, factors };
      }));
      process.stdout.write(JSON.stringify({ ms, forecasts }) + "\n");
    }
  } finally {
    await db.close();
  }
}

main().catch((error) => {
  process.stderr.write(String(error?.message ?? "forecast benchmark failed") + "\n");
  process.exitCode = 1;
});
