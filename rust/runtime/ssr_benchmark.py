"""Compare warmed fixed SSR over HTTPS using one real disposable release."""

import contextlib
import hashlib
import http.client
import json
import os
import re
import runpy
import shutil
import ssl
import tempfile
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PATH = "/about"
HEADERS = {"Host": "ferry.fyi"}
NODE_OWNER = HERE / "ssr_benchmark_node.ts"
RENDER_CLOCK = re.compile(rb'("renderedAt":")\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z(")')
RELEASE = re.compile(rb'("(?:contentRevision|version)":")([a-f0-9]{64})(")')


def document(html: bytes) -> bytes:
    """Normalize exactly the independent render-clock and immutable build identities."""
    snapshots = re.findall(
        rb'<script\b[^>]*\bid="ferry-fyi-public-ssr-snapshot"[^>]*>(.*?)</script>',
        html,
        flags=re.DOTALL,
    )
    assert len(snapshots) == 1, "expected one rendered fixed-page snapshot"
    snapshot = snapshots[0]
    decoded = json.loads(snapshot)
    assert decoded["routeId"] == "about"
    # Fixed-route source observations use the same per-document render clock.
    clock = decoded["renderedAt"].encode("ascii")
    observation = b'"observedAt":"' + clock + b'"'
    assert snapshot.count(observation) == 1
    normalized, clocks = RENDER_CLOCK.subn(rb"\1independent-clock\2", snapshot)
    normalized = normalized.replace(observation, b'"observedAt":"independent-clock"', 1)
    [release] = {match[2] for match in RELEASE.finditer(snapshot)}
    normalized, releases = RELEASE.subn(rb"\1equivalent-release\3", normalized)
    assert clocks == 1 and releases == 2, (clocks, releases)
    release_label = b"Web " + release + b"</button>"
    assert html.count(release_label) == 1
    return html.replace(snapshot, normalized, 1).replace(
        release_label, b"Web equivalent-release</button>", 1
    )


def parity(
    bench: dict, node: http.client.HTTPConnection, rust: http.client.HTTPConnection
) -> str:
    """Require full matching rendered markup and HEAD after narrow identity normalization."""
    results = []
    # Keep validators independent because they hash independently rendered representations.
    for connection in (node, rust):
        get = bench["response"](connection, "GET", PATH, headers=HEADERS)
        head = bench["response"](connection, "HEAD", PATH, headers=HEADERS)
        assert get["status"] == head["status"] == 200 and not head["body"]
        assert get["headers"] == head["headers"]
        results.append((get["headers"], document(get["body"])))
    (node_headers, node_body), (rust_headers, rust_body) = results
    # Report observable fixture drift rather than timing mismatched responses.
    assert node_headers == rust_headers, (node_headers, rust_headers)
    if node_body != rust_body:
        difference = next(
            (
                offset
                for offset, (left, right) in enumerate(
                    zip(node_body, rust_body, strict=False)
                )
                if left != right
            ),
            min(len(node_body), len(rust_body)),
        )
        raise AssertionError(
            f"fixed-page SSR differs after byte {difference}: "
            f"Node {node_body[max(0, difference - 48) : difference + 48]!r}; "
            f"Rust {rust_body[max(0, difference - 48) : difference + 48]!r}"
        )
    return hashlib.sha256(results[0][1]).hexdigest()


def node_workspace(scratch: Path, dist: Path) -> Path:
    """Bind the Node source router's eager default import to the disposable build."""
    workspace = scratch / "node-owner"
    workspace.mkdir()
    # copy the source directory so __dirname resolves into the disposable release
    shutil.copytree(
        ROOT / "server",
        workspace / "server",
        symlinks=True,
        ignore=shutil.ignore_patterns(".env*", "node_modules", "dist"),
    )
    # reuse the same source loader, shared contracts and installed dependencies
    for name in ("scripts", "shared", "node_modules", "tsconfig.json"):
        (workspace / name).symlink_to(ROOT / name)
    (workspace / "dist").symlink_to(dist, target_is_directory=True)
    return workspace / "server"


