#!/usr/bin/env python3
"""Compare HTTP reads from controlled Node and Rust owner harnesses."""

import argparse
import hashlib
import http.client
import json
import os
import runpy
import select
import shutil
import signal
import statistics
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
NODE_OWNER = Path(__file__).resolve().with_name("read_benchmark_node.ts")
NODE_NO_DATABASE = NODE_OWNER.with_name("benchmark_no_database.cjs")
PATH = "/api/terminals/bulletins/freshness"
POSTGRES_PATHS = ("/api/features", "/api/leaderboards/terminals/fixture-terminal")
STABLE_HEADERS = (
    "access-control-allow-origin",
    "cache-control",
    "cdn-cache-control",
    "content-length",
    "content-type",
    "surrogate-control",
)
NODE_SOURCE_INPUTS = (
    Path("server/controllers/api/terminals.ts"),
    Path("server/lib/httpApiPolicy.ts"),
    Path("server/lib/httpCachePolicy.ts"),
    Path("server/lib/wsf/api.ts"),
    Path("server/services/public/bulletins.ts"),
)


def start(
    command: list[str], *, cwd: Path, env: dict[str, str]
) -> tuple[subprocess.Popen[str], int]:
    """Start one isolated loopback owner and read its single bounded address line."""
    process = subprocess.Popen(
        command,
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert process.stdout is not None
    # Bound startup without sleeping or accepting unrelated output.
    ready, _, _ = select.select([process.stdout], [], [], 8)
    if not ready:
        process.kill()
        process.wait(timeout=2)
        raise RuntimeError(f"owner did not become ready: {command[0]}")
    line = process.stdout.readline().strip()
    # Treat early exits and non-loopback endpoints as fixture failures.
    if not line.startswith("listening 127.0.0.1:"):
        process.kill()
        process.wait(timeout=2)
        assert process.stderr is not None
        diagnostic = process.stderr.read(1024).strip()
        raise RuntimeError(f"invalid owner readiness line: {line!r}; {diagnostic}")
    return process, int(line.rsplit(":", 1)[1])


def stop(process: subprocess.Popen[str]) -> None:
    """Terminate only the child process started by this fixture."""
    # Avoid signaling an owner that already exited with a useful failure status.
    if process.poll() is None:
        process.send_signal(signal.SIGTERM)
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=2)
    # Surface diagnostics only after the benchmark's cleanup boundary.
    if process.returncode != 0:
        assert process.stderr is not None
        raise RuntimeError(
            process.stderr.read() or f"owner exited {process.returncode}"
        )


def response(
    connection: http.client.HTTPConnection,
    method: str,
    path: str,
    *,
    headers: dict[str, str] | None = None,
) -> dict[str, Any]:
    """Capture the observable response fields used by the parity gate."""
    connection.request(method, path, headers=headers or {})
    received = connection.getresponse()
    body = received.read()
    return {
        "status": received.status,
        "headers": {
            name: received.getheader(name)
            for name in STABLE_HEADERS
            if received.getheader(name) is not None
        },
        "body": body,
    }


def assert_parity(
    node: http.client.HTTPConnection, rust: http.client.HTTPConnection, path: str
) -> str:
    """Require GET and HEAD status, stable headers, and bytes before timing either owner."""
    get_node = response(node, "GET", path)
    get_rust = response(rust, "GET", path)
    # A timing comparison is invalid when either wire contract differs.
    if get_node != get_rust:
        raise AssertionError(
            f"GET parity failed for {path}: node={get_node!r}, rust={get_rust!r}"
        )
    head_node = response(node, "HEAD", path)
    head_rust = response(rust, "HEAD", path)
    # HEAD must preserve the GET metadata while omitting the body in both implementations.
    if head_node != head_rust or head_node["body"] != b"":
        raise AssertionError(
            f"HEAD parity failed: node={head_node!r}, rust={head_rust!r}"
        )
    return hashlib.sha256(get_node["body"]).hexdigest()


