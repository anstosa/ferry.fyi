"""Exercise typed tide forecast upserts against disposable PostgreSQL."""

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
    await require("./server/migrations/20260626000200-create-tide-tables.js")
      .up(database.getQueryInterface(), Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture tide forecast migration failed\n");
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the actual migration that owns the forecast table."""
    node = shutil.which("node")
    # The fixture cannot substitute a handwritten schema for the owning migration.
    if node is None:
        raise RuntimeError("Node is required for the checked-in tide migration")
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
        # Seed the conflict row plus adjacent rows that the terminal upsert cannot touch.
        sql(
            container,
            """
            INSERT INTO "TideForecasts"
              ("terminalId", "stationId", "forecastFor", "fetchedAt", "waterLevelM",
               "datum", "provider", "timezone", "createdAt", "updatedAt")
            VALUES
              ('7', 'old-station', 1800000000, 1700000000, 9.0,
               'OLD', 'noaa-coops', 'Old/Zone', '2000-01-01 UTC', '2000-01-01 UTC'),
              ('8', 'other-terminal', 1800000000, 1700000000, 8.0,
               'OTHER', 'noaa-coops', 'Other/Zone', '2000-01-01 UTC', '2000-01-01 UTC'),
              ('7', 'other-provider', 1800000000, 1700000000, 7.0,
               'OTHER', 'fixture-provider', 'Other/Zone', '2000-01-01 UTC', '2000-01-01 UTC');
            """,
        )
        command = [binary, "--verify-disposable-tide-forecast-store"]
        environment = {"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn}
        subprocess.run(command, env=environment, check=True, timeout=12)
        rows = sql(
            container,
            """
            SELECT "terminalId" || '|' || "forecastFor"::text || '|' || "provider" || '|' ||
                   "stationId" || '|' || "fetchedAt"::text || '|' ||
                   COALESCE("waterLevelM"::text, 'null') || '|' || "datum" || '|' ||
                   "timezone" || '|' || ("createdAt" = '2000-01-01 UTC')::text || '|' ||
                   ("updatedAt" > '2000-01-01 UTC')::text
              FROM "TideForecasts"
             ORDER BY "terminalId", "forecastFor", "provider";
            """,
        ).splitlines()
        assert rows == [
            "7|1800000000|fixture-provider|other-provider|1700000000|7|OTHER|Other/Zone|true|false",
            "7|1800000000|noaa-coops|9444900|1800000201|2.5|MHHW|UTC|true|true",
            "7|1800003600|noaa-coops|9447130|1800000100|null|MLLW|America/Los_Angeles|false|true",
            "8|1800000000|noaa-coops|other-terminal|1700000000|8|OTHER|Other/Zone|true|false",
        ]
        # reject the second row in a fresh batch and require the first to roll back
        sql(
            container,
            'TRUNCATE "TideForecasts"; ALTER TABLE "TideForecasts" '
            'ADD CONSTRAINT "fixture_reject_second_hour" CHECK ("forecastFor" != 1800003600);',
        )
        rejected_batch = subprocess.run(
            command,
            env=environment,
            capture_output=True,
            check=False,
            timeout=12,
        )
        assert rejected_batch.returncode != 0 and not rejected_batch.stdout
        assert sql(container, 'SELECT COUNT(*)::text FROM "TideForecasts";') == "0"
        # A missing owning table must fail without reporting a successful write.
        sql(container, 'DROP TABLE "TideForecasts";')
        unavailable = subprocess.run(
            command,
            env=environment,
            capture_output=True,
            check=False,
            timeout=12,
        )
        assert unavailable.returncode != 0 and not unavailable.stdout
        assert b"disposable tide forecast" in unavailable.stderr
        # The command must also refuse every non-fixture database name.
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
    print(
        "PostgreSQL tide forecasts: dedupe, exact conflict replacement, nulls, scope, and fail-closed storage passed"
    )
