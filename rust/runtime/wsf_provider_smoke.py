"""Exercise the typed WSF port against an isolated, certificate-verified HTTPS provider."""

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
HOST = "www.wsdot.wa.gov"
PATH = "/ferries/api/"
QUERY = "?apiaccesscode=fixture%20%2B%20key"
VESSEL_FLUSH = "vessels/rest/cacheflushdate"
VESSEL_VERBOSE = "vessels/rest/vesselverbose"
ROUTE_MATES = "schedule/rest/terminalsandmates/2026-11-29"
ROUTE_DETAILS = "schedule/rest/routedetails/2026-11-29/1/2"
SCHEDULE_FLUSH = "schedule/rest/cacheflushdate"
SCHEDULE_RANGE = "schedule/rest/validdaterange"
SCHEDULE_PAIR = "schedule/rest/schedule/2026-11-29/1/2"
CAMERAS = "/ferries/vesselwatch/Cameras.ashx"


def verbose_vessel(name: str) -> bytes:
    """Build the fields consumed by the actual verbose vessel decoder."""
    vessel = {
        "VesselID": 74,
        "VesselAbbrev": "CHI",
        "VesselName": name,
        "Class": {"ClassID": 2},
        "Beam": "80",
        "Length": "300",
        "Status": 1,
        "RegDeckSpace": 90,
        "TallDeckSpace": 30,
        "SpeedInKnots": 17.0,
        "ADAInfo": "Fixture ADA",
        "ADAAccessible": True,
        "CarDeckRestroom": False,
        "Elevator": False,
        "MainCabinGalley": False,
        "MainCabinRestroom": False,
        "PublicWifi": False,
    }
    return json.dumps([vessel], separators=(",", ":")).encode()