def timed_read(
    connection: http.client.HTTPConnection,
    path: str,
    *,
    headers: dict[str, str] | None = None,
) -> int:
    """Measure one complete sequential keep-alive GET including body consumption."""
    started = time.perf_counter_ns()
    result = response(connection, "GET", path, headers=headers)
    elapsed = time.perf_counter_ns() - started
    # Keep every timed sample behind the same successful contract condition.
    if result["status"] != 200 or not result["body"]:
        raise AssertionError(f"invalid timed response: {result!r}")
    return elapsed


def quantile(samples: list[int], percentile: float) -> float:
    """Select a nearest-rank latency and return milliseconds."""
    ordered = sorted(samples)
    index = max(0, min(len(ordered) - 1, int(percentile * len(ordered) + 0.999999) - 1))
    return ordered[index] / 1_000_000


def summary(samples: list[int]) -> dict[str, float | int]:
    """Report absolute distributions without inferring a speedup."""
    return {
        "samples": len(samples),
        "p50_ms": quantile(samples, 0.50),
        "p95_ms": quantile(samples, 0.95),
        "p99_ms": quantile(samples, 0.99),
        "mean_ms": statistics.fmean(samples) / 1_000_000,
    }


def file_digest(path: Path) -> str:
    """Fingerprint one exact binary or source file without persisting a receipt."""
    digest = hashlib.sha256()
    with path.open("rb") as source:
        # Keep memory bounded for the linked candidate binary.
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def source_digest(*, postgres: bool) -> str:
    """Fingerprint the ordered current-source owner and policy inputs."""
    digest = hashlib.sha256()
    # Include the relative path before bytes to distinguish renamed input sets.
    additional_sources = (
        (
            Path("server/controllers/api/features.ts"),
            Path("server/controllers/api/leaderboards.ts"),
            Path("server/lib/leaderboardFlags.ts"),
            Path("server/services/public/leaderboards.ts"),
        )
        if postgres
        else ()
    )
    for relative in (
        *NODE_SOURCE_INPUTS,
        NODE_OWNER.relative_to(ROOT),
        *((NODE_NO_DATABASE.relative_to(ROOT),) if not postgres else ()),
        *additional_sources,
    ):
        digest.update(str(relative).encode())
        digest.update(b"\0")
        digest.update((ROOT / relative).read_bytes())
        digest.update(b"\0")
    return digest.hexdigest()


@dataclass(frozen=True)
class ProcessResources:
    """Keep sampled CPU ticks and kernel-wide peak RSS distinct."""

    cpu_ticks: int
    rss_kib: int
    peak_rss_kib: int


def resources(process: subprocess.Popen[str]) -> ProcessResources:
    """Read Linux's process-wide counters for the exact child under measurement."""
    return pid_resources(process.pid)


def pid_resources(pid: int) -> ProcessResources:
    """Read exact process counters, including a verified retained renderer child."""
    proc = Path("/proc") / str(pid)
    # the command name can contain spaces and closing delimiters
    fields = (proc / "stat").read_text().rsplit(")", 1)[1].split()
    memory = dict(
        line.split(":", 1)
        for line in (proc / "status").read_text().splitlines()
        if ":" in line
    )
    # stat fields 14 and 15 are process-wide user and system CPU ticks
    return ProcessResources(
        int(fields[11]) + int(fields[12]),
        int(memory["VmRSS"].split()[0]),
        int(memory["VmHWM"].split()[0]),
    )


def resource_delta(
    warmed: ProcessResources, finished: ProcessResources
) -> dict[str, float | int]:
    """Report sampled CPU and RSS without implying sub-tick timing precision."""
    ticks_per_second = os.sysconf("SC_CLK_TCK")
    return {
        "cpu_tick_ms": 1_000 / ticks_per_second,
        "sampled_cpu_ms": (finished.cpu_ticks - warmed.cpu_ticks)
        * 1_000
        / ticks_per_second,
        "warmed_rss_kib": warmed.rss_kib,
        "finished_rss_kib": finished.rss_kib,
        "process_lifetime_peak_rss_kib": finished.peak_rss_kib,
    }


