"""Exercise public content policy routes against disposable real PostgreSQL."""

import concurrent.futures
import contextlib
import http.client
import json
import runpy
import select
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPOSITORY = HERE.parents[1]

MIGRATE = r"""
const { Sequelize } = require("sequelize");
const dsn = process.env.FERRY_FIXTURE_DSN;
const target = new URL(dsn);
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(dsn, { dialect: "postgres", logging: false });
const migrations = [
  "20260724000200-create-feature-flags.js",
  "20260724000300-add-automatic-checkins-feature-flag.js",
  "20260724000400-add-feature-flag-controls.js",
  "20260724000800-create-public-content-controls.js",
  "20260804000100-create-ad-placements.js",
  "20260817000600-add-server-policy-generation-to-feature-flags.js",
];
(async () => {
  try {
    for (const filename of migrations) {
      await require("./server/migrations/" + filename).up(database.getQueryInterface(), Sequelize);
    }
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture content migrations failed\n");
  process.exitCode = 1;
});
"""


def migrate_fixture(dsn: str) -> None:
    """Apply only the checked-in migrations needed by the two public policies."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required to run checked-in fixture migrations")
    subprocess.run(
        [node, "-e", MIGRATE],
        cwd=REPOSITORY,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        timeout=10,
        check=True,
    )


@contextlib.contextmanager
def listener(binary: Path, dsn: str, root: Path):
    """Run one isolated content-enabled loopback listener."""
    environment = {
        "LC_ALL": "C",
        "FERRY_LOCAL_DATABASE_URL": dsn,
        "FERRY_LOCAL_ENABLE_CONTENT": "1",
        "FERRY_LOCAL_ENABLE_FEATURES": "1",
        "FERRY_LOCAL_ASSET_ROOT": str(root),
    }
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=environment,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 4)[0]
            address = process.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:"), address
            yield int(address.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=7) == 0
        finally:
            # retain ownership of a listener if an assertion interrupts shutdown
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def request(port: int, target: str) -> tuple[int, bytes, dict[str, str]]:
    """Read one complete policy response without following redirects."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=6)
    try:
        connection.request("GET", target)
        response = connection.getresponse()
        return response.status, response.read(), dict(response.getheaders())
    finally:
        connection.close()


def seed(content_fixture: dict, container: str) -> None:
    """Install explicit persisted policy, public notices and feature decisions."""
    content_fixture["sql"](
        container,
        r"""
        INSERT INTO "SiteControls" (
          "key", "maintenanceEnabled", "maintenanceMessage",
          "leaderboardIndexingEnabled", "leaderboardSharingEnabled",
          "crawlerPolicy", "adsEnabled", "createdAt", "updatedAt"
        ) VALUES (
          'public', true, 'fixture maintenance', true, false,
          '{"aiCrawlers":"disallow","disallowPaths":["/admin","/account","/admin"]}'::jsonb,
          false, now(), now()
        );
        UPDATE "FeatureFlags"
        SET "enabled" = ("name" = 'leaderboards'),
            "killSwitch" = false,
            "serverPolicyGeneration" = 2,
            "updatedAt" = now();
        INSERT INTO "Announcements" (
          "id", "title", "body", "published", "createdAt", "updatedAt"
        ) VALUES
          ('00000000-0000-4000-8000-000000000001', 'old', 'old body', true, now(), now() - interval '1 hour'),
          ('00000000-0000-4000-8000-000000000002', 'new', 'new body', true, now(), now()),
          ('00000000-0000-4000-8000-000000000003', 'private', 'private body', false, now(), now() + interval '1 hour');
        """,
    )


@contextlib.contextmanager
def announcement_lock(content_fixture: dict, container: str):
    """Hold the published-notice read at a real PostgreSQL lock boundary."""
    command = content_fixture["docker_command"](
        "exec",
        "-i",
        container,
        "psql",
        "-X",
        "-q",
        "-At",
        "-v",
        "ON_ERROR_STOP=1",
        "-U",
        "postgres",
        "-d",
        "fixture",
    )
    with subprocess.Popen(
        command,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    ) as blocker:
        try:
            assert blocker.stdin is not None and blocker.stdout is not None
            blocker.stdin.write(
                'BEGIN; LOCK TABLE "Announcements" IN ACCESS EXCLUSIVE MODE; '
                "SELECT 'locked';\n"
            )
            blocker.stdin.flush()
            assert blocker.stdout.readline().strip() == "locked"
            yield
            blocker.stdin.write("COMMIT;\n\\q\n")
            blocker.stdin.flush()
            assert blocker.wait(timeout=4) == 0
        finally:
            # release only this fixture session if a test fails while the lock is held
            if blocker.poll() is None:
                assert blocker.stdin is not None
                blocker.stdin.write("ROLLBACK;\n\\q\n")
                blocker.stdin.flush()
                blocker.wait(timeout=4)


