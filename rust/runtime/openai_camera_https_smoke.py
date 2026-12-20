"""Exercise the OpenAI camera Responses boundary against isolated HTTPS only."""

import http.server
import json
import runpy
import ssl
import subprocess
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
HOST = "api.openai.com"
PATH = "/v1/responses"
API_KEY = "disposable-openai-camera-key"
MODEL = "synthetic-camera-model"
PNG_BASE64 = (
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42Y"
    "AAAAASUVORK5CYII="
)
CAMERAS = (
    "success-a",
    "http-status",
    "invalid-json",
    "refusal",
    "extra-property",
    "header-timeout",
    "body-timeout",
    "oversized-body",
)


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire intentional timeout handlers without delaying fixture cleanup."""

    daemon_threads = True


def prompt() -> str:
    """Read the exact prompt from the current TypeScript source of truth."""
    source = (ROOT / "server/lib/openaiCameraPrompt.ts").read_text()
    marker = "export const OPENAI_CAMERA_PROMPT = `"
    prefix, value = source.split(marker, 1)
    # retain the version export before the prompt marker
    assert "OPENAI_CAMERA_PROMPT_VERSION" in prefix
    assert value.endswith("`;\n")
    return value.removesuffix("`;\n")


def image(camera_id: str) -> dict[str, object]:
    """Construct one source-valid composite image input."""
    return {
        "cameraId": camera_id,
        "imageBase64": PNG_BASE64,
        "laneIds": [f"lane-{camera_id}"],
    }


def response_schema(images: list[dict[str, object]]) -> dict[str, object]:
    """Construct the exact dynamic schema independently of the Rust adapter."""
    camera_ids = [item["cameraId"] for item in images]
    lane_ids: list[object] = []
    # preserve first occurrence order across images
    for item in images:
        for lane_id in item["laneIds"]:
            # include each global section id once
            if lane_id not in lane_ids:
                lane_ids.append(lane_id)
    return {
        "type": "object",
        "additionalProperties": False,
        "required": ["images"],
        "properties": {
            "images": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": False,
                    "required": ["cameraId", "visibilityProblems", "lanes"],
                    "properties": {
                        "cameraId": {"type": "string", "enum": camera_ids},
                        "visibilityProblems": {"type": "boolean"},
                        "lanes": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "additionalProperties": False,
                                "required": [
                                    "cameraId",
                                    "laneId",
                                    "skippedDueToVisibility",
                                    "occupancyState",
                                    "passing",
                                ],
                                "properties": {
                                    "cameraId": {
                                        "type": "string",
                                        "enum": camera_ids,
                                    },
                                    "laneId": {"type": "string", "enum": lane_ids},
                                    "skippedDueToVisibility": {"type": "boolean"},
                                    "occupancyState": {
                                        "type": ["string", "null"],
                                        "enum": [
                                            "empty",
                                            "low",
                                            "high",
                                            "full",
                                            None,
                                        ],
                                    },
                                    "passing": {"type": ["boolean", "null"]},
                                },
                            },
                        },
                    },
                },
            },
        },
    }


def request_body(images: list[dict[str, object]]) -> dict[str, object]:
    """Build the source-equivalent flat Responses API document."""
    content: list[dict[str, object]] = []
    # place identity text immediately before each composite
    for item in images:
        lane_ids = item["laneIds"]
        metadata = {
            "cameraId": item["cameraId"],
            "laneIds": lane_ids,
            "laneMarkers": [
                {"marker": index, "laneId": lane_id}
                for index, lane_id in enumerate(lane_ids, 1)
            ],
        }
        content.extend(
            [
                {
                    "type": "input_text",
                    "text": json.dumps(metadata, separators=(",", ":")),
                },
                {
                    "type": "input_image",
                    "image_url": f"data:image/png;base64,{item['imageBase64']}",
                    "detail": "auto",
                },
            ]
        )
    return {
        "model": MODEL,
        "store": False,
        "instructions": prompt(),
        "input": [{"role": "user", "content": content}],
        "max_output_tokens": 4_000,
        "text": {
            "format": {
                "type": "json_schema",
                "name": "camera_lane_classifications",
                "strict": True,
                "schema": response_schema(images),
            }
        },
    }


def lane(camera_id: str, occupancy: str) -> dict[str, object]:
    """Return one exact visible section result."""
    return {
        "cameraId": camera_id,
        "laneId": f"lane-{camera_id}",
        "skippedDueToVisibility": False,
        "occupancyState": occupancy,
        "passing": False,
    }


def valid_result(camera_ids: list[str]) -> dict[str, object]:
    """Return response order opposite submission order for identity validation."""
    results = []
    # reverse provider order deliberately
    for camera_id in reversed(camera_ids):
        results.append(
            {
                "cameraId": camera_id,
                "visibilityProblems": False,
                "lanes": [
                    lane(camera_id, "empty" if camera_id == "success-b" else "high")
                ],
            }
        )
    return {"images": results}


def envelope(value: object) -> dict[str, object]:
    """wrap strict output with token counters"""
    text = json.dumps(value, separators=(",", ":"))
    split = len(text) // 2
    return {
        "status": "completed",
        "error": None,
        "model": MODEL,
        "service_tier": "default",
        "output": [
            {"type": "reasoning", "private": "ignored metadata"},
            {
                "type": "message",
                "content": [
                    {"type": "output_text", "text": text[:split]},
                    {"type": "output_text", "text": text[split:]},
                ],
            },
        ],
        "usage": {
            "input_tokens": 101,
            "input_tokens_details": {
                "cached_tokens": 11,
                "cache_write_tokens": 7,
                "cache_write_tokens_details": {
                    "ttl_30m_tokens": 5,
                    "ttl_12h_tokens": 2,
                    "other_tokens": 99,
                },
                "other": 99,
            },
            "output_tokens": 17,
            "output_tokens_details": {"reasoning_tokens": 3, "other": 99},
            "total_tokens": 118,
            "unretained": 999,
        },
        "unretainedProviderField": "ignored",
    }


def check(binary: Path) -> None:
    """Verify TLS identity, exact POST contract, failures, limits, and no retries."""
    observed: list[tuple[str, dict[str, str], dict[str, object]]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve one terminal selected only by synthetic camera identity."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep provider-shaped request data out of test logs."""

        def do_POST(self) -> None:
            """Record one request and serve its selected source-shaped response."""
            size = int(self.headers.get("Content-Length", "-1"))
            body = self.rfile.read(size)
            document = json.loads(body)
            observed.append(
                (
                    self.path,
                    {
                        name: self.headers.get(name, "")
                        for name in (
                            "Host",
                            "Authorization",
                            "Content-Type",
                            "Accept-Encoding",
                            "Connection",
                        )
                    },
                    document,
                )
            )
            metadata = json.loads(document["input"][0]["content"][0]["text"])
            camera_id = metadata["cameraId"]
            # delay before response headers
            if camera_id == "header-timeout":
                time.sleep(0.7)
                return
            # delay after response headers
            if camera_id == "body-timeout":
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", "2")
                self.send_header("Connection", "close")
                self.end_headers()
                time.sleep(0.7)
                return
            # reject from declared length
            if camera_id == "oversized-body":
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(5 * 1024 * 1024))
                self.send_header("Connection", "close")
                self.end_headers()
                return
            # retain private failure body handling
            if camera_id == "http-status":
                self.send_json(
                    429,
                    {"error": {"authorization": f"Bearer {API_KEY}"}},
                )
                return
            # reject non-json success bodies
            if camera_id == "invalid-json":
                self.send_bytes(200, b"not-json")
                return
            # reject model refusals
            if camera_id == "refusal":
                self.send_json(
                    200,
                    {
                        "status": "completed",
                        "error": None,
                        "output": [
                            {
                                "type": "message",
                                "content": [
                                    {"type": "refusal", "refusal": "private text"}
                                ],
                            }
                        ],
                    },
                )
                return
            camera_ids = [
                json.loads(part["text"])["cameraId"]
                for part in document["input"][0]["content"]
                if part["type"] == "input_text"
            ]
            result = valid_result(camera_ids)
            # reject escaped strict-schema properties
            if camera_id == "extra-property":
                result["explanation"] = "must not escape"
            self.send_json(200, envelope(result))

        def send_json(self, status: int, payload: object) -> None:
            """Send one compact and completely framed JSON response."""
            self.send_bytes(
                status,
                json.dumps(payload, separators=(",", ":")).encode(),
            )

        def send_bytes(self, status: int, body: bytes) -> None:
            """Ignore fixture disconnects caused by intentional client deadlines."""
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # deadline owns disconnects
                return

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-openai-camera-"
    ) as temp:
        folder = Path(temp)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            folder, f"DNS:{HOST}"
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        context.set_alpn_protocols(["http/1.1"])
        with FixtureServer(("127.0.0.1", 0), Handler) as server:
            server.socket = context.wrap_socket(server.socket, server_side=True)
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                command = [binary, "--verify-disposable-openai-camera-transport"]
                environment = {
                    "LC_ALL": "C",
                    "FERRY_LOCAL_OPENAI_CAMERA_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{server.server_port}"
                    ),
                    "FERRY_LOCAL_OPENAI_CAMERA_FIXTURE_CA": str(folder / "ca.crt"),
                }
                subprocess.run(command, env=environment, check=True, timeout=10)
                refused = subprocess.run(
                    command,
                    env={
                        **environment,
                        "FERRY_LOCAL_OPENAI_CAMERA_FIXTURE_CA": str(
                            folder / "other.crt"
                        ),
                    },
                    capture_output=True,
                    check=False,
                    timeout=4,
                )
                # wrong trust roots must fail before HTTP
                assert refused.returncode != 0 and not refused.stdout
            finally:
                server.shutdown()
                worker.join(timeout=2)
            assert not worker.is_alive()

    assert len(observed) == len(CAMERAS)
    # retain one request per configured terminal
    for expected_camera, (path, headers, document) in zip(
        CAMERAS, observed, strict=True
    ):
        camera_ids = (
            ["success-a", "success-b"]
            if expected_camera == "success-a"
            else [expected_camera]
        )
        images = [image(camera_id) for camera_id in camera_ids]
        assert path == PATH
        assert headers == {
            "Host": HOST,
            "Authorization": f"Bearer {API_KEY}",
            "Content-Type": "application/json",
            "Accept-Encoding": "identity",
            "Connection": "close",
        }
        assert document == request_body(images)
    provider_source = (ROOT / "server/lib/openaiCameraProvider.ts").read_text()
    assert (
        f'const OPENAI_RESPONSES_ENDPOINT = "https://{HOST}{PATH}"' in provider_source
    )
    print(
        "OpenAI camera HTTPS fixture: exact grouped POST/schema, dedicated bearer key, "
        "verified TLS, strict output, token counters, bounds, timeouts, and no retries passed"
    )