def measure(
    path: str,
    digest: str,
    node: subprocess.Popen[str],
    rust: subprocess.Popen[str],
    node_connection: http.client.HTTPConnection,
    rust_connection: http.client.HTTPConnection,
    warmups: int,
    samples: int,
) -> dict[str, Any]:
    """Measure one already parity-checked path with alternating sample order."""

    def timing(connection: http.client.HTTPConnection) -> int:
        """Use the stable header configuration for the selected workload."""
        return timed_read(connection, path)

    return {
        "request": {"method": "GET", "path": path, "keep_alive": True},
        "warmups_per_owner": warmups,
        "parity": {
            "get_and_head": True,
            "body_sha256": digest,
            "stable_headers": list(STABLE_HEADERS),
        },
        **pair_samples(
            node, rust, node_connection, rust_connection, timing, warmups, samples
        ),
    }


def pair_samples(
    node: subprocess.Popen[str],
    rust: subprocess.Popen[str],
    node_connection: http.client.HTTPConnection,
    rust_connection: http.client.HTTPConnection,
    timing,
    warmups: int,
    samples: int,
    *,
    rust_renderer: int | None = None,
) -> dict[str, Any]:
    """Alternate complete keep-alive reads and sample each relevant process."""
    for _ in range(warmups):
        timing(node_connection)
        timing(rust_connection)
    node_warmed = resources(node)
    rust_warmed = resources(rust)
    renderer_warmed = (
        pid_resources(rust_renderer) if rust_renderer is not None else None
    )
    node_samples: list[int] = []
    rust_samples: list[int] = []
    # Alternate first position to reduce order bias and avoid concurrent requests.
    for index in range(samples):
        if index % 2 == 0:
            node_samples.append(timing(node_connection))
            rust_samples.append(timing(rust_connection))
        else:
            rust_samples.append(timing(rust_connection))
            node_samples.append(timing(node_connection))
    consumption = {
        "available_cores": len(os.sched_getaffinity(0)),
        "node": resource_delta(node_warmed, resources(node)),
        "rust": resource_delta(rust_warmed, resources(rust)),
    }
    # Retain the actual child as a separate row rather than counting Rust alone.
    if rust_renderer is not None and renderer_warmed is not None:
        consumption["rust_renderer"] = resource_delta(
            renderer_warmed, pid_resources(rust_renderer)
        )
    return {
        "node": summary(node_samples),
        "rust": summary(rust_samples),
        "resources": consumption,
    }


