"""Exercise the production database policy against disposable TLS PostgreSQL."""

import contextlib
import http.client
import json
import runpy
import shutil
import signal
import socket
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def unused_port() -> int:
    """Reserve and release one loopback port immediately before the owned launch."""
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def production_dsn(local_dsn: str) -> str:
    """Convert the owned fixture URL into Terraform's exact generated URL shape."""
    address = local_dsn.split("?", 1)[0]
    address = address.replace("postgresql://", "postgres://", 1)
    address = address.replace("@127.0.0.1:", "@localhost:", 1)
    assert "@localhost:" in address and address.endswith("/fixture")
    return f"{address}?sslmode=require&uselibpqcompat=true"


def environment(
    dsn: str,
    ca: Path,
    release: Path,
    node: Path,
    port: int,
) -> dict[str, str]:
    """Construct only the production web environment plus disposable resources."""
    return {
        "AUTH0_CLIENT_AUDIENCE": "https://fixture-auth0.invalid/api",
        "AUTH0_DOMAIN": "fixture-auth0.invalid",
        "AUTH0_SERVER_SECRET": "synthetic-production-smoke-secret",
        "BASE_URL": "https://ferry.fyi",
        "DATABASE_URL": dsn,
        "FERRY_RDS_CA_BUNDLE": str(ca),
        "FERRY_RELEASE_ROOT": str(release),
        "FERRY_RENDERER_NODE": str(node),
        "LC_ALL": "C",
        "NODE_ENV": "production",
        "PORT": str(port),
        "PROCESS_ROLE": "web",
        "RELEASE_CREATED_AT": "2026-08-01T12:00:00.000Z",
        "RELEASE_VERSION": "production-smoke-v1",
        "RUN_SCHEDULER": "false",
    }


