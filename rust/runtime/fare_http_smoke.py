"""Verify official fare queries and JSONB replay against loopback TLS and PostgreSQL."""

import contextlib
import http.client
import http.server
import json
import runpy
import ssl
import subprocess
import tempfile
import threading
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
TRIP = {
    "arrivingTerminalId": "21",
    "departingTerminalId": "16",
    "tripDate": "2026-07-21",
}
QUOTE = {**TRIP, "lineItems": [{"fareLineItemId": 5, "quantity": 1}]}
CATALOG = "/api/fares/catalog?" + urllib.parse.urlencode(TRIP)
GENERATION = "/Date(1784494652500-0700)/"
PROVIDER_RESPONSES = {
    "cacheflushdate": GENERATION,
    # allow both the fixed trip and the audit-relative warmup day
    "validdaterange": {"StartDate": "2026-07-01", "EndDate": "2099-12-31"},
    "terminals": [{"TerminalID": 16}, {"TerminalID": 21}],
    "terminalmates": [{"TerminalID": 16}, {"TerminalID": 21}],
    "terminalcomboverbose": [
        {"DepartingTerminalID": 16, "ArrivingTerminalID": 21},
        {"DepartingTerminalID": 21, "ArrivingTerminalID": 16},
    ],
    "farelineitems": [
        {
            "Amount": 12.5,
            "Category": "Passenger",
            "DirectionIndependent": False,
            "FareLineItem": "Adult",
            "FareLineItemID": 5,
        }
    ],
    "faretotals": [
        {
            "Amount": 12.5,
            "BriefDescription": "Depart",
            "Description": "Departure total",
            "TotalType": 1,
        },
        {
            "Amount": 25,
            "BriefDescription": "Total",
            "Description": "Quote total",
            "TotalType": "Total",
        },
    ],
}


def canonical_directed_pairs() -> list[tuple[int, int]]:
    """Derive every directed fare pair from the canonical route graph."""
    root = HERE.parents[1]
    terminals = json.loads((root / "shared/data/terminals.json").read_text())
    routes = json.loads((root / "shared/data/route-terminal-ids.json").read_text())
    pairs = set()
    # validate each route member against the canonical terminal catalog
    for route in routes.values():
        terminal_ids = route["terminalIds"]
        # an unrepresentable route must not silently shrink fixture coverage
        if any(terminal_id not in terminals for terminal_id in terminal_ids):
            raise AssertionError("fare fixture route references an unknown terminal")
        # preserve every direction for multi-terminal routes
        for departure in terminal_ids:
            # pair the departure with every route mate
            for arrival in terminal_ids:
                # self-pairs are not canonical ferry directions
                if departure != arrival:
                    pairs.add((int(departure), int(arrival)))
    # require at least one canonical direction
    if not pairs:
        raise AssertionError("fare fixture has no canonical directed pairs")
    return sorted(pairs)


def generalized_provider_response(
    path: str, directed_pairs: tuple[tuple[int, int], ...]
) -> object | None:
    """Select one deterministic provider value for a canonical route request."""
    parts = path.split("/")
    operation = parts[0]
    pairs = set(directed_pairs)
    terminal_ids = sorted({terminal for pair in pairs for terminal in pair})
    # return source-global values without inspecting route parameters
    if operation in {"cacheflushdate", "validdaterange"}:
        return PROVIDER_RESPONSES[operation]
    # expose the complete terminal directory
    if operation == "terminals":
        return [{"TerminalID": terminal_id} for terminal_id in terminal_ids]
    # expose exact directed route combinations
    if operation == "terminalcomboverbose":
        return [
            {
                "DepartingTerminalID": departure,
                "ArrivingTerminalID": arrival,
            }
            for departure, arrival in directed_pairs
        ]
    # terminalmates is scoped to the requested departure terminal
    if operation == "terminalmates":
        # reject malformed departure requests
        if len(parts) != 3 or not parts[2].isdigit():
            return None
        departure = int(parts[2])
        return [
            {"TerminalID": arrival}
            for candidate, arrival in directed_pairs
            if candidate == departure
        ]
    # collected-fare endpoints must name a canonical direction
    if operation in {"farelineitems", "faretotals"}:
        # reject malformed directed-pair requests
        if len(parts) < 4 or not parts[2].isdigit() or not parts[3].isdigit():
            return None
        pair = (int(parts[2]), int(parts[3]))
        return PROVIDER_RESPONSES[operation] if pair in pairs else None
    return None


@contextlib.contextmanager
def provider(folder: Path, *, directed_pairs: list[tuple[int, int]] | None = None):
    """Expose only audited fixture endpoint shapes under the pinned HTTPS name."""
    seen: list[tuple[str, str, str]] = []
    pairs = None if directed_pairs is None else tuple(sorted(set(directed_pairs)))
    # an explicit generalized provider must carry at least one canonical direction
    if pairs == ():
        raise AssertionError("generalized fare provider requires directed pairs")

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve the actual fare adapter's ordered official endpoint requests."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Do not log provider test request data."""

        def do_GET(self) -> None:
            """Capture each API access code and send one strict fixture JSON value."""
            target = urllib.parse.urlsplit(self.path)
            path = target.path.split("/fares/rest/", 1)[-1]
            operation = path.split("/", 1)[0]
            code = urllib.parse.parse_qs(target.query).get("apiaccesscode", [""])[0]
            seen.append((path, code, self.headers.get("Host", "")))
            response = (
                PROVIDER_RESPONSES.get(operation)
                if pairs is None
                else generalized_provider_response(path, pairs)
            )
            # keep incomplete endpoint fixtures from masquerading as public data
            if response is None:
                self.send_error(404)
                return
            body = json.dumps(response, separators=(",", ":")).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    certificates(folder, "DNS:www.wsdot.wa.gov")
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(folder / "server.crt", folder / "server.key")
    tls.set_alpn_protocols(["http/1.1"])
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            yield server.server_port, seen
        finally:
            server.shutdown()
            worker.join(timeout=3)
            assert not worker.is_alive()


