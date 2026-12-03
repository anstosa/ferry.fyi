"""Compare actual historical schedule responses with the installed Node business owner."""

import json
import runpy
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
TARGET = "/api/schedule/7/9/2025-01-02"
FROM, TO = 1_735_815_600, 1_735_902_000
ORACLE = """
import { db, dbInit } from "~/lib/db";
import { setWsfCoreReady } from "~/lib/wsf/api";
import { hydrateWsfSeed } from "~/lib/wsf/seed";
import { getPublicSchedule } from "~/services/public/schedules";
const run = async () => {
  try {
    await dbInit;
    hydrateWsfSeed();
    // publish the same core-ready boundary as initializeWsf without starting refreshes
    setWsfCoreReady(true);
    const schedule = await getPublicSchedule({ departingId: "7", arrivingId: "9", date: "2025-01-02" });
    const missing = await getPublicSchedule({ departingId: "7", arrivingId: "9", date: "2025-01-04" });
    process.stdout.write("FERRY_HISTORY_FIXTURE " + JSON.stringify({ schedule, missing }) + "\\n");
  } finally {
    await db.close();
  }
};
run().catch(() => { process.exitCode = 1; });
"""


def node_source(dsn: str) -> dict:
    """Read the actual completed-date branches without starting a server or scheduler."""
    executable = shutil.which("node")
    if executable is None:
        raise RuntimeError("Node is required for historical schedule parity")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-history-oracle-"
    ) as tmp:
        script = Path(tmp) / "historical-fixture.ts"
        script.write_text(ORACLE)
        output = subprocess.run(
            [executable, ROOT / "scripts/register-esbuild.js", script],
            cwd=ROOT / "server",
            env={
                "LC_ALL": "C",
                "TZ": "UTC",
                "NODE_ENV": "test",
                "BASE_URL": "https://ferry.fyi",
                "DATABASE_URL": dsn,
            },
            timeout=12,
            capture_output=True,
            text=True,
            check=True,
        )
    prefix = "FERRY_HISTORY_FIXTURE "
    [line] = [
        line.removeprefix(prefix)
        for line in output.stdout.splitlines()
        if line.startswith(prefix)
    ]
    return json.loads(line)


def check(binary: Path) -> None:
    """Prove the canonical schedule envelope, crossing projection, and read-only boundaries."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    terminal_fixture = runpy.run_path(str(HERE / "terminal_smoke.py"))
    schedule_fixture = runpy.run_path(str(HERE / "historical_schedule_smoke.py"))

    def prepare(dsn: str) -> None:
        """Apply only the reviewed fixtures needed for the seeded and historical owners."""
        terminal_fixture["prepare"](dsn)
        schedule_fixture["migrate_fixture"](dsn)

    with fixture["database"](prepare=prepare) as (container, dsn):
        # two directional rows are in-range; the following three must not enter the response
        fixture["sql"](
            container,
            f"""
            INSERT INTO "Crossings"
                ("arrivalId", "departureId", "departureTime", "departureDelta",
                 "driveUpCapacity", "reservableCapacity", "totalCapacity",
                 "hasDriveUp", "hasReservations", "isCancelled", "vesselId",
                 "vesselName", "capacityReportUpdatedAt", "createdAt", "updatedAt")
            VALUES
                (9, 7, {FROM + 60}, 42, 12, 18, 150, true, true, true, 'unknown', NULL, NULL, now(), now()),
                (9, 7, {FROM}, NULL, 7, 10, 80, true, false, false, NULL, 'Old vessel', {FROM - 10}, now(), now()),
                (9, 7, {FROM - 1}, 0, 1, 1, 2, true, true, false, NULL, NULL, NULL, now(), now()),
                (9, 7, {TO}, 0, 1, 1, 2, true, true, false, NULL, NULL, NULL, now(), now()),
                (7, 9, {FROM + 1}, 0, 1, 1, 2, true, true, false, NULL, NULL, NULL, now(), now());
            """,
        )
        source = node_source(dsn)
        assert source["schedule"]["status"] == "available"
        assert source["missing"]["status"] == "not-found"
        assert len(source["schedule"]["schedule"]["slots"]) == 2
        options = {
            "FERRY_LOCAL_ENABLE_WSF_SEED": "1",
            "FERRY_LOCAL_ENABLE_HISTORICAL_SCHEDULE": "1",
        }
        request = fixture["request"]
        with fixture["application"](binary, dsn, False, tls_options=options) as port:
            before = time.time()
            status, body, headers = request(port, "GET", TARGET)
            after = time.time()
            assert status == 200
            response = json.loads(body)
            difference = terminal_fixture["difference"](
                response["body"]["schedule"],
                source["schedule"]["schedule"],
                path="schedule",
            )
            assert not difference, difference
            assert response["wsfStatus"]["coreReady"]
            assert before - 0.001 <= response["body"]["timestamp"] <= after
            headers = {name.lower(): value for name, value in headers.items()}
            assert headers["etag"] and headers["content-type"].startswith(
                "application/json"
            )

            status, body, headers = request(port, "HEAD", TARGET)
            headers = {name.lower(): value for name, value in headers.items()}
            assert status == 200 and body == b"" and int(headers["content-length"]) > 0
            status, body, _ = request(port, "GET", "/api/schedule/7/9/2025-01-04")
            assert status == 404 and json.loads(body)["body"] == {
                "error": "resource_not_found"
            }
            # the separate live date is not authorized to start a provider from this binary
            assert request(port, "GET", "/api/schedule/7/9/2035-01-01")[0] == 503
            # cache-only POST must not return the persisted rows or trigger a refresh
            for cache_path in (TARGET, "/api/schedule/7/9"):
                status, body, _ = request(port, "POST", cache_path)
                assert status == 404 and json.loads(body)["body"] == {
                    "error": "resource_not_found"
                }
        assert fixture["sql"](container, 'SELECT count(*) FROM "Crossings";') == "5"
    print(
        "Historical schedule parity: actual Node payload, completed-date bounds, misses and HEAD passed"
    )
