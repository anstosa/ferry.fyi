"""Verify signed manual runs, prompt evidence, process recovery and reset on loopback."""

import hashlib
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import time
from email.utils import formatdate
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BASE = "/api/admin/camera-detection/ai"
RESET = {
    "action": "reset-camera-ai-history",
    "target": "camera-ai-history:local",
    "confirmation": "CONFIRM reset-camera-ai-history camera-ai-history:local",
}
PROOF = r"""
const crypto = require("node:crypto");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");
(async () => {
  const { jwk, token, method, target } = JSON.parse(require("node:fs").readFileSync(0));
  const privateKey = await jose.importJWK(jwk, "ES256");
  const { d, ...publicKey } = jwk;
  const ath = jose.base64url.encode(crypto.createHash("sha256").update(token).digest());
  process.stdout.write(await new jose.SignJWT({
    ath, htm: method, htu: "https://ferry.fyi" + target.split("?")[0],
    iat: 1800000000, jti: crypto.randomUUID(),
  }).setProtectedHeader({ alg: "ES256", jwk: publicKey, typ: "application/dpop+jwt" })
    .sign(privateKey));
})().catch(() => { process.exitCode = 1; });
"""


def check(binary: Path) -> None:
    """pass exact fixture traffic without real provider calls"""
    admin = runpy.run_path(str(HERE / "admin_http_smoke.py"))
    pipeline = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    model_wire = runpy.run_path(str(HERE / "openai_camera_https_smoke.py"))
    features = runpy.run_path(str(HERE / "feature_smoke.py"))
    revocation = runpy.run_path(str(HERE / "revocation_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    server, fixture = pipeline["server"], pipeline["Fixture"]
    cameras = {
        identity: saved
        for identity, saved in pipeline["CAMERAS"]["cameras"].items()
        if saved["reviewed"]
        and saved.get("detectionEnabled", True)
        and saved["allowedAreas"]
    }
    selected_camera = sorted(cameras)[0]
    # select one saved unreviewed fixture
    unreviewed_camera = next(
        identity
        for identity, saved in pipeline["CAMERAS"]["cameras"].items()
        if not saved["reviewed"]
    )
    # select one reviewed fixture without polygons
    missing_polygon_camera = next(
        identity
        for identity, saved in pipeline["CAMERAS"]["cameras"].items()
        if saved["reviewed"]
        and saved.get("detectionEnabled", True)
        and not saved["allowedAreas"]
    )
    paths = {urlsplit(config["imageUrl"]).path: key for key, config in cameras.items()}
    modified = formatdate(usegmt=True)
    fetched = []
    prepared = []
    prompts = []
    node = shutil.which("node")
    assert node
    signer = admin["ORACLE"].replace(
        "identities[subject] = { proofs, token };",
        "identities[subject] = { token, jwk: await jose.exportJWK(proofKeys.privateKey) };",
    )
    identities = json.loads(
        subprocess.run(
            [node, "-e", signer], cwd=ROOT, capture_output=True, timeout=10, check=True
        ).stdout
    )

    class Camera(fixture):
        """Admit only reviewed camera URL occurrences with a fresh source frame."""

        def do_GET(self) -> None:
            """Return identity-bound PNG without external networking."""
            assert self.headers["Host"] == "images.wsdot.wa.gov"
            fetched.append(paths[self.path])
            data = pipeline["PNG"]
            self.send_response(200)
            self.send_header("Last-Modified", modified)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    class Detector(fixture):
        """Validate saved reviewed geometry and return deterministic native pixels."""

        def do_POST(self) -> None:
            """Retain the same fingerprint for immediate reuse."""
            assert self.path == "/prepare"
            identity = self.headers["X-Camera-Id"]
            saved = cameras[identity]
            assert self.payload() == pipeline["PNG"]
            geometry = json.loads(self.headers["X-Detection-Areas"])
            assert geometry["allowedAreas"] == saved["allowedAreas"]
            prepared.append(identity)
            self.json(
                {
                    "imageBase64": pipeline["IMAGE"],
                    "fingerprint": hashlib.sha256(identity.encode()).hexdigest(),
                    "width": 1,
                    "height": 1,
                    "sourceWidth": saved["frameSize"]["width"],
                    "sourceHeight": saved["frameSize"]["height"],
                    "rotationDegrees": 0,
                    "laneIds": [lane["id"] for lane in saved["allowedAreas"]],
                }
            )

    class Provider(fixture):
        """Return strict answers while verifying outbound authorization is not retained."""

        def do_POST(self) -> None:
            """produce grouped answers and credential-shaped evidence"""
            assert self.path == "/v1/responses"
            assert self.headers["Host"] == "api.openai.com"
            assert self.headers["Authorization"] == "Bearer fixture-camera-key"
            raw = self.payload()
            body = json.loads(raw)
            inputs = body["input"][0]["content"]
            assert body["instructions"] == model_wire["prompt"]()
            assert body["store"] is False and body["model"] == "fixture-camera-model"
            values = []
            for group, image in zip(inputs[::2], inputs[1::2], strict=True):
                fields = json.loads(group["text"])
                identity = fields["cameraId"]
                lanes = [entry["id"] for entry in cameras[identity]["allowedAreas"]]
                assert fields["laneIds"] == lanes
                assert (
                    image["image_url"] == f"data:image/png;base64,{pipeline['IMAGE']}"
                )
                values.append(
                    {
                        "cameraId": identity,
                        "visibilityProblems": False,
                        "lanes": [
                            {
                                "cameraId": identity,
                                "laneId": lane,
                                "skippedDueToVisibility": False,
                                "occupancyState": "high",
                                "passing": False,
                            }
                            for lane in lanes
                        ],
                    }
                )
            prompts.append(raw)
            response = model_wire["envelope"]({"images": values})
            response["model"] = body["model"]
            response["usage"]["input_tokens_details"]["unknown_tokens"] = (
                "fixture-camera-key"
            )
            response["usage"]["output_tokens_details"]["unknown_tokens"] = (
                "provider-token"
            )
            response["privateApiKey"] = "fixture-camera-key"
            response["provider-fixture-camera-key"] = "safe fixture value"
            self.json(response)

    def migrate(dsn: str) -> None:
        """Install only the signed route's real feature and revocation schema."""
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
            dir="/dev/shm", prefix="ferry-diagnostic-ai-"
        ) as temp,
    ):
        folder = Path(temp)
        auth = folder / "auth"
        auth.mkdir()
        certificates(
            folder,
            "IP:127.0.0.1,DNS:fixture-auth0.invalid,DNS:images.wsdot.wa.gov,DNS:api.openai.com",
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        with (
            admin["issuer"](identities, auth) as (auth_port, _observed, *_issuer_state),
            server(Camera, context) as camera_port,
            server(Detector) as detector_port,
            server(Provider, context) as provider_port,
        ):
            config = {
                "FERRY_LOCAL_CAMERA_AI_STORE": str(folder / "history"),
                "FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT": f"127.0.0.1:{provider_port}",
                "FERRY_LOCAL_CAMERA_AI_FIXTURE_CA": str(folder / "ca.crt"),
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT": f"127.0.0.1:{camera_port}",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA": str(folder / "ca.crt"),
                "FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE": f"http://127.0.0.1:{detector_port}/prepare",
                "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
                "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{auth_port}",
                "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(auth / "ca.crt"),
                "FERRY_LOCAL_HTTPS_CERT": str(folder / "server.crt"),
                "FERRY_LOCAL_HTTPS_KEY": str(folder / "server.key"),
            }

            def request(port: int, method: str, target: str, *, body=None, owner=True):
                """Sign each live method/path and return the private raw HTTP response."""
                subject = admin["OWNER_SUBJECT"] if owner else admin["NONOWNER_SUBJECT"]
                identity = identities["identities"][subject]
                proof = subprocess.run(
                    [node, "-e", PROOF],
                    cwd=ROOT,
                    timeout=5,
                    check=True,
                    input=json.dumps({**identity, "method": method, "target": target}),
                    capture_output=True,
                    text=True,
                ).stdout
                return admin["request"](
                    port,
                    folder / "ca.crt",
                    method,
                    target=target,
                    token=identity["token"],
                    proof=proof,
                    payload=body,
                )

            def payload(port: int, method: str, target: str, status=200, *, body=None):
                """Assert private wire policy on every diagnostic route."""
                response = request(port, method, target, body=body)
                assert response[0] == status, (method, target, response)
                assert response[2].get("cache-control") == "no-store"
                return json.loads(response[1])

            def wait(port: int, run: str) -> dict:
                """Poll bounded status until the independent run actually settles."""
                limit = time.monotonic() + 9
                while time.monotonic() < limit:
                    result = payload(port, "GET", f"{BASE}/runs/{run}")
                    if result["status"] != "running":
                        return result
                    time.sleep(0.08)
                raise AssertionError("diagnostic run did not settle")

            with features["application"](binary, dsn, True, tls_options=config) as port:
                refused = request(port, "POST", BASE + "/runs", owner=False)
                assert refused[0] == 403 and not fetched, refused
                initial = payload(port, "GET", BASE)
                assert initial["configured"] and initial["storageAvailable"]
                assert not initial["automaticEnabled"] and initial["runs"] == []
                run = payload(port, "POST", BASE + "/runs", 202)["runId"]
                value = wait(port, run)
                assert value["status"] == "completed", value
                assert {image["cameraId"] for image in value["images"]} == set(cameras)
                assert all(
                    image["disposition"] == "submitted" for image in value["images"]
                )
                [attempt] = value["attempts"]
                assert attempt["kind"] == "initial" and attempt["status"] == "completed"
                assert sorted(attempt["cameraIds"]) == sorted(cameras)
                results = json.loads(attempt["resultsJson"])
                assert (
                    len(results) == len(cameras)
                    and results[0]["lanes"][0]["passing"] is False
                )
                saved = json.loads(value["stateJson"])
                assert all(
                    observation["lanes"] for observation in saved["cameras"].values()
                )
                for descriptor in [
                    value["images"][0]["source"],
                    value["images"][0]["prepared"],
                    attempt["request"],
                    attempt["response"],
                ]:
                    target = f"{BASE}/runs/{run}/artifacts/{descriptor['artifactId']}"
                    status, evidence, headers = request(port, "GET", target)
                    assert (
                        status == 200 and headers["x-content-type-options"] == "nosniff"
                    )
                    assert hashlib.sha256(evidence).hexdigest() == descriptor["sha256"]
                    if descriptor["kind"] == "request":
                        assert (
                            evidence == prompts[0]
                            and b"fixture-camera-key" not in evidence
                        )
                    # verify sanitized response accounting
                    if descriptor["kind"] == "response":
                        retained = json.loads(evidence)
                        assert (
                            b"fixture-camera-key" not in evidence
                            and b"provider-token" not in evidence
                            and b"[redacted]" in evidence
                        )
                        assert retained["model"] == "fixture-camera-model"
                        assert retained["service_tier"] == "default"
                        assert retained["usage"] == {
                            "input_tokens": 101,
                            "input_tokens_details": {
                                "cached_tokens": 11,
                                "cache_write_tokens": 7,
                                "cache_write_tokens_details": {
                                    "ttl_30m_tokens": 5,
                                    "ttl_12h_tokens": 2,
                                },
                            },
                            "output_tokens": 17,
                            "output_tokens_details": {"reasoning_tokens": 3},
                            "total_tokens": 118,
                        }
                        assert retained["privateApiKey"] == "[redacted]"
                        assert retained["provider-[redacted]"] == "safe fixture value"
                    if descriptor["kind"] in ("source", "prepared"):
                        assert evidence == pipeline["PNG"]
                second = payload(port, "POST", BASE + "/runs", 202)["runId"]
                reused = wait(port, second)
                assert reused["status"] == "completed", reused
                assert not reused["attempts"] and len(prompts) == 1
                dispositions = {image["disposition"] for image in reused["images"]}
                assert "reused" in dispositions and dispositions <= {
                    "reused",
                    "skipped",
                }, reused
                first_page = payload(port, "GET", BASE + "?limit=1")
                assert [entry["runId"] for entry in first_page["runs"]] == [second]
                cursor = first_page["nextCursor"]

            with features["application"](binary, dsn, True, tls_options=config) as port:
                recovered = payload(port, "GET", BASE + f"?limit=1&cursor={cursor}")
                assert [entry["runId"] for entry in recovered["runs"]] == [run]
                assert recovered["generation"] == initial["generation"]
                assert request(port, "POST", BASE + "/reset", body={})[0] == 400
                reset = payload(port, "POST", BASE + "/reset", body=RESET)
                assert reset["generation"] != initial["generation"]
                assert payload(port, "GET", BASE)["runs"] == []
                assert request(port, "GET", BASE + f"?cursor={cursor}")[0] == 400
                assert request(port, "GET", f"{BASE}/runs/{run}")[0] == 404
                assert not (folder / "history" / run).exists()
                # bound only the full-inventory preparation and reuse phases here
                assert set(fetched) == set(cameras)
                assert len(cameras) < len(fetched) <= len(cameras) * 2
                before_selection = (len(fetched), len(prepared), len(prompts))
                malformed = request(
                    port,
                    "POST",
                    BASE + "/runs",
                    body={"cameraId": "camera-9161"},
                )
                assert malformed[0] == 422, malformed
                unknown = request(
                    port,
                    "POST",
                    BASE + "/runs",
                    body={"cameraId": "9999999999999999"},
                )
                assert unknown[0] == 422, unknown
                unreviewed = request(
                    port,
                    "POST",
                    BASE + "/runs",
                    body={"cameraId": unreviewed_camera},
                )
                assert unreviewed[0] == 422, unreviewed
                missing_polygon = request(
                    port,
                    "POST",
                    BASE + "/runs",
                    body={"cameraId": missing_polygon_camera},
                )
                assert missing_polygon[0] == 422, missing_polygon
                assert (len(fetched), len(prepared), len(prompts)) == before_selection
                assert payload(port, "GET", BASE)["runs"] == []

                selected_run = payload(
                    port,
                    "POST",
                    BASE + "/runs",
                    202,
                    body={"cameraId": selected_camera},
                )["runId"]
                selected_value = wait(port, selected_run)
                assert selected_value["status"] == "completed", selected_value
                assert len(selected_value["images"]) == 1
                assert selected_value["images"][0]["cameraId"] == selected_camera
                [selected_attempt] = selected_value["attempts"]
                assert selected_attempt["cameraIds"] == [selected_camera]
                assert fetched[before_selection[0] :] == [selected_camera]
                assert prepared[before_selection[1] :] == [selected_camera]
                assert len(prompts) == before_selection[2] + 1
                selected_content = json.loads(prompts[-1])["input"][0]["content"]
                assert len(selected_content) == 2
                assert json.loads(selected_content[0]["text"])["cameraId"] == selected_camera

                before_reuse = (len(fetched), len(prepared), len(prompts))
                reused_run = payload(
                    port,
                    "POST",
                    BASE + "/runs",
                    202,
                    body={"cameraId": selected_camera},
                )["runId"]
                selected_reuse = wait(port, reused_run)
                assert selected_reuse["status"] == "completed", selected_reuse
                assert not selected_reuse["attempts"]
                assert len(selected_reuse["images"]) == 1
                assert selected_reuse["images"][0]["cameraId"] == selected_camera
                assert selected_reuse["images"][0]["disposition"] == "reused"
                assert fetched[before_reuse[0] :] == [selected_camera]
                assert prepared[before_reuse[1] :] == [selected_camera]
                assert len(prompts) == before_reuse[2]
    assert sorted(fetched) == sorted(prepared)
    print(
        "Camera AI: signed isolated full/selected rounds, evidence, reuse, recovery and reset passed"
    )
