"""Exercise bounded cold SSR concurrency against a barrier renderer."""

import concurrent.futures
import contextlib
import http.client
import json
import re
import runpy
import ssl
import subprocess
import threading
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SNAPSHOT = re.compile(
    rb'<script(?=[^>]*\bid="ferry-fyi-public-ssr-snapshot")[^>]*>(.*?)</script>',
    re.DOTALL,
)
FAILURE_MARKER = b'data-ferry-fyi-render-mode="failure"'
CORPUS = r"""
import ROUTES from "shared/data/route-terminal-ids.json";
import { SEO_INDEXABLE_PATHS } from "shared/lib/seo";
import { getCanonicalRouteBasePath } from "shared/lib/ssrRouteMatch";

const directions = new Map<string, { mateId: string; path: string; terminalId: string }>();
// enumerate every checked-in directed terminal pair
for (const { terminalIds } of Object.values(ROUTES)) {
  for (const terminalId of terminalIds) {
    for (const mateId of terminalIds) {
      // omit self-pairs before asking the canonical resolver
      if (mateId === terminalId) continue;
      const path = getCanonicalRouteBasePath(terminalId, mateId);
      // retain only production-representable identities
      if (path) directions.set(path, { mateId, path, terminalId });
    }
  }
}
process.stdout.write(JSON.stringify({
  directions: [...directions.values()].sort((left, right) => left.path.localeCompare(right.path)),
  fixed: SEO_INDEXABLE_PATHS,
}));
"""


def canonical_corpus(node: Path, scratch: Path) -> tuple[list[str], list[dict]]:
    """Derive fixed and directional identities from production canonical sources."""
    script = scratch / "renderer-concurrency-corpus.ts"
    source = CORPUS.replace('from "shared/', f'from "{ROOT}/shared/')
    script.write_text(source)
    result = subprocess.run(
        [node, ROOT / "scripts/register-esbuild.js", script],
        cwd=ROOT,
        env={"HOME": str(Path.home()), "LC_ALL": "C", "NODE_ENV": "test"},
        capture_output=True,
        text=True,
        timeout=12,
        check=True,
    )
    corpus = json.loads(result.stdout)
    fixed = [path for path in corpus["fixed"] if path != "/"]
    directions = corpus["directions"]
    assert len(fixed) >= 8 and len(set(fixed)) == len(fixed)
    paths = [direction["path"] for direction in directions]
    assert len(directions) >= 8 and len(set(paths)) == len(directions)
    return fixed[:8], directions[:8]


def fixture_node(
    node: Path, scratch: Path, label: str, *, process_timeout: bool = False
) -> Path:
    """Create one executable barrier artifact with tmpfs-local control files."""
    executable = scratch / f"renderer-concurrency-{label}.mjs"
    source = (HERE / "renderer_concurrency_fixture.mjs").read_text()
    executable.write_text(f"#!{node}\n{source}")
    executable.chmod(0o700)
    # select the no-release process-timeout mode before child startup
    if process_timeout:
        control_file(executable, "timeout").write_text("timeout\n")
    return executable


def control_file(executable: Path, suffix: str) -> Path:
    """Name one fixture control file without exposing it to the renderer input."""
    return executable.with_name(f"{executable.name}.{suffix}")


def wait_for(path: Path, seconds: float) -> None:
    """Wait for one bounded fixture signal."""
    deadline = time.monotonic() + seconds
    # poll only the tmpfs fixture signal
    while not path.exists():
        # fail before an application deadline can obscure the cause
        if time.monotonic() >= deadline:
            raise AssertionError(f"fixture signal missing: {path.name}")
        time.sleep(0.005)


def lines(path: Path) -> list[str]:
    """Read a bounded correlation receipt if the renderer created it."""
    return path.read_text().splitlines() if path.exists() else []


def request(
    port: int,
    context: ssl.SSLContext,
    path: str,
    gate: threading.Barrier,
    dispatched: threading.Event,
) -> dict:
    """Issue one isolated HTTPS request and retain only bounded response evidence."""
    with contextlib.closing(
        http.client.HTTPSConnection("127.0.0.1", port, timeout=12, context=context)
    ) as connection:
        gate.wait(timeout=3)
        began = time.monotonic()
        connection.request(
            "GET", path, headers={"Host": "ferry.fyi", "Accept": "text/html"}
        )
        dispatched.set()
        response = connection.getresponse()
        body = response.read()
        return {
            "body": body,
            "elapsed_ms": int((time.monotonic() - began) * 1000),
            "retry_after": response.getheader("Retry-After"),
            "robots": response.getheader("X-Robots-Tag"),
            "status": response.status,
        }


