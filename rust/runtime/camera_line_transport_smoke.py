"""Verify WSDOT TLS, reviewed roster, exact saved mask, and recent-result reuse."""

import json
import runpy
import ssl
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
IMAGE = b"disposable classical detector pixels"


def check(binary: Path) -> None:
    """Use only local synthetic image and detector servers."""
    pipeline = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    fixture = pipeline["Fixture"]
    server = pipeline["server"]
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    cameras = json.loads((ROOT / "shared/data/camera-detection-areas.json").read_text())
    camera_id = "9172"
    camera = cameras["cameras"][camera_id]
    image_url = camera["imageUrl"]
    image_path = urlsplit(image_url).path
    fetched = []
    masks = []

    class Camera(fixture):
        """Assert source identity even when the connection is fixture-local."""

        def do_GET(self) -> None:
            """Return exact bytes only for the saved reviewed camera."""
            assert self.headers["Host"] == "images.wsdot.wa.gov"
            assert self.path == image_path
            fetched.append(self.path)
            self.binary(IMAGE, "image/jpeg")

    class Detector(fixture):
        """Require exact classical rather than OpenAI preparation headers."""

        def do_POST(self) -> None:
            """Verify uploaded bytes, camera identifiers, saved mask and closed scope."""
            assert self.path == "/detect"
            assert self.headers["Content-Type"] == "image/jpeg"
            assert self.headers["X-Camera-Id"] == camera_id
            assert self.headers["X-Image-Url"] == image_url
            assert not self.headers.get("Authorization")
            assert self.payload() == IMAGE
            masks.append(json.loads(self.headers["X-Detection-Areas"]))
            self.json({"detections": []})

    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-line-") as directory:
        folder = Path(directory)
        certificates(folder, "DNS:images.wsdot.wa.gov")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        with server(Camera, context) as camera_port, server(Detector) as detector_port:
            env = {
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT": f"127.0.0.1:{camera_port}",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA": str(folder / "ca.crt"),
                "FERRY_LOCAL_CLASSICAL_DETECTOR_FIXTURE_ENDPOINT": f"http://127.0.0.1:{detector_port}/detect",
                "FERRY_LOCAL_CLASSICAL_DETECTOR_FIXTURE_CAMERA": camera_id,
            }
            command = [str(binary), "--verify-disposable-camera-line-transport"]
            subprocess.run(command, env=env, timeout=10, check=True)
            # unreviewed identifiers never reach either provider
            excluded = next(
                key
                for key, saved in cameras["cameras"].items()
                if not saved["reviewed"]
            )
            env["FERRY_LOCAL_CLASSICAL_DETECTOR_FIXTURE_CAMERA"] = excluded
            unreachable = subprocess.run(
                command, env=env, timeout=5, capture_output=True, check=False
            )
            assert unreachable.returncode and b"not reviewed" in unreachable.stderr

    assert fetched == [image_path]
    assert len(masks) == 1
    assert {area["id"] for area in masks[0]["allowedAreas"]} == {
        area["id"] for area in camera["allowedAreas"]
    }
    print(
        "Classical camera: TLS image, exact saved mask, reviewed-only, sanitized result and reuse passed"
    )
