"""Exercise the complete fenced environment-forecast canary on local fixtures."""

import datetime
import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
NOAA_HOST = "api.tidesandcurrents.noaa.gov"
WEATHER_HOST = "api.open-meteo.com"
NOAA_PATH = "/api/prod/datagetter"
WEATHER_PATH = "/v1/forecast"
MIGRATION = r"""
const { Sequelize } = require("sequelize");
const target = new URL(process.env.FERRY_FIXTURE_DSN);
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(target.href, { dialect: "postgres", logging: false });
(async () => {
  try {
    const query = database.getQueryInterface();
    for (const filename of [
      "20260623041500-create-weather-tables.js",
      "20260626000100-add-weather-wind-gusts.js",
      "20260626000200-create-tide-tables.js",
      "20260724000600-create-admin-operation-statuses.js",
    ]) {
      await require("./server/migrations/" + filename).up(query, Sequelize);
    }
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture live scheduler migrations failed\n");
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the four migrations owned by the two covered jobs and leases."""
    node = shutil.which("node")
    # The smoke cannot replace source migrations with approximate fixture tables.
    if node is None:
        raise RuntimeError("Node is required for live scheduler fixture migrations")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=18,
    )


def node_targets(folder: Path, observed: list[tuple[str, str]]) -> list[str]:
    """Generate the same targets through the installed TypeScript provider owners."""
    node = shutil.which("node")
    # The differential cannot substitute a reimplemented URL builder.
    if node is None:
        raise RuntimeError("Node is required for live scheduler differential URLs")
    inputs: list[dict[str, object]] = []
    # Preserve observed concurrent order while projecting only public request fields.
    for host, target in observed:
        query = urllib.parse.parse_qs(urllib.parse.urlsplit(target).query)
        if host == NOAA_HOST:
            inputs.append(
                {
                    "kind": "noaa",
                    "endDate": datetime.date.fromisoformat(
                        query["end_date"][0]
                    ).isoformat(),
                    "startDate": datetime.date.fromisoformat(
                        query["begin_date"][0]
                    ).isoformat(),
                    "stationId": query["station"][0],
                }
            )
        else:
            inputs.append(
                {
                    "kind": "weather",
                    "endDate": query["end_date"][0],
                    "latitude": float(query["latitude"][0]),
                    "longitude": float(query["longitude"][0]),
                    "startDate": query["start_date"][0],
                }
            )
    script = folder / "provider-targets.ts"
    script.write_text(
        """
const tide = require(process.cwd() + "/server/lib/tides/noaa");
const weather = require(process.cwd() + "/server/lib/weather/openMeteo");
const inputs = JSON.parse(process.env.FERRY_DIFFERENTIAL_INPUTS);
const targets = inputs.map((input) => {
  const url = new URL(input.kind === "noaa"
    ? tide.getNoaaTideUrl(input)
    : weather.getOpenMeteoForecastUrl(input));
  return url.pathname + url.search;
});
process.stdout.write(JSON.stringify(targets));
"""
    )
    result = subprocess.run(
        [node, PROJECT / "scripts/register-esbuild.js", script],
        cwd=PROJECT,
        env={
            "LC_ALL": "C",
            "FERRY_DIFFERENTIAL_INPUTS": json.dumps(inputs, separators=(",", ":")),
            "NOAA_TIDE_APPLICATION": "ferry_fyi/test",
        },
        capture_output=True,
        check=True,
        text=True,
        timeout=10,
    )
    assert not result.stderr
    return json.loads(result.stdout)


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire every concurrent provider connection before its CA is removed."""

    daemon_threads = True


def check(binary: Path) -> None:
    """Prove concurrent direct work, no admin lease mutation, and idle owner loss."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    observed: list[tuple[str, str]] = []
    tide_in_flight = threading.Event()
    weather_during_tide = threading.Event()

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve the two fixed provider authorities from one loopback TLS socket."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep provider query targets out of test logs."""

        def do_GET(self) -> None:
            """Validate the selected authority and return two source-shaped hours."""
            host = self.headers.get("Host")
            if host not in (NOAA_HOST, WEATHER_HOST):
                self.send_json(421, {"error": "authority"})
                return
            observed.append((host, self.path))
            parsed = urllib.parse.urlsplit(self.path)
            query = urllib.parse.parse_qs(parsed.query, strict_parsing=True)
            # Each provider owns a disjoint fixed path and query vocabulary.
            if host == NOAA_HOST and parsed.path == NOAA_PATH:
                tide_in_flight.set()
                # withholding every NOAA reply exposes any global job serialization
                assert weather_during_tide.wait(timeout=4)
                self.serve_noaa(query)
                return
            if host == WEATHER_HOST and parsed.path == WEATHER_PATH:
                # record a physical request while NOAA is still awaiting its response
                assert tide_in_flight.wait(timeout=4)
                weather_during_tide.set()
                self.serve_weather(query)
                return
            self.send_json(404, {"error": "target"})

        def serve_noaa(self, query: dict[str, list[str]]) -> None:
            """Return two NOAA hours for one of the five reviewed station groups."""
            required = {
                "begin_date",
                "end_date",
                "station",
                "product",
                "datum",
                "time_zone",
                "interval",
                "units",
                "format",
                "application",
            }
            assert set(query) == required
            assert query["station"][0] in {
                "9444900",
                "9445958",
                "9446484",
                "9447659",
                "9449880",
                "9447130",
            }
            assert query["product"] == ["predictions"]
            assert query["datum"] == ["MLLW"]
            assert query["time_zone"] == ["lst_ldt"]
            assert query["interval"] == ["h"]
            assert query["units"] == ["metric"]
            assert query["format"] == ["json"]
            assert query["application"] == ["ferry_fyi/test"]
            start = datetime.date.fromisoformat(query["begin_date"][0])
            end = datetime.date.fromisoformat(query["end_date"][0])
            assert end - start == datetime.timedelta(days=15)
            date = start.isoformat()
            self.send_json(
                200,
                {
                    "predictions": [
                        {"t": f"{date} 12:00", "v": "1.25"},
                        {"t": f"{date} 13:00", "v": "not-a-number"},
                    ]
                },
            )

        def serve_weather(self, query: dict[str, list[str]]) -> None:
            """Return two Open-Meteo hours for one reviewed bundled terminal."""
            required = {
                "latitude",
                "longitude",
                "start_date",
                "end_date",
                "hourly",
                "timezone",
                "temperature_unit",
                "wind_speed_unit",
                "precipitation_unit",
            }
            assert set(query) == required
            start = datetime.date.fromisoformat(query["start_date"][0])
            end = datetime.date.fromisoformat(query["end_date"][0])
            assert end - start == datetime.timedelta(days=15)
            assert query["timezone"] == ["America/Los_Angeles"]
            assert query["temperature_unit"] == ["celsius"]
            assert query["wind_speed_unit"] == ["kmh"]
            assert query["precipitation_unit"] == ["mm"]
            assert query["hourly"] == [
                "temperature_2m,cloud_cover,wind_speed_10m,wind_gusts_10m,precipitation"
            ]
            latitude = float(query["latitude"][0])
            longitude = float(query["longitude"][0])
            date = start.isoformat()
            self.send_json(
                200,
                {
                    "latitude": latitude,
                    "longitude": longitude,
                    "timezone": "America/Los_Angeles",
                    "hourly": {
                        "time": [f"{date}T12:00", f"{date}T13:00"],
                        "temperature_2m": [8.5, None],
                        "cloud_cover": [40, None],
                        "wind_speed_10m": [10, 11],
                        "wind_gusts_10m": [20, 21],
                        "precipitation": [0, 0.5],
                    },
                },
            )

        def send_json(self, status: int, payload: object) -> None:
            """Send one compact, completely framed response and close its socket."""
            body = json.dumps(payload, separators=(",", ":")).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

    with fixture["database"](prepare=migrate) as (container, dsn):
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-live-scheduler-"
        ) as temp:
            folder = Path(temp)
            runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
                folder, f"DNS:{NOAA_HOST},DNS:{WEATHER_HOST}"
            )
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(folder / "server.crt", folder / "server.key")
            context.set_alpn_protocols(["http/1.1"])
            with FixtureServer(("127.0.0.1", 0), Handler) as server:
                server.socket = context.wrap_socket(server.socket, server_side=True)
                worker = threading.Thread(target=server.serve_forever)
                worker.start()
                try:
                    result = subprocess.run(
                        [binary, "--verify-disposable-live-scheduler"],
                        env={
                            "LC_ALL": "C",
                            "FERRY_LOCAL_DATABASE_URL": dsn,
                            "FERRY_LOCAL_ENVIRONMENT_FIXTURE_ENDPOINT": (
                                f"127.0.0.1:{server.server_port}"
                            ),
                            "FERRY_LOCAL_ENVIRONMENT_FIXTURE_CA": str(
                                folder / "ca.crt"
                            ),
                        },
                        capture_output=True,
                        check=True,
                        timeout=25,
                    )
                    assert not result.stdout and not result.stderr
                finally:
                    server.shutdown()
                    worker.join(timeout=2)
                assert not worker.is_alive()
            assert node_targets(folder, observed) == [target for _, target in observed]

        noaa_requests = [target for host, target in observed if host == NOAA_HOST]
        weather_requests = [target for host, target in observed if host == WEATHER_HOST]
        assert tide_in_flight.is_set() and weather_during_tide.is_set()
        # Six station groups and every one of the nineteen bundled terminals run exactly once.
        assert len(noaa_requests) == 6
        assert len(weather_requests) == 19
        sql = fixture["sql"]
        operations = sql(
            container,
            """
            SELECT "operation" || '|' || "status" || '|' ||
                   COALESCE("result", 'null') || '|' ||
                   ("leaseToken" IS NULL)::text || '|' ||
                   ("leaseExpiresAt" IS NULL)::text
              FROM "AdminOperationStatuses"
             ORDER BY "operation";
            """,
        ).splitlines()
        # automatic hooks do not impersonate a force-refresh from the admin registry
        assert operations == []
        tide_rows = sql(container, 'SELECT count(*) FROM "TideForecasts";')
        weather_rows = sql(container, 'SELECT count(*) FROM "WeatherForecasts";')
        assert tide_rows == "38"
        assert weather_rows == "38"
    print(
        "Rust live scheduler: exact canary roster, physical owner, concurrent fenced NOAA/Open-Meteo "
        "effects, durable rows, and idle owner-loss drain passed"
    )
