"""Exercise the active forecast worker against disposable PostgreSQL and Nager TLS."""

import runpy
import ssl
import subprocess
import tempfile
import time
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parent


def check(binary: Path) -> None:
    """Prove exact physical reads, holiday acquisition, compute and owner reconciliation."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    tls = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    paths: list[str] = []
    wsf_paths: list[str] = []
    service_date = datetime.now(ZoneInfo("America/Los_Angeles")).date() + timedelta(
        days=1
    )
    sailing = datetime(
        service_date.year,
        service_date.month,
        service_date.day,
        12,
        tzinfo=ZoneInfo("America/Los_Angeles"),
    )
    sailing_seconds = int(sailing.timestamp())

    class Providers(tls["Fixture"]):
        """Serve fixed holiday and WSF documents from their verified authorities."""

        def do_GET(self) -> None:
            """Record the exact requested year and return one bounded JSON document."""
            assert self.headers["Accept"] == "application/json"
            if self.headers["Host"] == "www.wsdot.wa.gov":
                wsf_paths.append(self.path)
                resource = self.path.partition("?")[0]
                if resource.endswith("schedule/rest/cacheflushdate"):
                    # keep the provider outstanding long enough to test actor responsiveness
                    time.sleep(0.25)
                    self.json(f"/Date({sailing_seconds * 1000}-0800)/")
                    return
                if resource.endswith("schedule/rest/validdaterange"):
                    self.json(
                        {
                            "DateFrom": f"/Date({(sailing_seconds - 86400) * 1000}-0800)/",
                            "DateThru": f"/Date({(sailing_seconds + 86400) * 1000}-0800)/",
                        }
                    )
                    return
                assert resource.endswith(
                    f"schedule/rest/schedule/{service_date.isoformat()}/1/10"
                )
                self.json(
                    {
                        "TerminalCombos": [
                            {
                                "Times": [
                                    {
                                        "DepartingTime": f"/Date({sailing_seconds * 1000}-0800)/",
                                        "ArrivingTime": None,
                                        "LoadingRule": 3,
                                        "VesselID": 999,
                                        "VesselName": "Fixture",
                                        "VesselPositionNum": None,
                                    }
                                ]
                            }
                        ]
                    }
                )
                return
            assert self.headers["Host"] == "date.nager.at"
            assert self.path.startswith("/api/v3/PublicHolidays/")
            assert self.path.endswith("/US")
            paths.append(self.path)
            self.json([])

    with (
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-active-forecast-"
        ) as scratch,
        fixture["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
    ):
        folder = Path(scratch)
        certificates(folder, "DNS:date.nager.at,DNS:www.wsdot.wa.gov")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        # retain two years of same-route weekly history for the real candidate estimator
        fixture["sql"](
            container,
            f"""
            INSERT INTO "Crossings"
                ("arrivalId", "departureId", "departureTime", "departureDelta",
                 "driveUpCapacity", "reservableCapacity", "totalCapacity",
                 "hasDriveUp", "hasReservations", "isCancelled", "vesselId",
                 "vesselName", "capacityReportUpdatedAt",
                 "capacityReportingStartedAt", "createdAt", "updatedAt")
            SELECT
                14, 5, extract(epoch from now())::integer + 86400
                    - occurrence * 604800, NULL,
                38 + occurrence % 7, 12 + occurrence % 5, 100,
                true, true, false, 'fixture-vessel', 'Fixture',
                extract(epoch from now())::integer - occurrence * 604800,
                extract(epoch from now())::integer - 63072000, now(), now()
            FROM generate_series(1, 104) AS occurrence;

            INSERT INTO "Crossings"
                ("arrivalId", "departureId", "departureTime", "departureDelta",
                 "driveUpCapacity", "reservableCapacity", "totalCapacity",
                 "hasDriveUp", "hasReservations", "isCancelled", "vesselId",
                 "vesselName", "capacityReportUpdatedAt",
                 "capacityReportingStartedAt", "createdAt", "updatedAt")
            SELECT
                10, 1, {sailing_seconds} - occurrence * 604800, NULL,
                35 + occurrence % 9, 10 + occurrence % 6, 100,
                true, true, false, 'fixture-vessel', 'Fixture',
                {sailing_seconds} - occurrence * 604800 - 1800,
                {sailing_seconds} - 63072000, now(), now()
            FROM generate_series(1, 104) AS occurrence;

            INSERT INTO "Crossings"
                ("arrivalId", "departureId", "departureTime", "departureDelta",
                 "driveUpCapacity", "reservableCapacity", "totalCapacity",
                 "hasDriveUp", "hasReservations", "isCancelled", "vesselId",
                 "vesselName", "capacityReportUpdatedAt",
                 "capacityReportingStartedAt", "createdAt", "updatedAt")
            VALUES
                (10, 1, {sailing_seconds}, NULL, 60, 40, 100, true, true,
                 false, 'fixture-vessel', 'Fixture', {sailing_seconds - 1801},
                 {sailing_seconds - 63072000}, now(), now());
            """,
        )
        with tls["server"](Providers, context) as port:
            subprocess.run(
                [binary, "--verify-disposable-active-forecast"],
                env={
                    "LC_ALL": "C",
                    "FERRY_LOCAL_DATABASE_URL": dsn,
                    "FERRY_LOCAL_NAGER_FIXTURE_ENDPOINT": f"127.0.0.1:{port}",
                    "FERRY_LOCAL_NAGER_FIXTURE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_WSF_FIXTURE_ENDPOINT": f"127.0.0.1:{port}",
                    "FERRY_LOCAL_WSF_FIXTURE_CA": str(folder / "ca.crt"),
                },
                check=True,
                timeout=20,
            )
        assert paths
        assert all(path.endswith("/US") for path in paths)
        assert wsf_paths == [
            "/ferries/api/schedule/rest/cacheflushdate",
            "/ferries/api/schedule/rest/validdaterange?apiaccesscode=fixture-key",
            (
                f"/ferries/api/schedule/rest/schedule/{service_date.isoformat()}/1/10"
                "?apiaccesscode=fixture-key"
            ),
        ]
    print(
        "Active forecast: fenced physical PostgreSQL reads, fixed Nager TLS years, "
        "historical compute, WSF cold fill and blended publication passed"
    )
