"""Exercise the linked Rust transport over actual loopback HTTP connections."""

import gzip
import http.client
import json
import shutil
import signal
import subprocess
import zlib
from pathlib import Path
from socket import create_connection


def request_coding_samples() -> dict[str, tuple[bytes, bytes]]:
    """Use the installed Node codecs to independently create bounded wire fixtures."""
    node = shutil.which("node")
    assert node is not None, "node is required for encoding parity"
    result = subprocess.run(
        [
            node,
            "-e",
            """
            const zlib = require("node:zlib");
            const samples = {};
            for (const [name, compress] of [
              ["br", zlib.brotliCompressSync],
              ["zstd", zlib.zstdCompressSync],
            ]) {
              samples[name] = [
                compress(Buffer.from('\ufeff{"label":"🚢"}', "utf16le")).toString("hex"),
                compress(Buffer.alloc(105 * 1024, 32)).toString("hex"),
              ];
            }
            console.log(JSON.stringify(samples));
            """,
        ],
        env={"LC_ALL": "C"},
        capture_output=True,
        text=True,
        check=True,
        timeout=10,
    )
    return {
        name: (bytes.fromhex(pair[0]), bytes.fromhex(pair[1]))
        for name, pair in json.loads(result.stdout).items()
    }


def check_parser_codings(connection: http.client.HTTPConnection) -> None:
    """Verify the common parser completes or rejects concrete Unicode and compressed inputs."""
    good = ' {"name":"Ferry 🚢"}'
    cases = [
        ("identity", "UTF-16", good.encode("utf-16be"), 404, "api_not_found"),
        ("identity", "utf--32le", good.encode("utf-32le"), 404, "api_not_found"),
        ("identity", "utf-32", good.encode("utf-32be"), 404, "api_not_found"),
        ("identity", "utf-7", good.encode("utf-7"), 404, "api_not_found"),
        ("identity", "utf-7-imap", b'{"name":"Ferry &2D3eog-"}', 404, "api_not_found"),
        ("identity", "utf-8", b'{"label":"\xff"}', 404, "api_not_found"),
        ("identity", "utf-8", b"\xef\xbb\xbf\xef\xbb\xbf{}", 400, "invalid_request"),
        ("identity", "utf-unrecognized", b"{}", 415, "unsupported_media_type"),
    ]
    for coding, (encoded, oversized) in request_coding_samples().items():
        cases.extend(
            (
                (coding, "utf-16le", encoded, 404, "api_not_found"),
                (coding, "utf-16le", encoded[:-1], 400, "invalid_request"),
                (coding, "utf-8", oversized, 413, "payload_too_large"),
            )
        )
    existing = connection.sock
    for coding, charset, body, status, error in cases:
        connection.request(
            "POST",
            "/api/features",
            body=body,
            headers={
                "Content-Type": f'application/json; charset="{charset}"',
                "Content-Encoding": coding,
            },
        )
        result = connection.getresponse()
        assert result.status == status, (coding, charset, result.status, result.read())
        assert json.loads(result.read())["body"]["error"] == error
        assert connection.sock is existing


def check_drain(server: subprocess.Popen, port: int) -> None:
    """Close an idle socket without dropping an already-admitted upload."""
    idle = http.client.HTTPConnection("127.0.0.1", port, timeout=1)
    try:
        idle.request("GET", "/healthz")
        response = idle.getresponse()
        assert response.status == 200 and response.read() == b"ok"
        assert idle.sock is not None
        with create_connection(("127.0.0.1", port), timeout=2) as active:
            active.sendall(
                b"POST /api/not-registered HTTP/1.1\r\nHost: 127.0.0.1\r\n"
                b"Content-Length: 2\r\nContent-Type: application/json\r\n"
                b"Expect: 100-continue\r\n\r\n"
            )
            interim = b""
            # the interim response proves that the request already owns the body reader
            while b"\r\n\r\n" not in interim:
                chunk = active.recv(128)
                assert chunk and len(interim) < 128
                interim += chunk
            assert interim == b"HTTP/1.1 100 Continue\r\n\r\n"

            server.send_signal(signal.SIGTERM)
            assert idle.sock.recv(1) == b"", "idle keep-alive survived drain"
            active.sendall(b"{}")
            result = http.client.HTTPResponse(active)
            result.begin()
            assert result.status == 404
            assert json.loads(result.read())["body"]["error"] == "api_not_found"
            assert active.recv(1) == b"", "drained socket accepted keep-alive"
        assert server.wait(timeout=5) == 0
    finally:
        idle.close()


