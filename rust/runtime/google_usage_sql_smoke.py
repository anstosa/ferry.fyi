"""Exercise physical Google usage accounting against disposable PostgreSQL."""

import runpy
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
MIGRATION = r"""
const { Sequelize } = require("sequelize");
const target = new URL(process.env.FERRY_FIXTURE_DSN);
// refuse every persistent or unmarked database target
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(target.href, { dialect: "postgres", logging: false });
(async () => {
  try {
    const query = database.getQueryInterface();
    await require("./server/migrations/20261003000200-create-google-routes-usage-months.js")
      .up(query, Sequelize);
    await require("./server/migrations/20261003000300-allow-autocomplete-usage.js")
      .up(query, Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture Google usage migrations failed\n");
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the two owning usage migrations to the marked fixture."""
    node = shutil.which("node")
    # require the installed migration runtime
    if node is None:
        raise RuntimeError("Node is required for Google usage migration parity")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=15,
    )


def check(binary: Path) -> None:
    """Prove committed attempts, exact completions, thresholds, contention, and cleanup."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=migrate) as (container, dsn):
        sql = fixture["sql"]
        sql(
            container,
            """
            INSERT INTO "GoogleRoutesUsageMonths"
              ("month", "sku", "attemptCount", "successCount",
               "knownFailureCount", "reached80At", "reached100At",
               "createdAt", "updatedAt")
            VALUES
              ('2026-11', 'compute_routes_essentials', 7999, 7998, 1,
               NULL, NULL, NOW(), NOW()),
              ('2026-11', 'compute_routes_pro', 4999, 4998, 0,
               NULL, NULL, NOW(), NOW()),
              ('2025-01', 'autocomplete_requests', 1, 0, 0,
               NULL, NULL, NOW(), NOW());
            """,
        )
        command = [binary, "--verify-disposable-google-usage"]
        environment = {"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn}
        subprocess.run(command, env=environment, check=True, timeout=15)

        # Attempts exist independently of completions, preserving unknown outcomes.
        rows = sql(
            container,
            """
            SELECT "sku" || '|' || "attemptCount"::text || '|' ||
                   "successCount"::text || '|' || "knownFailureCount"::text || '|' ||
                   ("reached80At" IS NOT NULL)::text || '|' ||
                   ("reached100At" IS NOT NULL)::text
              FROM "GoogleRoutesUsageMonths"
             WHERE "month" = '2026-11'
             ORDER BY "sku";
            """,
        ).splitlines()
        assert rows == [
            "autocomplete_requests|2|1|0|false|false",
            "compute_routes_essentials|8001|7999|1|true|false",
            "compute_routes_pro|5000|4998|1|true|true",
        ]
        assert (
            sql(
                container,
                'SELECT COUNT(*)::text FROM "GoogleRoutesUsageMonths" '
                "WHERE \"month\" = '2025-01';",
            )
            == "0"
        )

        # A missing physical aggregate table must fail closed without stdout.
        sql(container, 'DROP TABLE "GoogleRoutesUsageMonths";')
        unavailable = subprocess.run(
            command,
            env=environment,
            capture_output=True,
            check=False,
            timeout=10,
        )
        assert unavailable.returncode != 0 and not unavailable.stdout
        assert b"disposable Google usage" in unavailable.stderr

        # The write-bearing diagnostic refuses every unmarked database name.
        wrong_database = subprocess.run(
            command,
            env={
                **environment,
                "FERRY_LOCAL_DATABASE_URL": dsn.replace("/fixture?", "/postgres?"),
            },
            capture_output=True,
            check=False,
            timeout=5,
        )
        assert wrong_database.returncode != 0 and not wrong_database.stdout
        assert b"expected a disposable fixture database" in wrong_database.stderr
    print(
        "PostgreSQL Google usage: committed attempts, exact completions, thresholds, contention, unknowns, and retention passed"
    )