def request(
    port: int,
    target: str,
    headers: dict[str, str] | None = None,
    *,
    body: bytes | None = None,
) -> tuple[int, bytes, dict[str, str]]:
    """Read one local endpoint without redirects or inherited proxy settings."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
    try:
        request_headers = {"Host": "ferry.fyi"}
        request_headers.update(headers or {})
        # use exactly one explicit method without retrying or following redirects
        connection.request(
            "GET" if body is None else "POST",
            target,
            body=body,
            headers=request_headers,
        )
        response = connection.getresponse()
        return (
            response.status,
            response.read(),
            {name.lower(): value for name, value in response.getheaders()},
        )
    finally:
        connection.close()


def wait_for_listener(process: subprocess.Popen[str], port: int) -> None:
    """Wait for health without mistaking an early process exit for a timeout."""
    deadline = time.monotonic() + 8
    # retry only the owned loopback listener while startup completes
    while time.monotonic() < deadline:
        # surface an early configuration failure without waiting the full deadline
        if process.poll() is not None:
            break
        try:
            status, _, _ = request(port, "/healthz")
            # health proves the listener and its passive runtime are available
            if status == 200:
                return
        except (ConnectionError, OSError):
            pass
        time.sleep(0.05)
    stderr = (
        process.stderr.read() if process.stderr and process.poll() is not None else ""
    )
    raise AssertionError(f"production listener did not start: {stderr}")


@contextlib.contextmanager
def application(binary: Path, runtime: dict[str, str]):
    """Launch one production web process and guarantee bounded retirement."""
    with subprocess.Popen(
        [binary, "--serve-production"],
        env=runtime,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            wait_for_listener(process, int(runtime["PORT"]))
            yield process
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=10) == 0, process.stderr.read()
        finally:
            # never leave a renderer or database socket behind after a failed assertion
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def reject_unsafe_urls(
    binary: Path,
    canonical: str,
    ca: Path,
    release: Path,
    node: Path,
) -> None:
    """Prove production startup rejects identity bypass and TLS downgrade options."""
    unsafe = (
        canonical.replace("@localhost:", "@127.0.0.1:"),
        canonical.replace("sslmode=require", "sslmode=disable"),
        canonical.replace("&uselibpqcompat=true", ""),
        canonical + "&hostaddr=127.0.0.1",
        canonical + "&sslnegotiation=direct",
    )
    password = canonical.split(":", 2)[2].split("@", 1)[0]
    # each invalid configuration must fail before opening the production listener
    for dsn in unsafe:
        runtime = environment(dsn, ca, release, node, unused_port())
        completed = subprocess.run(
            [binary, "--serve-production"],
            env=runtime,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        output = completed.stdout + completed.stderr
        assert completed.returncode != 0
        assert dsn not in output and password not in output


def reject_unapproved_scheduler(binary: Path, runtime: dict[str, str]) -> None:
    """Verify active-misconfiguration refusal before any scheduler starts."""
    canary = "--serve-production-environment-scheduler"
    lane = {"FERRY_RUST_SCHEDULER_LANE": "covered-jobs-v9"}
    acknowledgement = {"FERRY_RUST_SCHEDULER_QUARANTINE": "acknowledged"}
    # never start this fixture with all gates present on the real-provider command
    for command, options in (
        ("--serve-production", {"RUN_SCHEDULER": "true"}),
        ("--serve-production", {**lane, **acknowledgement}),
        (canary, {}),
        (canary, lane),
        (canary, acknowledgement),
        (canary, {**lane, **acknowledgement, "RUN_SCHEDULER": "true"}),
    ):
        rejected = subprocess.run(
            [binary, command],
            env={**runtime, **options},
            capture_output=True,
            text=True,
            timeout=3,
            check=False,
        )
        assert rejected.returncode != 0
        assert "listening" not in rejected.stdout
        assert "schedul" in rejected.stderr


def check(binary: Path) -> None:
    """Prove canonical parsing, authenticated DNS TLS, and encrypted production SQL."""
    node_path = shutil.which("node")
    # the production renderer must use one resolved absolute Node executable
    if node_path is None:
        raise RuntimeError("Node is required for the production PostgreSQL smoke")
    node = Path(node_path).resolve()
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    tls = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
    renderer = runpy.run_path(str(HERE / "renderer_smoke.py"))
    with (
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-production-db-"
        ) as scratch,
        fixture["database"](prepare=lambda _: None) as (container, local_dsn),
    ):
        root = Path(scratch)
        correct = root / "correct"
        mismatch = root / "mismatch"
        correct.mkdir()
        mismatch.mkdir()
        tls["certificates"](correct, "DNS:localhost")
        tls["certificates"](mismatch, "DNS:not-localhost.invalid")
        release = renderer["build_release"](root / "release", node)
        dsn = production_dsn(local_dsn)
        reject_unsafe_urls(binary, dsn, correct / "ca.crt", release, node)
        reject_unapproved_scheduler(
            binary, environment(dsn, correct / "ca.crt", release, node, unused_port())
        )

        # requiring TLS must never fall back while PostgreSQL is still plaintext-only
        port = unused_port()
        with application(
            binary,
            environment(dsn, correct / "ca.crt", release, node, port),
        ):
            assert request(port, "/readyz")[0] == 503

        tls["enable_tls"](fixture, container, mismatch)
        # a trusted certificate for the wrong DNS identity must still be refused
        port = unused_port()
        with application(
            binary,
            environment(dsn, mismatch / "ca.crt", release, node, port),
        ):
            assert request(port, "/readyz")[0] == 503

        tls["enable_tls"](fixture, container, correct)
        # the right identity under an unrelated root is not authenticated
        port = unused_port()
        with application(
            binary,
            environment(dsn, correct / "other.crt", release, node, port),
        ):
            assert request(port, "/readyz")[0] == 503

        port = unused_port()
        with application(
            binary,
            environment(dsn, correct / "ca.crt", release, node, port),
        ):
            assert request(port, "/readyz")[0] == 200
            direct_status, _, direct_headers = request(port, "/about")
            assert direct_status in (301, 308)
            assert direct_headers.get("location") == "https://ferry.fyi/about"
            forwarded = {
                "X-Forwarded-For": "192.0.2.40, 127.0.0.1",
                "X-Forwarded-Proto": "https",
            }
            page_status, page, page_headers = request(port, "/about", headers=forwarded)
            assert page_status == 200 and b"greater Seattle area" in page
            assert b'"publishedAt":"2026-08-01T12:00:00.000Z"' in page
            assert b'"version":"production-smoke-v1"' in page
            assert page_headers.get("strict-transport-security", "").startswith(
                "max-age="
            )
            auth_status, _, auth_headers = request(
                port, "/api/features/me", headers=forwarded
            )
            assert auth_status == 401
            assert auth_headers.get("strict-transport-security", "").startswith(
                "max-age="
            )
            # production private routes refuse before opening storage or provider calls
            for private in ("/api/user", "/api/supporter", "/api/admin/operations"):
                status, _, headers = request(port, private, headers=forwarded)
                assert status == 401, (private, status)
                assert "no-store" in headers.get("cache-control", "")

            # a missing provider enable flag never billably serves an autocomplete call
            places_status, places, places_headers = request(
                port,
                "/api/sailing-recommendations/address-suggestions",
                {**forwarded, "Content-Type": "application/json"},
                body=b'{"input":"Seattle Ferry"}',
            )
            assert places_status == 200
            assert json.loads(places)["body"] == {"available": False, "suggestions": []}
            assert places_headers["cache-control"] == "no-store"
            observed = fixture["sql"](
                container,
                """
                SELECT count(*), bool_and(s.ssl)
                FROM pg_stat_ssl s
                JOIN pg_stat_activity a ON a.pid = s.pid
                WHERE a.datname = 'fixture' AND a.client_addr IS NOT NULL;
                """,
            )
            count, encrypted = observed.split("|", 1)
            assert int(count) >= 1 and encrypted == "t", observed
    print(
        "Production PostgreSQL: canonical URL, unsafe-option refusal, no downgrade, "
        "dedicated CA, DNS identity, encrypted readiness, proxy ingress, private-route "
        "refusal, disabled Places, and scheduler activation gates passed"
    )
