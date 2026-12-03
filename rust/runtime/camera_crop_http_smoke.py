"""Exercise signed camera editor documents and saved-polygon crop over physical TLS."""

import hashlib
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PATH = "/api/admin/camera-detection/crop-preview"
SAVE_ANNOTATIONS = "/api/admin/camera-detection/save-annotations"
SAVE_LABELS = "/api/admin/camera-detection/save-benchmark-labels"
PUBLIC_ANNOTATIONS = "/api/debug/camera-detection/camera-detection-areas.json"
PUBLIC_OVERRIDES = "/api/debug/camera-detection/camera-display-overrides.json"
PUBLIC_BENCHMARK = "/api/debug/camera-detection/camera-benchmark.json"
PUBLIC_LABELS = "/api/debug/camera-detection/camera-benchmark-labels.json"
PUBLIC_FRAME = "/api/debug/camera-detection/camera-benchmark-frame"
PUBLIC_CAPTURES = "/api/debug/camera-detection/capture-runs"
CAPTURE_START = "/api/admin/camera-detection/capture-runs"
CAPTURE_SESSION = "fixture-capture-run"
CAPTURE_STOP = f"{CAPTURE_START}/{CAPTURE_SESSION}/stop"
CAPTURE_IMPORT = f"{CAPTURE_START}/{CAPTURE_SESSION}/import"
CAPTURE_DELETE = f"{CAPTURE_START}/{CAPTURE_SESSION}"
PAGE = "/dev/camera-detection/editor"


