"""Prove local web readiness gates an inert tunnel peer without scheduler work."""

import contextlib
import http.client
import runpy
import select
import signal
import socket
import subprocess
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
DB_FIXTURE = runpy.run_path(str(HERE / "db_smoke.py"))


def request(port: int, path: str) -> tuple[int, bytes]:
    """Read one actual Rust response over a new loopback connection."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=4)
    try:
        connection.request("GET", path, headers={"Connection": "close"})
        response = connection.getresponse()
        return response.status, response.read()
    finally:
        connection.close()


def connection_refused(port: int) -> bool:
    """Report whether one fresh peer is denied before HTTP admission."""
    peer = socket.socket()
    peer.settimeout(0.5)
    try:
        return peer.connect_ex(("127.0.0.1", port)) != 0
    finally:
        peer.close()


def response_unavailable(port: int) -> bool:
    """Require closure before any HTTP response can be admitted."""
    try:
        request(port, "/healthz")
    except (OSError, http.client.HTTPException):
        return True
    return False


def probe(binary: Path, target: str) -> bool:
    """Run the exact native command selected by the candidate task definition."""
    return (
        subprocess.run(
            [binary, "--probe-ready", target],
            env={"LC_ALL": "C"},
            capture_output=True,
            check=False,
            timeout=4,
        ).returncode
        == 0
    )


class InertTunnelPeer:
    """Open one test-only forwarding listener only after verified readiness."""

    def __init__(self, upstream_port: int):
        """Reserve an address without placing it in the listening state."""
        self.upstream_port = upstream_port
        self.listener = socket.socket()
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.bind(("127.0.0.1", 0))
        self.listener.settimeout(2)
        self.port = self.listener.getsockname()[1]
        self.worker: threading.Thread | None = None

    def open(self) -> None:
        """Admit exactly one test peer after the caller observed ready."""
        self.listener.listen(1)
        self.worker = threading.Thread(target=self.forward_once)
        self.worker.start()

    def forward_once(self) -> None:
        """Relay bytes without manufacturing an HTTP response."""
        client, _ = self.listener.accept()
        with (
            client,
            socket.create_connection(
                ("127.0.0.1", self.upstream_port), timeout=2
            ) as upstream,
        ):
            request_bytes = client.recv(4096)
            upstream.sendall(request_bytes)
            # the client requests connection close so eof terminates the relay
            while response := upstream.recv(4096):
                client.sendall(response)

    def close(self) -> None:
        """Withdraw peer admission and reap its sole relay."""
        self.listener.close()
        # join only a relay that was actually admitted
        if self.worker is not None:
            self.worker.join(timeout=2)
            assert not self.worker.is_alive()


@contextlib.contextmanager
def application(binary: Path, dsn: str | None = None):
    """Launch only the local Rust binary and expose its process and port."""
    environment = {"LC_ALL": "C"}
    # opt in to the disposable database only for the readiness scenario
    if dsn is not None:
        environment["FERRY_LOCAL_DATABASE_URL"] = dsn
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=environment,
        stdout=subprocess.PIPE,
        text=True,
    ) as server:
        try:
            assert server.stdout is not None
            assert select.select([server.stdout], [], [], 4)[0]
            address = server.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:"), address
            yield server, int(address.rsplit(":", 1)[1])
        finally:
            # a failed assertion never leaves a listener behind
            if server.poll() is None:
                server.kill()
                server.wait(timeout=5)


def check(binary: Path) -> None:
    """Prove health separation, database-gated admission, and terminal closure."""
    # liveness remains available before any database-backed readiness exists
    with application(binary) as (server, port):
        assert request(port, "/healthz") == (200, b"ok")
        assert request(port, "/readyz") == (503, b"not ready")
        assert not probe(binary, f"127.0.0.1:{port}")
        assert not probe(binary, "192.0.2.1:4040")
        server.send_signal(signal.SIGTERM)
        assert server.wait(timeout=5) == 0
        # a queued kernel handshake may survive close but cannot produce HTTP
        assert response_unavailable(port)

    with DB_FIXTURE["postgres_fixture"]("ok") as database:
        pg_port = database.server_address[1]
        dsn = f"postgresql://fixture@127.0.0.1:{pg_port}/fixture?sslmode=disable"
        with application(binary, dsn) as (server, port):
            gate = InertTunnelPeer(port)
            readiness: list[bool] = []

            def open_after_readiness() -> None:
                """Open the peer only after the real readiness request succeeds."""
                readiness.append(probe(binary, f"127.0.0.1:{port}"))
                # a non-200 response must never expose the peer
                if readiness == [True]:
                    gate.open()

            observer = threading.Thread(target=open_after_readiness)
            observer.start()
            assert database.query_seen.wait(3)
            assert request(port, "/healthz") == (200, b"ok")
            assert connection_refused(gate.port)
            database.release_query.set()
            observer.join(timeout=4)
            assert not observer.is_alive() and readiness == [True]
            assert request(gate.port, "/healthz") == (200, b"ok")
            assert database.counts() == (1, 1)

            server.send_signal(signal.SIGTERM)
            assert server.wait(timeout=5) == 0
            gate.close()
            assert response_unavailable(port)
            assert response_unavailable(gate.port)
        assert database.terminated.wait(2)

    print(
        "Passive admission smoke: health/readiness separation, physical SQL gate, "
        "inert peer relay, and terminal closure passed"
    )