def classify(paths: list[str], results: list[dict], exchanges: list[str]) -> dict:
    """Classify snapshot, unavailable, and deadline outcomes without payload logging."""
    snapshots = 0
    unavailable = 0
    deadlines = 0
    # require every response to match its requested canonical identity
    for path, result in zip(paths, results, strict=True):
        body = result["body"]
        marker = FAILURE_MARKER in body
        embedded = SNAPSHOT.findall(body)
        # validate successful bytes as the real public snapshot document
        if result["status"] == 200 and not marker:
            assert len(embedded) == 1
            assert json.loads(embedded[0])["canonicalPath"] == path.partition("?")[0]
            snapshots += 1
        # distinguish the independent observer deadline from unavailable
        elif result["status"] == 200 and marker:
            assert result["retry_after"] is None and not embedded
            deadlines += 1
        # require the actor failure's complete HTTP policy
        elif result["status"] == 503:
            assert result["retry_after"] == "30"
            assert result["robots"].startswith("noindex")
            assert marker and not embedded
            unavailable += 1
        else:
            raise AssertionError((result["status"], result["retry_after"]))
    completed = [json.loads(line) for line in exchanges]
    process_elapsed = max((entry["elapsedMs"] for entry in completed), default=0)
    http_elapsed = max(result["elapsed_ms"] for result in results)
    return {
        "response_snapshot_200": snapshots,
        "response_unavailable_503": unavailable,
        "response_deadline_marker_200": deadlines,
        "http_elapsed_ms_max": http_elapsed,
        "process_elapsed_ms_max": process_elapsed,
    }


def burst(
    port: int,
    owner: int,
    context: ssl.SSLContext,
    executable: Path,
    paths: list[str],
    *,
    hold_first: bool,
) -> tuple[dict, list[dict]]:
    """Send eight requests together and release the first renderer exchange."""
    assert len(paths) == 8
    gate = threading.Barrier(9)
    dispatched = [threading.Event() for _ in paths]
    started_file = control_file(executable, "started")
    completed_file = control_file(executable, "completed")
    before_started = len(lines(started_file))
    before_completed = len(lines(completed_file))
    child_counts = []
    stop_monitor = threading.Event()

    def monitor_children() -> None:
        """Sample renderer custody throughout the complete HTTP burst."""
        # stop only after all response bodies have completed
        while not stop_monitor.is_set():
            child_counts.append(len(renderer_pids(owner)))
            stop_monitor.wait(0.005)

    monitor = threading.Thread(target=monitor_children, daemon=True)
    monitor.start()
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            futures = [
                pool.submit(request, port, context, path, gate, dispatched[index])
                for index, path in enumerate(paths)
            ]
            gate.wait(timeout=3)
            # confirm all client writes precede the fixture release
            for event in dispatched:
                assert event.wait(timeout=3)
            # a cold burst holds only its first actual exchange
            if hold_first:
                wait_for(control_file(executable, "entered"), 3)
                time.sleep(0.08)
                control_file(executable, "release").write_text("release\n")
            results = [future.result(timeout=12) for future in futures]
    finally:
        stop_monitor.set()
        monitor.join(timeout=1)
    child_counts.append(len(renderer_pids(owner)))
    assert child_counts and max(child_counts) == min(child_counts) == 1
    started = lines(started_file)[before_started:]
    completed = lines(completed_file)[before_completed:]
    classified = classify(paths, results, completed)
    receipt = {
        "http_requests_completed": len(results),
        "unique_request_identities": len(set(paths)),
        "renderer_exchanges_started": len(started),
        "renderer_exchanges_completed": len(completed),
        **classified,
        "renderer_child_count_min": min(child_counts),
        "renderer_child_count_max": max(child_counts),
    }
    return receipt, results


def renderer_pids(owner: int) -> set[int]:
    """Inspect the server's direct children across its Tokio threads."""
    children = set()
    # merge the stable child lists owned by every current server thread
    for thread in (Path("/proc") / str(owner) / "task").iterdir():
        try:
            children.update(
                int(pid) for pid in (thread / "children").read_text().split()
            )
        except FileNotFoundError:
            # tolerate only a worker retiring during observation
            continue
    return children


