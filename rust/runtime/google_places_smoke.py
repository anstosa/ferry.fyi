"""Exercise Google Places POST transport against an isolated HTTPS fixture."""

import http.server
import json
import runpy
import ssl
import subprocess
import tempfile
import threading
import time
from collections.abc import Callable
from pathlib import Path

HERE = Path(__file__).resolve().parent
HOST = "places.googleapis.com"
PATH = "/v1/places:autocomplete"
FIELD_MASK = (
    "suggestions.placePrediction.placeId,"
    "suggestions.placePrediction.text.text,"
    "suggestions.placePrediction.structuredFormat.mainText.text,"
    "suggestions.placePrediction.structuredFormat.secondaryText.text"
)
INPUTS = (
    "Seattle ferry terminal",
    "empty matches",
    "filtered entries",
    "too many entries",
    "http failure",
    "invalid json",
    "header timeout",
    "body timeout",
    "oversized body",
)


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire intentional timeout threads during bounded fixture cleanup."""

    daemon_threads = True


def check(
    binary: Path,
    *,
    dsn: str | None = None,
    on_first_request: Callable[[], None] | None = None,
) -> None:
    """Verify TLS identity, exact request bytes, no retry, bounds, and normalization."""
    observed: list[tuple[str, dict[str, str], bytes]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Return one source-shaped response selected by the private fixture input."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep request data out of test diagnostics."""

        def do_POST(self) -> None:
            """Record the fixed provider request before selecting a response terminal."""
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
            input_value = json.loads(body)["input"]
            # observe the durable attempt before the fixture sends response headers
            if len(observed) == 1 and on_first_request is not None:
                on_first_request()
            if input_value == "header timeout":
                time.sleep(0.7)
                return
            if input_value == "body timeout":
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", "2")
                self.send_header("Connection", "close")
                self.end_headers()
                time.sleep(0.7)
                return
            if input_value == "oversized body":
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(512 * 1024))
                self.send_header("Connection", "close")
                self.end_headers()
                return
            if input_value == "http failure":
                self.send_json(429, {"provider": "private error"})
                return
            if input_value == "invalid json":
                self.send_bytes(200, b"not-json")
                return
            if input_value == "empty matches":
                self.send_json(200, {})
                return
            if input_value == "too many entries":
                self.send_json(
                    200,
                    {"suggestions": [place(f"expanded_{index}") for index in range(6)]},
                )
                return
            if input_value == "filtered entries":
                self.send_json(
                    200,
                    {
                        "suggestions": [
                            {"queryPrediction": {"text": {"text": "ignored"}}},
                            place("kept_1"),
                            place("kept_1"),
                            place("bad/path"),
                            place("blank", address="\u3000", primary="blank"),
                        ]
                    },
                )
                return
            self.send_json(
                200,
                {
                    "suggestions": [
                        place("fixture_1", secondary="Seattle, WA"),
                        place("fixture-2", secondary=None),
                    ],
                    "unrequestedProviderField": "must not escape",
                },
            )

        def send_json(self, status: int, payload: object) -> None:
            """Send one completely framed compact JSON document."""
            self.send_bytes(status, json.dumps(payload, separators=(",", ":")).encode())

        def send_bytes(self, status: int, body: bytes) -> None:
            """Hide fixture disconnects caused by intentional client deadlines."""
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                return

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-google-places-"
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
                command = [binary, "--verify-disposable-google-places-transport"]
                environment = {
                    "LC_ALL": "C",
                    "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{server.server_port}"
                    ),
                    "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA": str(folder / "ca.crt"),
                }
                # the combined command connects only to this migrated disposable database
                if dsn is not None:
                    command[1] = "--verify-disposable-accounted-places"
                    environment["FERRY_LOCAL_DATABASE_URL"] = dsn
                subprocess.run(command, env=environment, check=True, timeout=12)
                # reject a different CA only in unaccounted mode to avoid a new attempt
                if dsn is None:
                    refused = subprocess.run(
                        command,
                        env={
                            **environment,
                            "FERRY_LOCAL_GOOGLE_PLACES_FIXTURE_CA": str(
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

    assert len(observed) == len(INPUTS)
    for input_value, (path, headers, body) in zip(INPUTS, observed, strict=True):
        assert path == PATH
        assert headers == {
            "Host": HOST,
            "Content-Type": "application/json",
            "X-Goog-Api-Key": "disposable-google-fixture",
            "X-Goog-FieldMask": FIELD_MASK,
            "Accept-Encoding": "identity",
            "Connection": "close",
        }
        assert body == request_body(input_value)
    print(
        "Google Places HTTPS fixture: exact POST, verified TLS, no retries, "
        "bounded failures, deduplication, and privacy-minimal projection passed"
    )


def check_accounted(binary: Path) -> None:
    """Require real accounting before HTTPS and settle only known HTTP outcomes."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    usage = runpy.run_path(str(HERE / "google_usage_sql_smoke.py"))
    with fixture["database"](prepare=usage["migrate"]) as (container, dsn):

        def counters() -> str:
            """Read the exact aggregate row without inspecting individual request data."""
            return fixture["sql"](
                container,
                """
                SELECT "attemptCount"::text || '|' || "successCount"::text || '|' ||
                       "knownFailureCount"::text
                  FROM "GoogleRoutesUsageMonths"
                 WHERE "month" = '2026-11' AND "sku" = 'autocomplete_requests';
                """,
            )

        def before_first_response() -> None:
            """Prove the independent database session sees the committed attempt."""
            assert counters() == "1|0|0"

        check(binary, dsn=dsn, on_first_request=before_first_response)
        # a missing response remains unresolved while a late body already has a status
        assert counters() == "9|7|1"
    print(
        "Google Places accounting: committed before HTTPS and unknown timeout retained"
    )


def request_body(input_value: str) -> bytes:
    """Render the TypeScript JSON.stringify field order used by the adapter."""
    return json.dumps(
        {
            "input": input_value,
            "includeQueryPredictions": False,
            "languageCode": "en-US",
            "regionCode": "us",
            "locationBias": {
                "rectangle": {
                    "low": {"latitude": 45, "longitude": -125},
                    "high": {"latitude": 50, "longitude": -119},
                }
            },
        },
        separators=(",", ":"),
    ).encode()


def place(
    identifier: str,
    *,
    address: str = "Washington State Ferry Terminal",
    primary: str = "Ferry Terminal",
    secondary: str | None = "Washington",
) -> dict:
    """Create one provider response entry with only requested fields."""
    structured: dict[str, object] = {"mainText": {"text": primary}}
    if secondary is not None:
        structured["secondaryText"] = {"text": secondary}
    return {
        "placePrediction": {
            "placeId": identifier,
            "text": {"text": address},
            "structuredFormat": structured,
        }
    }
