"""Exercise the typed RevenueCat inbox adapter against disposable PostgreSQL."""

import runpy
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
CUSTOMER_ID = "11111111-1111-4111-8111-111111111111"
MIGRATION = r"""
const { Sequelize } = require("sequelize");
const target = new URL(process.env.FERRY_FIXTURE_DSN);
// require the dedicated fixture endpoint
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(target.href, { dialect: "postgres", logging: false });
(async () => {
  try {
    await database.query(`
      CREATE TABLE "LeaderboardProfiles" (
        "subject" VARCHAR(255) PRIMARY KEY,
        "createdAt" TIMESTAMPTZ NOT NULL,
        "updatedAt" TIMESTAMPTZ NOT NULL
      )
    `);
    await require("./server/migrations/20260823000100-create-supporter-billing.js")
      .up(database.getQueryInterface(), Sequelize);
    await require("./server/migrations/20260825000100-add-supporter-ads-enabled.js")
      .up(database.getQueryInterface(), Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture RevenueCat inbox migrations failed\n");
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the owning billing schema to the disposable fixture."""
    node = shutil.which("node")
    # require the checked-in Sequelize migration runner
    if node is None:
        raise RuntimeError("Node is required for RevenueCat inbox migration parity")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=15,
    )


def check(binary: Path) -> None:
    """Require terminal, duplicate, collision, reconcile, and target persistence."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=migrate) as (container, dsn):
        sql = fixture["sql"]
        sql(
            container,
            f"""
            INSERT INTO "SupporterCustomers"
              ("id", "subject", "detachedAt", "runtimeProjectionGeneration",
               "createdAt", "updatedAt", "adsEnabled")
            VALUES
              ('{CUSTOMER_ID}', 'auth0|fixture-supporter', NULL, 0, NOW(), NOW(), FALSE);
            """,
        )
        command = [binary, "--verify-disposable-revenuecat-inbox"]
        environment = {"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn}
        subprocess.run(command, env=environment, check=True, timeout=12)
        assert sql(
            container,
            """
            SELECT "eventId" || '|' || "status" || '|' ||
                   ("processedAt" IS NOT NULL)::text || '|' || "bodyHash"
              FROM "RevenueCatWebhookEvents"
             ORDER BY "eventId";
            """,
        ).splitlines() == [
            f"fixture-targeted|pending|false|{'2' * 64}",
            f"fixture-terminal|succeeded|true|{'1' * 64}",
            "fixture-wire|succeeded|true|e74a986a0399a0b27dcf3177cd9dd7917e4b9d416a2283076fb0702a39aca916",
        ]
        assert (
            sql(
                container,
                """
                SELECT "environment" || '|' || "eventType" || '|' ||
                       (extract(epoch FROM "eventTimestamp") * 1000)::bigint::text || '|' ||
                       ("appId" IS NULL)::text
                  FROM "RevenueCatWebhookEvents"
                 WHERE "eventId" = 'fixture-wire';
                """,
            )
            == "sandbox|TEST|1800000001234|true"
        )
        assert (
            sql(
                container,
                """
                SELECT "customerId"::text || '|' || "eventId" || '|' ||
                       "environment" || '|' || "requiredGeneration"::text || '|' ||
                       "status"
                  FROM "RevenueCatWebhookEventTargets";
                """,
            )
            == f"{CUSTOMER_ID}|fixture-targeted|production|1|pending"
        )
        assert (
            sql(
                container,
                """
                SELECT "customerId"::text || '|' || "environment" || '|' ||
                       "providerProjectKey" || '|' || "requestedGeneration"::text || '|' ||
                       "claimedGeneration"::text || '|' || "completedGeneration"::text || '|' ||
                       "state" || '|' || ("requestedAt" IS NOT NULL)::text
                  FROM "SupporterReconcileWorks";
                """,
            )
            == f"{CUSTOMER_ID}|production|revenuecat-primary|1|0|0|pending|true"
        )
        assert (
            sql(
                container,
                """
                SELECT (SELECT COUNT(*) FROM "RevenueCatWebhookEvents")::text || '|' ||
                       (SELECT COUNT(*) FROM "RevenueCatWebhookEventTargets")::text || '|' ||
                       (SELECT COUNT(*) FROM "SupporterReconcileWorks")::text;
                """,
            )
            == "3|1|1"
        )

        # prove a missing durable target table fails closed
        sql(
            container,
            'TRUNCATE "RevenueCatWebhookEventTargets", "RevenueCatWebhookEvents", '
            '"SupporterReconcileWorks";',
        )
        sql(container, 'DROP TABLE "RevenueCatWebhookEventTargets";')
        unavailable = subprocess.run(
            command,
            env=environment,
            capture_output=True,
            check=False,
            timeout=12,
        )
        assert unavailable.returncode != 0 and not unavailable.stdout
        assert b"disposable RevenueCat inbox:" in unavailable.stderr

        # prove the diagnostic refuses every non-fixture database name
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
        "PostgreSQL RevenueCat inbox: signed raw dispatch, duplicate acknowledgements, collision, target, and fail-closed storage passed"
    )
