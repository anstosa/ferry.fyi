"""Exercise NOAA CO-OPS projection against an isolated verified HTTPS fixture."""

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
HOST = "api.tidesandcurrents.noaa.gov"
PATH = "/api/prod/datagetter"
PRIVATE_CANARY = "private-canary-provider-detail"


def target(date: str, end_date: str | None = None) -> str:
    """Spell the exact ordered URLSearchParams target emitted by the typed builder."""
    compact = date.replace("-", "")
    end = (end_date or date).replace("-", "")
    return (
        f"{PATH}?begin_date={compact}&end_date={end}&station=9447130"
        "&product=predictions&datum=MLLW&time_zone=lst_ldt&interval=h"
        "&units=metric&format=json&application=ferry+fyi%2Ftest"
    )


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire deliberate timeout handlers without delaying fixture cleanup."""

    daemon_threads = True


def check(binary: Path, *, dsn: str | None = None) -> None:
    """Verify query bytes, TLS identity, failures, sanitization, and projection."""
    observed: list[tuple[str, str | None, str | None, str | None]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve fixed responses selected only by canonical NOAA begin date."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep provider targets out of fixture diagnostics."""

        def do_GET(self) -> None:
            """Exercise accepted, HTTP, provider, sparse, invalid, and timeout paths."""
            observed.append(
                (
                    self.path,
                    self.headers.get("Host"),
                    self.headers.get("Accept"),
                    self.headers.get("Accept-Encoding"),
                )
            )
            # status failure case
            if "begin_date=20260116" in self.path:
                self.send_json(503, {"error": {"message": "not decoded"}})
                return
            # provider failure case
            if "begin_date=20260117" in self.path:
                self.send_json(200, {"error": {"message": PRIVATE_CANARY}})
                return
            # missing predictions case
            if "begin_date=20260118" in self.path:
                self.send_json(200, {})
                return
            # invalid local-time case
            if "begin_date=20260119" in self.path:
                self.send_json(200, {"predictions": [{"t": "invalid", "v": "1"}]})
                return
            # header timeout case
            if "begin_date=20260120" in self.path:
                time.sleep(0.7)
                return
            self.send_json(
                200,
                {
                    "predictions": [
                        {"t": "2026-01-15 12:00", "v": "1.25"},
                        {"t": "2026-01-15 13:00", "v": "not-a-number"},
                    ]
                },
            )

        def send_json(self, status: int, payload: object) -> None:
            """Send one completely framed compact JSON response."""
            body = json.dumps(payload, separators=(",", ":")).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # the timeout case intentionally retires the Rust peer first
                return

    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-noaa-tide-") as temp:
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
                command = [binary, "--verify-disposable-noaa-tide-transport"]
                environment = {
                    "LC_ALL": "C",
                    "FERRY_LOCAL_NOAA_TIDE_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{server.server_port}"
                    ),
                    "FERRY_LOCAL_NOAA_TIDE_FIXTURE_CA": str(folder / "ca.crt"),
                }
                # run the job path only with the matching migrated PostgreSQL fixture
                if dsn is not None:
                    command[1] = "--verify-disposable-noaa-tide-job"
                    environment["FERRY_LOCAL_DATABASE_URL"] = dsn
                accepted = subprocess.run(
                    command,
                    env=environment,
                    capture_output=True,
                    check=True,
                    timeout=7,
                )
                assert (
                    not accepted.stdout
                    and PRIVATE_CANARY.encode() not in accepted.stderr
                )
                # an unrelated CA must fail before the handler observes a target
                if dsn is None:
                    before_refused = len(observed)
                    refused = subprocess.run(
                        command,
                        env={
                            **environment,
                            "FERRY_LOCAL_NOAA_TIDE_FIXTURE_CA": str(
                                folder / "other.crt"
                            ),
                        },
                        capture_output=True,
                        check=False,
                        timeout=4,
                    )
                    assert refused.returncode != 0 and not refused.stdout
                    assert PRIVATE_CANARY.encode() not in refused.stderr
                    assert len(observed) == before_refused
            finally:
                server.shutdown()
                worker.join(timeout=2)
            assert not worker.is_alive()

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
    # the grouped one-shot emits exactly one 16-day request and no TTL retry
    if dsn is not None:
        expected = [
            (target("2026-01-15", "2026-01-30"), HOST, "application/json", "identity")
        ]
    assert observed == expected
    print(
        "NOAA tide HTTPS fixture: exact query, verified TLS, sanitized failures, "
        "and typed Pacific projection passed"
    )


def check_job(binary: Path) -> None:
    """Compare one real station fetch with the exact rows of both mapped terminals."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    tide = runpy.run_path(str(HERE / "tide_forecast_sql_smoke.py"))
    with fixture["database"](prepare=tide["migrate"]) as (container, dsn):
        check(binary, dsn=dsn)
        rows = fixture["sql"](
            container,
            """
            SELECT "terminalId" || '|' || "forecastFor"::text || '|' ||
                   "stationId" || '|' || COALESCE("waterLevelM"::text, 'null') || '|' ||
                   "fetchedAt"::text || '|' || "datum" || '|' || "provider"
              FROM "TideForecasts"
             ORDER BY "terminalId", "forecastFor";
            """,
        ).splitlines()
        assert rows == [
            f"{terminal}|{hour}|9447130|{level}|1768507200|MLLW|noaa-coops"
            for terminal in ("7", "9")
            for hour, level in ((1768507200, "1.25"), (1768510800, "null"))
        ]
    print(
        "NOAA tide refresh: one station request, four durable rows, and TTL skip passed"
    )
