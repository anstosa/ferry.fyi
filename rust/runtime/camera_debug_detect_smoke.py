"""Verify the signed debugger's fixed image origins and diagnostic detector response."""

import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
ROUTE = "/api/admin/camera-detection/detect-current-image"
CAMERA = "https://images.wsdot.wa.gov/wsf/ferry-fixture/frame.jpg"


def check(binary: Path) -> None:
    """Exercise both image branches with real signed ingress and synthetic transports."""
    admin = runpy.run_path(str(HERE / "admin_http_smoke.py"))
    manual = runpy.run_path(str(HERE / "camera_diagnostic_http_smoke.py"))
    pipeline = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    features = runpy.run_path(str(HERE / "feature_smoke.py"))
    revocation = runpy.run_path(str(HERE / "revocation_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    fixture, server, png = pipeline["Fixture"], pipeline["server"], pipeline["PNG"]
    node = shutil.which("node")
    assert node
    generated = json.loads(
        subprocess.run(
            [
                node,
                "-e",
                admin["ORACLE"].replace(
                    "identities[subject] = { proofs, token };",
                    "identities[subject] = { token, jwk: await jose.exportJWK(proofKeys.privateKey) };",
                ),
            ],
            cwd=ROOT,
            capture_output=True,
            timeout=10,
            check=True,
        ).stdout
    )
    sources = []
    masks = []

    class Source(fixture):
        """Return ephemeral bytes for one pinned TLS source identity."""

        def do_GET(self) -> None:
            """Reject every unanticipated authority or camera path."""
            assert self.headers["Host"] == "images.wsdot.wa.gov"
            assert self.path == "/wsf/ferry-fixture/frame.jpg"
            sources.append(self.path)
            self.binary(png, "image/png")

    class Detector(fixture):
        """Validate exact source image bytes and return ordered detector evidence."""

        def do_POST(self) -> None:
            """Do not load a model or read external camera data."""
            assert self.path == "/detect"
            assert self.headers["Content-Type"] == "image/png"
            assert self.payload() == png
            masks.append(self.headers["X-Detection-Areas"])
            self.binary(
                b'{"source":"bounded","detections":[{"z":1,"a":2}]}',
                "application/json",
            )

    def migrate(dsn: str) -> None:
        """Install only the genuine source feature and revocation schema."""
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
            dir="/dev/shm", prefix="ferry-debug-detect-"
        ) as temp,
    ):
        root = Path(temp)
        auth = root / "auth"
        auth.mkdir()
        documents = root / "docs"
        benchmark = documents / "benchmarks/camera-detection"
        benchmark.mkdir(parents=True)
        (benchmark / "fixture.png").write_bytes(png)
        (benchmark / "manifest.json").write_text(
            json.dumps(
                {
                    "frames": [
                        {
                            "frameId": "manifest-fixture",
                            "file": "fixture.png",
                            "cameraId": "9172",
                            "contentType": "image/png",
                        }
                    ]
                }
            )
        )
        certificates(root, "IP:127.0.0.1,DNS:images.wsdot.wa.gov")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(root / "server.crt", root / "server.key")
        with (
            admin["issuer"](generated, auth) as (auth_port, _observed, *_state),
            server(Source, context) as source_port,
            server(Detector) as detector_port,
        ):
            options = {
                "FERRY_LOCAL_ENABLE_CAMERA_CROP": "1",
                "FERRY_LOCAL_CAMERA_EDITOR_FIXTURE_ROOT": str(documents),
                "FERRY_LOCAL_CAMERA_DEBUG_DETECT_FIXTURE": f"http://127.0.0.1:{detector_port}/detect",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT": f"127.0.0.1:{source_port}",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA": str(root / "ca.crt"),
                "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
                "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{auth_port}",
                "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(auth / "ca.crt"),
                "FERRY_LOCAL_HTTPS_CERT": str(root / "server.crt"),
                "FERRY_LOCAL_HTTPS_KEY": str(root / "server.key"),
            }
            with features["application"](
                binary, dsn, True, tls_options=options
            ) as port:

                def post(body: dict, owner: bool = True):
                    """Sign a fresh request without reusing a proof across accepted calls."""
                    subject = (
                        admin["OWNER_SUBJECT"] if owner else admin["NONOWNER_SUBJECT"]
                    )
                    identity = generated["identities"][subject]
                    proof = subprocess.run(
                        [node, "-e", manual["PROOF"]],
                        cwd=ROOT,
                        timeout=5,
                        check=True,
                        input=json.dumps(
                            {**identity, "method": "POST", "target": ROUTE}
                        ),
                        capture_output=True,
                        text=True,
                    ).stdout
                    return admin["request"](
                        port,
                        root / "ca.crt",
                        "POST",
                        target=ROUTE,
                        token=identity["token"],
                        proof=proof,
                        payload=body,
                    )

                assert post({"imageUrl": CAMERA}, owner=False)[0] == 403
                assert (
                    post({"imageUrl": "https://images.wsdot.wa.gov.invalid/x"})[0]
                    == 502
                )
                assert post({"imageUrl": CAMERA, "frameId": "../fixture.png"})[0] == 502
                assert sources == masks == []
                selected = [
                    (
                        {"imageUrl": CAMERA, "allowedAreas": [[1, 2]]},
                        '{"allowedAreas":[[1,2]],"excludedAreas":[]}',
                    ),
                    (
                        {"frameId": "manifest-fixture", "excludedAreas": [3]},
                        '{"allowedAreas":[],"excludedAreas":[3]}',
                    ),
                ]
                for body, mask in selected:
                    status, wire, headers = post(body)
                    assert status == 200 and headers["cache-control"] == "no-store", (
                        status,
                        wire,
                    )
                    assert (
                        wire == b'{"source":"bounded","detections":[{"z":1,"a":2}]}\n'
                    )
                    assert masks[-1] == mask
    assert len(sources) == 1 and len(masks) == 2
    print(
        "Camera detect-current: exact photo and stored-frame POSTs, signed scope and origin refusal passed"
    )
