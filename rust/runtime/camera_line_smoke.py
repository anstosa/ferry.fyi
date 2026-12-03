"""Compare the Rust cold camera-line route with the installed Node public service."""

import contextlib
import http.client
import json
import select
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
ORACLE_MARKER = "FERRY_CAMERA_LINE_FIXTURE "
ORACLE = r"""
Date.now = () => 1700000000123;
const {
  getPublicCameraLineDetections,
  selectPublicLineDetectionCameraIds,
} = require("~/services/public/cameras");
const { getLineDetectionCameraIds } = require("~/lib/cameraLineDetection");

const run = async () => {
  const configured = getLineDetectionCameraIds();
  const defaults = await getPublicCameraLineDetections(configured);
  const single = await getPublicCameraLineDetections(["9164"]);
  const invalid = selectPublicLineDetectionCameraIds([
    "9164",
    "bad-camera",
    "bad-camera",
  ]);
  process.stdout.write(
    "FERRY_CAMERA_LINE_FIXTURE " +
      JSON.stringify({ configured, defaults, invalid, single }) +
      "\n"
  );
};
run().catch(() => { process.exitCode = 1; });
"""


def node_source() -> dict:
    """Run the installed cache-only service with a deterministic wall clock."""
    node = shutil.which("node")
    # require the actual installed Node owner for parity evidence
    if node is None:
        raise RuntimeError("Node is required for camera-line parity")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-line-oracle-"
    ) as temp:
        script = Path(temp) / "camera-line-fixture.ts"
        script.write_text(ORACLE)
        result = subprocess.run(
            [node, PROJECT / "scripts/register-esbuild.js", script],
            cwd=PROJECT / "server",
            env={
                "BASE_URL": "https://ferry.fyi",
                "LC_ALL": "C",
                "NODE_ENV": "test",
            },
            capture_output=True,
            text=True,
            check=True,
            timeout=10,
        )
    [wire] = [
        line.removeprefix(ORACLE_MARKER)
        for line in result.stdout.splitlines()
        # ignore incidental dependency output without accepting it as fixture data
        if line.startswith(ORACLE_MARKER)
    ]
    return json.loads(wire)


@contextlib.contextmanager
def listener(binary: Path, *, enabled: bool):
    """Run one opt-in local listener without database or provider configuration."""
    environment = {"LC_ALL": "C"}
    # keep the incomplete route unavailable unless the isolated fixture opts in
    if enabled:
        environment["FERRY_LOCAL_ENABLE_CAMERA_LINE_READ"] = "1"
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=environment,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 4)[0]
            announcement = process.stdout.readline().strip()
            assert announcement.startswith("listening 127.0.0.1:"), announcement
            yield int(announcement.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=7) == 0
        finally:
            # retain custody if an assertion interrupts the normal shutdown path
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def request(port: int, method: str, target: str):
    """Read one complete loopback response without redirect or decompression behavior."""
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        connection.request(method, target)
        response = connection.getresponse()
        return response.status, response.read(), dict(response.getheaders())
    finally:
        connection.close()


def normalized_statuses(statuses: dict) -> dict:
    """Remove only independently sampled clocks before structural parity comparison."""
    return {
        camera_id: {
            field: value
            for field, value in status.items()
            # compare all source-owned fields while allowing independent clocks
            if field != "checkedAt"
        }
        for camera_id, status in statuses.items()
    }


def assert_clocks(statuses: dict, before: int, after: int) -> None:
    """Require every cache-miss clock to come from the bounded HTTP request interval."""
    for status in statuses.values():
        checked_at = status["checkedAt"]
        assert before <= checked_at <= after, checked_at


def check(binary: Path) -> None:
    """Prove exact cold-cache bodies, query selection, HEAD policy, and opt-in isolation."""
    source = node_source()
    assert source["configured"] == [
        "9174",
        "9166",
        "9172",
        "9175",
        "9161",
        "9728",
        "9394",
        "9164",
    ]
    assert source["invalid"] == {
        "cameraIds": ["9164"],
        "invalidCameraIds": ["bad-camera"],
    }
    with listener(binary, enabled=False) as port:
        assert request(port, "GET", "/api/cameras/line-detection")[0] == 503
    with listener(binary, enabled=True) as port:
        before = int(time.time())
        status, body, headers = request(port, "GET", "/api/cameras/line-detection")
        after = int(time.time())
        assert status == 200
        assert headers.get("cache-control") == "no-store"
        assert headers.get("cdn-cache-control") == "no-store"
        assert headers.get("surrogate-control") == "no-store"
        payload = json.loads(body)
        assert normalized_statuses(payload["body"]) == normalized_statuses(
            source["defaults"]
        )
        assert_clocks(payload["body"], before, after)

        before = int(time.time())
        status, body, single_headers = request(
            port,
            "GET",
            "/api/cameras/line-detection?ids=%209164%20&includeDetections=true",
        )
        after = int(time.time())
        assert status == 200
        single_payload = json.loads(body)
        assert normalized_statuses(single_payload["body"]) == normalized_statuses(
            source["single"]
        )
        assert_clocks(single_payload["body"], before, after)

        status, repeated, _ = request(
            port,
            "GET",
            "/api/cameras/line-detection?ids=9164&ids=9166",
        )
        assert status == 200
        assert set(json.loads(repeated)["body"]) == set(source["defaults"])

        status, invalid, _ = request(
            port,
            "GET",
            "/api/cameras/line-detection?ids=9164,bad-camera,bad-camera",
        )
        assert status == 400
        assert json.loads(invalid)["body"] == {
            "error": "Invalid camera ids",
            "invalidCameraIds": ["bad-camera"],
        }
        assert request(port, "GET", "/api/cameras/line-detection?ids=9162")[0] == 400

        status, head_body, head_headers = request(
            port, "HEAD", "/api/cameras/line-detection?ids=9164"
        )
        assert status == 200 and not head_body
        assert head_headers.get("content-length") == single_headers.get(
            "content-length"
        )
        assert head_headers.get("etag")
    print(
        "Camera line parity: exact reviewed saved polygons, cold-cache misses, query selection, "
        "HEAD, no-store, and opt-in isolation passed"
    )