def check_camera_mount(connection: http.client.HTTPConnection) -> None:
    """check the bare camera error and child availability boundary."""
    connection.request("GET", "/api/cameras")
    response = connection.getresponse()
    body = response.read()
    assert response.status == 404, (response.status, body)
    payload = json.loads(body)
    assert payload["body"] == {"error": "api_not_found"}
    assert isinstance(payload["wsfStatus"]["offline"], bool)
    assert response.getheader("Content-Type") == "application/json; charset=utf-8"
    assert response.getheader("Cache-Control") == "no-store"
    assert response.getheader("Access-Control-Allow-Origin") == "*"
    assert response.getheader("RateLimit")

    connection.request("HEAD", "/api/cameras")
    head = connection.getresponse()
    assert head.status == 404 and head.read() == b""
    assert head.getheader("Content-Length") == str(len(body))
    assert head.getheader("Content-Type") == response.getheader("Content-Type")
    assert head.getheader("Cache-Control") == "no-store"

    # preserve public camera preflight
    connection.request("OPTIONS", "/api/cameras")
    options = connection.getresponse()
    assert options.status == 204 and options.read() == b""
    assert options.getheader("Access-Control-Allow-Origin") == "*"

    # the cold listener has no configured line detection owner
    connection.request("GET", "/api/cameras/line-detection")
    child = connection.getresponse()
    assert child.status == 503 and child.read() == b""


