"""Exercise the typed historical schedule transport against disposable PostgreSQL."""

import runpy
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
MIGRATE = r"""
const { Sequelize } = require("sequelize");
const dsn = process.env.FERRY_FIXTURE_DSN;
const target = new URL(dsn);
// reject every target outside the disposable loopback database
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(dsn, { dialect: "postgres", logging: false });
const migrations = [
  "20190627021500-create-crossing.js",
  "20190627031529-add-total-capacity.js",
  "20190630025148-add-departure-delta.js",
  "20260624000100-create-normal-route-vessels.js",
  "20260704000100-add-crossing-vessel.js",
  "20260704000200-add-crossing-capacity-report-updated-at.js",
  "20260817000500-create-leaderboard-vessel-verification-snapshots.js",
  "20260831000100-add-crossing-capacity-reporting-started-at.js",
  "20261003000100-create-capacity-observations.js",
];
(async () => {
  try {
    // apply each owned schema step in source order
    for (const filename of migrations) {
      await require("./server/migrations/" + filename)
        .up(database.getQueryInterface(), Sequelize);
    }
  } finally {
    await database.close();
  }
})().catch(() => {
  // never print connection config or SQL error detail from fixture setup
  process.stderr.write("fixture crossing migrations failed\n");
  process.exitCode = 1;
});
"""


def migrate_fixture(dsn: str) -> None:
    """Apply only the checked-in crossing schema migrations to the owned fixture."""
    node = shutil.which("node")
    # require the installed runtime before applying checked-in migrations
    if node is None:
        raise RuntimeError("Node is required to run the crossing fixture migrations")
    subprocess.run(
        [node, "-e", MIGRATE],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        timeout=10,
        check=True,
    )


def seed(fixture: dict, container: str) -> None:
    """Install directional, boundary, nullable, and typed synthetic crossing rows."""
    fixture["sql"](
        container,
        """
        INSERT INTO "Crossings"
            ("id", "arrivalId", "departureDelta", "departureId",
             "departureTime", "driveUpCapacity", "capacityReportUpdatedAt",
             "capacityReportingStartedAt", "hasDriveUp", "hasReservations",
             "isCancelled", "reservableCapacity", "totalCapacity", "vesselId",
             "vesselName", "createdAt", "updatedAt")
        VALUES
            (4101, 9, NULL, 7, 100, NULL, NULL, NULL, NULL, NULL, NULL,
             NULL, NULL, NULL, NULL,
             TIMESTAMPTZ '2026-11-29 10:00:00+00',
             TIMESTAMPTZ '2026-11-29 10:00:01+00'),
            (4102, 9, -4, 7, 105, 12, 101, 99, true, false, false,
             13, 25, 'v-typed', 'M/V Typed',
             TIMESTAMPTZ '2026-11-29 10:01:00+00',
             TIMESTAMPTZ '2026-11-29 10:01:01+00'),
            (4103, 9, NULL, 7, 109, NULL, NULL, NULL, NULL, NULL, NULL,
             NULL, NULL, NULL, NULL,
             TIMESTAMPTZ '2026-11-29 10:02:00+00',
             TIMESTAMPTZ '2026-11-29 10:02:01+00'),
            (4104, 9, 0, 7, 110, 0, 0, 0, false, true, true,
             0, 0, '', '',
             TIMESTAMPTZ '2026-11-29 10:03:00+00',
             TIMESTAMPTZ '2026-11-29 10:03:01+00'),
            (4105, 7, 1, 9, 106, 1, 1, 1, true, true, false,
             1, 2, 'reverse', 'Reverse',
             TIMESTAMPTZ '2026-11-29 10:04:00+00',
             TIMESTAMPTZ '2026-11-29 10:04:01+00'),
            (4106, 9, NULL, 7, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
             NULL, NULL, NULL, NULL,
             TIMESTAMPTZ '2026-11-29 10:05:00+00',
             TIMESTAMPTZ '2026-11-29 10:05:01+00');
        """,
    )


def check(binary: Path) -> None:
    """Verify the real half-open query and exact Rust row projection."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=migrate_fixture) as (container, dsn):
        seed(fixture, container)
        selected = fixture["sql"](
            container,
            """
            SELECT string_agg("id"::text, ',' ORDER BY "departureTime")
            FROM "Crossings"
            WHERE "arrivalId" = 9 AND "departureId" = 7
              AND "departureTime" >= 105 AND "departureTime" < 110;
            """,
        )
        assert selected == "4102,4103", selected
        subprocess.run(
            [binary, "--verify-disposable-historical-schedule"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            timeout=10,
            check=True,
        )
        subprocess.run(
            [binary, "--verify-disposable-wsf-schedule-sql"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            timeout=10,
            check=True,
        )
        subprocess.run(
            [binary, "--verify-disposable-wsf-short-sql"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            timeout=10,
            check=True,
        )
        assert (
            fixture["sql"](
                container,
                'SELECT "departureDelta" FROM "Crossings" WHERE "id" = 4102;',
            )
            == "-6"
        )
        assert (
            fixture["sql"](container, 'SELECT count(*) FROM "CapacityObservations";')
            == "1"
        )
        assert (
            fixture["sql"](
                container,
                'SELECT count(*) FROM "LeaderboardVesselVerificationSnapshots";',
            )
            == "1"
        )
        assert (
            fixture["sql"](
                container,
                'SELECT "routeId" || \':\' || "vesselId" || \':\' || "isNormal"::text '
                'FROM "NormalRouteVessels";',
            )
            == "7:74:true"
        )
        assert fixture["sql"](container, 'SELECT count(*) FROM "Crossings";') == "6"
    print(
        "Historical schedule PostgreSQL: directional half-open bounds, five fixed "
        "statements, nullable fields, timestamps, typed row decoding, live WSF "
        "crossing lookup, corrected-departure update, immutable capacity observation, "
        "vessel snapshot, and normal-route assignment passed"
    )
