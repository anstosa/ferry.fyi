"""Exercise the OTA release-index owner against isolated signed S3 HTTPS only."""

import base64
import contextlib
import hashlib
import hmac
import http.server
import json
import runpy
import select
import signal
import ssl
import subprocess
import tempfile
import threading
from datetime import datetime, timedelta, timezone
from http.client import HTTPConnection
from pathlib import Path

HERE = Path(__file__).resolve().parent
HOST = "fixture-ota-releases.s3.us-west-2.amazonaws.com"
PATH = "/releases.json"
ACCESS_KEY = "ASIADISPOSABLEOTA"
SECRET_KEY = "disposable-ota-secret"
SESSION_TOKEN = "disposable-ota-session"
AMZ_DATE = "20261129T120000Z"
REGION = "us-west-2"
ROTATING_CREDENTIALS = [
    ("ASIAROTATINGOTAONE", "rotating-ota-secret-one", "rotating-ota-session-one"),
    ("ASIAROTATINGOTATWO", "rotating-ota-secret-two", "rotating-ota-session-two"),
]


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire fixture connections before the temporary certificate directory closes."""

    daemon_threads = True


def release_index(version: str) -> bytes:
    """Serialize one source-valid production release index."""
    return json.dumps(
        {
            "releases": [
                {
                    "channel": "production",
                    "checksum": "c" * 64,
                    "url": (
                        "https://updates.example.invalid/bundles/"
                        f"ferry-fyi-{version}.zip"
                    ),
                    "version": version,
                }
            ]
        },
        separators=(",", ":"),
    ).encode()


def authorization(
    access_key: str = ACCESS_KEY,
    secret_key: str = SECRET_KEY,
    session_token: str = SESSION_TOKEN,
    amz_date: str = AMZ_DATE,
) -> str:
    """Compute one expected fixed-path SigV4 header independently."""
    date = amz_date[:8]
    signed_headers = (
        "host;x-amz-checksum-mode;x-amz-content-sha256;x-amz-date;x-amz-security-token"
    )
    canonical_headers = (
        f"host:{HOST}\n"
        "x-amz-checksum-mode:ENABLED\n"
        "x-amz-content-sha256:UNSIGNED-PAYLOAD\n"
        f"x-amz-date:{amz_date}\n"
        f"x-amz-security-token:{session_token}\n"
    )
    canonical_request = (
        f"GET\n{PATH}\n\n{canonical_headers}\n{signed_headers}\nUNSIGNED-PAYLOAD"
    )
    scope = f"{date}/{REGION}/s3/aws4_request"
    request_hash = hashlib.sha256(canonical_request.encode()).hexdigest()
    string_to_sign = f"AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{request_hash}"

    def sign(key: bytes, value: str) -> bytes:
        """Return one SHA-256 HMAC stage."""
        return hmac.new(key, value.encode(), hashlib.sha256).digest()

    date_key = sign(f"AWS4{secret_key}".encode(), date)
    region_key = sign(date_key, REGION)
    service_key = sign(region_key, "s3")
    signing_key = sign(service_key, "aws4_request")
    signature = hmac.new(
        signing_key, string_to_sign.encode(), hashlib.sha256
    ).hexdigest()
    return (
        f"AWS4-HMAC-SHA256 Credential={access_key}/{scope}, "
        f"SignedHeaders={signed_headers}, Signature={signature}"
    )


def checksum(body: bytes) -> str:
    """Return one canonical S3 SHA-256 response checksum."""
    return base64.b64encode(hashlib.sha256(body).digest()).decode()


def manifest_request(version: str) -> bytes:
    """Serialize one complete updater manifest request."""
    return json.dumps(
        {
            "app_id": "fyi.ferry",
            "device_id": "fixture-device",
            "is_emulator": False,
            "is_prod": True,
            "platform": "android",
            "plugin_version": "8.50.2",
            "version_build": "200",
            "version_code": "200",
            "version_name": version,
            "version_os": "15",
        },
        separators=(",", ":"),
    ).encode()


@contextlib.contextmanager
def listener(binary: Path, environment: dict[str, str]):
    """Start one disposable application listener and retire it on every outcome."""
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=environment,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 4)[0]
            address = process.stdout.readline().strip()
            assert address.startswith("listening 127.0.0.1:"), address
            yield int(address.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=5) == 0
        finally:
            # retain custody of a listener that failed before graceful retirement
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


def post_manifest(port: int, body: bytes) -> tuple[int, bytes, dict[str, str]]:
    """Submit one top-level OTA request and consume its complete response."""
    with contextlib.closing(HTTPConnection("127.0.0.1", port, timeout=4)) as http:
        http.request(
            "POST",
            "/api/ota/manifest",
            body=body,
            headers={
                "Content-Type": "application/json",
                "Content-Length": str(len(body)),
                "Host": "ferry.fyi",
            },
        )
        response = http.getresponse()
        payload = response.read()
        headers = {name.lower(): value for name, value in response.getheaders()}
        return response.status, payload, headers


def check(binary: Path) -> None:
    """Verify fixed and production S3 identities without external traffic or credentials."""
    valid_first = release_index("2.0.0")
    invalid_json = b"not-json"
    valid_recovered = release_index("2.1.0")
    rotating_first = release_index("2.2.0")
    rotating_second = release_index("2.3.0")
    public_index = release_index("2.4.0")
    valid_http = release_index("3.0.0")
    responses = [
        (valid_first, checksum(valid_first)),
        (invalid_json, checksum(invalid_json)),
        (valid_recovered, checksum(b"different-object")),
        (valid_recovered, checksum(valid_recovered)),
        (rotating_first, checksum(rotating_first)),
        (rotating_second, checksum(rotating_second)),
        (public_index, checksum(public_index)),
        (valid_http, checksum(valid_http)),
    ]
    observed: list[tuple[str, dict[str, str]]] = []
    observed_credentials: list[tuple[str, dict[str, str]]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve the next bounded S3 object in the expected adapter sequence."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep synthetic credentials out of fixture output."""

        def do_GET(self) -> None:
            """Record the signed request and return one checksum-bearing object."""
            observed.append(
                (
                    self.path,
                    {
                        name: self.headers.get(name, "")
                        for name in (
                            "Host",
                            "Accept",
                            "Accept-Encoding",
                            "Connection",
                            "X-Amz-Checksum-Mode",
                            "X-Amz-Content-Sha256",
                            "X-Amz-Date",
                            "X-Amz-Security-Token",
                            "Authorization",
                        )
                    },
                )
            )
            index = len(observed) - 1
            # fail an unexpected retry without inventing more fixture responses
            if index >= len(responses):
                self.send_response(500)
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
                return
            body, digest = responses[index]
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("X-Amz-Checksum-Type", "FULL_OBJECT")
            self.send_header("X-Amz-Checksum-Sha256", digest)
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

    class CredentialHandler(http.server.BaseHTTPRequestHandler):
        """Serve short-lived rotating ECS task credentials over the fixed local fixture."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep synthetic credentials out of fixture output."""

        def do_GET(self) -> None:
            """Record the exact metadata request and return the next credential set."""
            observed_credentials.append(
                (
                    self.path,
                    {
                        name: self.headers.get(name, "")
                        for name in (
                            "Host",
                            "Accept",
                            "Accept-Encoding",
                            "Connection",
                            "Authorization",
                        )
                    },
                )
            )
            index = len(observed_credentials) - 1
            # fail any retry or unexpected third refresh
            if index >= len(ROTATING_CREDENTIALS):
                self.send_response(500)
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
                return
            access_key, secret_key, token = ROTATING_CREDENTIALS[index]
            expiration = datetime.now(timezone.utc) + timedelta(seconds=60)
            body = json.dumps(
                {
                    "AccessKeyId": access_key,
                    "SecretAccessKey": secret_key,
                    "Token": token,
                    "Expiration": expiration.strftime("%Y-%m-%dT%H:%M:%SZ"),
                    "RoleArn": "arn:aws:iam::000000000000:role/disposable",
                },
                separators=(",", ":"),
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ota-release-index-"
    ) as temp:
        folder = Path(temp)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            folder, f"DNS:{HOST}"
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        context.set_alpn_protocols(["http/1.1"])
        with (
            FixtureServer(("127.0.0.1", 0), Handler) as server,
            FixtureServer(("127.0.0.1", 0), CredentialHandler) as credential_server,
        ):
            server.socket = context.wrap_socket(server.socket, server_side=True)
            worker = threading.Thread(target=server.serve_forever)
            credential_worker = threading.Thread(target=credential_server.serve_forever)
            worker.start()
            credential_worker.start()
            try:
                command = [binary, "--verify-disposable-ota-release-index"]
                environment = {
                    "LC_ALL": "C",
                    "FERRY_LOCAL_OTA_CREDENTIAL_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{credential_server.server_port}"
                    ),
                    "FERRY_LOCAL_OTA_S3_FIXTURE_ENDPOINT": (
                        f"127.0.0.1:{server.server_port}"
                    ),
                    "FERRY_LOCAL_OTA_S3_FIXTURE_CA": str(folder / "ca.crt"),
                }
                subprocess.run(command, env=environment, check=True, timeout=8)
                refused = subprocess.run(
                    command,
                    env={
                        **environment,
                        "FERRY_LOCAL_OTA_S3_FIXTURE_CA": str(folder / "other.crt"),
                    },
                    capture_output=True,
                    check=False,
                    timeout=4,
                )
                # wrong roots must fail during TLS without reaching HTTP
                assert refused.returncode != 0 and not refused.stdout
                with listener(binary, environment) as port:
                    invalid_status, invalid_payload, invalid_headers = post_manifest(
                        port, b"{}"
                    )
                    assert invalid_status == 200
                    assert json.loads(invalid_payload) == {
                        "error": "no_new_version_available",
                        "kind": "up_to_date",
                        "message": "No new version available",
                    }
                    assert len(observed) == len(responses) - 1
                    status, payload, headers = post_manifest(
                        port, manifest_request("1.0.0")
                    )
                    assert status == 200
                    assert json.loads(payload) == {
                        "channel": "production",
                        "checksum": "c" * 64,
                        "url": (
                            "https://updates.example.invalid/bundles/"
                            "ferry-fyi-3.0.0.zip"
                        ),
                        "version": "3.0.0",
                    }
                    assert headers["content-type"] == "application/json; charset=utf-8"
                    cached_status, cached_payload, _ = post_manifest(
                        port, manifest_request("1.0.0")
                    )
                    assert cached_status == 200 and cached_payload == payload
                # an unconfigured source returns the normal no-update manifest
                with listener(binary, {"LC_ALL": "C"}) as port:
                    status, payload, headers = post_manifest(
                        port, manifest_request("1.0.0")
                    )
                    assert status == 200 and json.loads(payload) == json.loads(
                        invalid_payload
                    )
                    assert headers["content-type"] == invalid_headers["content-type"]
                    assert headers.get("cache-control") == invalid_headers.get(
                        "cache-control"
                    )
            finally:
                server.shutdown()
                credential_server.shutdown()
                worker.join(timeout=2)
                credential_worker.join(timeout=2)
            assert not worker.is_alive() and not credential_worker.is_alive()

    assert len(observed) == len(responses)
    fixed_headers = {
        "Host": HOST,
        "Accept": "application/json",
        "Accept-Encoding": "identity",
        "Connection": "close",
        "X-Amz-Checksum-Mode": "ENABLED",
        "X-Amz-Content-Sha256": "UNSIGNED-PAYLOAD",
        "X-Amz-Date": AMZ_DATE,
        "X-Amz-Security-Token": SESSION_TOKEN,
        "Authorization": authorization(),
    }
    # fixed fixture requests must retain the original synthetic identity
    for path, headers in observed[:4] + observed[7:]:
        assert path == PATH
        assert headers == fixed_headers
    # each production cache miss must refresh and sign with the returned task credential
    for (_, headers), (access_key, secret_key, token) in zip(
        observed[4:6], ROTATING_CREDENTIALS, strict=True
    ):
        amz_date = headers["X-Amz-Date"]
        parsed = datetime.strptime(amz_date, "%Y%m%dT%H%M%SZ").replace(
            tzinfo=timezone.utc
        )
        assert abs((datetime.now(timezone.utc) - parsed).total_seconds()) < 10
        assert headers == {
            **fixed_headers,
            "X-Amz-Date": amz_date,
            "X-Amz-Security-Token": token,
            "Authorization": authorization(access_key, secret_key, token, amz_date),
        }
    # the public fallback is direct HTTPS with no signing or redirect surface
    assert observed[6] == (
        PATH,
        {
            "Host": HOST,
            "Accept": "application/json",
            "Accept-Encoding": "identity",
            "Connection": "close",
            "X-Amz-Checksum-Mode": "",
            "X-Amz-Content-Sha256": "",
            "X-Amz-Date": "",
            "X-Amz-Security-Token": "",
            "Authorization": "",
        },
    )
    assert observed_credentials == [
        (
            "/v2/credentials/disposable-ota",
            {
                "Host": "169.254.170.2",
                "Accept": "application/json",
                "Accept-Encoding": "identity",
                "Connection": "close",
                "Authorization": "",
            },
        ),
        (
            "/v2/credentials/disposable-ota",
            {
                "Host": "169.254.170.2",
                "Accept": "application/json",
                "Accept-Encoding": "identity",
                "Connection": "close",
                "Authorization": "",
            },
        ),
    ]
    print(
        "OTA release-index fixture: verified TLS, fixed and real-time SigV4, rotating "
        "task credentials, direct public HTTPS, checksum rejection, valid-only cache, "
        "exact HTTP shapes, default opt-out, and no retries passed"
    )