def wait_for_announcement_query(content_fixture: dict, container: str) -> None:
    """Require the otherwise-unused announcement branch to reach PostgreSQL."""
    deadline = time.monotonic() + 4
    while True:
        count = content_fixture["sql"](
            container,
            r"""
            SELECT count(*) FROM pg_stat_activity
            WHERE datname = 'fixture'
              AND pid <> pg_backend_pid()
              AND query LIKE '%FROM "Announcements" AS "Announcement"%'
              AND wait_event_type = 'Lock';
            """,
        )
        # the observed lock proves the sibling operation started before response composition
        if count == "1":
            return
        if time.monotonic() >= deadline:
            raise AssertionError("published announcement query did not reach its lock")
        time.sleep(0.05)


def install_site_control_conflict_gate(content_fixture: dict, container: str) -> None:
    """Make each fixture singleton insert cross one externally held advisory lock."""
    content_fixture["sql"](
        container,
        r"""
        CREATE OR REPLACE FUNCTION ferry_fixture_site_control_gate()
        RETURNS trigger
        LANGUAGE plpgsql
        AS $gate$
        BEGIN
          PERFORM pg_advisory_xact_lock(20261129);
          RETURN NEW;
        END;
        $gate$;
        DROP TRIGGER IF EXISTS ferry_fixture_site_control_gate
          ON "SiteControls";
        CREATE TRIGGER ferry_fixture_site_control_gate
          BEFORE INSERT ON "SiteControls"
          FOR EACH ROW
          EXECUTE FUNCTION ferry_fixture_site_control_gate();
        """,
    )


@contextlib.contextmanager
def site_control_conflict_lock(content_fixture: dict, container: str):
    """Hold the fixture insert gate until two missing-row transactions reach it."""
    command = content_fixture["docker_command"](
        "exec",
        "-i",
        container,
        "psql",
        "-X",
        "-q",
        "-At",
        "-v",
        "ON_ERROR_STOP=1",
        "-U",
        "postgres",
        "-d",
        "fixture",
    )
    with subprocess.Popen(
        command,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    ) as blocker:
        try:
            assert blocker.stdin is not None and blocker.stdout is not None
            blocker.stdin.write(
                "BEGIN; SELECT 'locked' FROM "
                "(SELECT pg_advisory_xact_lock(20261129)) AS gate;\n"
            )
            blocker.stdin.flush()
            assert blocker.stdout.readline().strip() == "locked"
            yield
            blocker.stdin.write("COMMIT;\n\\q\n")
            blocker.stdin.flush()
            assert blocker.wait(timeout=4) == 0
        finally:
            # release only this fixture session if the conflict assertion fails
            if blocker.poll() is None:
                assert blocker.stdin is not None
                blocker.stdin.write("ROLLBACK;\n\\q\n")
                blocker.stdin.flush()
                blocker.wait(timeout=4)


def wait_for_site_control_inserts(content_fixture: dict, container: str) -> None:
    """Require two transactions to finish their missing read before either insert wins."""
    deadline = time.monotonic() + 4
    while True:
        count = int(
            content_fixture["sql"](
                container,
                r"""
                SELECT count(*) FROM pg_stat_activity
                WHERE datname = 'fixture'
                  AND pid <> pg_backend_pid()
                  AND query LIKE 'INSERT INTO "SiteControls"%'
                  AND wait_event_type = 'Lock';
                """,
            )
        )
        # both blocked inserts prove their transaction-owned reads observed absence
        if count >= 2:
            return
        if time.monotonic() >= deadline:
            raise AssertionError(
                "concurrent SiteControl inserts did not reach their gate"
            )
        time.sleep(0.05)


