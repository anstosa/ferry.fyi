"""Rehearse a current-build Node-to-Rust cutover in one no-egress fixture."""

from __future__ import annotations

import argparse
import base64
import contextlib
import hashlib
import json
import os
import runpy
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from collections.abc import Iterator
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
NODE_IMAGE = "node:24-bookworm-slim"
POSTGRES_IMAGE = "postgres:17-bookworm"
RUST_IMAGE = "mcr.microsoft.com/playwright:v1.62.1-noble"
PORT = 4040


def execute(
    command: list[str],
    *,
    timeout: float = 30,
    check: bool = True,
) -> subprocess.CompletedProcess[str]:
    """Run one bounded local command without retaining its output on disk."""
    result = subprocess.run(
        command,
        capture_output=True,
        check=False,
        text=True,
        timeout=timeout,
    )
    # surface only the owned command when its declared expectation fails
    if check and result.returncode != 0:
        detail = (result.stderr or result.stdout)[-4_000:]
        raise RuntimeError(f"command failed: {command[0]}: {detail}")
    return result


def docker(*arguments: str, timeout: float = 30, check: bool = True) -> str:
    """Run Docker against only explicitly named disposable fixture resources."""
    result = execute(
        ["docker", *arguments],
        timeout=timeout,
        check=check,
    )
    return result.stdout.strip()


def digest_file(path: Path) -> str:
    """Hash one frozen artifact without reading it all into memory."""
    digest = hashlib.sha256()
    with path.open("rb") as source:
        # stream fixed-size blocks for the large native binary
        while block := source.read(1024 * 1024):
            digest.update(block)
    return digest.hexdigest()


def digest_tree(root: Path) -> tuple[str, int, int]:
    """Bind every regular release file to one deterministic tree digest."""
    digest = hashlib.sha256()
    files = 0
    size = 0
    # sort relative paths so filesystem enumeration cannot change the receipt
    for path in sorted(item for item in root.rglob("*") if item.is_file()):
        relative = path.relative_to(root).as_posix().encode()
        content = digest_file(path).encode()
        length = path.stat().st_size
        digest.update(relative + b"\0" + str(length).encode() + b"\0" + content + b"\n")
        files += 1
        size += length
    return digest.hexdigest(), files, size


def ensure_private_network_namespace(arguments: list[str]) -> None:
    """Re-exec the controller without host network routes before any build or launch."""
    # create a user-owned network namespace exactly once
    if os.environ.get("FERRY_COLD_CUTOVER_NETNS") != "1":
        environment = {**os.environ, "FERRY_COLD_CUTOVER_NETNS": "1"}
        os.execvpe(
            "unshare",
            [
                "unshare",
                "--user",
                "--map-root-user",
                "--net",
                "--",
                sys.executable,
                "-I",
                "-B",
                str(Path(__file__).resolve()),
                *arguments,
            ],
            environment,
        )
    interfaces = {name for _, name in socket.if_nameindex()}
    # fail closed if the new namespace exposes anything beyond loopback
    if not interfaces.issubset({"lo"}):
        raise RuntimeError(
            f"controller network namespace is not isolated: {interfaces}"
        )


class DockerCustody:
    """Track exact fixture container names and remove only those names on exit."""

    def __init__(self, prefix: str):
        """Create an empty exact-name custody set."""
        self.prefix = prefix
        self.names: set[str] = set()
        self.counter = 0

    def name(self, role: str) -> str:
        """Allocate one collision-resistant owned container name."""
        self.counter += 1
        name = f"{self.prefix}-{self.counter}-{role}"
        self.names.add(name)
        return name

    def discard(self, name: str) -> None:
        """Forget a one-shot container only after Docker removed it."""
        self.names.discard(name)

    def cleanup(self) -> None:
        """Force-remove only still-present containers from this invocation."""
        # preserve other Docker applications by never enumerating or matching names
        for name in sorted(self.names, reverse=True):
            docker("rm", "-f", name, timeout=15, check=False)
        self.names.clear()


