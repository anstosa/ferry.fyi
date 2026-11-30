"""Verify real published files, validators and containment over one HTTP socket."""

import contextlib
import gzip
import json
import os
import select
import signal
import subprocess
import tempfile
import zlib
from http.client import HTTPConnection
from pathlib import Path


@contextlib.contextmanager
def listener(binary: Path, root: Path):
    """Run a local listener with one private temporary release directory."""
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env={"LC_ALL": "C", "FERRY_LOCAL_ASSET_ROOT": str(root)},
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
            # keep failures from leaving a file server running
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


def check(binary: Path) -> None:
    """Check streamed full and partial bytes before and after a release rename."""
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-assets-") as temp:
        fixture = Path(temp)
        root = fixture / "current"
        assets = root / "assets"
        assets.mkdir(parents=True)
        body = bytes(range(256)) * 512
        path = "/assets/committed.bin"
        (assets / "committed.bin").write_bytes(body)
        script = b"const selected = 'published';\n" * 8_000
        (assets / "packed.js").write_bytes(script)
        (assets / "empty.txt").touch()
        (assets / ".hidden").write_bytes(b"hidden fixture")
        (fixture / "outside.txt").write_bytes(b"outside fixture")
        (assets / "ignored-link.txt").symlink_to(fixture / "outside.txt")
        (assets / "ignored-directory").symlink_to(fixture)
        os.mkfifo(assets / "ignored-pipe")
        (root / "openapi.json").write_text('{"openapi": "fixture release"}')
        (root / "static").mkdir()
        (root / "static" / "openapi.json").write_text('{"openapi": "fallback release"}')
        os.utime(assets / "committed.bin", ns=(1_750_000_000_000_900_000,) * 2)

        with (
            listener(binary, root) as port,
            contextlib.closing(HTTPConnection("127.0.0.1", port, timeout=4)) as http,
        ):
            http.request("GET", path)
            response = http.getresponse()
            assert response.status == 200 and response.read() == body
            assert response.getheader("Content-Length") == str(len(body))
            assert response.getheader("Accept-Ranges") == "bytes"
            assert (
                response.getheader("Cache-Control")
                == "public, max-age=31536000, immutable"
            )
            assert response.getheader("Content-Type") == "application/octet-stream"
            assert response.getheader("Transfer-Encoding") is None
            modified = response.getheader("Last-Modified")
            etag = response.getheader("ETag")
            assert etag == f'W/"{len(body):x}-{1_750_000_000_001:x}"'
            assert modified == "Sun, 15 Jun 2025 15:06:40 GMT"
            socket = http.sock

            start, stop = 8_000, 52_000
            partial = {"Range": f"bytes={start}-{stop}", "If-Range": modified}
            for method in ("GET", "HEAD"):
                http.request(method, path, headers=partial)
                response = http.getresponse()
                length = stop - start + 1
                assert response.status == 206
                assert response.getheader("Content-Length") == str(length)
                assert (
                    response.getheader("Content-Range")
                    == f"bytes {start}-{stop}/{len(body)}"
                )
                assert response.read() == (
                    body[start : stop + 1] if method == "GET" else b""
                )
                assert http.sock is socket

            for header, value in (
                ("If-Modified-Since", modified),
                ("If-None-Match", etag),
            ):
                http.request("GET", path, headers={header: value, "Range": "bytes=0-5"})
                response = http.getresponse()
                assert response.status == 304 and response.read() == b""
                assert response.getheader("ETag") == etag
                assert response.getheader("Content-Length") is None

            http.request(
                "HEAD",
                path,
                headers={"If-Unmodified-Since": "Fri, 13 Jun 2025 15:06:40 GMT"},
            )
            response = http.getresponse()
            assert response.status == 412 and response.read() == b""
            assert response.getheader("Content-Range") is None
            assert response.getheader("ETag") == etag

            http.request("GET", path, headers={"Range": "bytes=999999-"})
            response = http.getresponse()
            assert (
                response.status == 416
                and b"<pre>Range Not Satisfiable</pre>" in response.read()
            )
            assert response.getheader("Content-Range") == f"bytes */{len(body)}"
            assert response.getheader("ETag") == etag
            assert http.sock is socket

            for offer, coding, decode in (
                ("gzip, br", "gzip", gzip.decompress),
                ("deflate", "deflate", zlib.decompress),
            ):
                http.request(
                    "GET", "/assets/packed.js", headers={"Accept-Encoding": offer}
                )
                response = http.getresponse()
                assert response.status == 200 and decode(response.read()) == script
                assert response.getheader("Content-Encoding") == coding
                assert response.getheader("Vary") == "Accept-Encoding"
                assert response.getheader("Content-Length") is None
                assert response.getheader("Transfer-Encoding") == "chunked"
                assert http.sock is socket

            http.request(
                "HEAD", "/assets/packed.js", headers={"Accept-Encoding": "gzip"}
            )
            response = http.getresponse()
            assert response.status == 200 and response.read() == b""
            assert response.getheader("Content-Encoding") is None
            assert response.getheader("Vary") == "Accept-Encoding"
            assert response.getheader("Content-Length") == str(len(script))

            http.request("GET", "/assets?version=1")
            response = http.getresponse()
            assert response.status == 301 and response.read()
            assert response.getheader("Location") == "/assets/?version=1"

            http.request("GET", "/openapi.json")
            response = http.getresponse()
            assert response.status == 200
            assert json.loads(response.read())["openapi"] == "fixture release"
            assert response.getheader("RateLimit-Policy")
            assert response.getheader("ETag").startswith('"')

            http.request("GET", "/assets/empty.txt")
            response = http.getresponse()
            assert response.status == 200 and response.read() == b""
            assert response.getheader("Content-Length") == "0"

            for missing in (
                "/assets/ignored-link.txt",
                "/assets/ignored-directory/outside.txt",
                "/assets/ignored-pipe",
                "/assets/.hidden",
            ):
                http.request("GET", missing)
                response = http.getresponse()
                assert response.status == 503 and response.read() == b""

            # an operator replacing the release path cannot change the directory already held
            root.rename(fixture / "released")
            assets.mkdir(parents=True)
            (assets / "committed.bin").write_bytes(b"different release")
            http.request("GET", path)
            response = http.getresponse()
            assert response.status == 200 and response.read() == body
            assert http.sock is socket
    print(
        "Published asset socket smoke: complete streams, ranges, validators, and release containment passed"
    )