def compare(
    binary: Path,
    dist: Path,
    node_executable: Path,
    scratch: Path,
    *,
    warmups: int,
    samples: int,
) -> dict[str, Any]:
    """Require the same release asset, public host, and persistent TLS on both owners."""
    bench = runpy.run_path(str(HERE / "read_benchmark.py"))
    renderer = runpy.run_path(str(HERE / "renderer_smoke.py"))
    node_source = node_workspace(scratch, dist)
    tls = scratch / "tls"
    secure = renderer["tls_environment"](tls)
    node_env = {
        "AUTH0_DOMAIN": "benchmark-auth0.invalid",
        "AUTH0_CLIENT_AUDIENCE": "https://benchmark-auth0.invalid/api",
        "BASE_URL": "https://ferry.fyi",
        "DATABASE_URL": "postgres://fixture:fixture@127.0.0.1:1/fixture",
        "FERRY_BENCHMARK_CERT": secure["FERRY_LOCAL_HTTPS_CERT"],
        "FERRY_BENCHMARK_KEY": secure["FERRY_LOCAL_HTTPS_KEY"],
        "FERRY_BENCHMARK_RELEASE": str(dist),
        "HOME": str(Path.home()),
        "LC_ALL": "C",
        # Artifacts are production-built; the harness refuses any live Firebase credential.
        "NODE_ENV": "test",
        "NODE_PATH": str(ROOT / "node_modules"),
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "RELEASE_VERSION": "0" * 64,
    }
    rust_env = renderer["environment"](dist, node_executable) | secure
    with contextlib.ExitStack() as stack:
        node, node_port = bench["start"](
            bench["node_command"](str(node_executable), NODE_OWNER, has_database=False),
            cwd=node_source,
            env=node_env,
        )
        stack.callback(bench["stop"], node)
        rust, rust_port = bench["start"](
            [str(binary), "127.0.0.1:0"], cwd=ROOT, env=rust_env
        )
        stack.callback(bench["stop"], rust)
        (renderer_pid,) = renderer["renderer_pids"](rust.pid)
        ca = ssl.create_default_context(cafile=str(tls / "ca.crt"))
        node_connection, rust_connection = (
            stack.enter_context(
                contextlib.closing(
                    http.client.HTTPSConnection(
                        "127.0.0.1", port, timeout=5, context=ca
                    )
                )
            )
            for port in (node_port, rust_port)
        )
        digest = parity(bench, node_connection, rust_connection)

        def timing(connection: http.client.HTTPConnection) -> int:
            """Read the warmed complete fixed page over persistent TLS."""
            return bench["timed_read"](connection, PATH, headers=HEADERS)

        measurements = bench["pair_samples"](
            node,
            rust,
            node_connection,
            rust_connection,
            timing,
            warmups,
            samples,
            rust_renderer=renderer_pid,
        )
        assert renderer["renderer_pids"](rust.pid) == {renderer_pid}
    return {
        "classification": "controlled fixed-page SSR cache hit; not frozen Tier F",
        "request": {"path": PATH, "transport": "loopback TLS", "keep_alive": True},
        "identity": {
            "node_harness_sha256": bench["file_digest"](NODE_OWNER),
            "node_no_database_sha256": bench["file_digest"](bench["NODE_NO_DATABASE"]),
            "rust_binary_sha256": bench["file_digest"](binary),
            "react_artifact_sha256": bench["file_digest"](
                dist / "ssr/entry-server.mjs"
            ),
        },
        "parity": {"get_and_head": True, "normalized_body_sha256": digest},
        "warmups_per_owner": warmups,
        "resource_scope": "owner processes and retained Node renderer; no database or jobs",
        **measurements,
    }


def run(binary: Path, warmups: int, samples: int) -> dict[str, Any]:
    """Build the real React release in bounded scratch, then compare both owners."""
    found = shutil.which("node")
    if found is None:
        raise RuntimeError("Node is required for the fixed SSR benchmark")
    node = Path(found).resolve()
    renderer = runpy.run_path(str(HERE / "renderer_smoke.py"))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ssr-benchmark-"
    ) as temp:
        scratch = Path(temp)
        dist = renderer["build_release"](scratch, node)
        return compare(binary, dist, node, scratch, warmups=warmups, samples=samples)
