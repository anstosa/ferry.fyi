"""Compare the standalone application-token watermark with the actual Node owner."""

import hmac
import runpy
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
SECRET = "disposable-revocation-fixture-only"
MIGRATION = """
const { Sequelize } = require("sequelize");
const target = new URL(process.env.FERRY_FIXTURE_DSN);
if (target.hostname !== "127.0.0.1" || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const db = new Sequelize(target.href, { dialect: "postgres", logging: false });
const migration = require("./server/migrations/20260724000500-create-admin-session-revocations.js");
migration.up(db.getQueryInterface(), Sequelize).finally(() => db.close())
  .catch(() => { process.exitCode = 1; });
"""
ORACLE = """
import { db, dbInit } from "~/lib/db";
import { isApplicationTokenRevoked } from "~/lib/admin/sessionRevocation";
const now = new Date(1800000000123);
const cases = [
  ["auth0|fixture-operator", 0],
  ["auth0|fixture-operator", 1799999999.999],
  ["auth0|fixture-operator", 1800000000],
  ["auth0|fixture-operator", 1800000000.001],
  ["auth0|unrelated-fixture", 0],
  ["auth0|expired-fixture", 0],
] as const;
const run = async () => {
  try {
    await dbInit;
    const outcomes = [];
    for (const [subject, iat] of cases) {
      outcomes.push(await isApplicationTokenRevoked(subject, iat, now));
    }
    process.stdout.write("FERRY_REVOCATION_FIXTURE " + JSON.stringify(outcomes) + "\\n");
  } finally {
    await db.close();
  }
};
run().catch(() => { process.exitCode = 1; });
"""


def digest(subject: str) -> str:
    """Use the synthetic HMAC key, never any installed credentials."""
    return hmac.digest(SECRET.encode(), subject.encode(), "sha256").hex()


def check(binary: Path) -> None:
    """Require watermark boundaries, expiry cleanup, and fail-closed SQL errors."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    node = shutil.which("node")
    # require the real Node owner for the differential run
    if node is None:
        raise RuntimeError("Node is required for revocation parity")

    def migrate(dsn: str) -> None:
        """Apply only the original watermark migration to the disposable schema."""
        subprocess.run(
            [node, "-e", MIGRATION],
            cwd=PROJECT,
            env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
            check=True,
            timeout=10,
        )

    active = digest("auth0|fixture-operator")
    expired = digest("auth0|expired-fixture")
    # timestamps are fixed fixture rows, unrelated to any live auth provider
    seed = f"""
      INSERT INTO "AdminSessionRevocations"
        ("subjectHash", "revokedAfter", "expiresAt", "createdAt", "updatedAt")
      VALUES ('{active}', to_timestamp(1800000000), to_timestamp(1800000010), now(), now()),
             ('{expired}', to_timestamp(1799999999), to_timestamp(1800000000.123), now(), now());
    """
    with (
        fixture["database"](prepare=migrate) as (container, dsn),
        tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-watermark-") as temp,
    ):
        sql = fixture["sql"]
        sql(container, seed)
        command = [binary, "--verify-disposable-revocation"]
        env = {"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn}
        subprocess.run(command, env=env, check=True, timeout=8)
        assert (
            sql(container, 'SELECT "subjectHash" FROM "AdminSessionRevocations";')
            == active
        )
        sql(container, 'DELETE FROM "AdminSessionRevocations";')
        sql(container, seed)
        script = Path(temp) / "revocation-fixture.ts"
        script.write_text(ORACLE)
        node_result = subprocess.run(
            [node, PROJECT / "scripts/register-esbuild.js", script],
            cwd=PROJECT / "server",
            env={
                "LC_ALL": "C",
                "NODE_ENV": "test",
                "AUTH0_SERVER_SECRET": SECRET,
                "DATABASE_URL": dsn,
            },
            capture_output=True,
            text=True,
            check=True,
            timeout=10,
        )
        assert (
            "FERRY_REVOCATION_FIXTURE [true,true,true,false,false,false]"
            in node_result.stdout
        )
        assert (
            sql(container, 'SELECT "subjectHash" FROM "AdminSessionRevocations";')
            == active
        )

        # prove a storage failure cannot be reported as an accepted claim
        sql(container, 'DROP TABLE "AdminSessionRevocations";')
        unavailable = subprocess.run(
            command,
            env=env,
            capture_output=True,
            check=False,
            timeout=8,
        )
        assert unavailable.returncode != 0 and not unavailable.stdout
        assert b"disposable token revocation verification failed" in unavailable.stderr
        # a database with the wrong name never reaches the fixture effects
        wrong_db = subprocess.run(
            command,
            env={
                **env,
                "FERRY_LOCAL_DATABASE_URL": dsn.replace("/fixture?", "/postgres?"),
            },
            capture_output=True,
            check=False,
            timeout=4,
        )
        assert b"expected a disposable fixture database" in wrong_db.stderr
    print(
        "PostgreSQL token watermark parity: HMAC scope, inclusive cutoff, expiry, and fail-closed storage passed"
    )
