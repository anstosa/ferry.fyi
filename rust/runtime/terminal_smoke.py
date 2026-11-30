"""Compare the physical terminal cache and dock scan with the installed Node owner."""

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
const dsn = process.env.FERRY_FIXTURE_DSN;
const target = new URL(dsn);
if (target.hostname !== "127.0.0.1" || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(dsn, { dialect: "postgres", logging: false });
(async () => {
  try {
    await require("./server/migrations/20261003000400-create-terminal-location-settings.js")
      .up(database.getQueryInterface(), Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => { process.exitCode = 1; });
"""
ORACLE = r"""
import { db, dbInit } from "~/lib/db";
import { hydrateWsfSeed } from "~/lib/wsf/seed";
import { getSitemap } from "~/getSitemap";
import { getPublicTerminals } from "~/services/public/terminals";
import { getPublicVesselSnapshot } from "~/services/public/vessels";
const run = async () => {
  try {
    await dbInit;
    hydrateWsfSeed();
    const terminals = await getPublicTerminals();
    const fleet = await getPublicVesselSnapshot();
    const sitemap = (await getSitemap()).toString("utf8");
    process.stdout.write("FERRY_TERMINAL_FIXTURE " + JSON.stringify({ terminals, fleet, sitemap }) + "\n");
  } finally {
    await db.close();
  }
};
run().catch(() => { process.exitCode = 1; });
"""


def prepare(dsn: str) -> None:
    """Apply the exact dock and public policy migrations only in the disposable database."""
    content = runpy.run_path(str(HERE / "content_smoke.py"))
    content["migrate_fixture"](dsn)
    subprocess.run(
        [node(), "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        timeout=10,
        check=True,
    )


def node() -> str:
    """Read the installed Node executable without consulting the application config."""
    found = shutil.which("node")
    if not found:
        raise RuntimeError("Node is required for the terminal parity fixture")
    return found


def source_terminals(dsn: str) -> dict:
    """Read the actual legacy cache and dock overlay without startup jobs."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-terminal-oracle-"
    ) as temp:
        script = Path(temp) / "terminal-fixture.ts"
        script.write_text(ORACLE)
        result = subprocess.run(
            [node(), PROJECT / "scripts/register-esbuild.js", script],
            cwd=PROJECT / "server",
            env={
                "LC_ALL": "C",
                "NODE_ENV": "test",
                "DATABASE_URL": dsn,
                "BASE_URL": "https://ferry.fyi",
            },
            capture_output=True,
            text=True,
            check=True,
            timeout=12,
        )
    [wire] = [
        line.removeprefix("FERRY_TERMINAL_FIXTURE ")
        for line in result.stdout.splitlines()
        if line.startswith("FERRY_TERMINAL_FIXTURE ")
    ]
    return json.loads(wire)


def difference(actual, expected, path="terminals"):
    """Point to the first structural mismatch without dumping terminal records."""
    if isinstance(expected, dict) and isinstance(actual, dict):
        if actual.keys() != expected.keys():
            return f"{path}: keys {sorted(actual.keys() ^ expected.keys())}"
        for key in expected:
            delta = difference(actual[key], expected[key], f"{path}.{key}")
            if delta:
                return delta
    elif isinstance(expected, list) and isinstance(actual, list):
        if len(actual) != len(expected):
            return f"{path}: count {len(actual)} instead of {len(expected)}"
        for index, (left, right) in enumerate(zip(actual, expected, strict=True)):
            delta = difference(left, right, f"{path}.{index}")
            if delta:
                return delta
    elif actual != expected:
        return f"{path}: projected value differs"
    return None


def check(binary: Path) -> None:
    """Compare all 19 terminals, nested mates, camera links and saved dock coordinates."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=prepare) as (container, dsn):
        fixture["sql"](
            container,
            """
            INSERT INTO "TerminalLocationSettings"
                ("terminalId", "dockLatitude", "dockLongitude", "createdAt", "updatedAt")
            VALUES ('1', 48.501, -122.672, NOW(), NOW());
            """,
        )
        source = source_terminals(dsn)
        expected = source["terminals"]
        assert len(expected) == 19
        with fixture["application"](
            binary,
            dsn,
            True,
            tls_options={
                "FERRY_LOCAL_ENABLE_WSF_SEED": "1",
                "FERRY_LOCAL_ENABLE_CONTENT": "1",
            },
        ) as port:
            status, payload, headers = fixture["request"](port, "GET", "/api/terminals")
            assert status == 200
            response = json.loads(payload)
            assert response["wsfStatus"]["coreReady"] is True
            delta = difference(response["body"], expected)
            assert delta is None, delta
            assert response["body"]["1"]["location"]["latitude"] == 48.501
            assert response["body"]["1"]["location"]["longitude"] == -122.672
            status, body, _ = fixture["request"](port, "GET", "/api/terminals/1")
            assert status == 200 and json.loads(body)["body"] == expected["1"]
            status, body, head = fixture["request"](port, "HEAD", "/api/terminals")
            assert status == 200 and not body
            assert head.get("content-length") == str(len(payload))
            assert head.get("etag") == headers.get("etag")
            status, _, _ = fixture["request"](
                port, "GET", "/api/terminals/no-such-terminal"
            )
            assert status == 404
            status, body, _ = fixture["request"](port, "GET", "/api/vessels")
            assert (
                status == 200 and json.loads(body)["body"] == source["fleet"]["vessels"]
            )
            status, body, _ = fixture["request"](port, "GET", "/api/vessels/snapshot")
            assert status == 200 and json.loads(body)["body"] == source["fleet"]
            status, _, _ = fixture["request"](
                port, "GET", "/api/vessels/no-such-vessel"
            )
            assert status == 404
            # passive web must answer both foreground refreshes without starting a provider
            for path, message in (
                ("/api/vessels/refresh", "Unable to refresh vessel data"),
                ("/api/terminals/bulletins/refresh", "Unable to refresh bulletins"),
            ):
                status, body, headers = fixture["request"](port, "POST", path)
                assert status == 502 and json.loads(body)["body"] == {
                    "error": message
                }, (path, status, body)
                assert headers.get("cache-control") == "no-store"
            status, body, _ = fixture["request"](
                port, "GET", "/api/terminals/bulletins/freshness"
            )
            assert status == 200 and json.loads(body)["body"] == {
                "sourceUpdatedAt": None
            }
            status, body, _ = fixture["request"](port, "GET", "/sitemap.xml")
            assert status == 200 and body.decode("utf8") == source["sitemap"]
            # a persisted feature change must be observed without rebuilding a snapshot
            fixture["sql"](
                container,
                """UPDATE "FeatureFlags" SET "enabled" = true, "killSwitch" = false
                   WHERE "name" = 'leaderboards';""",
            )
            status, body, _ = fixture["request"](port, "GET", "/sitemap.xml")
            assert (
                status == 200 and b"https://ferry.fyi/leaderboards/terminals/1" in body
            )
    print(
        "Terminal and sitemap parity: actual Node seed, 19 terminals, nested relations, docks, and fresh XML gates passed"
    )
