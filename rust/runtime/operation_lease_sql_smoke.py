"""Exercise token-fenced admin-operation leases against disposable PostgreSQL."""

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
    await require("./server/migrations/20260724000600-create-admin-operation-statuses.js")
      .up(database.getQueryInterface(), Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => {
  // retain no migration or connection diagnostics
  process.stderr.write("fixture admin-operation migration failed\n");
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the true owning Sequelize migration to the marked fixture."""
    node = shutil.which("node")
    # require the installed migration runtime rather than recreating its schema
    if node is None:
        raise RuntimeError("Node is required for admin-operation migration parity")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=15,
    )


def check(binary: Path) -> None:
    """Prove takeover, fencing, terminal state, rollback, and refusal boundaries."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=migrate) as (container, dsn):
        sql = fixture["sql"]
        command = [binary, "--verify-disposable-operation-leases"]
        environment = {"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn}
        subprocess.run(command, env=environment, check=True, timeout=15)

        # The second token's success survives a later distorted update rollback.
        row = sql(
            container,
            """
            SELECT "operation" || '|' || "status" || '|' ||
                   COALESCE("result", 'null') || '|' ||
                   COALESCE("error", 'null') || '|' ||
                   ("leaseToken" IS NULL)::text || '|' ||
                   ("leaseExpiresAt" IS NULL)::text || '|' ||
                   ("startedAt" IS NOT NULL)::text || '|' ||
                   ("endedAt" IS NOT NULL)::text
              FROM "AdminOperationStatuses";
            """,
        )
        assert row == (
            "tide-forecast-refresh|succeeded|Completed|null|true|true|true|true"
        )
        assert (
            sql(
                container,
                'SELECT COUNT(*)::text FROM "AdminOperationStatuses";',
            )
            == "1"
        )

        # an identically named database without fixture provenance cannot admit writes
        sql(container, 'COMMENT ON DATABASE "fixture" IS NULL;')
        unmarked = subprocess.run(
            command, env=environment, capture_output=True, check=False, timeout=6
        )
        assert unmarked.returncode != 0 and not unmarked.stdout
        assert b"expected the disposable fixture database marker" in unmarked.stderr
        sql(
            container,
            """COMMENT ON DATABASE "fixture" IS 'ferry-runtime-disposable-v1';""",
        )

        # A missing owning table must fail closed without stdout or recreation.
        sql(container, 'DROP TABLE "AdminOperationStatuses";')
        unavailable = subprocess.run(
            command,
            env=environment,
            capture_output=True,
            check=False,
            timeout=12,
        )
        assert unavailable.returncode != 0 and not unavailable.stdout
        assert b"operation lease" in unavailable.stderr.lower()

        # The write-bearing fixture refuses every unmarked database name.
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
        "PostgreSQL operation leases: busy, renewal, takeover, stale-token fencing, finish, and rollback passed"
    )
