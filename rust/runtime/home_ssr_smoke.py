"""Compare actual terminal, notice, and feature values in Rust-rendered Home HTML."""

import contextlib
import http.client
import json
import os
import re
import runpy
import ssl
import subprocess
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SNAPSHOT = re.compile(
    rb'<script(?=[^>]*\bid="ferry-fyi-public-ssr-snapshot")[^>]*>(.*?)</script>',
    re.DOTALL,
)
ORACLE = """
import { FARE_POLICY_REVIEWED_AT } from "shared/lib/fareCollectionPolicy";
import { db, dbInit } from "~/lib/db";
import { getWsfStatus, setWsfCoreReady } from "~/lib/wsf/api";
import { hydrateWsfSeed } from "~/lib/wsf/seed";
import { getServableAdCreative } from "~/services/public/adTracking";
import { getPublicContent } from "~/services/public/content";
import { createPublicFareQueryService } from "~/services/public/fares";
import { publicLeaderboardsEnabled } from "~/services/public/leaderboards";
import { getPublicSsrSchedule } from "~/services/public/schedules";
import { getPublicTerminals } from "~/services/public/terminals";
import { createPublicSsrSnapshotLoader } from "~/ssr/publicSnapshot";

const unrelated = async (): Promise<never> => {
  throw new Error("unexpected local home source");
};

const run = async () => {
  try {
    await dbInit;
    hydrateWsfSeed();
    setWsfCoreReady(true);
    const fixedClock = new Date(process.env.FERRY_HOME_CLOCK as string);
    const fareQueries = createPublicFareQueryService({
      adapter: {
        // fail closed before any external provider access in this disposable oracle
        getCatalog: async (request) => ({
          calculatorUrl: "https://wsdot.wa.gov/ferries/fares/",
          kind: "unavailable",
          reason: "upstream-unavailable",
          request,
        }),
        // preserve cache fallback without permitting a live quote
        getQuote: async (request) => ({
          calculatorUrl: "https://wsdot.wa.gov/ferries/fares/",
          kind: "unavailable",
          reason: "upstream-unavailable",
          request,
        }),
      },
      // read the same audit-relative fixture clock as the Rust fare owner
      now: () => new Date(FARE_POLICY_REVIEWED_AT),
    });
    const load = createPublicSsrSnapshotLoader({
      services: {
        getAdCreative: getServableAdCreative,
        // compare the same coalesced live frame sample without another physical HEAD
        getCameraFrames: async (ids) => {
          const value = process.env.FERRY_HOME_CAMERA_FRAMES;
          if (!value) return unrelated();
          const frames = JSON.parse(value);
          if (ids.some((id) => !Object.hasOwn(frames.frames, id))) return unrelated();
          return frames;
        },
        getContent: getPublicContent,
        getFareCatalog: async (input) => {
          const outcome = await fareQueries.getCatalog(input);
          const defaultRates = await fareQueries.getDefaultRates(outcome, input);
          return defaultRates && outcome.kind !== "unavailable"
            ? { ...outcome, defaultRates }
            : outcome;
        },
        getLeaderboard: unrelated,
        getPublicLeaderboardsEnabled: publicLeaderboardsEnabled,
        getSchedule: getPublicSsrSchedule,
        getTerminals: getPublicTerminals,
        getVessels: unrelated,
        getWsfStatus,
      },
    });
    const output = await load({
      absoluteUrl: "https://" + process.env.FERRY_HOME_HOST + process.env.FERRY_HOME_PATH,
      contentRevision: "disposable-home",
      fixedClock,
      release: { publishedAt: null, version: "disposable-home" },
    });
    if (output.classification !== "snapshot") {
      throw new Error("actual Home loader did not produce a snapshot");
    }
    process.stdout.write("FERRY_HOME_FIXTURE " + JSON.stringify(output.snapshot) + "\\n");
  } finally {
    await db.close();
  }
};

run().catch((error) => {
  console.error(error instanceof Error ? error.stack : error);
  process.exitCode = 1;
});
"""


def node_snapshot(
    node: Path,
    scratch: Path,
    dsn: str,
    now: str,
    path: str = "/",
    host: str = "ferry.fyi",
    frames: dict | None = None,
) -> dict:
    """Read from the actual Node Home loader at the Rust snapshot's clock."""
    script = scratch / "home-fixture.ts"
    script.write_text(ORACLE)
    process = subprocess.run(
        [node, ROOT / "scripts/register-esbuild.js", script],
        cwd=ROOT / "server",
        env={
            "LC_ALL": "C",
            "NODE_ENV": "test",
            "DATABASE_URL": dsn,
            "BASE_URL": "https://ferry.fyi",
            "AD_MEASUREMENT_ENABLED": "false",
            "FERRY_HOME_CLOCK": now,
            "FERRY_HOME_PATH": path,
            "FERRY_HOME_HOST": host,
            "FERRY_HOME_CAMERA_FRAMES": json.dumps(frames) if frames else "",
        },
        capture_output=True,
        text=True,
        check=False,
        timeout=12,
    )
    # preserve fixture diagnostics without exposing them through production responses
    if process.returncode != 0:
        raise AssertionError((path, process.stdout[-2000:], process.stderr[-4000:]))
    prefix = "FERRY_HOME_FIXTURE "
    [wire] = [
        line.removeprefix(prefix)
        for line in process.stdout.splitlines()
        if line.startswith(prefix)
    ]
    return json.loads(wire)


