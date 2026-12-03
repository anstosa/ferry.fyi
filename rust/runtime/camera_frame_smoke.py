"""Compare public camera frames with Node through a verified TLS fixture."""

import concurrent.futures
import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
URLS = (
    ("images.wsdot.wa.gov", "/wsf/fridayharbor/friholding.jpg"),
    ("www.seattle.gov", "/trafficcams/images/Fauntleroy_SW_Cloverdale_NS.jpg"),
)
MODIFIED = "Sun, 06 Nov 1994 08:49:37 GMT"
API = "/api/cameras/frames"
SELECTED = f"{API}?ids=9377,1233,1233,unknown"
ENV_KEY = "FERRY_LOCAL_CAMERA_FRAME_FIXTURE"
ORACLE = r"""
const { cameras } = require("shared/data/wsf-core.json");
const { Camera } = require("~/models/Camera");
for (const id of ["1233", "9377"]) {
  // populate the same source cache as normal camera refresh
  const camera = new Camera({});
  Object.assign(camera, cameras[id]);
  camera.save();
}
global.fetch = async (url, options) => {
  if (options.method !== "HEAD") throw new Error("unexpected method");
  if (url === cameras["9377"].image.url) return new Response(null, {status: 503});
  if (url !== cameras["1233"].image.url) throw new Error("unexpected target");
  return new Response(null, {headers: {
    "etag": '"frame-1"',
    "last-modified": "Sun, 06 Nov 1994 08:49:37 GMT",
    "content-length": "123",
  }});
};
// install the egress-free fetch boundary before the tracker captures it
const { getPublicCameraFrames } = require("~/services/public/cameras");
getPublicCameraFrames(["9377", "1233", "1233", "unknown"]).then((result) => {
  process.stdout.write(JSON.stringify(result));
}).catch(() => { process.exitCode = 1; });
"""


def normalize(value: dict) -> dict:
    """Compare every field except the independently sampled check instant."""
    for status in value["frames"].values():
        del status["checkedAt"]
    return value


def expected() -> dict:
    """Read the source service with checked-in camera data and fixed headers."""
    node = shutil.which("node")
    # use the checked-in source via the installed runtime without inheriting environment
    if node is None:
        raise RuntimeError("Node is required for camera frame parity")
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-frame-js-") as temp:
        script = Path(temp) / "frames.ts"
        script.write_text(ORACLE)
        result = subprocess.run(
            [node, ROOT / "scripts/register-esbuild.js", script],
            cwd=ROOT / "server",
            env={
                "BASE_URL": "https://ferry.fyi",
                "NODE_ENV": "test",
                "LC_ALL": "C",
                "NODE_PATH": str(ROOT / "node_modules"),
            },
            capture_output=True,
            check=True,
            timeout=8,
        )
    return normalize(json.loads(result.stdout))


def exercise(
    binary: Path,
    server: http.server.ThreadingHTTPServer,
    folder: Path,
    observed: list[tuple[str, str]],
    canonical: dict,
) -> None:
    """Exercise HTTP admission, coalescing, isolated routes and wrong-root rejection."""
    process = runpy.run_path(str(HERE / "read_benchmark.py"))
    request = runpy.run_path(str(HERE / "camera_line_smoke.py"))["request"]
    environment = {
        "LC_ALL": "C",
        ENV_KEY: "1",
        f"{ENV_KEY}_ENDPOINT": f"127.0.0.1:{server.server_port}",
        f"{ENV_KEY}_CA": str(folder / "ca.crt"),
    }
    runtime, port = process["start"](
        [str(binary), "127.0.0.1:0"], cwd=ROOT, env=environment
    )
    try:
        assert request(port, "GET", "/api/cameras/line-detection")[0] == 503
        absent = request(port, "GET", f"{API}?ids=1233&ids=9377")
        assert json.loads(absent[1])["body"] == {"frames": {}, "sourceUpdatedAt": None}
        # two clients overlap before either camera's HEAD response can settle
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as workers:
            reads = [workers.submit(request, port, "GET", SELECTED) for _ in range(2)]
            first, joined = (read.result(timeout=4) for read in reads)
        assert first[0] == joined[0] == 200 and first[1] == joined[1]
        assert first[2]["cache-control"] == "no-store"
        value = json.loads(first[1])["body"]
        assert list(value["frames"]) == list(canonical["frames"])
        assert normalize(value) == canonical
        head = request(port, "HEAD", SELECTED)
        assert head[:2] == (200, b"")
        assert head[2]["content-length"] == first[2]["content-length"]
        assert sorted(observed) == sorted(URLS)
    finally:
        process["stop"](runtime)
    runtime, port = process["start"](
        [str(binary), "127.0.0.1:0"],
        cwd=ROOT,
        env=environment | {f"{ENV_KEY}_CA": str(folder / "other.crt")},
    )
    try:
        status, body, _ = request(port, "GET", f"{API}?ids=1233")
        assert status == 200
        assert json.loads(body)["body"]["frames"]["1233"]["error"] == "fetch failed"
        assert sorted(observed) == sorted(URLS)
    finally:
        process["stop"](runtime)


def check(binary: Path) -> None:
    """Drive real parallel HEAD requests without letting either owner call the Internet."""
    canonical = expected()
    observed: list[tuple[str, str]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Return immutable source validators or a second provider's error."""

        def log_message(self, *_args: object) -> None:
            """Keep request targets out of fixture diagnostics."""

        def do_HEAD(self) -> None:
            """Observe exactly the seeded authority and target without sending images."""
            target = (self.headers["Host"], self.path)
            observed.append(target)
            time.sleep(0.15)
            # return only one allowed success with a deliberately stale source time
            if target == URLS[0]:
                self.send_response(200)
                self.send_header("ETag", '"frame-1"')
                self.send_header("Last-Modified", MODIFIED)
                self.send_header("Content-Length", "123")
            else:
                self.send_response(503 if target == URLS[1] else 404)
            self.end_headers()

    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-frame-tls-") as temp:
        folder = Path(temp)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            folder, ",".join(f"DNS:{host}" for host, _ in URLS)
        )
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(folder / "server.crt", folder / "server.key")
        tls.set_alpn_protocols(["http/1.1"])
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            server.socket = tls.wrap_socket(server.socket, server_side=True)
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                exercise(binary, server, folder, observed, canonical)
            finally:
                server.shutdown()
                worker.join(timeout=2)
            assert not worker.is_alive()
    print(
        "Camera frame HTTP: source parity, exact HEADs, coalescing, HEAD metadata and TLS passed"
    )
