"""Compare the typed public leaderboard SQL owner with the installed Node service."""

import http.client
import json
import runpy
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]

MIGRATION = r"""
const { Sequelize } = require("sequelize");
const target = new URL(process.env.FERRY_FIXTURE_DSN);
// refuse nonfixture migration targets
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(target.href, { dialect: "postgres", logging: false });
const migrations = [
  "20260723000100-create-leaderboards.js",
  "20260723000200-add-verbose-leaderboard-notifications.js",
  "20260724000100-add-automatic-leaderboard-checkins.js",
  "20260724000200-create-feature-flags.js",
  "20260724000300-add-automatic-checkins-feature-flag.js",
  "20260724000400-add-feature-flag-controls.js",
  "20260817000600-add-server-policy-generation-to-feature-flags.js",
  "20260823000100-create-supporter-billing.js",
  "20260824000200-default-supporter-badge-visible.js",
  "20260825000100-add-supporter-ads-enabled.js",
];
(async () => {
  try {
    // preserve source migration order
    for (const filename of migrations) {
      await require("./server/migrations/" + filename)
        .up(database.getQueryInterface(), Sequelize);
    }
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture public leaderboard migrations failed\n");
  process.exitCode = 1;
});
"""

NODE_ORACLE = r"""
import { db } from "~/lib/db";
import { getPublicLeaderboard } from "~/services/public/leaderboards";

(async () => {
  try {
    const board = await getPublicLeaderboard({
      entityId: "fixture-terminal",
      kind: "terminal",
      period: "all",
    });
    process.stdout.write(JSON.stringify(board) + "\n");
  } finally {
    await db.close();
  }
})().catch(() => {
  process.stderr.write("fixture public leaderboard oracle failed\n");
  process.exitCode = 1;
});
"""

EXPECTED = {
    "entityId": "fixture-terminal",
    "period": "all",
    "ranks": [
        {"label": "Alpha Rider", "rank": 1, "score": 3, "supporterBadge": True},
        {"label": "Anonymous", "rank": 2, "score": 2, "supporterBadge": False},
        {"label": "Expired", "rank": 3, "score": 1, "supporterBadge": False},
        {"label": "No Badge", "rank": 4, "score": 1, "supporterBadge": False},
    ],
}


def migrate(dsn: str) -> None:
    """Apply only the owning leaderboard and supporter schema to the fixture."""
    node = shutil.which("node")
    # require the installed source runner
    if node is None:
        raise RuntimeError("Node is required for leaderboard migration parity")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=20,
    )


def seed(container: str, sql) -> None:
    """Create ranked, private, absent-profile, badge-disabled and expired cases."""
    sql(
        container,
        r"""
        INSERT INTO "LeaderboardProfiles"
          ("subject", "displayName", "useFullName", "notificationsEnabled",
           "optedOut", "supporterBadgeVisible", "supporterBadgePreferenceSet",
           "createdAt", "updatedAt")
        VALUES
          ('auth0|alpha', '  Alpha   Rider  ', FALSE, TRUE, FALSE, TRUE, FALSE, NOW(), NOW()),
          ('auth0|private', 'Private', FALSE, TRUE, TRUE, TRUE, FALSE, NOW(), NOW()),
          ('auth0|no-badge', 'No Badge', FALSE, TRUE, FALSE, FALSE, TRUE, NOW(), NOW()),
          ('auth0|expired', 'Expired', FALSE, TRUE, FALSE, TRUE, FALSE, NOW(), NOW());

        INSERT INTO "LeaderboardCheckins"
          ("subject", "kind", "entityId", "occurredAt", "createdAt", "updatedAt")
        VALUES
          ('auth0|alpha', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|alpha', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|alpha', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|private', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|private', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|anonymous', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|anonymous', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|no-badge', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|expired', 'terminal', 'fixture-terminal', NOW(), NOW(), NOW()),
          ('auth0|other-entity', 'terminal', 'other-terminal', NOW(), NOW(), NOW()),
          ('auth0|other-kind', 'vessel', 'fixture-terminal', NOW(), NOW(), NOW());

        UPDATE "FeatureFlags"
           SET "enabled" = TRUE, "killSwitch" = FALSE
         WHERE "name" = 'leaderboards';

        INSERT INTO "SupporterCustomers"
          ("id", "subject", "detachedAt", "runtimeProjectionGeneration",
           "createdAt", "updatedAt")
        VALUES
          ('11111111-1111-4111-8111-111111111111', 'auth0|alpha', NULL, 0, NOW(), NOW()),
          ('22222222-2222-4222-8222-222222222222', 'auth0|expired', NULL, 0, NOW(), NOW());

        INSERT INTO "SupporterEntitlements"
          ("customerId", "providerProjectKey", "environment", "entitlementIdentifier",
           "accessState", "lifecycleState", "activeUntil", "lastVerifiedAt",
           "lastReconciledAt", "sourceCount", "primaryStore", "reconcileGeneration",
           "createdAt", "updatedAt")
        VALUES
          ('11111111-1111-4111-8111-111111111111', 'revenuecat-primary', 'production',
           'ferry_fyi_supporter', 'active', 'active', '2050-01-01T00:00:00Z', NOW(), NOW(),
           1, 'app_store', 1, NOW(), NOW()),
          ('22222222-2222-4222-8222-222222222222', 'revenuecat-primary', 'production',
           'ferry_fyi_supporter', 'active', 'expired', '2000-01-01T00:00:00Z', NOW(), NOW(),
           1, 'app_store', 1, NOW(), NOW());
        """,
    )