def check(binary: Path) -> None:
    """Check probes, automatic methods, route errors, and controlled shutdown."""
    with subprocess.Popen(
        [binary, "127.0.0.1:0"], env={"LC_ALL": "C"}, stdout=subprocess.PIPE, text=True
    ) as server:
        try:
            assert server.stdout is not None
            address = server.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:"), address
            port = int(address.rsplit(":", 1)[1])
            connection = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
            try:
                # all bodyless requests reuse the same socket through distinct owners
                connection.request("GET", "/healthz")
                result = connection.getresponse()
                assert result.status == 200 and result.read() == b"ok"
                assert result.getheader("X-Content-Type-Options") == "nosniff"
                socket = connection.sock

                connection.request("HEAD", "/healthz")
                result = connection.getresponse()
                assert result.status == 200 and result.read() == b""
                assert result.getheader("Content-Length") == "2"
                assert socket is connection.sock and socket is not None

                connection.request("GET", "/readyz")
                result = connection.getresponse()
                assert result.status == 503 and result.read() == b"not ready"
                assert result.getheader("Retry-After") == "5"

                connection.request("OPTIONS", "/api/features/me")
                result = connection.getresponse()
                assert result.status == 200 and result.read() == b"GET, HEAD"
                assert result.getheader("Allow") == "GET, HEAD"

                connection.request("OPTIONS", "/api/terminals")
                result = connection.getresponse()
                assert result.status == 204 and result.read() == b""
                assert result.getheader("Access-Control-Allow-Origin") == "*"

                connection.request("GET", "/api/features/me")
                result = connection.getresponse()
                assert result.status == 503 and result.read() == b""

                check_camera_mount(connection)

                connection.request("GET", "/.well-known/assetlinks.json")
                result = connection.getresponse()
                assert result.status == 200 and isinstance(
                    json.loads(result.read()), list
                )
                etag = result.getheader("ETag")
                assert etag and result.getheader("RateLimit-Policy")

                connection.request(
                    "GET",
                    "/.well-known/assetlinks.json",
                    headers={"If-None-Match": etag},
                )
                result = connection.getresponse()
                assert result.status == 304 and result.read() == b""

                connection.request("GET", "/openapi.json")
                result = connection.getresponse()
                assert result.status == 200 and json.loads(result.read())["openapi"]

                connection.request("GET", "/.well-known/security.txt")
                result = connection.getresponse()
                assert result.status == 200 and b"Contact:" in result.read()

                # a cold publisher has no live freshness timestamp and does not trigger a refresh
                connection.request("GET", "/api/terminals/bulletins/freshness")
                result = connection.getresponse()
                assert result.status == 200
                assert json.loads(result.read())["body"] == {"sourceUpdatedAt": None}
                assert result.getheader("Cache-Control") == "no-store"

                connection.request("HEAD", "/api/terminals/bulletins/freshness")
                result = connection.getresponse()
                assert result.status == 200 and result.read() == b""
                assert int(result.getheader("Content-Length")) > 0

                connection.request(
                    "POST",
                    "/api/not-registered",
                    body=b"{}",
                    headers={"Content-Type": "application/json"},
                )
                result = connection.getresponse()
                assert result.status == 404
                assert json.loads(result.read())["body"]["error"] == "api_not_found"

                connection.request(
                    "POST",
                    "/api/not-registered",
                    body=b"{",
                    headers={"Content-Type": "application/json"},
                )
                result = connection.getresponse()
                assert result.status == 400
                assert json.loads(result.read())["body"]["error"] == "invalid_request"
                assert socket is connection.sock

                connection.request(
                    "POST",
                    "/api/user",
                    body=b"{}",
                    headers={"Content-Type": "application/json"},
                )
                result = connection.getresponse()
                assert result.status == 503 and result.read() == b""
                assert socket is connection.sock

                connection.request(
                    "POST",
                    "/api/not-registered",
                    body=b" " * (104 * 1024),
                    headers={"Content-Type": "application/json"},
                )
                result = connection.getresponse()
                assert result.status == 413
                assert json.loads(result.read())["body"]["error"] == "payload_too_large"

                encoded = gzip.compress(b"{}", mtime=0)
                bad_crc = encoded[:-8] + bytes([encoded[-8] ^ 1]) + encoded[-7:]
                split = gzip.compress(b"{", mtime=0) + gzip.compress(b"}", mtime=0)
                # the body limit applies to decoded bytes, with framing still owned by Hyper
                for coding, body, status, error in (
                    ("gzip", encoded, 404, "api_not_found"),
                    ("deflate", zlib.compress(b"{}") + b"tail", 404, "api_not_found"),
                    ("gzip", split, 404, "api_not_found"),
                    ("gzip", encoded + b"\x00tail", 404, "api_not_found"),
                    ("gzip", encoded[:-1], 400, "invalid_request"),
                    ("gzip", bad_crc, 400, "invalid_request"),
                    (
                        "gzip",
                        gzip.compress(b" " * (105 * 1024), mtime=0),
                        413,
                        "payload_too_large",
                    ),
                    ("unknown", encoded, 415, "unsupported_media_type"),
                ):
                    connection.request(
                        "POST",
                        "/api/not-registered",
                        body=body,
                        headers={
                            "Content-Type": "application/json",
                            "Content-Encoding": coding,
                        },
                    )
                    result = connection.getresponse()
                    assert result.status == status, (coding, result.status)
                    assert json.loads(result.read())["body"]["error"] == error
                    assert socket is connection.sock

                check_parser_codings(connection)

                connection.request("POST", "/api/user", body=b" " * (136 * 1024))
                result = connection.getresponse()
                assert result.status == 413 and result.read() == b""
                assert result.getheader("Connection") == "close"
            finally:
                connection.close()
            # health is selected from the head and does not wait for an upload
            with create_connection(("127.0.0.1", port), timeout=2) as pending:
                pending.sendall(
                    b"GET /healthz HTTP/1.1\r\nHost: 127.0.0.1\r\n"
                    b"Content-Length: 200000\r\nExpect: 100-continue\r\n\r\n"
                )
                result = http.client.HTTPResponse(pending)
                result.begin()
                assert result.status == 200 and result.read() == b"ok"
                assert result.getheader("Connection") == "close"
            check_drain(server, port)
        finally:
            # a failed assertion never leaves a test endpoint running
            if server.poll() is None:
                server.kill()
                server.wait(timeout=5)
    print(
        "Rust loopback HTTP smoke: camera mount, framing, health-before-body, and graceful drain passed"
    )
