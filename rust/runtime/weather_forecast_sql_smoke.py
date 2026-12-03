"""Exercise typed weather forecast upserts against disposable PostgreSQL."""

import runpy
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
MIGRATION = r"""
const { Sequelize } = require("sequelize");
const target = new URL(process.env.FERRY_FIXTURE_DSN);
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(target.href, { dialect: "postgres", logging: false });
(async () => {
  try {
    const query = database.getQueryInterface();
    await require("./server/migrations/20260623041500-create-weather-tables.js")
      .up(query, Sequelize);
    await require("./server/migrations/20260626000100-add-weather-wind-gusts.js")
      .up(query, Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture weather forecast migration failed\n");
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the actual migrations that own the forecast table."""
    node = shutil.which("node")
    # the fixture cannot substitute a handwritten schema for the owning migrations
    if node is None:
        raise RuntimeError("Node is required for the checked-in weather migrations")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=12,
    )


def check(binary: Path) -> None:
    """Require exact conflict replacement, nulls, scope, and fail-closed storage."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=migrate) as (container, dsn):
        sql = fixture["sql"]
        # seed the conflict row plus adjacent rows that the terminal upsert cannot touch
        sql(
            container,
            """
            INSERT INTO "WeatherForecasts"
              ("terminalId", "forecastFor", "fetchedAt", "latitude", "longitude",
               "temperatureC", "cloudCoverPercent", "windSpeedKmh", "windGustKmh",
               "precipitationMm", "provider", "timezone", "createdAt", "updatedAt")
            VALUES
              ('7', 1800000000, 1700000000, 40, -120,
               1, 2, 3, 4, 5, 'open-meteo', 'Old/Zone',
               '2000-01-01 UTC', '2000-01-01 UTC'),
              ('8', 1800000000, 1700000000, 41, -121,
               6, 7, 8, 9, 10, 'open-meteo', 'Other/Zone',
               '2000-01-01 UTC', '2000-01-01 UTC'),
              ('7', 1800000000, 1700000000, 42, -122,
               11, 12, 13, 14, 15, 'fixture-provider', 'Other/Zone',
               '2000-01-01 UTC', '2000-01-01 UTC');
            """,
        )
        command = [binary, "--verify-disposable-weather-forecast-store"]
        environment = {"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn}
        subprocess.run(command, env=environment, check=True, timeout=12)
        rows = sql(
            container,
            """
            SELECT "terminalId" || '|' || "forecastFor"::text || '|' || "provider" || '|' ||
                   "fetchedAt"::text || '|' || "latitude"::text || '|' ||
                   "longitude"::text || '|' || COALESCE("temperatureC"::text, 'null') || '|' ||
                   COALESCE("cloudCoverPercent"::text, 'null') || '|' ||
                   COALESCE("windSpeedKmh"::text, 'null') || '|' ||
                   COALESCE("windGustKmh"::text, 'null') || '|' ||
                   COALESCE("precipitationMm"::text, 'null') || '|' ||
                   COALESCE("timezone", 'null') || '|' ||
                   ("createdAt" = '2000-01-01 UTC')::text || '|' ||
                   ("updatedAt" > '2000-01-01 UTC')::text
              FROM "WeatherForecasts"
             ORDER BY "terminalId", "forecastFor", "provider";
            """,
        ).splitlines()
        assert rows == [
            "7|1800000000|fixture-provider|1700000000|42|-122|11|12|13|14|15|Other/Zone|true|false",
            "7|1800000000|open-meteo|1800000200|48|-123|null|99|22|null|null|null|true|true",
            "7|1800003600|open-meteo|1800000101|47.6|-122.3|null|null|null|null|null|null|false|true",
            "8|1800000000|open-meteo|1700000000|41|-121|6|7|8|9|10|Other/Zone|true|false",
        ]
        # a missing owning table must fail without reporting a successful write
        sql(container, 'DROP TABLE "WeatherForecasts";')
        unavailable = subprocess.run(
            command,
            env=environment,
            capture_output=True,
            check=False,
            timeout=12,
        )
        assert unavailable.returncode != 0 and not unavailable.stdout
        assert b"disposable weather forecast" in unavailable.stderr
        # the command must also refuse every non-fixture database name
        refused = subprocess.run(
            command,
            env={
                **environment,
                "FERRY_LOCAL_DATABASE_URL": dsn.replace("/fixture?", "/postgres?"),
            },
            capture_output=True,
            check=False,
            timeout=5,
        )
        assert refused.returncode != 0 and not refused.stdout
        assert b"expected a disposable fixture database" in refused.stderr
    # use a separate clean fixture to prove one rejected row rolls back its whole batch
    with fixture["database"](prepare=migrate) as (container, dsn):
        sql = fixture["sql"]
        sql(
            container,
            'ALTER TABLE "WeatherForecasts" '
            'ADD CONSTRAINT "fixture_reject_second_hour" CHECK ("forecastFor" != 1800003600);',
        )
        rejected_batch = subprocess.run(
            command,
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            capture_output=True,
            check=False,
            timeout=12,
        )
        assert rejected_batch.returncode != 0 and not rejected_batch.stdout
        assert sql(container, 'SELECT COUNT(*)::text FROM "WeatherForecasts";') == "0"
    print(
        "PostgreSQL weather forecasts: dedupe, exact conflict replacement, nulls, scope, and fail-closed storage passed"
    )
