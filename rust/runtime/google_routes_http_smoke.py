"""Verify canonical Routes provider wiring and billing against marked PostgreSQL and TLS."""

import http.server
import json
import runpy
import ssl
import subprocess
import tempfile
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent


def check(binary: Path) -> None:
    """Confirm the paid request is only sent after the attempt is durable."""
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    usage = runpy.run_path(str(HERE / "google_usage_sql_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    calls: list[dict] = []

    with (
        feature["database"](prepare=usage["migrate"]) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-google-routes-"
        ) as temp,
    ):

        def counts() -> str:
            """Read only the fixture's aggregate computeRoutes counters."""
            return feature["sql"](
                container,
                """
                SELECT "attemptCount"::text || ':' || "successCount"::text
                    FROM "GoogleRoutesUsageMonths"
                    WHERE "sku" = 'compute_routes_pro';
                """,
            )

        class Routes(http.server.BaseHTTPRequestHandler):
            """Respond only to the exact synthetic Google Routes provider request."""

            protocol_version = "HTTP/1.1"

            def log_message(self, *_args: object) -> None:
                """Do not log a routing query or usage identifier."""

            def do_POST(self) -> None:
                """Check request fields, accounting order, and independent client authority."""
                assert self.path == "/directions/v2:computeRoutes"
                assert self.headers["Host"] == "routes.googleapis.com"
                assert self.headers["X-Goog-Api-Key"] == "disposable-routes-fixture"
                assert "routes.duration" in self.headers["X-Goog-FieldMask"]
                assert "geocodingResults.origin" not in self.headers["X-Goog-FieldMask"]
                assert counts() == "1:0"
                calls.append(
                    json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                )
                output = json.dumps(
                    {
                        "routes": [
                            {
                                "duration": "210s",
                                "legs": [
                                    {
                                        "steps": [
                                            {
                                                "navigationInstruction": {
                                                    "maneuver": "FERRY"
                                                }
                                            }
                                        ]
                                    }
                                ],
                            },
                            {
                                "duration": "600.1s",
                                "staticDuration": "540s",
                                "legs": [{"steps": [{"travelMode": "DRIVE"}]}],
                            },
                        ],
                    },
                    separators=(",", ":"),
                ).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(output)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(output)

        folder = Path(temp)
        certificates(folder, "DNS:routes.googleapis.com")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        context.set_alpn_protocols(["http/1.1"])
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Routes) as server:
            server.socket = context.wrap_socket(server.socket, server_side=True)
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                command = subprocess.run(
                    [binary, "--verify-disposable-google-routes-transport"],
                    env={
                        "LC_ALL": "C",
                        "FERRY_LOCAL_DATABASE_URL": dsn,
                        "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_ENDPOINT": f"127.0.0.1:{server.server_port}",
                        "FERRY_LOCAL_GOOGLE_ROUTES_FIXTURE_CA": str(folder / "ca.crt"),
                    },
                    capture_output=True,
                    check=False,
                    text=True,
                    timeout=12,
                )
                assert command.returncode == 0, command.stderr
            finally:
                server.shutdown()
                worker.join(timeout=4)
                assert not worker.is_alive()
        assert counts() == "1:1"
        assert calls == [
            {
                "destination": {
                    "location": {"latLng": {"latitude": 47.8, "longitude": -122.4}}
                },
                "origin": {
                    "location": {"latLng": {"latitude": 47.7, "longitude": -122.3}}
                },
                "routeModifiers": {"avoidFerries": True},
                "routingPreference": "TRAFFIC_AWARE",
                "travelMode": "DRIVE",
            }
        ]
    print(
        "Google Routes HTTPS: fixed host, committed attempt, land-only routing, response settlement passed"
    )