@contextlib.contextmanager
def monitor_child_sets(owner: int):
    """Sample direct renderer custody until the bounded case settles."""
    samples = []
    stop = threading.Event()

    def sample() -> None:
        """Retain PID sets without reading child command lines."""
        # sample until the owning case completes its last observation
        while not stop.is_set():
            samples.append(renderer_pids(owner))
            stop.wait(0.005)

    monitor = threading.Thread(target=sample, daemon=True)
    monitor.start()
    try:
        yield samples
    finally:
        stop.set()
        monitor.join(timeout=1)
        samples.append(renderer_pids(owner))


def assert_green(label: str, receipt: dict, *, exchanges: int) -> None:
    """Require the bounded healthy concurrency acceptance thresholds."""
    print(
        "Renderer concurrency receipt:",
        json.dumps({"case": label, **receipt}, sort_keys=True),
        flush=True,
    )
    assert receipt["http_requests_completed"] == 8
    assert receipt["renderer_exchanges_started"] == exchanges
    assert receipt["renderer_exchanges_completed"] == exchanges
    assert receipt["response_snapshot_200"] == 8
    assert receipt["response_unavailable_503"] == 0
    assert receipt["response_deadline_marker_200"] == 0
    assert receipt["renderer_child_count_min"] == 1
    assert receipt["renderer_child_count_max"] == 1
    # whole HTTP time conservatively bounds actor residence
    assert receipt["http_elapsed_ms_max"] <= 6_000
    assert receipt["process_elapsed_ms_max"] <= 6_000
    assert receipt["http_elapsed_ms_max"] < 12_000


def timeout_check(
    binary: Path,
    node: Path,
    scratch: Path,
    dist: Path,
    tls: dict[str, str],
    ca: Path,
    listener,
    path: str,
) -> None:
    """Observe one physical renderer timeout and nonoverlapping replacement."""
    executable = fixture_node(
        node, scratch, "fixed-process-timeout", process_timeout=True
    )
    configuration = {
        "LC_ALL": "C",
        "NODE_OPTIONS": "--invalid-renderer-fixture-option",
        "FERRY_LOCAL_RENDERER_RELEASE_ROOT": str(dist),
        "FERRY_LOCAL_RENDERER_NODE": str(executable),
        **tls,
    }
    context = ssl.create_default_context(cafile=str(ca))
    private = scratch / "private-descriptor"
    with (
        private.open("rb") as sentinel,
        listener(binary, configuration, sentinel.fileno()) as (port, owner),
    ):
        (old_child,) = renderer_pids(owner)
        with monitor_child_sets(owner) as child_sets:
            result = request(
                port,
                context,
                path,
                threading.Barrier(1),
                threading.Event(),
            )
            deadline = time.monotonic() + 6
            replacement = set()
            # wait for actor-owned replacement after old custody retires
            while not replacement:
                current = renderer_pids(owner)
                child_sets.append(current)
                replacement = current - {old_child}
                # bound replacement observation independently of HTTP time
                if not replacement and time.monotonic() >= deadline:
                    raise AssertionError("renderer replacement was not observed")
                time.sleep(0.01)
        started = lines(control_file(executable, "started"))
        completed = lines(control_file(executable, "completed"))
        classified = classify([path], [result], completed)
        assert len(started) == 1 and not completed
        assert classified["response_unavailable_503"] == 1
        assert classified["response_snapshot_200"] == 0
        assert classified["response_deadline_marker_200"] == 0
        assert len(replacement) == 1
        assert old_child not in renderer_pids(owner)
        assert child_sets and max(map(len, child_sets)) == 1
        assert result["elapsed_ms"] < 9_000
        receipt = {
            "case": "fixed-physical-process-timeout",
            "http_requests_completed": 1,
            "renderer_exchanges_started": len(started),
            "renderer_exchanges_completed": len(completed),
            **classified,
            "old_child_retired": True,
            "replacement_child_observed": bool(replacement),
            "renderer_child_count_max": max(map(len, child_sets)),
        }
        print(
            "Renderer concurrency receipt:",
            json.dumps(receipt, sort_keys=True),
            flush=True,
        )


