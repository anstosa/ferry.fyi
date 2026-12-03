"""Check the production HTTP policy over verified local TLS and plaintext sockets."""

import contextlib
import gzip
import runpy
import select
import signal
import ssl
import subprocess
import tempfile
from http.client import HTTPConnection, HTTPSConnection
from pathlib import Path

HERE = Path(__file__).resolve().parent


@contextlib.contextmanager
def listener(binary: Path, credentials: dict[str, str]):
    """Run only the Rust loopback listener; allow no external TLS or database settings."""
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env={"LC_ALL": "C", "FERRY_LOCAL_PRODUCTION_HTTP": "1", **credentials},
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 4)[0]
            address = process.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:"), address
            yield int(address.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=5) == 0
        finally:
            # retain ownership of any listener created by a failing case
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


def check(binary: Path) -> None:
    """Confirm that HSTS and redirect precedence are driven only by real transport."""
    with (
        listener(binary, {}) as port,
        contextlib.closing(HTTPConnection("127.0.0.1", port, timeout=4)) as http,
    ):
        http.request("GET", "/healthz")
        response = http.getresponse()
        assert response.status == 200 and response.read() == b"ok"
        assert response.getheader("Strict-Transport-Security") is None
        http.request(
            "GET",
            "/about?mode=plain",
            headers={
                "Host": "ferry.fyi",
                "X-Forwarded-Proto": "https",
            },
        )
        response = http.getresponse()
        assert response.status == 301 and response.read()
        assert response.getheader("Location") == "https://ferry.fyi/about?mode=plain"
        assert response.getheader("Strict-Transport-Security") is None

    fixture = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-http-tls-"
    ) as scratch:
        folder = Path(scratch)
        fixture["certificates"](folder)
        credentials = {
            "FERRY_LOCAL_HTTPS_CERT": str(folder / "server.crt"),
            "FERRY_LOCAL_HTTPS_KEY": str(folder / "server.key"),
        }
        with listener(binary, credentials) as port:
            context = ssl.create_default_context(cafile=str(folder / "ca.crt"))
            context.set_alpn_protocols(["h2", "http/1.1"])
            with contextlib.closing(
                HTTPSConnection("127.0.0.1", port, context=context, timeout=4)
            ) as http:
                http.request("GET", "/openapi.json")
                response = http.getresponse()
                assert response.status == 200 and response.read()
                assert (
                    response.getheader("Strict-Transport-Security")
                    == "max-age=15552000"
                )
                assert response.getheader("X-Frame-Options") == "DENY"
                assert http.sock.selected_alpn_protocol() == "http/1.1"
                http.request("OPTIONS", "/api/features/me")
                response = http.getresponse()
                assert response.status == 200 and response.read() == b"GET, HEAD"
                # the production web body owner appears before static document delivery
                http.request(
                    "GET",
                    "/openapi.json",
                    body=b"{",
                    headers={"Content-Type": "application/json"},
                )
                response = http.getresponse()
                assert (
                    response.status == 400
                    and b"<pre>Bad Request</pre>" in response.read()
                )
                http.request(
                    "GET",
                    "/openapi.json",
                    body=gzip.compress(b"{}"),
                    headers={
                        "Content-Type": "application/json",
                        "Content-Encoding": "gzip",
                    },
                )
                response = http.getresponse()
                assert response.status == 200 and b'"openapi"' in response.read()

            wrong = ssl.create_default_context(cafile=str(folder / "other.crt"))
            with contextlib.closing(
                HTTPSConnection("127.0.0.1", port, context=wrong, timeout=4)
            ) as http:
                try:
                    http.request("GET", "/healthz")
                except ssl.SSLCertVerificationError:
                    pass
                else:
                    raise AssertionError("untrusted HTTPS certificate was accepted")
    print(
        "HTTPS socket smoke: verified TLS, HTTP/1 ALPN, HSTS, health ordering, and forwarded-header refusal passed"
    )
