"""Exercise the exact fixture-only paid Places HTTP continuation."""

import contextlib
import http.client
import http.server
import json
import runpy
import ssl
import tempfile
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
HOST = "places.googleapis.com"
ROUTE = "/api/sailing-recommendations/address-suggestions"
FIELD_MASK = (
    "suggestions.placePrediction.placeId,"
    "suggestions.placePrediction.text.text,"
    "suggestions.placePrediction.structuredFormat.mainText.text,"
    "suggestions.placePrediction.structuredFormat.secondaryText.text"
)


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire every bounded TLS fixture handler during cleanup."""

    daemon_threads = True


@contextlib.contextmanager
def provider(folder: Path, before_response):
    """Serve one exact fixed-host Places response over verified loopback TLS."""
    observed: list[tuple[str, dict[str, str], bytes]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Record only the one expected autocomplete request."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep provider request data out of test output."""

        def do_POST(self) -> None:
            """Verify durable accounting before returning one minimal suggestion."""
            size = int(self.headers.get("Content-Length", "-1"))
            body = self.rfile.read(size)
            observed.append(
                (
                    self.path,
                    {
                        name: self.headers.get(name, "")
                        for name in (
                            "Host",
                            "Content-Type",
                            "X-Goog-Api-Key",
                            "X-Goog-FieldMask",
                            "Accept-Encoding",
                            "Connection",
                        )
                    },
                    body,
                )
            )
            before_response()
            payload = {
                "suggestions": [
                    {
                        "placePrediction": {
                            "placeId": "fixture_paid_1",
                            "text": {"text": "Seattle Ferry Terminal"},
                            "structuredFormat": {
                                "mainText": {"text": "Seattle Ferry Terminal"},
                                "secondaryText": {"text": "Seattle, WA"},
                            },
                        }
                    }
                ]
            }
            encoded = json.dumps(payload, separators=(",", ":")).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(encoded)

    certificate = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    certificate(folder, f"DNS:{HOST}")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(folder / "server.crt", folder / "server.key")
    context.set_alpn_protocols(["http/1.1"])
    with FixtureServer(("127.0.0.1", 0), Handler) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            yield server.server_port, observed
        finally:
            server.shutdown()
            worker.join(timeout=2)
            assert not worker.is_alive()


def request(port: int, path: str, payload: object) -> tuple[int, bytes, dict[str, str]]:
    """Send one common-JSON POST without redirect or retry behavior."""
    body = json.dumps(payload, separators=(",", ":")).encode()
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        connection.request(
            "POST",
            path,
            body=body,
            headers={"Content-Type": "application/json"},
        )
        response = connection.getresponse()
        return (
            response.status,
            response.read(),
            {name.lower(): value for name, value in response.getheaders()},
        )
    finally:
        connection.close()


def check(binary: Path) -> None:
    """Prove exact routing, pre-fetch validation, one fetch, and committed accounting."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    usage = runpy.run_path(str(HERE / "google_usage_sql_smoke.py"))
    with fixture["database"](prepare=usage["migrate"]) as (container, dsn):
        sql = fixture["sql"]

        def counters() -> str:
            """Read only aggregate attempt and completion counters."""
            return sql(
                container,
                """
                SELECT "attemptCount"::text || '|' || "successCount"::text || '|' ||
                       "knownFailureCount"::text
                  FROM "GoogleRoutesUsageMonths"
                 WHERE "month" = '2026-11' AND "sku" = 'autocomplete_requests';
                """,
            )

        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-paid-places-"
        ) as temporary:
            folder = Path(temporary)

            def before_response() -> None:
                """Require the provider attempt to be visible before response headers."""
                assert counters() == "1|0|0"

            with provider(folder, before_response) as (provider_port, observed):
                enabled = {
                    "FERRY_LOCAL_ENABLE_PAID_PLACES_FIXTURE": "1",
                    "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{provider_port}"
                    ),
                }
                application = fixture["application"]
                # the default paid surface stays unavailable without explicit admission
                with application(binary, dsn, False) as port:
                    status, _, _ = request(port, ROUTE, {"input": "Seattle ferry"})
                    assert status == 503
                assert not observed

                with application(binary, dsn, False, tls_options=enabled) as port:
                    # bodyless router options cannot consume a billable provider attempt
                    status, body, headers = fixture["request"](port, "OPTIONS", ROUTE)
                    assert status == 200 and body == b"POST"
                    assert {key.lower(): value for key, value in headers.items()}[
                        "allow"
                    ] == "POST"
                    assert not observed and counters() == ""

                    # validation completes before any accounting or provider fetch
                    status, body, headers = request(port, ROUTE, {})
                    assert status == 400
                    assert json.loads(body) == {
                        "wsfStatus": {
                            "coreReady": False,
                            "offline": True,
                            "warming": True,
                        },
                        "body": {"error": "invalid_request"},
                    }
                    assert headers["cache-control"] == "no-store"
                    assert not observed
                    assert counters() == ""

                    # both recommendation protocols reject malformed input before paid effects
                    for suffix in ("", "/v2"):
                        status, body, _ = request(
                            port,
                            f"/api/sailing-recommendations{suffix}",
                            {"departingTerminalId": "7", "arrivingTerminalId": "3"},
                        )
                        assert status == 400 and json.loads(body)["body"] == {
                            "error": "invalid_request"
                        }
                    assert not observed

                    status, body, headers = request(
                        port, ROUTE, {"input": " Seattle ferry terminal "}
                    )
                    assert status == 200
                    assert headers["cache-control"] == "no-store"
                    assert headers["content-type"] == "application/json; charset=utf-8"
                    assert json.loads(body) == {
                        "wsfStatus": {
                            "coreReady": False,
                            "offline": True,
                            "warming": True,
                        },
                        "body": {
                            "available": True,
                            "suggestions": [
                                {
                                    "address": "Seattle Ferry Terminal",
                                    "placeId": "fixture_paid_1",
                                    "primaryText": "Seattle Ferry Terminal",
                                    "secondaryText": "Seattle, WA",
                                }
                            ],
                        },
                    }
                assert counters() == "1|1|0"

            assert len(observed) == 1
            path, headers, body = observed[0]
            assert path == "/v1/places:autocomplete"
            assert headers == {
                "Host": HOST,
                "Content-Type": "application/json",
                "X-Goog-Api-Key": "disposable-google-fixture",
                "X-Goog-FieldMask": FIELD_MASK,
                "Accept-Encoding": "identity",
                "Connection": "close",
            }
            provider_body = json.loads(body)
            assert provider_body["input"] == "Seattle ferry terminal"
            assert provider_body["includeQueryPredictions"] is False
    print(
        "Paid Places HTTP: exact address route, pre-fetch 400, one committed request, "
        "sanitized response, default refusal, and sailing isolation passed"
    )