def disconnect_check(
    binary: Path,
    node: Path,
    scratch: Path,
    dist: Path,
    tls: dict[str, str],
    ca: Path,
    listener,
    paths: list[str],
) -> None:
    """Close one client while its retained render settles before the next."""
    executable = fixture_node(node, scratch, "fixed-client-disconnect")
    configuration = {
        "LC_ALL": "C",
        "NODE_OPTIONS": "--invalid-renderer-fixture-option",
        "FERRY_LOCAL_RENDERER_RELEASE_ROOT": str(dist),
        "FERRY_LOCAL_RENDERER_NODE": str(executable),
        **tls,
    }
    context = ssl.create_default_context(cafile=str(ca))
    private = scratch / "private-descriptor"
    with (
        private.open("rb") as sentinel,
        listener(binary, configuration, sentinel.fileno()) as (port, owner),
    ):
        (child,) = renderer_pids(owner)
        first = http.client.HTTPSConnection(
            "127.0.0.1", port, timeout=12, context=context
        )
        try:
            with monitor_child_sets(owner) as child_sets:
                first.request(
                    "GET",
                    paths[0],
                    headers={"Host": "ferry.fyi", "Accept": "text/html"},
                )
                wait_for(control_file(executable, "entered"), 3)
                first.close()
                gate = threading.Barrier(2)
                dispatched = threading.Event()
                with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                    second = pool.submit(
                        request,
                        port,
                        context,
                        paths[1],
                        gate,
                        dispatched,
                    )
                    gate.wait(timeout=3)
                    assert dispatched.wait(timeout=3)
                    time.sleep(0.08)
                    control_file(executable, "release").write_text("release\n")
                    result = second.result(timeout=12)
        finally:
            first.close()
        started = lines(control_file(executable, "started"))
        completed = lines(control_file(executable, "completed"))
        classified = classify([paths[1]], [result], completed)
        assert len(started) == len(completed) == 2
        assert set(started) == {json.loads(line)["correlationId"] for line in completed}
        assert classified["response_snapshot_200"] == 1
        assert classified["response_unavailable_503"] == 0
        assert classified["response_deadline_marker_200"] == 0
        assert child_sets and all(sample == {child} for sample in child_sets)
        receipt = {
            "case": "fixed-client-disconnect",
            "client_disconnects_issued": 1,
            "observed_http_responses": 1,
            "renderer_exchanges_started": len(started),
            "renderer_exchanges_completed": len(completed),
            **classified,
            "renderer_child_count_min": min(map(len, child_sets)),
            "renderer_child_count_max": max(map(len, child_sets)),
        }
        print(
            "Renderer concurrency receipt:",
            json.dumps(receipt, sort_keys=True),
            flush=True,
        )


def fixed_check(
    binary: Path,
    node: Path,
    scratch: Path,
    dist: Path,
    tls: dict[str, str],
    ca: Path,
    listener,
    paths: list[str],
) -> dict:
    """Run the fixed distinct-cold actor control through isolated HTTPS."""
    executable = fixture_node(node, scratch, "fixed")
    configuration = {
        "LC_ALL": "C",
        "NODE_OPTIONS": "--invalid-renderer-fixture-option",
        "FERRY_LOCAL_RENDERER_RELEASE_ROOT": str(dist),
        "FERRY_LOCAL_RENDERER_NODE": str(executable),
        **tls,
    }
    context = ssl.create_default_context(cafile=str(ca))
    private = scratch / "private-descriptor"
    private.write_text("fixture descriptor")
    with (
        private.open("rb") as sentinel,
        listener(binary, configuration, sentinel.fileno()) as (port, owner),
    ):
        receipt, _ = burst(port, owner, context, executable, paths, hold_first=True)
        assert receipt["unique_request_identities"] == 8
    print(
        "Renderer concurrency receipt:",
        json.dumps({"case": "fixed-distinct-cold", **receipt}, sort_keys=True),
        flush=True,
    )
    timeout_check(binary, node, scratch, dist, tls, ca, listener, paths[0])
    disconnect_check(binary, node, scratch, dist, tls, ca, listener, paths[1:3])
    return receipt


