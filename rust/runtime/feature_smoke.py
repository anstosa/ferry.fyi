"""Exercise the Rust feature route against disposable real PostgreSQL."""

import concurrent.futures
import contextlib
import http.client
import json
import os
import secrets
import select
import shutil
import signal
import subprocess
import time
from pathlib import Path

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
  // never print connection config or SQL error detail from fixture setup
  process.stderr.write("fixture feature migrations failed\n");
  process.exitCode = 1;
});
"""


def docker_command(*args: str) -> list[str]:
    """Use only the local Unix socket and never an inherited Docker context."""
    docker = shutil.which("docker")
    if docker is None:
        raise RuntimeError("local Docker is required for --check-postgres")
    return [docker, "--host", "unix:///var/run/docker.sock", *args]


def docker(
    *args: str, sql: str | None = None, check: bool = True, password: str | None = None
):
    """Execute a bounded container or fixture command."""
    return subprocess.run(
        docker_command(*args),
        input=sql,
        capture_output=True,
        text=True,
        timeout=15,
        check=check,
        env=(os.environ | {"POSTGRES_PASSWORD": password}) if password else None,
    )


def sql(container: str, statement: str) -> str:
    """Run fixture administration inside the disposable database only."""
    return docker(
        "exec",
        "-i",
        container,
        "psql",
        "-X",
        "-At",
        "-v",
        "ON_ERROR_STOP=1",
        "-U",
        "postgres",
        "-d",
        "fixture",
        sql=statement,
    ).stdout.strip()


def migrate_fixture(dsn: str) -> None:
    """Run only the four current feature migrations against the owned fixture."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required to run the checked-in fixture migrations")
    subprocess.run(
        [node, "-e", MIGRATE],
        cwd=Path(__file__).resolve().parents[2],
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        timeout=8,
        check=True,
    )


@contextlib.contextmanager
def database(*, image_tag: str = "postgres:17-bookworm", prepare=migrate_fixture):
    """Run a cached PostgreSQL image with only bounded tmpfs storage."""
    image = docker("image", "inspect", "--format", "{{.Id}}", image_tag).stdout.strip()
    name = f"ferry-rust-feature-{secrets.token_hex(8)}"
    password = secrets.token_hex(16)
    started = False
    try:
        launched = docker(
            "run",
            "-d",
            "--rm",
            "--pull=never",
            "--name",
            name,
            "--read-only",
            "--tmpfs",
            "/var/lib/postgresql/data:rw,size=128m",
            "--tmpfs",
            "/var/run/postgresql:rw,size=8m",
            "--tmpfs",
            "/tmp:rw,size=8m",
            "--shm-size",
            "32m",
            "-p",
            "127.0.0.1::5432",
            "-e",
            "POSTGRES_DB=fixture",
            "-e",
            "POSTGRES_PASSWORD",
            image,
            check=False,
            password=password,
        )
        # establish ownership even if Docker reports a late launch failure
        started = launched.returncode == 0 or bool(launched.stdout.strip())
        if launched.returncode:
            raise RuntimeError(launched.stderr.strip())
        deadline = time.monotonic() + 12
        while True:
            # require a TCP-ready server, not the entrypoint's temporary Unix-only server
            ready = docker(
                "exec",
                name,
                "pg_isready",
                "-h",
                "127.0.0.1",
                "-p",
                "5432",
                "-U",
                "postgres",
                "-d",
                "fixture",
                check=False,
            )
            if ready.returncode == 0:
                break
            if time.monotonic() >= deadline:
                raise RuntimeError("disposable PostgreSQL did not become ready")
            time.sleep(0.1)
        address = docker("port", name, "5432/tcp").stdout.strip()
        assert address.startswith("127.0.0.1:")
        dsn = f"postgresql://postgres:{password}@{address}/fixture?sslmode=disable"
        # declare provenance on the owned temporary database without adding a schema relation
        sql(name, """COMMENT ON DATABASE "fixture" IS 'ferry-runtime-disposable-v1';""")
        prepare(dsn)
        yield name, dsn
    finally:
        # remove only the unique fixture launched by this invocation
        if (
            started
            and docker("ps", "-aq", "--filter", f"name=^/{name}$").stdout.strip()
        ):
            stopped = docker("stop", "-t", "2", name, check=False)
            if stopped.returncode:
                raise RuntimeError(f"could not stop owned fixture {name}")


