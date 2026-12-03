/** Controlled current-source Node owners without application bootstrap. */

import express from "express";

import { terminalRouter } from "~/controllers/api/terminals";
import {
  apiErrorHandler,
  createApiCorsMiddleware,
  createApiRateLimitMiddleware,
  wrapApiResponse,
} from "~/lib/httpApiPolicy";
import { httpCachePolicy } from "~/lib/httpCachePolicy";
import { getWsfStatus } from "~/lib/wsf/api";

// Align both candidates at the same cold, unavailable-provider state without making a provider call.
getWsfStatus().offline = true;

const app = express();
app.disable("x-powered-by");
app.use(httpCachePolicy);
app.use("/api", createApiCorsMiddleware());
app.use("/api", wrapApiResponse);
app.use("/api", createApiRateLimitMiddleware());
app.use("/api/terminals", terminalRouter);

const start = async (): Promise<void> => {
  const postgres = process.env.FERRY_BENCHMARK_POSTGRES === "1";
  // Cold-read mode has no database to close.
  let stopStore = (): Promise<void> => Promise.resolve();
  // Mount the real read owners only after vetting the disposable database.
  if (postgres) {
    const url = new URL(process.env.DATABASE_URL ?? "");
    // Require the explicitly opened fixture, not a default local database.
    if (
      url.protocol !== "postgresql:" ||
      url.hostname !== "127.0.0.1" ||
      !url.port ||
      url.pathname !== "/fixture" ||
      url.search !== "?sslmode=disable"
    ) {
      throw new Error("expected a loopback benchmark database");
    }
    const { db, dbInit } = await import("~/lib/db");
    await dbInit;
    const [attestation] = await db.query(
      "SELECT shobj_description(oid, 'pg_database') AS marker FROM pg_database WHERE datname = current_database()"
    );
    if (
      (attestation[0] as { marker?: string } | undefined)?.marker !==
      "ferry-runtime-disposable-v1"
    ) {
      throw new Error("missing benchmark database marker");
    }
    stopStore = () => db.close();
    const { featureRouter } = await import("~/controllers/api/features");
    const { leaderboardRouter } =
      await import("~/controllers/api/leaderboards");
    app.use("/api/features", featureRouter);
    app.use("/api/leaderboards", leaderboardRouter);
  }
  app.use("/api", apiErrorHandler);

  const listener = app.listen(0, "127.0.0.1", () => {
    const address = listener.address();
    // Refuse a non-IP listener without printing request or provider data.
    if (typeof address !== "object" || address === null) {
      throw new Error("expected an IP listener");
    }
    process.stdout.write(`listening 127.0.0.1:${address.port}\n`);
  });

  // Settle only the listener and store owned by this harness.
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.once(signal, () => {
      listener.closeAllConnections();
      listener.close((error) => {
        stopStore().then(
          () => process.exit(error ? 1 : 0),
          () => process.exit(1)
        );
      });
    });
  }
};

// The local result must not include connection details.
start().catch(() => {
  process.stderr.write("Node read benchmark startup failed\n");
  process.exit(1);
});