def assert_site_control_defaults(content_fixture: dict, container: str) -> None:
    """Verify the winning insert persisted every exact model default and one timestamp."""
    encoded = content_fixture["sql"](
        container,
        r"""
        SELECT json_build_object(
          'key', "key",
          'crawlerPolicy', "crawlerPolicy",
          'leaderboardIndexingEnabled', "leaderboardIndexingEnabled",
          'leaderboardSharingEnabled', "leaderboardSharingEnabled",
          'maintenanceEnabled', "maintenanceEnabled",
          'maintenanceMessage', "maintenanceMessage",
          'adsEnabled', "adsEnabled",
          'timestampsMatch', "createdAt" = "updatedAt"
        )::text
        FROM "SiteControls"
        WHERE "key" = 'public';
        """,
    )
    assert json.loads(encoded) == {
        "key": "public",
        "crawlerPolicy": {"aiCrawlers": "allow", "disallowPaths": []},
        "leaderboardIndexingEnabled": True,
        "leaderboardSharingEnabled": True,
        "maintenanceEnabled": False,
        "maintenanceMessage": "",
        "adsEnabled": False,
        "timestampsMatch": True,
    }
    assert (
        content_fixture["sql"](
            container,
            'SELECT count(*) FROM "SiteControls" WHERE "key" = \'public\';',
        )
        == "1"
    )


def check(binary: Path) -> None:
    """Verify crawler projection, sibling read custody and both llms policy decisions."""
    content_fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with (
        tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-content-") as temp,
        content_fixture["database"](prepare=migrate_fixture) as (container, dsn),
    ):
        root = Path(temp)
        (root / "llms.txt").write_bytes(
            b"before\n<!-- LEADERBOARDS:START -->\nleaderboards\n"
            b"<!-- LEADERBOARDS:END -->\nafter\n"
        )
        seed(content_fixture, container)
        with listener(binary, dsn, root) as port:
            # hold the unused announcement branch and observe its actual selected SQL
            with concurrent.futures.ThreadPoolExecutor(max_workers=1) as executor:
                with announcement_lock(content_fixture, container):
                    pending = executor.submit(request, port, "/robots.txt")
                    wait_for_announcement_query(content_fixture, container)
                    assert not pending.done()
                status, body, headers = pending.result(timeout=4)
            assert (
                status == 200
                and headers.get("content-type") == "text/plain; charset=utf-8"
            )
            assert (
                b"User-agent: *\nDisallow: /account\nDisallow: /admin\nAllow: /" in body
            )
            assert b"User-agent: GPTBot\nDisallow: /" in body
            assert b"old body" not in body and b"private body" not in body

            status, body, _ = request(port, "/llms.txt")
            assert status == 200 and body == b"before\nleaderboards\nafter\n"

            content_fixture["sql"](
                container,
                'UPDATE "SiteControls" SET "leaderboardIndexingEnabled" = false;',
            )
            status, body, _ = request(port, "/llms.txt")
            assert status == 200 and body == b"before\nafter\n"

            content_fixture["sql"](
                container,
                """UPDATE "SiteControls" SET "leaderboardIndexingEnabled" = true;
                   UPDATE "FeatureFlags" SET "killSwitch" = true WHERE "name" = 'leaderboards';""",
            )
            status, body, _ = request(port, "/llms.txt")
            assert status == 200 and body == b"before\nafter\n"

            content_fixture["sql"](
                container,
                'DELETE FROM "SiteControls" WHERE "key" = \'public\';',
            )
            install_site_control_conflict_gate(content_fixture, container)
            # force both requests through the exact missing-row conflict/reread branch
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as executor:
                with site_control_conflict_lock(content_fixture, container):
                    pending = [
                        executor.submit(request, port, "/robots.txt") for _ in range(2)
                    ]
                    wait_for_site_control_inserts(content_fixture, container)
                    assert all(not operation.done() for operation in pending)
                results = [operation.result(timeout=4) for operation in pending]
            assert all(
                status == 200
                and headers.get("content-type") == "text/plain; charset=utf-8"
                for status, _, headers in results
            )
            assert_site_control_defaults(content_fixture, container)
    print(
        "Public content socket smoke: persisted crawler policy, mandatory notice read, "
        "llms gates, exact defaults, and conflict reread passed"
    )
