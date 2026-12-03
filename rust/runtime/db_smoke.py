"""Exercise the real PostgreSQL client against a bounded local protocol fixture."""

import concurrent.futures
import contextlib
import http.client
import select
import signal
import socketserver
import struct
import subprocess
import threading
import time
from pathlib import Path

ROW_DESCRIPTION = b"\x00\x01?column?\0" + struct.pack("!IhIhih", 0, 0, 23, 4, -1, 0)
DATA_ROW = struct.pack("!HI", 1, 1) + b"1"


def message(tag: bytes, payload: bytes) -> bytes:
    """Frame a normal PostgreSQL server message."""
    return tag + struct.pack("!I", len(payload) + 4) + payload


class ProtocolServer(socketserver.ThreadingTCPServer):
    """Capture only the fixture command and connection lifecycle."""

    daemon_threads = True

    def __init__(self, mode: str):
        self.mode = mode
        self.count_lock = threading.Lock()
        self.connection_count = 0
        self.query_count = 0
        self.failure: BaseException | None = None
        self.query_seen = threading.Event()
        self.release_query = threading.Event()
        self.disconnected = threading.Event()
        self.terminated = threading.Event()
        super().__init__(("127.0.0.1", 0), ProtocolConnection)

    def counts(self) -> tuple[int, int]:
        """Observe physical connections separately from SQL request count."""
        with self.count_lock:
            return self.connection_count, self.query_count


class ProtocolConnection(socketserver.StreamRequestHandler):
    """Reply only to the intended startup and read-only query."""

    def handle(self) -> None:
        """Stop on EOF or after one graceful PostgreSQL Terminate."""
        self.connection.settimeout(8)
        try:
            self.serve_protocol()
        except (AssertionError, OSError, struct.error) as failure:
            self.server.failure = failure
        finally:
            self.server.disconnected.set()

    def serve_protocol(self) -> None:
        """Limit all reads and refuse statements other than the exact probe."""
        initial = self.rfile.read(4)
        assert len(initial) == 4
        length = struct.unpack("!I", initial)[0]
        assert 8 <= length <= 2048
        startup = self.rfile.read(length - 4)
        assert startup[:4] == struct.pack("!I", 196608)
        assert b"user\0fixture\0" in startup and b"database\0fixture\0" in startup
        with self.server.count_lock:
            self.server.connection_count += 1
        self.wfile.write(
            message(b"R", struct.pack("!I", 0))
            + message(b"K", struct.pack("!II", 42, 1))
            + message(b"Z", b"I")
        )
        # expect only a simple query or a normal lease termination
        while tag := self.rfile.read(1):
            length = struct.unpack("!I", self.rfile.read(4))[0]
            assert 4 <= length <= 128
            payload = self.rfile.read(length - 4)
            if tag == b"X":
                assert not payload
                self.server.terminated.set()
                return
            assert tag == b"Q" and payload == b"SELECT 1\0"
            with self.server.count_lock:
                self.server.query_count += 1
            self.server.query_seen.set()
            if self.server.mode == "hold":
                # the adapter should close the socket when its deadline expires
                assert not self.rfile.read(1)
                return
            if self.server.mode == "error":
                self.wfile.write(
                    message(b"E", b"SERROR\0CXX000\0Mfixture failure\0\0")
                    + message(b"Z", b"I")
                )
                continue
            assert self.server.release_query.wait(4)
            self.wfile.write(
                message(b"T", ROW_DESCRIPTION)
                + message(b"D", DATA_ROW)
                + message(b"C", b"SELECT 1\0")
                + message(b"Z", b"I")
            )


@contextlib.contextmanager
def postgres_fixture(mode: str):
    """Serve the fixture on an ephemeral loopback port without credentials."""
    with ProtocolServer(mode) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join(timeout=2)
            assert server.failure is None, server.failure


@contextlib.contextmanager
def application(binary: Path, database: ProtocolServer):
    """Launch the real Rust binary with only its synthetic local connection address."""
    pg_port = database.server_address[1]
    dsn = f"postgresql://fixture@127.0.0.1:{pg_port}/fixture?sslmode=disable"
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
        stdout=subprocess.PIPE,
        text=True,
    ) as server:
        try:
            assert server.stdout is not None
            assert select.select([server.stdout], [], [], 4)[0]
            address = server.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:"), address
            yield int(address.rsplit(":", 1)[1])
            server.send_signal(signal.SIGTERM)
            assert server.wait(timeout=5) == 0
        finally:
            # clean up even when an HTTP or protocol assertion fails
            if server.poll() is None:
                server.kill()
                server.wait(timeout=5)


def request(port: int, path: str) -> tuple[int, bytes, str | None]:
    """Make one real HTTP request without following redirects."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
    try:
        connection.request("GET", path)
        response = connection.getresponse()
        return response.status, response.read(), response.getheader("Retry-After")
    finally:
        connection.close()


def check(binary: Path) -> None:
    """Prove coalescing, session reuse, fail-closed health and bounded timeout."""
    with postgres_fixture("ok") as database:
        with application(binary, database) as port:
            # the initiator can abandon its HTTP connection without canceling the shared probe
            first = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
            try:
                first.request("GET", "/readyz")
                assert database.query_seen.wait(3)
            finally:
                first.close()
            with concurrent.futures.ThreadPoolExecutor(max_workers=4) as parallel:
                responses = [
                    parallel.submit(request, port, "/readyz") for _ in range(4)
                ]
                assert request(port, "/healthz") == (200, b"ok", None)
                assert not concurrent.futures.wait(responses, timeout=0.1).done
                database.release_query.set()
                assert [response.result(timeout=4) for response in responses] == [
                    (200, b"ready", None)
                ] * 4
            assert request(port, "/readyz") == (200, b"ready", None)
            assert database.counts() == (1, 1)
            # expire the application cache, then verify reuse of the same physical TCP session
            time.sleep(5.1)
            assert request(port, "/readyz") == (200, b"ready", None)
            assert database.counts() == (1, 2)
        assert database.terminated.wait(2)

    for mode in ("error", "hold"):
        with postgres_fixture(mode) as database, application(binary, database) as port:
            started = time.monotonic()
            assert request(port, "/readyz") == (503, b"not ready", "5")
            elapsed = time.monotonic() - started
            if mode == "hold":
                assert 1.3 <= elapsed < 3, elapsed
            assert database.disconnected.wait(2)
            assert request(port, "/healthz") == (200, b"ok", None)
            assert request(port, "/readyz") == (503, b"not ready", "5")
            assert database.counts() == (1, 1)

    for dsn in (
        "postgresql://fixture:secret-canary@192.0.2.1/fixture?sslmode=disable",
        "postgresql://fixture:secret-canary@localhost/fixture?sslmode=disable",
        "postgresql://fixture:secret-canary@127.0.0.1/fixture?sslmode=require",
        "postgresql://fixture:secret-canary@127.0.0.1/fixture?sslmode=disable&hostaddr=192.0.2.1",
    ):
        denied = subprocess.run(
            [binary, "127.0.0.1:0"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            capture_output=True,
            timeout=4,
            check=False,
        )
        assert denied.returncode != 0 and not denied.stdout
        assert b"secret-canary" not in denied.stderr
    print(
        "PostgreSQL client smoke: shared SELECT 1, session reuse, SQL failure, deadline, host guard and shutdown passed"
    )
