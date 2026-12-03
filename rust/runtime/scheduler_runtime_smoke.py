"""Exercise physical scheduler ownership through one admitted NOAA tide effect."""

import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
HOST = "api.tidesandcurrents.noaa.gov"
TARGET = (
    "/api/prod/datagetter?begin_date=20260115&end_date=20260130&station=9447130"
    "&product=predictions&datum=MLLW&time_zone=lst_ldt&interval=h"
    "&units=metric&format=json&application=ferry+fyi%2Ftest"
)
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
    for (const filename of [
      "20260626000200-create-tide-tables.js",
      "20260724000600-create-admin-operation-statuses.js",
    ]) {
      await require("./server/migrations/" + filename)
        .up(database.getQueryInterface(), Sequelize);
    }
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture scheduler migrations failed\n");
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the two owning migrations used by the composed dispatch."""
    node = shutil.which("node")
    # The smoke cannot substitute handwritten tables for source migrations.
    if node is None:
        raise RuntimeError("Node is required for scheduler fixture migrations")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=15,
    )


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire all HTTPS handlers before the temporary certificates are removed."""

    daemon_threads = True


def check(binary: Path) -> None:
    """Prove one effect plus duplicate, owner-loss, and stale-token suppression."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    observed: list[tuple[str, str | None, str | None, str | None]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve only the canonical scheduler-dispatched NOAA request."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep fixture provider targets out of command diagnostics."""

        def do_GET(self) -> None:
            """Record one request and return two typed hourly predictions."""
            observed.append(
                (
                    self.path,
                    self.headers.get("Host"),
                    self.headers.get("Accept"),
                    self.headers.get("Accept-Encoding"),
                )
            )
            body = json.dumps(
                {
                    "predictions": [
                        {"t": "2026-01-15 12:00", "v": "1.25"},
                        {"t": "2026-01-15 13:00", "v": "not-a-number"},
                    ]
                },
                separators=(",", ":"),
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

    with fixture["database"](prepare=migrate) as (container, dsn):
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-scheduler-runtime-"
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
                    result = subprocess.run(
                        [binary, "--verify-disposable-scheduler-runtime"],
                        env={
                            "LC_ALL": "C",
                            "FERRY_LOCAL_DATABASE_URL": dsn,
                            "FERRY_LOCAL_NOAA_TIDE_FIXTURE_ENDPOINT": (
                                f"127.0.0.1:{server.server_port}"
                            ),
                            "FERRY_LOCAL_NOAA_TIDE_FIXTURE_CA": str(folder / "ca.crt"),
                        },
                        capture_output=True,
                        check=True,
                        timeout=12,
                    )
                    assert not result.stdout and not result.stderr
                finally:
                    server.shutdown()
                    worker.join(timeout=2)
                assert not worker.is_alive()

        assert observed == [(TARGET, HOST, "application/json", "identity")]
        sql = fixture["sql"]
        operation = sql(
            container,
            """
            SELECT "operation" || '|' || "status" || '|' ||
                   COALESCE("result", 'null') || '|' ||
                   ("leaseToken" IS NULL)::text || '|' ||
                   ("leaseExpiresAt" IS NULL)::text
              FROM "AdminOperationStatuses";
            """,
        )
        assert operation == "tide-forecast-refresh|failed|null|true|true"
        rows = sql(
            container,
            """
            SELECT "terminalId" || '|' || "forecastFor"::text || '|' ||
                   "stationId" || '|' || COALESCE("waterLevelM"::text, 'null')
              FROM "TideForecasts"
             ORDER BY "terminalId", "forecastFor";
            """,
        ).splitlines()
        assert rows == [
            f"{terminal}|{hour}|9447130|{level}"
            for terminal in ("7", "9")
            for hour, level in ((1768507200, "1.25"), (1768510800, "null"))
        ]
    print(
        "Rust scheduler runtime: physical owner, one provider effect, duplicate suppression, "
        "owner-loss closure, and stale-token fencing passed"
    )