@contextlib.contextmanager
def application(
    binary: Path,
    dsn: str,
    features: bool,
    *,
    tls_options: dict[str, str] | None = None,
):
    """Launch the linked Rust server with a disposable local DSN."""
    environment = {
        "LC_ALL": "C",
        "FERRY_LOCAL_DATABASE_URL": dsn,
    }
    if features:
        environment["FERRY_LOCAL_ENABLE_FEATURES"] = "1"
    if tls_options:
        environment.update(tls_options)
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=environment,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 4)[0]
            announcement = process.stdout.readline().strip()
            assert announcement.startswith("listening 127.0.0.1:"), announcement
            yield int(announcement.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=7) == 0
        finally:
            # do not leave a local service retaining any code or database connection
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def request(port: int, method: str, target: str):
    """Capture the actual Rust API envelope without automatic redirects."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        connection.request(method, target)
        result = connection.getresponse()
        return result.status, result.read(), dict(result.getheaders())
    finally:
        connection.close()


def flags(port: int) -> dict:
    """Read only the public anonymous decision from the ordinary API envelope."""
    status, body, headers = request(port, "GET", "/api/features")
    assert status == 200, (status, body)
    assert headers.get("access-control-allow-origin") == "*"
    return json.loads(body)["body"]


def check_conflict(container: str, port: int) -> None:
    """Make the actual SQL owner recover a concurrent insert on another connection."""
    sql(
        container,
        """
        DELETE FROM "FeatureFlags" WHERE "name" = 'automaticLeaderboardCheckins';
        UPDATE "FeatureFlags" SET "enabled" = true, "killSwitch" = false;
    """,
    )
    command = docker_command(
        "exec",
        "-i",
        container,
        "psql",
        "-X",
        "-qAt",
        "-v",
        "ON_ERROR_STOP=1",
        "-U",
        "postgres",
        "-d",
        "fixture",
    )
    with (
        concurrent.futures.ThreadPoolExecutor(max_workers=1) as thread,
        subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        ) as blocker,
    ):
        try:
            assert blocker.stdin is not None and blocker.stdout is not None
            blocker.stdin.write("""
                BEGIN;
                INSERT INTO "FeatureFlags"
                    ("name", "enabled", "createdAt", "updatedAt")
                    VALUES ('automaticLeaderboardCheckins', true, NOW(), NOW());
                SELECT 'fixture-held';
            """)
            blocker.stdin.flush()
            assert select.select([blocker.stdout], [], [], 4)[0]
            assert blocker.stdout.readline().strip() == "fixture-held"
            response = thread.submit(flags, port)
            # wait for the actual Rust insert to encounter the uncommitted conflicting row
            deadline = time.monotonic() + 1.7
            while (
                sql(
                    container,
                    """
                SELECT count(*) FROM pg_stat_activity
                WHERE pid <> pg_backend_pid() AND wait_event_type = 'Lock'
                  AND query LIKE 'INSERT INTO "FeatureFlags"%';
            """,
                )
                != "1"
            ):
                assert time.monotonic() < deadline, "feature insert did not wait"
                time.sleep(0.015)
            blocker.stdin.write("COMMIT;\n")
            blocker.stdin.close()
            assert blocker.wait(timeout=3) == 0
            assert response.result(timeout=4) == {
                "automaticLeaderboardCheckinsEnabled": True,
                "leaderboardsEnabled": True,
            }
        finally:
            # a fixture failure releases the transaction before awaiting the HTTP worker
            if blocker.poll() is None:
                blocker.kill()
                blocker.wait(timeout=4)


def check(binary: Path) -> None:
    """Prove that only an opted-in server opens the inventoried SQL route."""
    with database() as (container, dsn):
        # confirm lifecycle custody without registering any source or running effects
        subprocess.run(
            [binary, "--verify-disposable-owner-lock"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            timeout=10,
            check=True,
        )
        print(
            "Disposable PostgreSQL scheduler: passive web, contention, quarantine, "
            "session loss, explicit takeover, and draining passed"
        )
        assert sql(container, 'SELECT count(*) FROM "FeatureFlags";') == "2"
        # remove only disposable seed rows to force the real find-or-create branch
        sql(container, 'DELETE FROM "FeatureFlags";')
        with application(binary, dsn, features=False) as port:
            assert request(port, "GET", "/api/features")[0] == 503
            assert sql(container, 'SELECT count(*) FROM "FeatureFlags";') == "0"
        with application(binary, dsn, features=True) as port:
            assert flags(port) == {
                "leaderboardsEnabled": False,
                "automaticLeaderboardCheckinsEnabled": False,
            }
            rows = sql(
                container,
                """
                SELECT "name", "enabled", "killSwitch", "serverPolicyGeneration",
                  "createdAt" = "updatedAt" FROM "FeatureFlags" ORDER BY "name";
            """,
            )
            assert (
                rows == "automaticLeaderboardCheckins|f|f|0|t\nleaderboards|f|f|0|t"
            ), rows
            sql(container, 'UPDATE "FeatureFlags" SET "enabled" = true;')
            assert flags(port) == {
                "leaderboardsEnabled": True,
                "automaticLeaderboardCheckinsEnabled": True,
            }
            sql(
                container,
                """
                UPDATE "FeatureFlags" SET "killSwitch" = true WHERE "name" = 'leaderboards';
            """,
            )
            assert flags(port) == {
                "leaderboardsEnabled": False,
                "automaticLeaderboardCheckinsEnabled": False,
            }
            get_status, get_body, _ = request(port, "GET", "/api/features")
            status, body, headers = request(port, "HEAD", "/api/features")
            assert get_status == 200 and status == 200 and not body
            assert int(headers["content-length"]) == len(get_body)
            assert request(port, "GET", "/api/features/me")[0] == 503
            check_conflict(container, port)
            sql(container, 'DROP TABLE "FeatureFlags";')
            status, body, _ = request(port, "GET", "/api/features")
            assert (
                status == 500 and json.loads(body)["body"]["error"] == "internal_error"
            )
            assert request(port, "GET", "/healthz")[0] == 200
    print(
        "Live disposable PostgreSQL: feature defaults, SQL update, parent kill switch, HEAD, concurrent insert, and failure handling passed"
    )