@contextlib.contextmanager
def custody(prefix: str) -> Iterator[DockerCustody]:
    """Guarantee exact fixture cleanup on success, failure, or interruption."""
    owned = DockerCustody(prefix)
    try:
        yield owned
    finally:
        owned.cleanup()


def require_local_images() -> None:
    """Refuse an implicit pull because this rehearsal must not use external egress."""
    # check both pinned local image tags before creating any fixture state
    for image in (NODE_IMAGE, POSTGRES_IMAGE, RUST_IMAGE):
        docker("image", "inspect", image, timeout=10)


def wait_for_postgres(container: str) -> None:
    """Wait for only the owned PostgreSQL process to accept fixture connections."""
    deadline = time.monotonic() + 35
    # poll the container-local server with a bounded deadline
    while time.monotonic() < deadline:
        result = execute(
            [
                "docker",
                "exec",
                container,
                "pg_isready",
                "-U",
                "postgres",
                "-d",
                "fixture",
            ],
            timeout=4,
            check=False,
        )
        # accept only the normal pg_isready success code
        if result.returncode == 0:
            return
        time.sleep(0.2)
    raise RuntimeError("disposable PostgreSQL did not become ready")


def start_postgres(owned: DockerCustody, tls: Path, password: str) -> tuple[str, str]:
    """Start one tmpfs PostgreSQL holder with no Docker network attachment."""
    name = owned.name("postgres")
    command = (
        "install -o postgres -g postgres -m 0600 /fixture-tls/server.key /tmp/server.key; "
        "install -o postgres -g postgres -m 0644 /fixture-tls/server.crt /tmp/server.crt; "
        "exec docker-entrypoint.sh postgres -c ssl=on "
        "-c ssl_cert_file=/tmp/server.crt -c ssl_key_file=/tmp/server.key"
    )
    identifier = docker(
        "run",
        "-d",
        "--name",
        name,
        "--label",
        f"ferry.cutover.fixture={owned.prefix}",
        "--network",
        "none",
        "--tmpfs",
        "/var/lib/postgresql/data:rw,nosuid,nodev,size=768m",
        "-e",
        f"POSTGRES_PASSWORD={password}",
        "-e",
        "POSTGRES_DB=fixture",
        "-v",
        f"{tls}:/fixture-tls:ro",
        POSTGRES_IMAGE,
        "bash",
        "-ceu",
        command,
        timeout=20,
    )
    wait_for_postgres(name)
    mode = docker("inspect", "--format", "{{.HostConfig.NetworkMode}}", name)
    # the holder defines the only shared namespace and must have no network
    if mode != "none":
        raise RuntimeError(f"PostgreSQL holder has unexpected network mode: {mode}")
    routes = docker("exec", name, "cat", "/proc/net/route")
    # no default route may exist inside the shared process namespace
    for line in routes.splitlines()[1:]:
        fields = line.split()
        if len(fields) > 1 and fields[1] == "00000000":
            raise RuntimeError("fixture network namespace has a default route")
    return name, identifier


def migrate_current_schema(
    owned: DockerCustody,
    postgres: str,
    password: str,
) -> None:
    """Apply the repository's current migrations inside the no-egress namespace."""
    name = owned.name("migrate")
    dsn = f"postgresql://postgres:{password}@127.0.0.1:5432/fixture"
    result = execute(
        [
            "docker",
            "run",
            "--rm",
            "--name",
            name,
            "--label",
            f"ferry.cutover.fixture={owned.prefix}",
            "--network",
            f"container:{postgres}",
            "-e",
            f"DATABASE_URL={dsn}",
            "-e",
            "NODE_ENV=development",
            "-v",
            f"{ROOT}:/app:ro",
            "-w",
            "/app",
            NODE_IMAGE,
            "node",
            "node_modules/sequelize-cli/lib/sequelize",
            "db:migrate",
        ],
        timeout=180,
        check=False,
    )
    owned.discard(name)
    # migration failures invalidate the shared schema for every later phase
    if result.returncode != 0:
        raise RuntimeError(f"current schema migration failed: {result.stderr[-4_000:]}")
    docker(
        "exec",
        postgres,
        "psql",
        "-U",
        "postgres",
        "-d",
        "fixture",
        "-v",
        "ON_ERROR_STOP=1",
        "-c",
        "COMMENT ON DATABASE fixture IS 'ferry-runtime-disposable-v1';",
        timeout=8,
    )