def seed_historical_schedules(
    fixture: dict, container: str, directions: list[dict]
) -> list[str]:
    """Seed two completed service days for source-derived directional owners."""
    service_date = datetime(2026, 7, 21, 18, tzinfo=timezone.utc)
    rows = []
    # create one sailing for the selected day and its next-schedule day
    for index, direction in enumerate(directions):
        departure = direction["terminalId"]
        arrival = direction["mateId"]
        # canonical data IDs must remain safe integer SQL literals
        if not departure.isdecimal() or not arrival.isdecimal():
            raise AssertionError("non-numeric canonical terminal identity")
        # both source reads must resolve as completed historical values
        for day in range(2):
            departure_time = int((service_date + timedelta(days=day)).timestamp())
            rows.append(
                f"({index * 2 + day + 10000}, {departure}, {arrival}, "
                f"{departure_time}, 40, true, false, false, 0, 40, now(), now())"
            )
    fixture["sql"](
        container,
        """
        INSERT INTO "Crossings" (
          "id", "departureId", "arrivalId", "departureTime",
          "driveUpCapacity", "hasDriveUp", "hasReservations", "isCancelled",
          "reservableCapacity", "totalCapacity", "createdAt", "updatedAt"
        ) VALUES
        """
        + ",\n".join(rows)
        + ";",
    )
    return [f"{direction['path']}?date=2026-07-21" for direction in directions]


def dynamic_check(
    binary: Path,
    node: Path,
    scratch: Path,
    dist: Path,
    tls: dict[str, str],
    ca: Path,
    listener,
    directions: list[dict],
) -> None:
    """Run seeded dynamic distinct, same-key, and warm cache cases."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    content = runpy.run_path(str(HERE / "content_smoke.py"))
    with fixture["database"](
        image_tag="postgres:16-bookworm", prepare=schema["migrate"]
    ) as (container, dsn):
        content["seed"](fixture, container)
        completed_paths = seed_historical_schedules(fixture, container, directions)
        undated_paths = [direction["path"] for direction in directions]
        base = {
            "LC_ALL": "C",
            "NODE_OPTIONS": "--invalid-renderer-fixture-option",
            "FERRY_LOCAL_DATABASE_URL": dsn,
            "FERRY_LOCAL_ENABLE_CONTENT": "1",
            "FERRY_LOCAL_ENABLE_FEATURES": "1",
            "FERRY_LOCAL_ENABLE_HISTORICAL_SCHEDULE": "1",
            "FERRY_LOCAL_ENABLE_WSF_SEED": "1",
            "FERRY_LOCAL_RENDERER_RELEASE_ROOT": str(dist),
            "FERRY_LOCAL_SSR_HOME_NO_ADS": "1",
            **tls,
        }
        context = ssl.create_default_context(cafile=str(ca))
        private = scratch / "private-descriptor"
        # retain the undated cold case used for direct pre-fix comparison
        executable = fixture_node(node, scratch, "dynamic-undated")
        with (
            private.open("rb") as sentinel,
            listener(
                binary,
                {**base, "FERRY_LOCAL_RENDERER_NODE": str(executable)},
                sentinel.fileno(),
            ) as (port, owner),
        ):
            cold, _ = burst(
                port, owner, context, executable, undated_paths, hold_first=True
            )
            assert cold["unique_request_identities"] == 8
            assert_green("dynamic-undated-distinct-cold", cold, exchanges=8)
        # completed dated sources are cache-eligible for cold and warm proof
        executable = fixture_node(node, scratch, "dynamic-completed-dated")
        with (
            private.open("rb") as sentinel,
            listener(
                binary,
                {**base, "FERRY_LOCAL_RENDERER_NODE": str(executable)},
                sentinel.fileno(),
            ) as (port, owner),
        ):
            cold, _ = burst(
                port, owner, context, executable, completed_paths, hold_first=True
            )
            assert cold["unique_request_identities"] == 8
            assert_green("dynamic-completed-dated-distinct-cold", cold, exchanges=8)
            warm, _ = burst(
                port,
                owner,
                context,
                executable,
                completed_paths,
                hold_first=False,
            )
            assert_green("dynamic-completed-dated-warm", warm, exchanges=0)
            assert warm["unique_request_identities"] == 8
        # a fresh cache proves one owner and seven same-key coalesced callers
        executable = fixture_node(node, scratch, "dynamic-completed-dated-same-key")
        same_paths = [completed_paths[0]] * 8
        with (
            private.open("rb") as sentinel,
            listener(
                binary,
                {**base, "FERRY_LOCAL_RENDERER_NODE": str(executable)},
                sentinel.fileno(),
            ) as (port, owner),
        ):
            same, _ = burst(
                port, owner, context, executable, same_paths, hold_first=True
            )
            assert_green("dynamic-completed-dated-same-key", same, exchanges=1)
            assert same["unique_request_identities"] == 1
