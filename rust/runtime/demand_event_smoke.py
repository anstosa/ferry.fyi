"""Exercise fixed demand providers and physical PostgreSQL writes without public traffic."""

import datetime
import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
from pathlib import Path
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parent
PACIFIC = ZoneInfo("America/Los_Angeles")
PROJECT = HERE.parents[1]
HOSTS = "DNS:statsapi.mlb.com,DNS:site.api.espn.com,DNS:ospi.k12.wa.us"
MIGRATE = r"""
const { Sequelize } = require("sequelize");
const dsn = process.env.FERRY_FIXTURE_DSN;
const target = new URL(dsn);
// reject every target outside the disposable loopback database
if (target.protocol !== "postgresql:" || target.hostname !== "127.0.0.1"
    || target.pathname !== "/fixture" || !target.port) {
  throw new Error("refusing a non-fixture migration target");
}
const database = new Sequelize(dsn, { dialect: "postgres", logging: false });
(async () => {
  try {
    await require("./server/migrations/20260704000300-create-demand-events-and-forecast-calibrations.js")
      .up(database.getQueryInterface(), Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write("fixture demand-event migration failed\n");
  process.exitCode = 1;
});
"""


def migrate_fixture(dsn: str) -> None:
    """Apply only the checked-in demand-event schema to the owned fixture."""
    node = shutil.which("node")
    # require the installed Node runtime before applying a checked-in migration
    if node is None:
        raise RuntimeError("Node is required to run the demand-event migration")
    subprocess.run(
        [node, "-e", MIGRATE],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        timeout=10,
        check=True,
    )


def shift_years(day: datetime.date, years: int) -> datetime.date:
    """Move a civil date by whole years, clamping a leap day."""
    try:
        return day.replace(year=day.year + years)
    except ValueError:
        return day.replace(year=day.year + years, day=28)


def midnight(day: datetime.date) -> int:
    """Return the epoch seconds of one Pacific local midnight."""
    return int(datetime.datetime.combine(day, datetime.time(), PACIFIC).timestamp())