def check(
    binary: Path, node: Path, scratch: Path, env: dict, ca: Path, listener
) -> None:
    """Match the real hydrated public Home snapshot and physical cache response."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    terminal = runpy.run_path(str(HERE / "terminal_smoke.py"))
    content = runpy.run_path(str(HERE / "content_smoke.py"))
    fare = runpy.run_path(str(HERE / "fare_http_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    fare_provider = scratch / "fare-provider"
    fare_provider.mkdir()
    camera_fixture = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    camera_provider = scratch / "camera-provider"
    camera_provider.mkdir()
    certificates(camera_provider, "DNS:images.wsdot.wa.gov,DNS:www.seattle.gov")
    camera_tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    camera_tls.load_cert_chain(
        camera_provider / "server.crt", camera_provider / "server.key"
    )
    observed = []
    suffix = "Tue, 21 Jul 2026 15:59:30 GMT"

    class Frames(camera_fixture["Fixture"]):
        """Return deterministic source status without serving real camera frames."""

        def do_HEAD(self) -> None:
            """Retain each requested source identity for the cache assertion."""
            observed.append((self.headers["Host"], self.path))
            self.send_response(200)
            self.send_header("Last-Modified", suffix)
            self.send_header("ETag", '"fixture-ssr-frame"')
            self.send_header("Content-Length", "123")
            self.send_header("Connection", "close")
            self.end_headers()

    with (
        fixture["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        fare["provider"](
            fare_provider, directed_pairs=fare["canonical_directed_pairs"]()
        ) as (fare_port, _fare_seen),
        camera_fixture["server"](Frames, camera_tls) as camera_port,
    ):
        content["seed"](fixture, container)
        configuration = {
            **env,
            "FERRY_LOCAL_DATABASE_URL": dsn,
            "FERRY_LOCAL_ENABLE_CONTENT": "1",
            "FERRY_LOCAL_CAMERA_FRAME_FIXTURE": "1",
            "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT": f"127.0.0.1:{camera_port}",
            "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA": str(camera_provider / "ca.crt"),
            "FERRY_LOCAL_ENABLE_FEATURES": "1",
            "FERRY_LOCAL_ENABLE_FARES_FIXTURE": "1",
            "FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD": "1",
            "FERRY_LOCAL_ENABLE_WSF_SEED": "1",
            "FERRY_LOCAL_SSR_HOME_NO_ADS": "1",
            "FERRY_LOCAL_SSR_LEADERBOARDS": "1",
            "FERRY_LOCAL_WSF_FARE_FIXTURE_CA": str(fare_provider / "ca.crt"),
            "FERRY_LOCAL_WSF_FARE_FIXTURE_ENDPOINT": f"127.0.0.1:{fare_port}",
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
            # warm content from the terminal actor before any main-runtime Home read
            # the later synchronous notice families must reuse sessions whose drivers stay runnable
            for path in (
                "/clinton",
                "/clinton/terminal",
                "/clinton/alerts",
                "/clinton/map",
                "/clinton/subscribe",
            ):
                connection.request("GET", path, headers=headers)
                result = connection.getresponse()
                body = result.read()
                assert result.status == 200 and SNAPSHOT.search(body), (
                    "schedule-first content ownership",
                    path,
                    result.status,
                )
            print("Schedule-first content ownership: all notice families rendered")
            connection.request("GET", "/", headers=headers)
            result = connection.getresponse()
            html = result.read()
            assert result.status == 200
            [embedded] = SNAPSHOT.findall(html)
            actual = json.loads(embedded)
            assert actual["routeId"] == "home"
            # compare full structural values and source metadata at the same clock
            connection.close()
            reference = node_snapshot(node, scratch, dsn, actual["renderedAt"])
            difference = terminal["difference"](actual, reference, path="home")
            assert not difference, difference
            assert actual["sources"]["features"]["value"]["leaderboardsEnabled"]
            assert b"fixture maintenance" in html and b"private body" not in html
            etag = result.getheader("ETag")
            assert etag and result.getheader("Cache-Control") == "no-store"

            connection.request("HEAD", "/", headers=headers)
            result = connection.getresponse()
            assert result.status == 200 and result.read() == b""
            assert result.getheader("ETag") == etag
            assert result.getheader("Content-Length") == str(len(html))

            connection.request("GET", "/", headers={**headers, "If-None-Match": etag})
            result = connection.getresponse()
            assert result.status == 304 and result.read() == b""

            # render each installed directional owner before comparing its full source projection
            for path, route in (
                ("/clinton/terminal", "terminal-details"),
                ("/clinton/alerts", "terminal-alerts"),
                ("/seattle/bainbridge/subscribe", "mate-subscribe"),
                ("/clinton/map", "terminal-map"),
                ("/clinton", "terminal-schedule"),
                ("/seattle/bainbridge", "mate-schedule"),
                ("/defiance/fare?date=2026-07-21", "terminal-fares"),
                ("/today", "today"),
            ):
                connection.request("GET", path, headers=headers)
                result = connection.getresponse()
                html = result.read()
                assert result.status == 200, (path, result.status, html[:512])
                [embedded] = SNAPSHOT.findall(html)
                actual = json.loads(embedded)
                assert actual["routeId"] == route, (path, actual["routeId"])
                # oracle subprocess time does not count against one socket's service life
                connection.close()
                reference = node_snapshot(
                    node, scratch, dsn, actual["renderedAt"], path
                )
                difference = terminal["difference"](actual, reference, path=path)
                assert not difference, difference

            # the rendered camera page and API share the HEAD tracker, not image downloads
            path = "/clinton/cameras"
            connection.request("GET", path, headers=headers)
            result = connection.getresponse()
            html = result.read()
            assert result.status == 200, (path, result.status, html[:512])
            [embedded] = SNAPSHOT.findall(html)
            actual = json.loads(embedded)
            assert actual["routeId"] == "terminal-cameras", actual["routeId"]
            projected = actual["sources"]["cameraFrames"]["value"]
            assert "9172" in projected["frames"], projected
            identities = ",".join(projected["frames"])
            connection.request(
                "GET", f"/api/cameras/frames?ids={identities}", headers=headers
            )
            result = connection.getresponse()
            assert result.status == 200
            source = json.loads(result.read())["body"]
            assert len(observed) == len(source["frames"])
            assert sorted(observed) == sorted(
                (urlsplit(frame["imageUrl"]).netloc, urlsplit(frame["imageUrl"]).path)
                for frame in source["frames"].values()
            )
            assert all(
                frame["frameUpdatedAt"] == 1784649570
                for frame in source["frames"].values()
            )
            # close the fixture socket before running the independent node oracle
            connection.close()
            reference = node_snapshot(
                node, scratch, dsn, actual["renderedAt"], path, frames=source
            )
            assert not terminal["difference"](actual, reference, path=path)

            # a single-mate explicit path redirects rather than filling a duplicate document
            connection.request("GET", "/clinton/mukilteo/subscribe", headers=headers)
            result = connection.getresponse()
            assert result.status == 301
            assert result.getheader("Location") == "/clinton/subscribe"
            result.read()

            # status host shares the same source result without sharing a cache or canonical URL
            status_host = "howmanyboats.today"
            status_headers = {**headers, "Host": status_host}
            connection.request("GET", "/", headers=status_headers)
            result = connection.getresponse()
            status_document = result.read()
            assert result.status == 200, (result.status, status_document[:512])
            [embedded] = SNAPSHOT.findall(status_document)
            actual = json.loads(embedded)
            assert actual["routeId"] == "today"
            # open a fresh socket after the status host's independent oracle
            connection.close()
            reference = node_snapshot(
                node, scratch, dsn, actual["renderedAt"], "/", status_host
            )
            assert not terminal["difference"](actual, reference, path="status")
            connection.request("GET", "/about", headers=status_headers)
            result = connection.getresponse()
            assert result.status == 301
            assert result.getheader("Location") == "https://ferry.fyi/about"
            result.read()

            # hydrate this actual Home document with the release's browser bundle
            subprocess.run(
                [node, HERE / "renderer_browser_smoke.mjs", str(port), ca, "--home"],
                env={"HOME": os.fspath(Path.home()), "LC_ALL": "C"},
                timeout=25,
                check=True,
            )
            # validate every canonical against this same isolated source and release
            # the fare and camera owners above are confined to loopback fixtures
            template = (
                Path(env["FERRY_LOCAL_RENDERER_RELEASE_ROOT"]) / "client/index.html"
            ).read_text()
            [release] = re.findall(
                r'<meta\s+name="ferry-fyi-release"\s+content="([^"]+)"', template
            )
            subprocess.run(
                [
                    node,
                    ROOT / "scripts/register-esbuild.js",
                    ROOT / "scripts/check-local-seo-corpus.cjs",
                    "--base-url",
                    f"https://127.0.0.1:{port}",
                    "--host",
                    "ferry.fyi",
                    "--release",
                    release,
                    "--expect-leaderboards",
                    "enabled",
                ],
                cwd=ROOT,
                env={
                    "HOME": os.fspath(Path.home()),
                    "LC_ALL": "C",
                    "NODE_ENV": "test",
                    "NODE_EXTRA_CA_CERTS": str(ca),
                },
                timeout=180,
                check=True,
            )
    print(
        "Home SSR parity: real Node snapshot matched Rust HTML with actual public SQL sources"
    )
