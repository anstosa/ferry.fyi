"""Exercise admitted NWS reads over loopback HTTP and a verified local TLS peer."""

from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path
import http.client
import http.server
import json
import runpy
from socket import create_connection
import ssl
import subprocess
import tempfile
import threading

HERE = Path(__file__).resolve().parent
HOST = "api.weather.gov"
PAIR = "/api/weather-advisories/11/17"
OTHER_PAIR = "/api/weather-advisories/3/7"


def collection() -> bytes:
    """Build a current actual message for Admiralty Inlet only."""
    now = datetime.now(timezone.utc)
    identifier = "urn:oid:2.49.0.1.840.0.ferry-nws-fixture"
    return json.dumps(
        {
            "type": "FeatureCollection",
            "updated": now.isoformat(),
            "features": [
                {
                    "type": "Feature",
                    "id": f"https://{HOST}/alerts/{identifier}",
                    "geometry": None,
                    "properties": {
                        "id": identifier,
                        "sent": now.isoformat(),
                        "effective": now.isoformat(),
                        "expires": (now + timedelta(hours=1)).isoformat(),
                        "ends": (now + timedelta(hours=2)).isoformat(),
                        "scope": "Public",
                        "status": "Actual",
                        "messageType": "Alert",
                        "urgency": "Expected",
                        "event": "Small Craft Advisory",
                        "headline": "Fixture: small craft advisory",
                        "geocode": {"UGC": ["PZZ134"]},
                    },
                }
            ],
        }
    ).encode()


def check(binary: Path) -> None:
    """Verify the native route, shared HTTPS fetch, and unavailable outcomes."""
    calls: list[tuple] = []
    requests_entered = threading.Event()
    unblock = threading.Event()
    response_status = 200

    class Handler(http.server.BaseHTTPRequestHandler):
        """Hold each provider call so client concurrency is observable."""

        def log_message(self, *_args: object) -> None:
            """Keep fixture transport logs quiet."""

        def do_GET(self) -> None:
            """Return one scoped collection unless testing provider failure."""
            calls.append(
                (
                    self.path,
                    self.headers["Host"],
                    self.headers["Accept"],
                    self.headers["User-Agent"],
                )
            )
            requests_entered.set()
            # a timeout fails the admitting client and never becomes an empty result
            if not unblock.wait(3):
                return
            body = collection()
            self.send_response(response_status)
            self.send_header("Content-Type", "application/geo+json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-nws-") as temp:
        folder = Path(temp)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            folder, f"DNS:{HOST}"
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        context.set_alpn_protocols(["http/1.1"])
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as fixture:
            fixture.socket = context.wrap_socket(fixture.socket, server_side=True)
            worker = threading.Thread(target=fixture.serve_forever)
            worker.start()
            try:
                environment = {
                    "LC_ALL": "C",
                    "FERRY_LOCAL_NWS_FIXTURE": "1",
                    "FERRY_LOCAL_NWS_FIXTURE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_NWS_FIXTURE_ENDPOINT": f"127.0.0.1:{fixture.server_port}",
                }
                with subprocess.Popen(
                    [binary, "127.0.0.1:0"], env=environment,
                    stdout=subprocess.PIPE, text=True
                ) as server:
                    try:
                        port = port_for(server)
                        assert request(port, PAIR, "HEAD")[:2] == (200, b"")
                        assert request(port, PAIR, "OPTIONS")[0] == 204
                        assert_error(port, "/api/weather-advisories/3/17", 404, "resource_not_found")
                        assert_error(port, "/api/weather-advisories/%zz/17", 400, "invalid_request")
                        assert calls == []
                        # start a provider request from a client that disconnects
                        with create_connection(("127.0.0.1", port), timeout=2) as abandoned:
                            abandoned.sendall(
                                (f"GET {PAIR} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").encode()
                            )
                            assert requests_entered.wait(2)
                        with ThreadPoolExecutor(max_workers=2) as pool:
                            # wait for both requests to reach the wire before releasing the source
                            sent = threading.Barrier(3)
                            first = pool.submit(request, port, PAIR, sent=sent)
                            other = pool.submit(request, port, OTHER_PAIR, sent=sent)
                            sent.wait(timeout=2)
                            assert not first.done() and not other.done()
                            unblock.set()
                            status, body, headers = first.result(5)
                            assert status == 200 and headers["Cache-Control"] == "no-store"
                            assert json.loads(body)["wsfStatus"]["offline"] is True
                            pair = json.loads(body)["body"]
                            assert pair["status"] == "current" and len(pair["advisories"]) == 1
                            assert pair["advisories"][0]["relevance"] == {"crossing": True, "terminalIds": []}
                            status, body, _ = other.result(5)
                            assert status == 200 and json.loads(body)["body"]["advisories"] == []
                        assert len(calls) == 1
                    finally:
                        unblock.set()
                        server.terminate()
                        server.wait(timeout=8)

                # a new process begins with no previously qualified snapshot
                response_status = 503
                with subprocess.Popen(
                    [binary, "127.0.0.1:0"], env=environment,
                    stdout=subprocess.PIPE, text=True
                ) as server:
                    try:
                        port = port_for(server)
                        status, body, _ = request(port, PAIR)
                        assert status == 200
                        result = json.loads(body)["body"]
                        assert result["status"] == "unavailable"
                        assert result["reason"] == "source-unavailable"
                        assert "advisories" not in result
                        assert request(port, OTHER_PAIR)[0] == 200
                        assert len(calls) == 2
                    finally:
                        server.terminate()
                        server.wait(timeout=8)
            finally:
                fixture.shutdown()
                worker.join(timeout=3)
            assert not worker.is_alive()
    assert calls == [
        (
            "/alerts/active?area=WA,PZ&status=actual",
            HOST,
            "application/geo+json",
            "Ferry FYI (https://ferry.fyi)",
        )
    ] * 2
    print("NWS HTTPS fixture: admitted pairs, cache coalescing, and source failure passed")


def port_for(server: subprocess.Popen) -> int:
    """Read the ephemeral loopback listener selected by the binary."""
    assert server.stdout is not None
    address = server.stdout.readline().strip()
    assert address.startswith("listening 127.0.0.1:"), address
    return int(address.rsplit(":", 1)[1])


def request(
    port: int, path: str, method: str = "GET", *, sent: threading.Barrier | None = None
) -> tuple[int, bytes, http.client.HTTPMessage]:
    """Read one physical native route response."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        connection.request(method, path)
        # keep the source blocked until each joining request is sent
        if sent is not None:
            sent.wait(timeout=2)
        response = connection.getresponse()
        return response.status, response.read(), response.headers
    finally:
        connection.close()


def assert_error(port: int, path: str, status_code: int, code: str) -> None:
    """Check ordinary error policy for get and head over loopback."""
    status, body, headers = request(port, path)
    assert status == status_code
    assert json.loads(body)["body"] == {"error": code}
    status, head_body, head = request(port, path, "HEAD")
    assert status == status_code and head_body == b""
    assert head["Content-Length"] == str(len(body))
    # apply the same policy to both methods
    for response in (headers, head):
        assert response["Cache-Control"] == "no-store"
        assert response["X-Robots-Tag"] == "noindex, noarchive"
