"""Exercise synthetic Auth0 discovery, JWKS, RS256, and claims over local HTTPS."""

import http.server
import json
import runpy
import ssl
import subprocess
import tempfile
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
HOST = "fixture-auth0.invalid"
ISSUER = f"https://{HOST}/"
DISCOVERY_PATH = "/.well-known/openid-configuration"
JWKS_PATH = "/.well-known/jwks.json"
JWKS_URL = f"https://{HOST}{JWKS_PATH}"
PRIVATE_CANARY = "private-auth0-fixture-canary"
MODULUS = (
    "sYrOPhceCx-yj5svIcveEt1po6iPbHnfw-GDnAwWI77tp9ICcyGqImC-8UICAA0S"
    "g3M7D0lCLCux6NJ28oIIMW3jfxnYCNKWpg_95SJLy4Ec8YkDshNXTzw46oKJkmn1"
    "OTUnsZR9vZeid7ftJHrPRNt-FdRFIrVRvd7deEZxkTe8YMSf9BUJ1Yx83ZMgVdf1"
    "eMAB_tVP9aIlb_lUhUH32FazxacJOfxkJE7nIk_hlxXO6ZKLnVvfv_ubkk1pBPByo"
    "EGlxw6QtvAEaBtsEQYu3VMTa9bolm8pQT_H1zE7yuIc5FCgQTW7oGfqzMjmAXhgGW"
    "8P2EJv2QCsmySXmzpSNw"
)


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire independent TLS handlers without delaying fixture shutdown."""

    daemon_threads = True


def check(binary: Path) -> None:
    """Verify physical discovery, origin custody, rotation, unknown key, and TLS trust."""
    observed: list[tuple[str, str | None, str | None, str | None]] = []
    state = {"mode": "valid"}

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve fixed metadata and public keys selected by the test-owned mode."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep fixture paths and documents out of diagnostics."""

        def do_GET(self) -> None:
            """Return only the canonical metadata and JWKS resources."""
            observed.append(
                (
                    self.path,
                    self.headers.get("Host"),
                    self.headers.get("Accept"),
                    self.headers.get("Accept-Encoding"),
                )
            )
            # discovery varies only to prove alien JWKS rejection before a second request
            if self.path == DISCOVERY_PATH:
                jwks_uri = (
                    "https://alien.invalid/jwks.json"
                    if state["mode"] == "alien"
                    else JWKS_URL
                )
                self.send_json(
                    200,
                    {
                        "issuer": ISSUER,
                        "jwks_uri": jwks_uri,
                        "authorization_endpoint": f"https://{HOST}/authorize",
                        "fixture_detail": PRIVATE_CANARY,
                    },
                )
                return
            # the unknown-key run omits the exact current key but preserves rotation shape
            if self.path == JWKS_PATH:
                keys = [
                    {
                        "kty": "EC",
                        "kid": "fixture-old",
                        "use": "sig",
                        "alg": "ES256",
                        "crv": "P-256",
                        "x": "AQ",
                        "y": "Ag",
                    }
                ]
                if state["mode"] == "valid":
                    keys.append(
                        {
                            "kty": "RSA",
                            "kid": "fixture-2026",
                            "use": "sig",
                            "alg": "RS256",
                            "n": MODULUS,
                            "e": "AQAB",
                            "x5t": PRIVATE_CANARY,
                        }
                    )
                self.send_json(200, {"keys": keys})
                return
            self.send_json(404, {"error": PRIVATE_CANARY})

        def send_json(self, status: int, payload: object) -> None:
            """Send one compact, completely framed JSON response."""
            body = json.dumps(payload, separators=(",", ":")).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # failed peers intentionally retire the TLS connection first
                return

    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-auth0-") as temp:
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
                command = [binary, "--verify-disposable-auth0-fixture"]
                environment = {
                    "LC_ALL": "C",
                    "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{server.server_port}"
                    ),
                    "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(folder / "ca.crt"),
                }
                accepted = subprocess.run(
                    command,
                    env=environment,
                    capture_output=True,
                    check=True,
                    timeout=5,
                )
                assert (
                    not accepted.stdout
                    and PRIVATE_CANARY.encode() not in accepted.stderr
                )

                state["mode"] = "alien"
                alien = subprocess.run(
                    command,
                    env=environment,
                    capture_output=True,
                    check=False,
                    timeout=5,
                )
                assert alien.returncode != 0 and not alien.stdout
                assert PRIVATE_CANARY.encode() not in alien.stderr

                state["mode"] = "unknown"
                unknown = subprocess.run(
                    command,
                    env=environment,
                    capture_output=True,
                    check=False,
                    timeout=5,
                )
                assert unknown.returncode != 0 and not unknown.stdout
                assert PRIVATE_CANARY.encode() not in unknown.stderr

                before_refused = len(observed)
                refused = subprocess.run(
                    command,
                    env={
                        **environment,
                        "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(folder / "other.crt"),
                    },
                    capture_output=True,
                    check=False,
                    timeout=5,
                )
                assert refused.returncode != 0 and not refused.stdout
                assert PRIVATE_CANARY.encode() not in refused.stderr
                assert len(observed) == before_refused
            finally:
                server.shutdown()
                worker.join(timeout=2)
            assert not worker.is_alive()

    request = (DISCOVERY_PATH, HOST, "application/json", "identity")
    jwks = (JWKS_PATH, HOST, "application/json", "identity")
    expected = [
        request,
        jwks,
        request,
        jwks,
        request,
        jwks,
        request,
        request,
        jwks,
    ]
    assert observed == expected, (observed, expected)
    print(
        "Auth0 HTTPS fixture: production and fixture discovery, rotated JWKS selection, "
        "RS256 claims, unknown-kid refresh cooldown, alien URL rejection, and wrong CA passed"
    )