def shared_network_arguments(postgres: str) -> list[str]:
    """Return the exact no-egress namespace binding shared by every process."""
    return ["--network", f"container:{postgres}"]


def start_process(
    owned: DockerCustody,
    role: str,
    postgres: str,
    environment: dict[str, str],
    mounts: list[tuple[Path, str]],
    command: list[str],
    image: str = NODE_IMAGE,
) -> str:
    """Start one named process under serial custody in the shared namespace."""
    name = owned.name(role)
    arguments = [
        "run",
        "-d",
        "--name",
        name,
        "--label",
        f"ferry.cutover.fixture={owned.prefix}",
        *shared_network_arguments(postgres),
        "-w",
        "/app",
    ]
    # pass only the synthetic environment assembled by this script
    for key, value in sorted(environment.items()):
        arguments.extend(("-e", f"{key}={value}"))
    # mount only frozen release, binary, trust, and static-data paths
    for source, destination in mounts:
        arguments.extend(("-v", f"{source}:{destination}:ro"))
    arguments.extend((image, *command))
    docker(*arguments, timeout=20)
    return name


def process_running(name: str) -> bool:
    """Read one exact container state without enumerating unrelated applications."""
    return (
        docker("inspect", "--format", "{{.State.Running}}", name, check=False) == "true"
    )


def process_state(name: str) -> str:
    """Capture one exact non-secret Docker exit state for failure diagnosis."""
    return docker(
        "inspect",
        "--format",
        "running={{.State.Running}} exit={{.State.ExitCode}} error={{json .State.Error}}",
        name,
        check=False,
    )


def probe_http(
    owned: DockerCustody,
    postgres: str,
    path: str,
    expected_status: int,
) -> bool:
    """Probe one loopback endpoint from a disposable peer in the same namespace."""
    name = owned.name("probe")
    source = r"""
const http = require("http");
const expected = Number(process.argv[1]);
const path = process.argv[2];
const request = http.get({host:"127.0.0.1",port:4040,path,headers:{Host:"ferry.fyi"}}, response => {
  response.resume();
  response.on("end", () => process.exit(response.statusCode === expected ? 0 : 3));
});
request.setTimeout(2500, () => request.destroy());
request.on("error", () => process.exit(2));
"""
    result = execute(
        [
            "docker",
            "run",
            "--rm",
            "--name",
            name,
            "--label",
            f"ferry.cutover.fixture={owned.prefix}",
            *shared_network_arguments(postgres),
            NODE_IMAGE,
            "node",
            "-e",
            source,
            str(expected_status),
            path,
        ],
        timeout=8,
        check=False,
    )
    owned.discard(name)
    return result.returncode == 0


def wait_for_http(
    owned: DockerCustody,
    postgres: str,
    process: str,
    path: str,
    expected_status: int,
    timeout: float = 45,
) -> None:
    """Wait for one owned process to reach the declared observable state."""
    deadline = time.monotonic() + timeout
    # retry only while the exact process remains alive
    while time.monotonic() < deadline:
        if not process_running(process):
            logs = docker("logs", process, timeout=5, check=False)[-4_000:]
            raise RuntimeError(
                f"{process} exited before {path}: {process_state(process)} logs={logs}"
            )
        if probe_http(owned, postgres, path, expected_status):
            return
        time.sleep(0.25)
    logs = docker("logs", process, timeout=5, check=False)[-4_000:]
    raise RuntimeError(f"{process} did not reach {path}: {logs}")