def check(binary: Path) -> None:
    """Prove fixed host/path requests, fallback projection, cleanup, and upserts."""
    observed: list[tuple[str, str]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve only the installed sports and school provider routes."""

        def log_message(self, *_args: object) -> None:
            """Keep synthetic URLs out of ordinary test output."""

        def do_GET(self) -> None:
            """Return one bounded provider payload selected by the trusted Host."""
            host = self.headers.get("Host")
            observed.append((host, self.path))
            # Mariners response includes one home and one away record
            if host == "statsapi.mlb.com":
                self.send_json(
                    {
                        "dates": [
                            {
                                "games": [
                                    {
                                        "gamePk": 8001,
                                        "gameDate": "2026-12-01T20:00:00Z",
                                        "teams": {
                                            "away": {
                                                "team": {"name": "Portland Pioneers"}
                                            },
                                            "home": {
                                                "team": {
                                                    "id": 136,
                                                    "name": "Seattle Mariners",
                                                }
                                            },
                                        },
                                    },
                                    {
                                        "gamePk": 8002,
                                        "gameDate": "2026-12-02T20:00:00Z",
                                        "teams": {
                                            "away": {
                                                "team": {"name": "Seattle Mariners"}
                                            },
                                            "home": {
                                                "team": {"id": 1, "name": "Away Club"}
                                            },
                                        },
                                    },
                                ]
                            }
                        ]
                    }
                )
                return
            # only one ESPN team/year carries an event; all other schedules are empty
            if host == "site.api.espn.com":
                body = {"events": []}
                if "/football/nfl/teams/sea/schedule?dates=2026" in self.path:
                    body = {
                        "events": [
                            {
                                "id": "9001",
                                "date": "2026-12-03T01:00:00Z",
                                "name": "Seattle Seahawks fixture",
                                "competitions": [
                                    {"competitors": [{"homeAway": "home"}]}
                                ],
                            },
                            {
                                "id": "outside",
                                "date": "2030-01-01T00:00:00Z",
                                "competitions": [
                                    {"competitors": [{"homeAway": "home"}]}
                                ],
                            },
                        ]
                    }
                self.send_json(body)
                return
            # one official school year replaces stale generated rows; others fall back
            if host == "ospi.k12.wa.us":
                if "/2026-27-school-breaks" in self.path:
                    body = (
                        b"<p>12/22 - 1/2</p><p>12/22 - 1/2</p>"
                        b"<p>2/15 - 2/19</p><p>4/5 - 4/9</p>"
                    )
                    self.send_response(200)
                    self.send_header("Content-Type", "text/html")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                else:
                    self.send_response(404)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                return
            self.send_response(404)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def send_json(self, value: object) -> None:
            """Write one compact JSON response with a complete frame."""
            body = json.dumps(value, separators=(",", ":")).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](prepare=migrate_fixture) as (container, dsn):
        # official replacement must delete both accepted source families in this window
        fixture["sql"](
            container,
            """
            INSERT INTO "DemandEvents"
              ("eventType","title","location","startsAt","endsAt","pressure",
               "source","sourceId","createdAt","updatedAt")
            VALUES
              ('school-break','stale','washington-state',1788246000,1788332400,0.08,
               'generated-school-breaks','stale-generated',now(),now()),
              ('school-break','stale','washington-state',1788246000,1788332400,0.08,
               'ospi-school-breaks','stale-official',now(),now());
            """,
        )
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-demand-provider-"
        ) as temp:
            folder = Path(temp)
            runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](folder, HOSTS)
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(folder / "server.crt", folder / "server.key")
            context.set_alpn_protocols(["http/1.1"])
            with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
                server.socket = context.wrap_socket(server.socket, server_side=True)
                thread = threading.Thread(target=server.serve_forever)
                thread.start()
                try:
                    target = f"127.0.0.1:{server.server_port}"
                    environment = {
                        "LC_ALL": "C",
                        "FERRY_LOCAL_DATABASE_URL": dsn,
                        "FERRY_LOCAL_DEMAND_FIXTURE_ENDPOINT": target,
                        "FERRY_LOCAL_DEMAND_FIXTURE_CA": str(folder / "ca.crt"),
                    }
                    subprocess.run(
                        [binary, "--verify-disposable-demand-events"],
                        env=environment,
                        check=True,
                        timeout=15,
                    )
                    before_refusal = len(observed)
                    refused = subprocess.run(
                        [binary, "--verify-disposable-demand-events"],
                        env={
                            **environment,
                            "FERRY_LOCAL_DEMAND_FIXTURE_CA": str(folder / "other.crt"),
                        },
                        check=False,
                        capture_output=True,
                        timeout=8,
                    )
                    assert refused.returncode != 0 and len(observed) == before_refusal
                finally:
                    server.shutdown()
                    thread.join(timeout=2)
                assert not thread.is_alive()
        # generated fallbacks follow the clock-relative window, so derive their count from it
        rows = [
            line.split("|")
            for line in fixture["sql"](
                container,
                'SELECT "source","startsAt","endsAt" FROM "DemandEvents";',
            ).splitlines()
        ]
        generated = [
            (int(starts), int(ends))
            for source, starts, ends in rows
            if source == "generated-school-breaks"
        ]
        today = datetime.datetime.now(PACIFIC).date()
        earliest = midnight(shift_years(today, -1))
        latest = midnight(shift_years(today, 2))
        assert generated
        for starts, ends in generated:
            assert ends >= earliest and starts <= latest
            begins = datetime.datetime.fromtimestamp(starts, PACIFIC).date()
            # the official 2026-27 page replaces that school year's generated rows
            assert (begins.year if begins.month >= 7 else begins.year - 1) != 2026
        assert sum(source == "ospi-school-breaks" for source, _, _ in rows) == 3
        assert len(rows) == 2 + 3 + len(generated)
        assert (
            fixture["sql"](
                container,
                'SELECT count(*) FROM "DemandEvents" WHERE "eventType"=\'sports\';',
            )
            == "2"
        )
        assert (
            fixture["sql"](
                container,
                'SELECT count(*) FROM "DemandEvents" WHERE "sourceId" LIKE \'stale-%\';',
            )
            == "0"
        )
        assert (
            fixture["sql"](
                container,
                'SELECT "title" FROM "DemandEvents" WHERE "sourceId"=\'mlb-8001\';',
            )
            == "Portland Pioneers at Seattle Mariners"
        )
    hosts = {host for host, _path in observed}
    assert hosts == {"statsapi.mlb.com", "site.api.espn.com", "ospi.k12.wa.us"}
    print(
        "Demand events: fixed MLB/ESPN/OSPI TLS, bounded provider projection, "
        "official school cleanup, generated fallback, and serial PostgreSQL writes passed"
    )