def check(binary: Path) -> None:
    """Reject nonowners and drafts before fetching one valid camera."""
    admin = runpy.run_path(str(HERE / "admin_http_smoke.py"))
    pipeline = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    features = runpy.run_path(str(HERE / "feature_smoke.py"))
    revocation = runpy.run_path(str(HERE / "revocation_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    server = pipeline["server"]
    fixture = pipeline["Fixture"]
    raw = pipeline["PNG"]
    camera = pipeline["SELECTED"]["9172"]
    fetched = []
    prepared = []
    node = shutil.which("node")
    assert node
    oracle = admin["ORACLE"].replace(
        '["GET", "/api/admin/operations"],',
        "\n".join(
            [
                f'["POST", "{PATH}"],',
                f'["POST", "{SAVE_ANNOTATIONS}"],',
                f'["POST", "{SAVE_LABELS}"],',
                f'["POST", "{CAPTURE_START}"],',
                f'["POST", "{CAPTURE_STOP}"],',
                f'["POST", "{CAPTURE_IMPORT}"],',
                f'["DELETE", "{CAPTURE_DELETE}"],',
            ]
        ),
    )
    generated = subprocess.run(
        [node, "-e", oracle], cwd=ROOT, capture_output=True, timeout=10, check=True
    )
    generated = json.loads(generated.stdout)

    class Camera(fixture):
        """Keep the exact saved camera host and route on synthetic loopback."""

        def do_GET(self) -> None:
            """Return a constant frame guarded by the installed identity."""
            assert self.headers["Host"] == "images.wsdot.wa.gov"
            assert self.path == urlsplit(camera["imageUrl"]).path
            fetched.append(self.path)
            self.binary(raw, "image/png")

    class Detector(fixture):
        """Validate fresh saved geometry without invoking a model."""

        def do_POST(self) -> None:
            """Return one validated native-scale PNG."""
            assert self.path == "/prepare"
            assert self.headers["X-Camera-Id"] == "9172"
            assert self.payload() == raw
            mask = json.loads(self.headers["X-Detection-Areas"])
            assert mask == {
                key: camera[key]
                for key in ("frameSize", "allowedAreas", "excludedAreas")
            }
            prepared.append(mask)
            self.json(
                {
                    "imageBase64": pipeline["IMAGE"],
                    "fingerprint": "a" * 64,
                    "sourceWidth": mask["frameSize"]["width"],
                    "sourceHeight": mask["frameSize"]["height"],
                    "width": 1,
                    "height": 1,
                    "rotationDegrees": camera.get("rotationDegrees", 0),
                    "laneIds": [lane["id"] for lane in mask["allowedAreas"]],
                }
            )

    def migrate(dsn: str) -> None:
        """Install only the authenticated fixture's feature and revocation schema."""
        features["migrate_fixture"](dsn)
        subprocess.run(
            [node, "-e", revocation["MIGRATION"]],
            cwd=ROOT,
            env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
            timeout=12,
            check=True,
        )

    with (
        features["database"](image_tag="postgres:16-bookworm", prepare=migrate) as (
            _,
            dsn,
        ),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-crop-tls-"
        ) as temporary,
    ):
        folder = Path(temporary)
        auth = folder / "auth"
        auth.mkdir()
        editor = folder / "editor"
        # mirror only fixed checked-in inputs under the explicit writable fixture root
        for relative in [
            "shared/data",
            "benchmarks/camera-detection",
            "scripts/camera-polygon-annotator",
        ]:
            (editor / relative).mkdir(parents=True)
        for relative in [
            "shared/data/camera-detection-areas.json",
            "shared/data/cameras.json",
            "benchmarks/camera-detection/labels.json",
            "benchmarks/camera-detection/manifest.json",
            "scripts/camera-polygon-annotator/index.html",
        ]:
            shutil.copy2(ROOT / relative, editor / relative)
        recorder = editor / "scripts/record-camera-detection-frames.py"
        recorder.write_text(
            """#!/usr/bin/env python3
import argparse
import hashlib
import json
import time
from datetime import datetime, timezone
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("--camera-config")
parser.add_argument("--camera-id", action="append", dest="camera_ids")
parser.add_argument("--image-limit", type=int)
parser.add_argument("--interval-seconds", type=int)
parser.add_argument("--output-dir", type=Path)
parser.add_argument("--session-id")
parser.add_argument("--once", action="store_true")
parser.add_argument("--stop-at")
args = parser.parse_args()
output = args.output_dir
frames = output / "frames"
frames.mkdir(parents=True, exist_ok=True)
captured = datetime.now(timezone.utc).replace(microsecond=0).isoformat()
body = b"fixture-capture-frame"
frame = frames / "fixture.jpg"
frame.write_bytes(body)
record = {
    "cameraId": args.camera_ids[0],
    "cameraName": "Fixture camera",
    "capturedAt": captured,
    "contentType": "image/jpeg",
    "file": "frames/fixture.jpg",
    "frameSize": {"height": 1, "width": 1},
    "sha256": hashlib.sha256(body).hexdigest(),
    "sourceImageUrl": "https://images.wsdot.wa.gov/fixture.jpg",
    "status": "stored",
}
(output / "manifest.jsonl").write_text(json.dumps(record) + "\\n")
session = {
    "cameraIds": args.camera_ids,
    "duplicateFrames": 0,
    "failedFrames": 0,
    "imageLimit": args.image_limit,
    "importedFrames": 0,
    "intervalSeconds": args.interval_seconds,
    "roundsCompleted": 1,
    "sessionId": args.session_id,
    "startedAt": captured,
    "status": "running",
    "storedFrames": 1,
}
(output / "session.json").write_text(json.dumps(session) + "\\n")
print("fixture-recorder-started", flush=True)
deadline = time.monotonic() + 10
while not args.once and not (output / ".stop-requested").exists() and time.monotonic() < deadline:
    time.sleep(0.05)
session["status"] = "completed" if args.once else "stopped"
(output / "session.json").write_text(json.dumps(session) + "\\n")
print("fixture-recorder-finished", flush=True)
"""
        )
        manifest = json.loads(
            (editor / "benchmarks/camera-detection/manifest.json").read_text()
        )
        selected_frame = manifest["frames"][0]
        selected_frame_path = (
            Path("benchmarks/camera-detection") / selected_frame["file"]
        )
        (editor / selected_frame_path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / selected_frame_path, editor / selected_frame_path)
        certificates(
            folder, "IP:127.0.0.1,DNS:fixture-auth0.invalid,DNS:images.wsdot.wa.gov"
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        with (
            admin["issuer"](generated, auth) as (auth_port, _observed, *_issuer_state),
            server(Camera, context) as camera_port,
            server(Detector) as detector_port,
        ):
            options = {
                "FERRY_LOCAL_ENABLE_CAMERA_CROP": "1",
                "FERRY_LOCAL_CAMERA_EDITOR_FIXTURE_ROOT": str(editor),
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT": f"127.0.0.1:{camera_port}",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA": str(folder / "ca.crt"),
                "FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE": f"http://127.0.0.1:{detector_port}/prepare",
                "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
                "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{auth_port}",
                "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(auth / "ca.crt"),
                "FERRY_LOCAL_HTTPS_CERT": str(folder / "server.crt"),
                "FERRY_LOCAL_HTTPS_KEY": str(folder / "server.key"),
            }
            with features["application"](
                binary, dsn, True, tls_options=options
            ) as port:

                def get(target: str):
                    """Read one exact public development artifact without credentials."""
                    return admin["request"](
                        port,
                        folder / "ca.crt",
                        "GET",
                        target=target,
                    )

                def post(subject: str, target: str, body: object):
                    """Send a fresh signed proof to one canonical camera mutation."""
                    identity = generated["identities"][subject]
                    return admin["request"](
                        port,
                        folder / "ca.crt",
                        "POST",
                        token=identity["token"],
                        proof=identity["proofs"][f"POST {target}"],
                        target=target,
                        payload=body,
                    )

                def delete(subject: str, target: str):
                    """Send one signed destructive request without a JSON body."""
                    identity = generated["identities"][subject]
                    return admin["request"](
                        port,
                        folder / "ca.crt",
                        "DELETE",
                        token=identity["token"],
                        proof=identity["proofs"][f"DELETE {target}"],
                        target=target,
                    )

                status, body, headers = get(PUBLIC_ANNOTATIONS)
                assert status == 200 and headers["cache-control"] == "no-store"
                assert (
                    body
                    == (editor / "shared/data/camera-detection-areas.json").read_bytes()
                )
                status, body, _ = get(PUBLIC_OVERRIDES)
                assert status == 200
                assert body == (editor / "shared/data/cameras.json").read_bytes()
                status, body, _ = get(PUBLIC_BENCHMARK)
                assert status == 200 and json.loads(body)["frames"]
                status, body, _ = get(PUBLIC_LABELS)
                assert status == 200 and "frames" in json.loads(body)
                status, body, headers = get(
                    f"{PUBLIC_FRAME}/{Path(selected_frame['file']).name}"
                )
                assert (
                    status == 200
                    and body == (editor / selected_frame_path).read_bytes()
                )
                assert headers["content-type"] == selected_frame["contentType"]
                status, body, _ = get(f"{PUBLIC_FRAME}/unknown.jpg")
                assert (
                    status == 404
                    and json.loads(body)["error"] == "Unknown benchmark frame"
                )
                status, body, headers = get(PAGE)
                assert status == 200 and headers["content-type"].startswith("text/html")
                assert b"ferry-fyi-dev-camera-detection-access-token" in body

                capture_request = {
                    "cameraIds": ["9172"],
                    "durationSeconds": 60,
                    "imageLimit": 2,
                    "intervalSeconds": 1,
                    "sessionId": CAPTURE_SESSION,
                }
                status, body, _ = post(
                    admin["NONOWNER_SUBJECT"], CAPTURE_START, capture_request
                )
                run = editor / "benchmarks/camera-detection/captures" / CAPTURE_SESSION
                assert status == 403 and not run.exists(), (status, body)
                status, body, _ = post(
                    admin["OWNER_SUBJECT"], CAPTURE_START, capture_request
                )
                assert status == 202, (status, body)
                assert json.loads(body)["sessionId"] == CAPTURE_SESSION
                status, body, _ = post(admin["OWNER_SUBJECT"], CAPTURE_STOP, {})
                assert status == 202 and json.loads(body) == {"ok": True}, (
                    status,
                    body,
                )
                deadline = time.monotonic() + 5
                # wait only for the retained external process to persist its terminal session
                while time.monotonic() < deadline:
                    session_file = run / "session.json"
                    if session_file.exists():
                        session = json.loads(session_file.read_text())
                        if session["status"] == "stopped":
                            break
                    time.sleep(0.05)
                else:
                    raise AssertionError("capture recorder did not stop")
                status, body, _ = get(PUBLIC_CAPTURES)
                captures = json.loads(body)
                assert status == 200 and len(captures) == 1, (status, body)
                assert captures[0]["sessionId"] == CAPTURE_SESSION
                assert captures[0]["status"] == "stopped"
                assert captures[0]["storedFrames"] == 1
                assert "fixture-recorder-started" in captures[0]["logTail"]
                status, body, _ = post(admin["OWNER_SUBJECT"], CAPTURE_IMPORT, {})
                assert status == 200 and json.loads(body) == {
                    "importedFrames": 1,
                    "ok": True,
                }, (status, body)
                imported_manifest = json.loads(
                    (editor / "benchmarks/camera-detection/manifest.json").read_text()
                )
                imported = imported_manifest["frames"][-1]
                assert imported["cameraId"] == "9172"
                assert (
                    editor / "benchmarks/camera-detection" / imported["file"]
                ).read_bytes() == b"fixture-capture-frame"
                assert (
                    json.loads((run / "session.json").read_text())["importedFrames"]
                    == 1
                )
                status, body, _ = delete(admin["OWNER_SUBJECT"], CAPTURE_DELETE)
                assert status == 200 and json.loads(body) == {"ok": True}, (
                    status,
                    body,
                )
                assert not run.exists()

                annotations = json.loads(
                    (editor / "shared/data/camera-detection-areas.json").read_text()
                )
                annotations.setdefault("source", {})["fixtureMarker"] = "saved"
                # change real preprocessing geometry so preview proves it rereads the saved file
                annotations["cameras"]["9172"]["rotationDegrees"] = (
                    180
                    if annotations["cameras"]["9172"].get("rotationDegrees") != 180
                    else 0
                )
                before = json.dumps(annotations, sort_keys=True)
                status, body, _ = post(
                    admin["NONOWNER_SUBJECT"], SAVE_ANNOTATIONS, annotations
                )
                assert status == 403, (status, body)
                assert (
                    json.dumps(
                        json.loads(
                            (
                                editor / "shared/data/camera-detection-areas.json"
                            ).read_text()
                        ),
                        sort_keys=True,
                    )
                    != before
                )
                status, body, _ = post(
                    admin["OWNER_SUBJECT"], SAVE_ANNOTATIONS, annotations
                )
                assert status == 200 and json.loads(body)["ok"] is True, (status, body)
                saved = json.loads(
                    (editor / "shared/data/camera-detection-areas.json").read_text()
                )
                assert saved["source"]["fixtureMarker"] == "saved"
                assert (
                    saved["source"]["savedBy"] == "ferry-fyi-camera-detection-debugger"
                )
                camera.clear()
                camera.update(saved["cameras"]["9172"])
                compact = subprocess.run(
                    [
                        node,
                        "-e",
                        "const fs=require('node:fs');const p=JSON.parse(fs.readFileSync(process.argv[1],'utf8'));process.stdout.write(JSON.stringify(p.cameras['9172']));",
                        str(editor / "shared/data/camera-detection-areas.json"),
                    ],
                    cwd=ROOT,
                    capture_output=True,
                    timeout=5,
                    check=True,
                ).stdout
                status, body, _ = post(
                    admin["FALLBACK_OWNER_SUBJECT"], SAVE_LABELS, {"frames": {}}
                )
                assert status == 200 and json.loads(body)["ok"] is True, (status, body)
                labels = json.loads(
                    (editor / "benchmarks/camera-detection/labels.json").read_text()
                )
                assert labels["frames"] == {} and labels["schemaVersion"] == 1
                assert labels["updatedAt"].endswith("Z")

                status, body, _ = post(
                    admin["NONOWNER_SUBJECT"], PATH, {"cameraId": "9172"}
                )
                assert status == 403 and not fetched, (status, body)
                status, body, _ = post(
                    admin["OWNER_SUBJECT"], PATH, {"cameraId": "9172", "draft": {}}
                )
                assert status == 400 and not fetched, (status, body)
                # use a separate signed owner in the replay-aware verifier
                status, body, headers = post(
                    admin["FALLBACK_OWNER_SUBJECT"], PATH, {"cameraId": "9172"}
                )
                assert status == 200, (status, body)
                result = json.loads(body)
                assert headers["cache-control"] == "no-store"
                assert result["savedConfigJson"].encode() == compact
                assert result["annotationDigest"] == hashlib.sha256(compact).hexdigest()
                assert (
                    result["source"]["imageBase64"]
                    == result["prepared"]["imageBase64"]
                    == pipeline["IMAGE"]
                )
    assert len(fetched) == len(prepared) == 1
    print(
        "Camera editor/crop: public files/page, signed atomic saves, retained Python capture lifecycle/import/delete, shared saved geometry, draft rejection and exact preview passed"
    )