def stop_process(
    owned: DockerCustody,
    postgres: str,
    process: str,
) -> str:
    """Gracefully stop one owner and prove its listener is closed before succession."""
    docker("stop", "--time", "15", process, timeout=25)
    logs = docker("logs", process, timeout=5, check=False)
    # a successor may not start while the prior listener still answers
    if probe_http(owned, postgres, "/healthz", 200):
        raise RuntimeError(f"{process} listener remained available after stop")
    return logs


def node_environment(password: str, service_account: str) -> dict[str, str]:
    """Create the legacy process environment from synthetic identities only."""
    return {
        "AUTH0_CLIENT_AUDIENCE": "https://cutover-fixture.invalid/api",
        "AUTH0_DOMAIN": "cutover-fixture.invalid",
        "AUTH0_SERVER_SECRET": "synthetic-cutover-secret",
        "BASE_URL": "https://ferry.fyi",
        "DATABASE_URL": f"postgresql://postgres:{password}@127.0.0.1:5432/fixture",
        "FIREBASE_PROJECT_ID": "cutover-fixture-project",
        "FIREBASE_SERVICE_ACCOUNT": service_account,
        "NODE_ENV": "production",
        "PORT": str(PORT),
        "RELEASE_VERSION": "current-build-cutover-fixture",
        "RUN_SCHEDULER": "false",
        "WSDOT_API_KEY": "synthetic-cutover-wsdot-key",
    }


def rust_environment(
    password: str,
    *,
    active: bool,
    service_account: str | None = None,
) -> dict[str, str]:
    """Create the passive or explicitly acknowledged Rust production environment."""
    environment = {
        "AUTH0_CLIENT_AUDIENCE": "https://cutover-fixture.invalid/api",
        "AUTH0_DOMAIN": "cutover-fixture.invalid",
        "AUTH0_SERVER_SECRET": "synthetic-cutover-secret",
        "BASE_URL": "https://ferry.fyi",
        "DATABASE_URL": (
            f"postgres://postgres:{password}@localhost:5432/fixture"
            "?sslmode=require&uselibpqcompat=true"
        ),
        "FERRY_RDS_CA_BUNDLE": "/fixture-tls/ca.crt",
        "FERRY_RELEASE_ROOT": "/release",
        "FERRY_RENDERER_NODE": "/usr/bin/node",
        "NODE_ENV": "production",
        "PORT": str(PORT),
        "PROCESS_ROLE": "web",
        "RELEASE_CREATED_AT": "2026-11-29T12:00:00.000Z",
        "RELEASE_VERSION": "current-build-cutover-fixture",
        "RUN_SCHEDULER": "false",
    }
    # active custody requires every explicit operator and synthetic provider gate
    if active:
        if service_account is None:
            raise RuntimeError("active rehearsal requires a synthetic service account")
        environment.update(
            {
                "FERRY_RUST_ENABLE_FIREBASE_SEND": "1",
                "FERRY_RUST_SCHEDULER_LANE": "covered-jobs-v9",
                "FERRY_RUST_SCHEDULER_QUARANTINE": "acknowledged",
                "FIREBASE_PROJECT_ID": "cutover-fixture-project",
                "FIREBASE_SERVICE_ACCOUNT": service_account,
                "NOAA_TIDE_APPLICATION": "ferry_fyi/cutover-fixture",
                "WSDOT_API_KEY": "synthetic-cutover-wsdot-key",
            }
        )
    return environment


def synthetic_service_account(scratch: Path) -> str:
    """Generate one ephemeral RSA identity accepted by the production parser."""
    key = scratch / "firebase-private-key.pem"
    execute(
        [
            "openssl",
            "genpkey",
            "-algorithm",
            "RSA",
            "-pkeyopt",
            "rsa_keygen_bits:2048",
            "-out",
            str(key),
        ],
        timeout=15,
    )
    document = {
        "client_email": "cutover-fixture@cutover-fixture-project.iam.gserviceaccount.com",
        "private_key": key.read_text(),
        "project_id": "cutover-fixture-project",
        "token_uri": "https://oauth2.googleapis.com/token",
    }
    return base64.b64encode(json.dumps(document).encode()).decode()