def check(binary: Path) -> None:
    """Observe exact paths, independent header/body deadlines, and body limits."""
    observed: list[tuple[str, str, str]] = []
    vessel_flushes = iter((100_000, 100_000, 101_000, 101_000, 202_000, 202_000))
    verbose_responses = iter(
        (
            b"\xef\xbb\xbf" + verbose_vessel("Chimacum"),
            b'[{"VesselID":74}]',
            verbose_vessel("Chimacum updated").replace(
                b'"VesselName":"Chimacum updated"',
                b'"VesselName":"discarded","VesselName":"Chimacum updated"',
            ),
            verbose_vessel("Live batch"),
        )
    )

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve only the fixed synthetic provider cases."""

        def log_message(self, *_args: object) -> None:
            """Keep request URLs and credentials out of diagnostics."""

        def do_GET(self) -> None:
            """Return one selected synthetic response with a deliberate phase boundary."""
            observed.append(
                (self.path, self.headers.get("Host"), self.headers.get("Accept"))
            )
            name = self.path.removeprefix(PATH).partition("?")[0]
            # the camera endpoint shares the fixed WSDOT origin outside `/ferries/api`
            if self.path.partition("?")[0] == CAMERAS:
                self.json_body(
                    b'{"FeedContentList":[{"TerminalID":19,"FerryCamera":{'
                    b'"CamID":9,"ImgHeight":480,"ImgURL":"https://images.test/9.jpg",'
                    b'"ImgWidth":640,"IsActive":true,"Lat":47.6,"Lon":-122.3,'
                    b'"CamOwner":"fixture owner","OwnerURL":"https://owner.test",'
                    b'"Title":"Provider title"}}]}'
                )
                return
            # the two real endpoints share the trusted fixture TLS transport
            if name == VESSEL_FLUSH:
                self.json_body(
                    json.dumps(f"/Date({next(vessel_flushes)}-0700)/").encode()
                )
                return
            if name == VESSEL_VERBOSE:
                self.json_body(next(verbose_responses))
                return
            # the split route generation fetches all inputs before actor application
            if name == ROUTE_MATES:
                self.json_body(b'[{"DepartingTerminalID":1,"ArrivingTerminalID":2}]')
                return
            if name == ROUTE_DETAILS:
                self.json_body(
                    b'[{"RouteID":7,"RouteAbbrev":"BAT",'
                    b'"Description":"Batch route","CrossingTime":35}]'
                )
                return
            if name == SCHEDULE_FLUSH:
                self.json_body(b'"/Date(303000-0700)/"')
                return
            if name == SCHEDULE_RANGE:
                self.json_body(
                    b'{"DateFrom":"/Date(100000-0700)/",'
                    b'"DateThru":"/Date(200000-0700)/"}'
                )
                return
            if name == SCHEDULE_PAIR:
                self.json_body(b'{"TerminalCombos":[{"Times":[]}]}')
                return
            if name == "fixture-header-timeout":
                time.sleep(0.7)
                return
            self.send_response(200)
            oversized = name == "fixture-large-body"
            self.send_header(
                "Content-Length", str(32 * 1024 * 1024 if oversized else 2)
            )
            self.end_headers()
            if name == "fixture-body-timeout":
                time.sleep(0.7)
                return
            # unconsumed content must never be needed for a known oversized body refusal
            if not oversized:
                self.wfile.write(b"{}")

        def json_body(self, body: bytes) -> None:
            """Deliver one fully framed real provider payload."""
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-provider-"
    ) as temp:
        folder = Path(temp)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            folder, f"DNS:{HOST}"
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        context.set_alpn_protocols(["http/1.1"])
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            server.socket = context.wrap_socket(server.socket, server_side=True)
            thread = threading.Thread(target=server.serve_forever)
            thread.start()
            try:
                target = f"127.0.0.1:{server.server_port}"
                subprocess.run(
                    [binary, "--verify-disposable-wsf-transport"],
                    env={
                        "LC_ALL": "C",
                        "FERRY_LOCAL_WSF_FIXTURE_ENDPOINT": target,
                        "FERRY_LOCAL_WSF_FIXTURE_CA": str(folder / "ca.crt"),
                    },
                    check=True,
                    timeout=8,
                )
                # the wrong CA must not reach the provider's request handler
                refused = subprocess.run(
                    [binary, "--verify-disposable-wsf-transport"],
                    env={
                        "LC_ALL": "C",
                        "FERRY_LOCAL_WSF_FIXTURE_ENDPOINT": target,
                        "FERRY_LOCAL_WSF_FIXTURE_CA": str(folder / "other.crt"),
                    },
                    check=False,
                    capture_output=True,
                    timeout=4,
                )
                assert refused.returncode != 0 and not refused.stdout
            finally:
                server.shutdown()
                thread.join(timeout=2)
            assert not thread.is_alive()
        paths = (
            "fixture-json" + QUERY,
            "cacheflushdate",
            "fixture-header-timeout" + QUERY,
            "fixture-body-timeout" + QUERY,
            "fixture-large-body" + QUERY,
            VESSEL_FLUSH,
            VESSEL_VERBOSE + QUERY,
            VESSEL_FLUSH,
            VESSEL_FLUSH,
            VESSEL_VERBOSE + QUERY,
            VESSEL_FLUSH,
            VESSEL_VERBOSE + QUERY,
            CAMERAS + QUERY,
            VESSEL_FLUSH,
            VESSEL_VERBOSE + QUERY,
            VESSEL_FLUSH,
            ROUTE_MATES + QUERY,
            ROUTE_DETAILS + QUERY,
            SCHEDULE_FLUSH,
            SCHEDULE_RANGE + QUERY,
            SCHEDULE_PAIR + QUERY,
            SCHEDULE_FLUSH,
        )
        assert observed == [
            (path if path.startswith("/") else PATH + path, HOST, "application/json")
            for path in paths
        ]
    print(
        "WSF HTTPS fixture: verified TLS and deadlines, bounded bodies, "
        "real camera/vessel and schedule cache revalidation, typed route/schedule projection, "
        "shape rejection, and same-object recovery passed"
    )
