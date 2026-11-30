"""Run one guarded five-minute camera loop with migrated SQL and inert TLS providers."""

import base64
import contextlib
import hashlib
import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CAMERAS = json.loads((ROOT / "shared/data/camera-detection-areas.json").read_text())
TERMINAL = CAMERAS["cameras"]["9172"]["terminalId"]
SELECTED = {
    camera_id: config
    for camera_id, config in CAMERAS["cameras"].items()
    if config["terminalId"] == TERMINAL
    and config["reviewed"]
    and config.get("detectionEnabled", True)
    and config["allowedAreas"]
}
PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+i6D0AAAAASUVORK5CYII="
)
IMAGE = base64.b64encode(PNG).decode()


class Fixture(http.server.BaseHTTPRequestHandler):
    """Return bounded fixture content and keep request evidence private."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_args: object) -> None:
        """Omit source identifiers from provider logs."""

    def binary(
        self, value: bytes, content_type: str, *, modified: bool = False
    ) -> None:
        """Write exactly one length-framed response."""
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(value)))
        self.send_header("Connection", "close")
        # use an independently fixed camera freshness witness
        if modified:
            self.send_header("Last-Modified", "Tue, 21 Jul 2026 15:59:30 GMT")
            self.send_header("ETag", '"fixture camera"')
        self.end_headers()
        self.wfile.write(value)

    def json(self, value: object) -> None:
        """Return compact exact JSON."""
        self.binary(
            json.dumps(value, separators=(",", ":")).encode(), "application/json"
        )

    def payload(self) -> bytes:
        """Read only the advertised request content length."""
        return self.rfile.read(int(self.headers["Content-Length"]))


@contextlib.contextmanager
def server(handler, context=None):
    """Serve one disposable authorized loopback listener."""
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as instance:
        # use fixed TLS identities for both simulated external origins
        if context is not None:
            instance.socket = context.wrap_socket(instance.socket, server_side=True)
        worker = threading.Thread(target=instance.serve_forever)
        worker.start()
        try:
            yield instance.server_port
        finally:
            instance.shutdown()
            worker.join(timeout=4)
            assert not worker.is_alive()


def check(binary: Path) -> None:
    """Prove reviewed-only fetches, ordered polygons, one grouped prompt and a durable result."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    tls = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
    oracle = runpy.run_path(str(HERE / "openai_camera_https_smoke.py"))
    fetched: list[str] = []
    prepared: list[str] = []
    prompts: list[list[str]] = []
    paths = {
        urlsplit(config["imageUrl"]).path: camera_id
        for camera_id, config in SELECTED.items()
    }

    class Camera(Fixture):
        """Verify real WSDOT authority and return one synthetic recent image."""

        def do_GET(self) -> None:
            """Serve only the saved reviewed camera routes."""
            assert self.headers["Host"] == "images.wsdot.wa.gov"
            fetched.append(paths[self.path])
            self.binary(PNG, "image/png", modified=True)

    class Detector(Fixture):
        """Return native-scale PNG plus independently checked marker evidence."""

        def do_POST(self) -> None:
            """Receive saved polygons without any provider key or caller URL."""
            assert self.path == "/prepare"
            assert self.headers["Content-Type"] == "image/png"
            assert not self.headers.get("Authorization")
            camera_id = self.headers["X-Camera-Id"]
            saved = SELECTED[camera_id]
            geometry = json.loads(self.headers["X-Detection-Areas"])
            assert geometry == {
                key: saved[key]
                for key in ("allowedAreas", "excludedAreas", "frameSize")
                if key in saved
            }
            assert self.payload() == PNG
            prepared.append(camera_id)
            size = saved["frameSize"]
            self.json(
                {
                    "imageBase64": IMAGE,
                    "fingerprint": hashlib.sha256(camera_id.encode()).hexdigest(),
                    "sourceWidth": size["width"],
                    "sourceHeight": size["height"],
                    "width": 1,
                    "height": 1,
                    "rotationDegrees": 0,
                    "laneIds": [area["id"] for area in saved["allowedAreas"]],
                }
            )

    class Model(Fixture):
        """Validate exact prepared image content before returning strict lane results."""

        def do_POST(self) -> None:
            """Return one result per supplied camera and lane."""
            assert self.path == "/v1/responses"
            assert self.headers["Host"] == "api.openai.com"
            assert self.headers["Authorization"] == "Bearer fixture-camera-key"
            payload = json.loads(self.payload())
            assert payload["model"] == "fixture-camera-model"
            assert (
                payload["store"] is False
                and payload["instructions"] == oracle["prompt"]()
            )
            content = payload["input"][0]["content"]
            images = []
            ids = []
            # keep the submitted paired content and marker order observable
            for text, image in zip(content[::2], content[1::2], strict=True):
                details = json.loads(text["text"])
                camera_id = details["cameraId"]
                lanes = [lane["id"] for lane in SELECTED[camera_id]["allowedAreas"]]
                assert details["laneIds"] == lanes
                assert details["laneMarkers"] == [
                    {"marker": index, "laneId": lane_id}
                    for index, lane_id in enumerate(lanes, 1)
                ]
                assert image["image_url"] == f"data:image/png;base64,{IMAGE}"
                ids.append(camera_id)
                images.append(
                    {
                        "cameraId": camera_id,
                        "visibilityProblems": False,
                        "lanes": [
                            {
                                "cameraId": camera_id,
                                "laneId": lane_id,
                                "skippedDueToVisibility": False,
                                "occupancyState": "high",
                                "passing": False,
                            }
                            for lane_id in lanes
                        ],
                    }
                )
            prompts.append(ids)
            self.json(oracle["envelope"]({"images": images}))

    with (
        fixture["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-camera-round-"
        ) as temp,
    ):
        folder = Path(temp)
        tls["certificates"](folder, "DNS:images.wsdot.wa.gov,DNS:api.openai.com")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        context.set_alpn_protocols(["http/1.1"])
        with (
            server(Camera, context) as camera_port,
            server(Detector) as detector_port,
            server(Model, context) as model_port,
        ):
            run = subprocess.run(
                [binary, "--verify-disposable-openai-camera-pipeline"],
                env={
                    "LC_ALL": "C",
                    "FERRY_LOCAL_DATABASE_URL": dsn,
                    "FERRY_LOCAL_CAMERA_PIPELINE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_CAMERA_PIPELINE_SOURCE": f"127.0.0.1:{camera_port}",
                    "FERRY_LOCAL_CAMERA_PIPELINE_PROVIDER": f"127.0.0.1:{model_port}",
                    "FERRY_LOCAL_CAMERA_PIPELINE_DETECTOR": f"http://127.0.0.1:{detector_port}/prepare",
                },
                capture_output=True,
                check=False,
                text=True,
                timeout=30,
            )
            assert run.returncode == 0, (run.stderr, fetched, prepared, prompts)
        assert sorted(fetched) == sorted(SELECTED)
        assert sorted(prepared) == sorted(SELECTED)
        assert len(prompts) == 1 and sorted(prompts[0]) == sorted(SELECTED)
        stored = fixture["sql"](
            container,
            'SELECT "state" FROM "OpenaiCameraPipelineStates" WHERE "key"=\'default\';',
        )
        assert "imageBase64" not in stored and "fixture-camera-key" not in stored
        state = json.loads(stored)
        node = shutil.which("node")
        assert node is not None
        signature = subprocess.run(
            [
                node,
                "scripts/register-esbuild.js",
                "rust/runtime/openai_camera_digest_oracle.cjs",
            ],
            cwd=ROOT,
            env={"LC_ALL": "C", "TS_NODE_PROJECT": "server/tsconfig.json"},
            capture_output=True,
            check=True,
            text=True,
            timeout=8,
        ).stdout
        assert state["cameras"]["9172"]["inferenceKey"] == signature
        assert state["terminals"][TERMINAL]["coverage"] == "full"
        assert state["cameras"]["9166"]["lanes"][0] == {
            "cameraId": "9166",
            "laneId": "clinton_holding_lane_1",
            "sectionIds": [
                "clinton_clinton_terminal_holding_lane_1_front",
                "clinton_clinton_terminal_holding_lane_1_back",
            ],
            "occupancyState": "high",
            "skippedDueToVisibility": False,
        }
    print(
        "OpenAI production round: reviewed source bytes, private packing, one prompt, slot replay and merged lane state passed"
    )