def assert_serial_custody(active: str | None, successor: str) -> str:
    """Reject overlapping Node and Rust application ownership in the controller."""
    # every application phase must explicitly release its predecessor
    if active is not None:
        raise RuntimeError(f"cannot start {successor} while {active} owns the stack")
    return successor


def operation_snapshot(postgres: str) -> tuple[int, int, str]:
    """Fingerprint operation rows without retaining provider or result payloads."""
    value = docker(
        "exec",
        postgres,
        "psql",
        "-U",
        "postgres",
        "-d",
        "fixture",
        "-Atc",
        (
            "SELECT count(*) || '|' || "
            "count(*) FILTER (WHERE status = 'failed') || '|' || "
            "md5(COALESCE(string_agg(operation || '|' || status || '|' || "
            "COALESCE(\"updatedAt\"::text, ''), E'\\n' ORDER BY operation), '')) "
            'FROM "AdminOperationStatuses";'
        ),
        timeout=8,
    )
    rows, failed, fingerprint = value.split("|", 2)
    return int(rows), int(failed), fingerprint


def advisory_lock_count(postgres: str) -> int:
    """Count granted advisory locks in only the owned PostgreSQL server."""
    value = docker(
        "exec",
        postgres,
        "psql",
        "-U",
        "postgres",
        "-d",
        "fixture",
        "-Atc",
        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND granted;",
        timeout=8,
    )
    return int(value)


def run_owner_transition(
    owned: DockerCustody,
    postgres: str,
    binary: Path,
    password: str,
) -> None:
    """Run the native physical contention and explicit-takeover verifier in isolation."""
    name = owned.name("owner-transition")
    dsn = f"postgresql://postgres:{password}@127.0.0.1:5432/fixture?sslmode=disable"
    result = execute(
        [
            "docker",
            "run",
            "--rm",
            "--name",
            name,
            "--label",
            f"ferry.cutover.fixture={owned.prefix}",
            *shared_network_arguments(postgres),
            "-e",
            f"FERRY_LOCAL_DATABASE_URL={dsn}",
            "-e",
            "LC_ALL=C",
            "-v",
            f"{binary}:/fixture/ferry-server:ro",
            RUST_IMAGE,
            "/fixture/ferry-server",
            "--verify-disposable-owner-lock",
        ],
        timeout=45,
        check=False,
    )
    owned.discard(name)
    # the verifier returns zero only after its full physical transition assertion set
    if result.returncode != 0:
        raise RuntimeError(
            f"physical owner transition failed: {result.stderr[-4_000:]}"
        )


