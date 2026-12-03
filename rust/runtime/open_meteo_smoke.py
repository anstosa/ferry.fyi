"""Exercise Open-Meteo transport and projection against an isolated HTTPS fixture."""

import http.server
import json
import runpy
import ssl
import subprocess
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
HOST = "api.open-meteo.com"
PATH = "/v1/forecast"
QUERY_SUFFIX = (
    "&hourly=temperature_2m%2Ccloud_cover%2Cwind_speed_10m%2Cwind_gusts_10m%2Cprecipitation"
    "&timezone=America%2FLos_Angeles&temperature_unit=celsius"
    "&wind_speed_unit=kmh&precipitation_unit=mm"
)


def target(date: str, end_date: str | None = None) -> str:
    """Spell the URLSearchParams-equivalent target emitted by the typed builder."""
    return (
        f"{PATH}?latitude=47.6&longitude=-122.3&start_date={date}&end_date={end_date or date}"
        f"{QUERY_SUFFIX}"
    )


class FixtureServer(http.server.ThreadingHTTPServer):
    """Do not let deliberate timeout handlers delay bounded fixture cleanup."""

    daemon_threads = True


def check(binary: Path, *, dsn: str | None = None) -> None:
    """Verify target bytes, TLS identity, failure phases, body bound, and projection."""
    observed: list[tuple[str, str | None, str | None, str | None]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve one fixed response selected only by its canonical start date."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep provider targets out of fixture diagnostics."""

        def do_GET(self) -> None:
            """Exercise success, status, shape, header, body, and size terminals."""
            observed.append(
                (
                    self.path,
                    self.headers.get("Host"),
                    self.headers.get("Accept"),
                    self.headers.get("Accept-Encoding"),
                )
            )
            # status failure case
            if "start_date=2026-01-16" in self.path:
                self.send_json(503, {"reason": "fixture unavailable"})
                return
            # shape failure case
            if "start_date=2026-01-17" in self.path:
                payload = valid_payload()
                del payload["hourly"]["precipitation"]
                self.send_json(200, payload)
                return
            # header timeout case
            if "start_date=2026-01-18" in self.path:
                time.sleep(0.7)
                return
            # body timeout case
            if "start_date=2026-01-19" in self.path:
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", "2")
                self.send_header("Connection", "close")
                self.end_headers()
                time.sleep(0.7)
                return
            # declared size case
            if "start_date=2026-01-20" in self.path:
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(2 * 1024 * 1024))
                self.send_header("Connection", "close")
                self.end_headers()
                return
            self.send_json(200, valid_payload())

        def send_json(self, status: int, payload: object) -> None:
            """Send one completely framed JSON fixture response."""
            body = json.dumps(payload, separators=(",", ":")).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # timeout cases intentionally retire the Rust peer first
                return

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-open-meteo-"
    ) as temp:
        folder = Path(temp)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            folder, f"DNS:{HOST}"
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        context.set_alpn_protocols(["http/1.1"])
        with FixtureServer(("127.0.0.1", 0), Handler) as server:
            server.socket = context.wrap_socket(server.socket, server_side=True)
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                command = [binary, "--verify-disposable-open-meteo-transport"]
                environment = {
                    "LC_ALL": "C",
                    "FERRY_LOCAL_OPEN_METEO_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{server.server_port}"
                    ),
                    "FERRY_LOCAL_OPEN_METEO_FIXTURE_CA": str(folder / "ca.crt"),
                }
                # the job path additionally opens its vetted disposable database
                if dsn is not None:
                    command[1] = "--verify-disposable-open-meteo-job"
                    environment["FERRY_LOCAL_DATABASE_URL"] = dsn
                subprocess.run(
                    command,
                    env=environment,
                    check=True,
                    timeout=8,
                )
                # test the unrelated CA without opening a second database job attempt
                if dsn is None:
                    refused = subprocess.run(
                        command,
                        env={
                            **environment,
                            "FERRY_LOCAL_OPEN_METEO_FIXTURE_CA": str(
                                folder / "other.crt"
                            ),
                        },
                        capture_output=True,
                        check=False,
                        timeout=4,
                    )
                    assert refused.returncode != 0 and not refused.stdout
            finally:
                server.shutdown()
                worker.join(timeout=2)
            assert not worker.is_alive()

    # preserve physical call order
    expected = [
        (target(date), HOST, "application/json", "identity")
        for date in (
            "2026-01-15",
            "2026-01-16",
            "2026-01-17",
            "2026-01-18",
            "2026-01-19",
            "2026-01-20",
        )
    ]
    # the refresh asks for its entire range once and the immediate retry skips
    if dsn is not None:
        expected = [
            (target("2026-01-15", "2026-01-30"), HOST, "application/json", "identity")
        ]
    assert observed == expected
    print(
        "Open-Meteo HTTPS fixture: exact query, verified TLS, bounded body, "
        "status/shape/timeouts, and typed hourly projection passed"
    )


def check_job(binary: Path) -> None:
    """Require both provider hours and exact nullable projections in real PostgreSQL."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    weather = runpy.run_path(str(HERE / "weather_forecast_sql_smoke.py"))
    with fixture["database"](prepare=weather["migrate"]) as (container, dsn):
        check(binary, dsn=dsn)
        rows = fixture["sql"](
            container,
            """
            SELECT "terminalId" || '|' || "forecastFor"::text || '|' ||
                   "fetchedAt"::text || '|' || "provider" || '|' || "timezone" || '|' ||
                   "latitude"::text || '|' || "longitude"::text || '|' ||
                   COALESCE("temperatureC"::text, 'null') || '|' ||
                   COALESCE("cloudCoverPercent"::text, 'null') || '|' ||
                   "windSpeedKmh"::text || '|' || "windGustKmh"::text || '|' ||
                   "precipitationMm"::text
              FROM "WeatherForecasts" ORDER BY "forecastFor";
            """,
        ).splitlines()
        assert rows == [
            "7|1768507200|1768507200|open-meteo|America/Los_Angeles|47.6|-122.3|8.5|40|10|20|0",
            "7|1768510800|1768507200|open-meteo|America/Los_Angeles|47.6|-122.3|null|null|11|21|0.5",
        ]
    print(
        "Open-Meteo refresh: one terminal request, two durable hours, and TTL skip passed"
    )


def valid_payload() -> dict:
    """Return sparse arrays that exercise null and short-array projection."""
    return {
        "elevation": 50,
        "latitude": 47.6,
        "longitude": -122.3,
        "timezone": "America/Los_Angeles",
        "hourly": {
            "time": ["2026-01-15T12:00", "2026-01-15T13:00"],
            "temperature_2m": [8.5, None],
            "cloud_cover": [40],
            "wind_speed_10m": [10, 11],
            "wind_gusts_10m": [20, 21],
            "precipitation": [0, 0.5],
        },
    }
