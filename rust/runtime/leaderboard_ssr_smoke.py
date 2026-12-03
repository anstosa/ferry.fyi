"""Compare rendered leaderboard documents with the actual Node public snapshot loader."""

import contextlib
import http.client
import json
import runpy
import ssl
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ORACLE = r"""
import { db, dbInit } from "~/lib/db";
import { hydrateWsfSeed } from "~/lib/wsf/seed";
import { getPublicContent } from "~/services/public/content";
import {
  getPublicLeaderboard, publicLeaderboardsEnabled,
} from "~/services/public/leaderboards";
import { getPublicTerminals } from "~/services/public/terminals";
import { getPublicVessels } from "~/services/public/vessels";
import { createPublicSsrSnapshotLoader } from "~/ssr/publicSnapshot";

const noRead = async (): Promise<never> => {
  throw new Error("unexpected leaderboard source");
};

async function compare() {
  try {
    await dbInit;
    hydrateWsfSeed();
    const load = createPublicSsrSnapshotLoader({
      services: {
        getAdCreative: noRead,
        getCameraFrames: noRead,
        getContent: getPublicContent,
        getFareCatalog: noRead,
        getLeaderboard: getPublicLeaderboard,
        getPublicLeaderboardsEnabled: publicLeaderboardsEnabled,
        getSchedule: noRead,
        getTerminals: getPublicTerminals,
        getVessels: getPublicVessels,
        getWsfStatus: noRead,
      },
    });
    const output = await load({
      absoluteUrl: "https://ferry.fyi" + process.env.FERRY_DOCUMENT_PATH,
      contentRevision: "disposable-leaderboards",
      fixedClock: new Date(process.env.FERRY_DOCUMENT_CLOCK as string),
      release: { publishedAt: null, version: "disposable-leaderboards" },
    });
    if (output.classification !== "snapshot") {
      process.stderr.write("leaderboard fixture classification: " + output.classification + "\n");
      throw new Error("actual leaderboard loader did not produce a snapshot");
    }
    process.stdout.write("FERRY_LEADERBOARD_FIXTURE " + JSON.stringify(output.snapshot) + "\n");
  } finally {
    await db.close();
  }
}

compare().catch((error: unknown) => {
  process.stderr.write(error instanceof Error ? error.message + "\n" : "fixture failed\n");
  process.exitCode = 1;
});
"""


def legacy_snapshot(node: Path, scratch: Path, dsn: str, path: str, now: str) -> dict:
    """Load the same route in Node at the observed candidate's snapshot clock."""
    script = scratch / "leaderboard-document-fixture.ts"
    script.write_text(ORACLE)
    process = subprocess.run(
        [node, ROOT / "scripts/register-esbuild.js", script],
        cwd=ROOT / "server",
        env={
            "LC_ALL": "C",
            "NODE_ENV": "test",
            "DATABASE_URL": dsn,
            "BASE_URL": "https://ferry.fyi",
            "FERRY_DOCUMENT_PATH": path,
            "FERRY_DOCUMENT_CLOCK": now,
        },
        capture_output=True,
        text=True,
        check=False,
        timeout=12,
    )
    assert process.returncode == 0, process.stderr
    prefix = "FERRY_LEADERBOARD_FIXTURE "
    [serialized] = [
        line.removeprefix(prefix)
        for line in process.stdout.splitlines()
        if line.startswith(prefix)
    ]
    return json.loads(serialized)


def check(
    binary: Path, node: Path, scratch: Path, env: dict, ca: Path, listener
) -> None:
    """Test directory and ranked detail with production renderer bytes, no providers."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    terminal = runpy.run_path(str(HERE / "terminal_smoke.py"))
    content = runpy.run_path(str(HERE / "content_smoke.py"))
    ranking = runpy.run_path(str(HERE / "public_leaderboard_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    snapshots = runpy.run_path(str(HERE / "home_ssr_smoke.py"))["SNAPSHOT"]
    with fixture["database"](
        image_tag="postgres:16-bookworm", prepare=schema["migrate"]
    ) as (container, dsn):
        content["seed"](fixture, container)
        ranking["seed"](container, fixture["sql"])
        fixture["sql"](
            container,
            """UPDATE "LeaderboardCheckins" SET "entityId" = '5'
               WHERE "kind" = 'terminal' AND "entityId" = 'fixture-terminal'""",
        )
        configuration = {
            **env,
            "FERRY_LOCAL_DATABASE_URL": dsn,
            "FERRY_LOCAL_ENABLE_CONTENT": "1",
            "FERRY_LOCAL_ENABLE_FEATURES": "1",
            "FERRY_LOCAL_ENABLE_WSF_SEED": "1",
            "FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD": "1",
            "FERRY_LOCAL_SSR_LEADERBOARDS": "1",
        }
        context = ssl.create_default_context(cafile=str(ca))
        with (
            (scratch / "private-descriptor").open("rb") as sentinel,
            listener(binary, configuration, sentinel.fileno()) as (port, _owner),
            contextlib.closing(
                http.client.HTTPSConnection(
                    "127.0.0.1", port, timeout=8, context=context
                )
            ) as connection,
        ):
            headers = {"Host": "ferry.fyi", "Accept": "text/html"}
            for path, route in (
                ("/leaderboards", "leaderboards"),
                ("/leaderboards/terminals/5", "leaderboards-terminal"),
            ):
                connection.request("GET", path, headers=headers)
                result = connection.getresponse()
                html = result.read()
                assert result.status == 200, (path, result.status)
                [embedded] = snapshots.findall(html)
                actual = json.loads(embedded)
                assert actual["routeId"] == route
                assert b"auth0|" not in html and b"private body" not in html
                reference = legacy_snapshot(
                    node, scratch, dsn, path, actual["renderedAt"]
                )
                difference = terminal["difference"](actual, reference, path=route)
                assert not difference, difference
            assert b"Alpha Rider" in html and b"Anonymous" in html
            connection.request("HEAD", "/leaderboards/terminals/5", headers=headers)
            result = connection.getresponse()
            assert result.status == 200 and result.read() == b""
            assert result.getheader("Content-Length") == str(len(html))
            # require the ranked page to survive actual hydration and the deferred browser app
            subprocess.run(
                [
                    node,
                    HERE / "renderer_browser_smoke.mjs",
                    str(port),
                    ca,
                    "--leaderboard",
                ],
                env={"HOME": str(Path.home()), "LC_ALL": "C"},
                timeout=25,
                check=True,
            )
    print("Leaderboard SSR: actual Node directory and ranked detail snapshots matched")