def node_oracle(dsn: str) -> dict:
    """Run the actual source service over the same disposable rows."""
    node = shutil.which("node")
    # require the actual service oracle
    if node is None:
        raise RuntimeError("Node is required for public leaderboard parity")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-leaderboard-node-"
    ) as temp:
        script = Path(temp) / "leaderboard-oracle.ts"
        script.write_text(NODE_ORACLE)
        result = subprocess.run(
            [node, PROJECT / "scripts/register-esbuild.js", script],
            cwd=PROJECT / "server",
            env={
                "LC_ALL": "C",
                "NODE_ENV": "test",
                "DATABASE_URL": dsn,
                "PGSSLMODE": "disable",
                "SUPPORTER_SANDBOX_RUNTIME_ENABLED": "false",
            },
            capture_output=True,
            text=True,
            check=True,
            timeout=15,
        )
    return json.loads(result.stdout)


def request(port: int, method: str, target: str):
    """Capture one physical candidate response without redirects or implicit retries."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        connection.request(method, target)
        result = connection.getresponse()
        return result.status, result.read(), dict(result.getheaders())
    finally:
        connection.close()


def check_http(binary: Path, dsn: str, container: str, sql) -> None:
    """Verify GET, HEAD, query rejection and feature-first disabled admission."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["application"](
        binary,
        dsn,
        features=True,
        tls_options={"FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD": "1"},
    ) as port:
        target = "/api/leaderboards/terminals/fixture-terminal"
        status, body, headers = request(port, "GET", target)
        assert status == 200 and headers["cache-control"] == "no-store"
        decoded = json.loads(body)
        assert decoded["body"] == EXPECTED
        serialized = body.decode()
        assert "auth0|" not in serialized
        assert "11111111-1111-4111-8111-111111111111" not in serialized

        head_status, head_body, head_headers = request(port, "HEAD", target)
        assert head_status == 200 and not head_body
        assert int(head_headers["content-length"]) == len(body)

        invalid_status, invalid_body, invalid_headers = request(
            port, "GET", target + "?period=week&period=month"
        )
        assert invalid_status == 400
        assert json.loads(invalid_body)["body"]["error"] == "Invalid leaderboard period"
        assert "noindex" in invalid_headers["x-robots-tag"]

        sql(
            container,
            'UPDATE "FeatureFlags" SET "enabled" = FALSE '
            "WHERE \"name\" = 'leaderboards';",
        )
        disabled_status, disabled_body, disabled_headers = request(port, "GET", target)
        assert disabled_status == 404
        assert "noindex" in disabled_headers["x-robots-tag"]
        assert b"auth0|" not in disabled_body


def check(binary: Path) -> None:
    """Require ranking parity and fail closed when a mandatory profile read breaks."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=migrate) as (container, dsn):
        sql = fixture["sql"]
        seed(container, sql)
        assert node_oracle(dsn) == EXPECTED
        command = [binary, "--verify-disposable-public-leaderboard"]
        environment = {
            "LC_ALL": "C",
            "FERRY_LOCAL_DATABASE_URL": dsn,
            "SUPPORTER_SANDBOX_RUNTIME_ENABLED": "false",
        }
        subprocess.run(command, env=environment, check=True, timeout=12)
        check_http(binary, dsn, container, sql)

        # restore the flag so the standalone SQL diagnostic reaches mandatory profile reads
        sql(
            container,
            'UPDATE "FeatureFlags" SET "enabled" = TRUE '
            "WHERE \"name\" = 'leaderboards';",
        )

        # a ranked subject profile failure cannot degrade to anonymous output
        sql(container, 'DROP TABLE "LeaderboardProfiles";')
        unavailable = subprocess.run(
            command,
            env=environment,
            capture_output=True,
            check=False,
            timeout=12,
        )
        assert unavailable.returncode != 0 and not unavailable.stdout
        assert b"disposable public leaderboard" in unavailable.stderr

        # every command must retain the explicit fixture database marker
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
        "Public leaderboard PostgreSQL and HTTP: Node ranking, privacy, profile, supporter badge, GET, HEAD, query, disabled, and failure parity passed"
    )