def run_rehearsal(binary_source: Path) -> dict[str, object]:
    """Build, freeze, and execute one serial current-build rollback rehearsal."""
    if not binary_source.is_file():
        raise RuntimeError(f"Rust binary does not exist: {binary_source}")
    require_local_images()
    prefix = f"ferry-cutover-{secrets.token_hex(6)}"
    started = time.time()
    with (
        tempfile.TemporaryDirectory(
            prefix="ferry-cold-cutover-", dir="/dev/shm"
        ) as raw,
        custody(prefix) as owned,
    ):
        scratch = Path(raw)
        binary = scratch / "ferry-server"
        shutil.copy2(binary_source, binary)
        binary.chmod(0o700)
        binary_hash = digest_file(binary)
        node_path = shutil.which("node")
        # the current production builder requires the repository's pinned Node runtime
        if node_path is None:
            raise RuntimeError("Node is required for the current production build")
        renderer = runpy.run_path(str(HERE / "renderer_smoke.py"))
        release = renderer["build_release"](
            scratch / "release", Path(node_path).resolve()
        )
        node_server = release / "server/server.js"
        # a current rollback artifact must include the actual production bootstrap
        if not node_server.is_file():
            raise RuntimeError("current production build omitted dist/server/server.js")
        release_hash, release_files, release_size = digest_tree(release)

        tls = scratch / "tls"
        tls.mkdir()
        pg_tls = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
        pg_tls["certificates"](tls, "DNS:localhost")
        password = f"fixture-{secrets.token_hex(12)}"
        service_account = synthetic_service_account(scratch)
        postgres, postgres_id = start_postgres(owned, tls, password)
        migrate_current_schema(owned, postgres, password)

        node_mounts = [
            (release, "/app/dist"),
            (ROOT / "node_modules", "/app/node_modules"),
            (ROOT / "shared/data/wsf-core.json", "/app/shared/data/wsf-core.json"),
        ]
        rust_mounts = [
            (binary, "/fixture/ferry-server"),
            (release, "/release"),
            (tls, "/fixture-tls"),
        ]
        phases: list[dict[str, object]] = []
        active_process: str | None = None

        # establish the freshly built legacy rollback process before cutover
        phase_started = time.monotonic()
        node_before = start_process(
            owned,
            "node-before",
            postgres,
            node_environment(password, service_account),
            node_mounts,
            ["node", "/app/dist/server/server.js"],
        )
        active_process = assert_serial_custody(active_process, node_before)
        wait_for_http(owned, postgres, node_before, "/readyz", 200, timeout=60)
        stop_process(owned, postgres, node_before)
        active_process = None
        phases.append(
            {"phase": "node_before", "seconds": time.monotonic() - phase_started}
        )

        # prove passive Rust readiness without admitting scheduler effects
        phase_started = time.monotonic()
        rust_passive = start_process(
            owned,
            "rust-passive-before",
            postgres,
            rust_environment(password, active=False),
            rust_mounts,
            ["/fixture/ferry-server", "--serve-production"],
            RUST_IMAGE,
        )
        active_process = assert_serial_custody(active_process, rust_passive)
        wait_for_http(owned, postgres, rust_passive, "/readyz", 200, timeout=45)
        stop_process(owned, postgres, rust_passive)
        active_process = None
        phases.append(
            {
                "phase": "rust_passive_before",
                "seconds": time.monotonic() - phase_started,
            }
        )

        # prove contention, quarantine, takeover, and draining on the same schema
        phase_started = time.monotonic()
        run_owner_transition(owned, postgres, binary, password)
        phases.append(
            {
                "phase": "physical_owner_transition",
                "seconds": time.monotonic() - phase_started,
            }
        )

        # activate the actual production scheduler after its fixed thirty-second quarantine
        phase_started = time.monotonic()
        operations_before = operation_snapshot(postgres)
        rust_active = start_process(
            owned,
            "rust-active",
            postgres,
            rust_environment(password, active=True, service_account=service_account),
            rust_mounts,
            ["/fixture/ferry-server", "--serve-production-environment-scheduler"],
            RUST_IMAGE,
        )
        active_process = assert_serial_custody(active_process, rust_active)
        wait_for_http(owned, postgres, rust_active, "/readyz", 200, timeout=45)
        deadline = time.monotonic() + 35
        # remain past quarantine while continuously requiring the active process
        while time.monotonic() < deadline:
            if not process_running(rust_active):
                logs = docker("logs", rust_active, timeout=5, check=False)[-4_000:]
                raise RuntimeError(
                    f"active Rust process exited during quarantine: {logs}"
                )
            time.sleep(0.5)
        active_logs = docker("logs", rust_active, timeout=5, check=False)
        # fixed scheduler terminal alerts invalidate active custody
        if '"phase":"failed"' in active_logs or '"phase":"lost"' in active_logs:
            raise RuntimeError(
                f"active Rust scheduler lost custody: {active_logs[-4_000:]}"
            )
        locks = advisory_lock_count(postgres)
        # the environment scheduler must retain one physical owner after quarantine
        if locks < 1:
            raise RuntimeError(
                "active Rust scheduler did not retain an advisory owner lock"
            )
        operation_deadline = time.monotonic() + 20
        operations_after = operation_snapshot(postgres)
        # require one persisted scheduler effect after elapsed quarantine
        while (
            operations_after == operations_before
            and time.monotonic() < operation_deadline
        ):
            if not process_running(rust_active):
                raise RuntimeError(
                    "active Rust process exited before operation persistence"
                )
            time.sleep(0.5)
            operations_after = operation_snapshot(postgres)
        if operations_after == operations_before:
            raise RuntimeError("active Rust scheduler persisted no operation change")
        stop_process(owned, postgres, rust_active)
        active_process = None
        phases.append(
            {
                "advisory_locks": locks,
                "failed_operation_rows_after": operations_after[1],
                "operation_fingerprint_after": operations_after[2],
                "operation_fingerprint_before": operations_before[2],
                "operation_rows_after": operations_after[0],
                "operation_rows_before": operations_before[0],
                "phase": "rust_active_after_quarantine",
                "seconds": time.monotonic() - phase_started,
            }
        )

        # reverse to passive Rust before withdrawing Rust from the stack
        phase_started = time.monotonic()
        rust_rollback = start_process(
            owned,
            "rust-passive-rollback",
            postgres,
            rust_environment(password, active=False),
            rust_mounts,
            ["/fixture/ferry-server", "--serve-production"],
            RUST_IMAGE,
        )
        active_process = assert_serial_custody(active_process, rust_rollback)
        wait_for_http(owned, postgres, rust_rollback, "/readyz", 200, timeout=45)
        stop_process(owned, postgres, rust_rollback)
        active_process = None
        phases.append(
            {
                "phase": "rust_passive_rollback",
                "seconds": time.monotonic() - phase_started,
            }
        )

        # restore the exact current-build Node artifact as the sole final owner
        phase_started = time.monotonic()
        node_after = start_process(
            owned,
            "node-after",
            postgres,
            node_environment(password, service_account),
            node_mounts,
            ["node", "/app/dist/server/server.js"],
        )
        active_process = assert_serial_custody(active_process, node_after)
        wait_for_http(owned, postgres, node_after, "/readyz", 200, timeout=60)
        stop_process(owned, postgres, node_after)
        active_process = None
        phases.append(
            {"phase": "node_after", "seconds": time.monotonic() - phase_started}
        )

        # immutable snapshots must retain their entry hashes through every launch
        if digest_file(binary) != binary_hash:
            raise RuntimeError("Rust binary changed during the rehearsal")
        final_release_hash, final_files, final_size = digest_tree(release)
        if (final_release_hash, final_files, final_size) != (
            release_hash,
            release_files,
            release_size,
        ):
            raise RuntimeError("current Node release changed during the rehearsal")
        if active_process is not None:
            raise RuntimeError("application ownership remained active at receipt time")
        return {
            "classification": "current-build local serial cutover rehearsal; not frozen P1 Tier F",
            "controller_network": "private user+network namespace",
            "database_container_id": postgres_id,
            "database_network": "none",
            "duration_seconds": time.time() - started,
            "node_release": {
                "files": release_files,
                "sha256": release_hash,
                "size_bytes": release_size,
            },
            "phases": phases,
            "providers": "synthetic identities only; no default route",
            "rust_binary": {
                "sha256": binary_hash,
                "size_bytes": binary.stat().st_size,
            },
            "scope_limitations": [
                "does not recreate the deleted P1 frozen Node artifact",
                "does not exercise cloudflared, ECS, ARM64, or live provider credentials",
                "does not provide throughput or latency benchmark evidence",
            ],
        }


def parse_arguments(arguments: list[str]) -> argparse.Namespace:
    """Parse the one required immutable Rust binary input."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="existing Rust server binary")
    return parser.parse_args(arguments)


def main(arguments: list[str]) -> int:
    """Run one bounded rehearsal and print its non-secret receipt."""
    options = parse_arguments(arguments)
    ensure_private_network_namespace(arguments)
    receipt = run_rehearsal(options.binary.resolve())
    print(json.dumps(receipt, indent=2, sort_keys=True))
    return 0


# run only when selected as the one-shot rehearsal command
if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