def request(
    port: int, method: str, path: str, value: dict | None = None
) -> tuple[int, dict | None, dict[str, str]]:
    """Read the complete application response without redirects or implicit retries."""
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=6)
    try:
        encoded = json.dumps(value) if value is not None else None
        headers = {"Content-Type": "application/json"} if encoded is not None else {}
        client.request(method, path, body=encoded, headers=headers)
        response = client.getresponse()
        body = response.read()
        return (
            response.status,
            json.loads(body)["body"] if body else None,
            {key.lower(): value for key, value in response.getheaders()},
        )
    finally:
        client.close()


def check(binary: Path) -> None:
    """Prove generation-fenced wire parity and persisted exact fare replay."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    with (
        fixture["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-fares-") as scratch,
    ):
        folder = Path(scratch)
        with provider(folder) as (provider_port, seen):
            options = {
                "FERRY_LOCAL_ENABLE_FARES_FIXTURE": "1",
                "FERRY_LOCAL_WSF_FARE_FIXTURE_ENDPOINT": f"127.0.0.1:{provider_port}",
                "FERRY_LOCAL_WSF_FARE_FIXTURE_CA": str(folder / "ca.crt"),
            }
            app = fixture["application"]
            with app(binary, dsn, False, tls_options=options) as port:
                bad = request(port, "POST", "/api/fares/quote", {})
                assert bad[1]["reason"] == "invalid-request"
                assert not seen

                status, quote, headers = request(
                    port, "POST", "/api/fares/quote", QUOTE
                )
                assert status == 200 and quote["state"] == "current", (
                    status,
                    quote,
                    seen,
                )
                assert quote["quote"]["request"]["roundTrip"] is True
                assert quote["quote"]["totals"][-1]["amount"] == 25
                assert headers["cache-control"] == "no-store"
                assert seen[-1][0] == "cacheflushdate"
                assert (
                    "faretotals/2026-07-21/16/21/true/5/1",
                    "fixture fare + key",
                    "www.wsdot.wa.gov",
                ) in seen
                assert all(
                    code == ("" if path == "cacheflushdate" else "fixture fare + key")
                    and host == "www.wsdot.wa.gov"
                    for path, code, host in seen
                ), seen
                before = len(seen)
                assert request(port, "POST", "/api/fares/quote", QUOTE)[1] == quote
                assert len(seen) == before

                status, catalog, headers = request(port, "GET", CATALOG)
                assert status == 200 and catalog["state"] == "current", (
                    status,
                    catalog,
                    seen,
                )
                assert catalog["catalog"]["fares"][0]["id"] == 5
                assert headers["cache-control"] == "no-store"
                before = len(seen)
                # a HEAD replay reuses the same provider-free cached response
                assert request(port, "HEAD", CATALOG)[:2] == (200, None)
                assert len(seen) == before

                sql = fixture["sql"]
                rows = sql(
                    container,
                    'SELECT count(*) FROM "PersistedFareCatalogs";',
                )
                assert rows == "1", (rows, seen)
                assert (
                    sql(container, 'SELECT count(*) FROM "PersistedFareQuotes";') == "1"
                )
            # warm the exact current-day rows through the same provider and SQL ports
            subprocess.run(
                [binary, "--verify-disposable-fare-refresh"],
                env={**options, "FERRY_LOCAL_DATABASE_URL": dsn, "LC_ALL": "C"},
                check=True,
                timeout=35,
            )
        pairs = canonical_directed_pairs()
        generalized = folder / "generalized"
        generalized.mkdir()
        with provider(generalized, directed_pairs=pairs) as (provider_port, seen):
            options = {
                "FERRY_LOCAL_ENABLE_FARES_FIXTURE": "1",
                "FERRY_LOCAL_WSF_FARE_FIXTURE_ENDPOINT": f"127.0.0.1:{provider_port}",
                "FERRY_LOCAL_WSF_FARE_FIXTURE_CA": str(generalized / "ca.crt"),
            }
            # select one nondefault canonical pair without naming a production route
            departure, arrival = next(pair for pair in pairs if pair != (16, 21))
            target = "/api/fares/catalog?" + urllib.parse.urlencode(
                {
                    "arrivingTerminalId": str(arrival),
                    "departingTerminalId": str(departure),
                    "tripDate": TRIP["tripDate"],
                }
            )
            with app(binary, dsn, False, tls_options=options) as port:
                status, catalog, _headers = request(port, "GET", target)
                assert status == 200 and catalog["state"] in {
                    "current",
                    "no-fare",
                }, (status, catalog, seen)
            assert (
                f"terminalmates/{TRIP['tripDate']}/{departure}",
                "fixture fare + key",
                "www.wsdot.wa.gov",
            ) in seen
    print(
        "Fare HTTP: sealed WSF endpoints, canonical pair source coverage, audited fare policy, catalog and quote JSONB replay, HEAD and no-store passed"
    )