def run(
    binary: Path, warmups: int, samples: int, *, dsn: str | None = None
) -> dict[str, Any]:
    """Run identical sequential keep-alive work against both controlled owners."""
    node_executable = shutil.which("node")
    # The actual source harness requires the repository's installed Node runtime.
    if node_executable is None:
        raise RuntimeError("Node is not installed")
    common = {
        "HOME": str(Path.home()),
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "LC_ALL": "C",
        "NODE_ENV": "test",
        "BASE_URL": "https://ferry.fyi",
        # Imports can define Sequelize models, but this cold read never checks out a DB session.
        "DATABASE_URL": "postgres://fixture:fixture@127.0.0.1:1/fixture",
        "NODE_PATH": str(ROOT / "node_modules"),
    }
    rust_env = {"LC_ALL": "C"}
    paths = (PATH,)
    # Use the same preseeded schema and actual route owners for both candidates.
    if dsn is not None:
        common.update(
            {
                "AUTH0_DOMAIN": "benchmark-auth0.invalid",
                "AUTH0_CLIENT_AUDIENCE": "https://benchmark-auth0.invalid/api",
                "DATABASE_URL": dsn,
                "FERRY_BENCHMARK_POSTGRES": "1",
                "PGSSLMODE": "disable",
                "SUPPORTER_SANDBOX_RUNTIME_ENABLED": "false",
            }
        )
        rust_env.update(
            {
                "FERRY_LOCAL_DATABASE_URL": dsn,
                "FERRY_LOCAL_ENABLE_FEATURES": "1",
                "FERRY_LOCAL_ENABLE_PUBLIC_LEADERBOARD": "1",
            }
        )
        paths = POSTGRES_PATHS
    node, node_port = start(
        node_command(node_executable, NODE_OWNER, has_database=dsn is not None),
        cwd=ROOT / "server",
        env=common,
    )
    # Clean up Node if the candidate cannot reach its own readiness boundary.
    try:
        rust, rust_port = start([str(binary), "127.0.0.1:0"], cwd=ROOT, env=rust_env)
    except BaseException:
        stop(node)
        raise
    node_connection = http.client.HTTPConnection("127.0.0.1", node_port, timeout=3)
    rust_connection = http.client.HTTPConnection("127.0.0.1", rust_port, timeout=3)
    failure: BaseException | None = None
    try:
        # Reject the whole receipt if any selected route differs before timing.
        digests = {
            path: assert_parity(node_connection, rust_connection, path)
            for path in paths
        }
        results = [
            measure(
                path,
                digest,
                node,
                rust,
                node_connection,
                rust_connection,
                warmups,
                samples,
            )
            for path, digest in digests.items()
        ]
        receipt = {
            "classification": "controlled component/candidate smoke; not frozen Tier F",
            "claim": "paired fixture latencies only; not production throughput or application-wide capacity",
            "identity": {
                "node_source_sha256": source_digest(postgres=dsn is not None),
                "rust_binary_sha256": file_digest(binary),
            },
        }
        if dsn is None:
            return {
                **receipt,
                **results[0],
                "resource_scope": "owner processes only; no database, renderer, providers or job workers",
            }
        return {
            **receipt,
            "workloads": results,
            "resource_scope": "owner processes only; one shared PostgreSQL, no renderer or jobs",
        }
    except BaseException as error:
        failure = error
        raise
    finally:
        node_connection.close()
        rust_connection.close()
        # Preserve the primary benchmark exception when cleanup also exposes a failure.
        cleanup_failure = None
        # Always retire both owners even if the first shutdown fails.
        for process in (node, rust):
            try:
                stop(process)
            except (OSError, RuntimeError, subprocess.SubprocessError) as error:
                cleanup_failure = cleanup_failure or error
        if failure is None and cleanup_failure is not None:
            raise cleanup_failure


def node_command(executable: str, owner: Path, *, has_database: bool) -> list[str]:
    """Keep eager Sequelize authentication out of database-free route owners."""
    preload = [] if has_database else ["--require", str(NODE_NO_DATABASE)]
    return [executable, *preload, "../scripts/register-esbuild.js", str(owner)]


def run_postgres(binary: Path, warmups: int, samples: int) -> dict[str, Any]:
    """Benchmark both actual read owners against the same migrated synthetic rows."""
    fixture = runpy.run_path(str(Path(__file__).with_name("feature_smoke.py")))
    ranking = runpy.run_path(
        str(Path(__file__).with_name("public_leaderboard_smoke.py"))
    )
    with fixture["database"](prepare=ranking["migrate"]) as (container, dsn):
        ranking["seed"](container, fixture["sql"])
        return run(binary, warmups, samples, dsn=dsn)


def main() -> None:
    """Validate arguments, execute the bounded comparison, and print one JSON receipt."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--warmups", type=int, default=20)
    parser.add_argument("--samples", type=int, default=200)
    arguments = parser.parse_args()
    # Refuse zero-sized distributions and unexpectedly large local runs.
    if not 1 <= arguments.warmups <= 100 or not 2 <= arguments.samples <= 500:
        parser.error("warmups must be 1..100 and samples must be 2..500")
    # Stay below the installed anonymous-read minute budget even on a fast host.
    if arguments.warmups + arguments.samples > 500:
        parser.error("warmups plus samples must not exceed 500")
    if not arguments.binary.is_file() or not os.access(arguments.binary, os.X_OK):
        parser.error("binary must be an executable file")
    print(
        json.dumps(
            run(arguments.binary.resolve(), arguments.warmups, arguments.samples),
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
