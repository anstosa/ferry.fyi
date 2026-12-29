"""Exercise owner-only operation reads through signed auth and real PostgreSQL."""

import base64
import contextlib
import http.client
import http.server
import json
import runpy
import select
import shutil
import signal
import ssl
import subprocess
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
ISSUER_HOST = "fixture-auth0.invalid"
ISSUER = f"https://{ISSUER_HOST}/"
DISCOVERY_PATH = "/.well-known/openid-configuration"
JWKS_PATH = "/.well-known/jwks.json"
JWKS_URL = f"https://{ISSUER_HOST}{JWKS_PATH}"
OWNER_SUBJECT = "auth0|fixture-owner"
NONOWNER_SUBJECT = "auth0|fixture-nonowner"
UNAVAILABLE_SUBJECT = "auth0|fixture-unavailable"
FALLBACK_OWNER_SUBJECT = "auth0|fixture-fallback-owner"
ORACLE = r"""
const crypto = require("node:crypto");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");
(async () => {
  const accessKeys = await jose.generateKeyPair("RS256", { modulusLength: 2048 });
  const proofKeys = await jose.generateKeyPair("ES256");
  const accessJwk = await jose.exportJWK(accessKeys.publicKey);
  const proofJwk = await jose.exportJWK(proofKeys.publicKey);
  accessJwk.alg = "RS256";
  accessJwk.kid = "fixture-admin-key";
  accessJwk.use = "sig";
  const thumbprint = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const subjects = [
    "auth0|fixture-owner",
    "auth0|fixture-nonowner",
    "auth0|fixture-unavailable",
    "auth0|fixture-fallback-owner",
  ];
  const identities = {};
  for (const subject of subjects) {
    const token = await new jose.SignJWT({
      client_id: "fixture-admin-client", cnf: { jkt: thumbprint },
      jti: `fixture-admin-${subject}`,
    })
      .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
      .setIssuer("https://fixture-auth0.invalid/")
      .setAudience("https://ferry.fyi/api")
      .setSubject(subject)
      .setIssuedAt(1800000000).setNotBefore(1700000000).setExpirationTime(2000000000)
      .sign(accessKeys.privateKey);
    const tokenHash = jose.base64url.encode(
      crypto.createHash("sha256").update(token, "ascii").digest(),
    );
    const proofs = {};
    const targets = [
      ["PUT", "/api/notifications/account"],
      ["POST", "/api/user"],
      ["POST", "/api/admin/users/auth0%7Cfixture-nonowner/force-sign-out"],
      ["GET", "/api/admin/operations"],
      ["HEAD", "/api/admin/operations"],
      ["POST", "/api/admin/operations/wsf-long-refresh/run"],
      ["POST", "/api/admin/operations/tide-forecast-refresh/run"],
      ["POST", "/api/admin/operations/fixture-unknown/run"],
      ["GET", "/api/admin/features/leaderboards"],
      ["PUT", "/api/admin/features/leaderboards"],
      ["PUT", "/api/admin/features/leaderboards/kill-switch"],
      ["GET", "/api/admin/tickets"],
      ["PUT", "/api/admin/tickets/settings"],
      ["GET", "/api/admin/terminal-locations"],
      ["PUT", "/api/admin/terminal-locations/1"],
      ["GET", "/api/admin/content"],
      ["POST", "/api/admin/content/announcements"],
      ["PUT", "/api/admin/content/maintenance"],
      ["PUT", "/api/admin/content/settings"],
      ["PUT", "/api/admin/content/crawler-policy"],
      ["PUT", "/api/admin/content/leaderboard-discovery"],
      ["GET", "/api/admin/ads"],
      ["PUT", "/api/admin/ads/global"],
      ["PUT", "/api/admin/ads/placements/home"],
      ["GET", "/api/admin/ads/campaigns?placementKey=home"],
      ["POST", "/api/admin/ads/campaigns"],
      ["POST", "/api/admin/ads/campaigns/11111111-1111-4111-8111-111111111111/end"],
      ["GET", "/api/admin/ads/reports/campaigns/11111111-1111-4111-8111-111111111111"],
      ["GET", "/api/admin/ads/reports/campaigns/11111111-1111-4111-8111-111111111111.csv"],
      ["GET", "/api/admin/ads/campaigns/11111111-1111-4111-8111-111111111111/shares"],
      ["POST", "/api/admin/ads/campaigns/11111111-1111-4111-8111-111111111111/shares"],
      ["POST", "/api/admin/ads/shares/22222222-2222-4222-8222-222222222222/revoke"],
      ["GET", "/api/admin/ads/reports/inventory?startDate=2026-11-01&endDate=2026-11-07&placementKey=home"],
      ["GET", "/api/admin/leaderboards/metrics"],
      ["GET", "/api/admin/leaderboards/subjects/auth0%7Cfixture-subject?limit=1&offset=0"],
      ["DELETE", "/api/admin/leaderboards/checkins/41"],
      ["POST", "/api/admin/leaderboards/subjects/auth0%7Cfixture-subject/hide"],
      ["POST", "/api/admin/leaderboards/subjects/auth0%7Cfixture-subject/opt-out"],
      ["POST", "/api/admin/leaderboards/subjects/auth0%7Cfixture-subject/reset"],
      ["GET", "/api/admin/openai-cameras"],
      ["HEAD", "/api/admin/openai-cameras"],
      ["GET", "/api/admin/notifications"],
      ["POST", "/api/admin/notifications/pause"],
      ["POST", "/api/admin/notifications/resume"],
      ["POST", "/api/admin/notifications/broadcast/preview"],
      ["POST", "/api/admin/notifications/targeted/auth0%7Cfixture-subject/preview"],
      ["POST", "/api/admin/notifications/test/preview"],
      ["POST", "/api/admin/notifications/broadcast/send"],
      ["POST", "/api/admin/notifications/targeted/auth0%7Cfixture-subject/send"],
      ["POST", "/api/admin/notifications/test/send"],
      ["GET", "/api/admin/users?page=0&query=fixture"],
      ["GET", "/api/admin/users/lookup?email=rider%40example.com"],
      ["GET", "/api/admin/users/lookup?subject=auth0%7Cfixture-subject"],
      ["POST", "/api/admin/users/auth0%7Cfixture-subject/force-sign-out"],
      ["DELETE", "/api/admin/users/auth0%7Cfixture-subject"],
    ];
    for (const [method, path] of targets) {
      const proof = await new jose.SignJWT({
        ath: tokenHash, htm: method,
        htu: `https://ferry.fyi${path}`,
        iat: 1800000000, jti: crypto.randomUUID(),
      })
        .setProtectedHeader({ alg: "ES256", jwk: proofJwk, typ: "application/dpop+jwt" })
        .sign(proofKeys.privateKey);
      proofs[`${method} ${path}`] = proof;
      if (path === "/api/admin/operations") proofs[method] = proof;
    }
    identities[subject] = { proofs, token };
  }
  process.stdout.write(JSON.stringify({ accessJwk, identities }));
})().catch(() => {
  process.stderr.write("synthetic admin auth generation failed\n");
  process.exitCode = 1;
});
"""


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire independent TLS handlers without delaying fixture shutdown."""

    daemon_threads = True


def generate_fixture(node: str) -> dict[str, object]:
    """Generate signed tokens and exact-target proof bytes."""
    result = subprocess.run(
        [node, "-e", ORACLE],
        cwd=PROJECT,
        env={"LC_ALL": "C"},
        capture_output=True,
        text=True,
        check=True,
        timeout=10,
    )
    generated = json.loads(result.stdout)
    assert set(generated) == {"accessJwk", "identities"}
    return generated


def firebase_service_account(folder: Path) -> str:
    """Generate one disposable signed Firebase service-account document."""
    private_key = folder / "firebase-private.pem"
    public_key = folder / "firebase-public.pem"
    subprocess.run(
        [
            "openssl",
            "genpkey",
            "-algorithm",
            "RSA",
            "-pkeyopt",
            "rsa_keygen_bits:2048",
            "-out",
            private_key,
        ],
        check=True,
        capture_output=True,
        timeout=10,
    )
    subprocess.run(
        ["openssl", "pkey", "-in", private_key, "-pubout", "-out", public_key],
        check=True,
        capture_output=True,
        timeout=10,
    )
    document = {
        "client_email": "fixture@ferry-fixture.iam.gserviceaccount.com",
        "private_key": private_key.read_text(),
        "project_id": "ferry-fixture",
        "token_uri": "https://oauth2.googleapis.com/token",
    }
    return base64.b64encode(
        json.dumps(document, separators=(",", ":")).encode()
    ).decode()


def valid_firebase_assertion(assertion: str, folder: Path) -> bool:
    """Verify the exact RS256 OAuth assertion produced by the Rust runtime."""
    try:
        header_text, claims_text, signature_text = assertion.split(".")

        def decode(value: str) -> bytes:
            """Decode one unpadded JWT segment."""
            return base64.urlsafe_b64decode(value + "=" * (-len(value) % 4))

        header = json.loads(decode(header_text))
        claims = json.loads(decode(claims_text))
        signature = decode(signature_text)
        now = int(time.time())
        if header != {"alg": "RS256", "typ": "JWT"}:
            return False
        if claims.get("aud") != "https://oauth2.googleapis.com/token":
            return False
        if claims.get("iss") != "fixture@ferry-fixture.iam.gserviceaccount.com":
            return False
        if claims.get("scope") != "https://www.googleapis.com/auth/firebase.messaging":
            return False
        issued = claims.get("iat")
        expires = claims.get("exp")
        if (
            not isinstance(issued, int)
            or not isinstance(expires, int)
            or expires - issued != 3600
            or not issued - 5 <= now <= expires
        ):
            return False
        with tempfile.TemporaryDirectory(dir=folder, prefix="firebase-jwt-") as scratch:
            scratch_path = Path(scratch)
            signed = scratch_path / "signed"
            signature_path = scratch_path / "signature"
            signed.write_bytes(f"{header_text}.{claims_text}".encode())
            signature_path.write_bytes(signature)
            verified = subprocess.run(
                [
                    "openssl",
                    "dgst",
                    "-sha256",
                    "-verify",
                    folder / "firebase-public.pem",
                    "-signature",
                    signature_path,
                    signed,
                ],
                capture_output=True,
                check=False,
                timeout=5,
            )
        return verified.returncode == 0
    except (ValueError, TypeError, json.JSONDecodeError, subprocess.SubprocessError):
        return False


@contextlib.contextmanager
def issuer(generated: dict[str, object], folder: Path, *, firebase_reply=None, oauth_available=None):
    """Serve fixed Auth0, OAuth, and FCM identities over verified fixture TLS."""
    observed: list[str] = []
    firebase_messages: list[dict[str, object]] = []
    identities = generated["identities"]
    token_subjects = {value["token"]: subject for subject, value in identities.items()}

    class Handler(http.server.BaseHTTPRequestHandler):
        """Respond only to the three required Auth0 resources."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep signed request details out of diagnostics."""

        def do_GET(self) -> None:
            """Return one bounded provider response."""
            observed.append(self.path)
            # bind discovery to the fixed TLS authority
            if self.path == DISCOVERY_PATH:
                self.send_json(200, {"issuer": ISSUER, "jwks_uri": JWKS_URL})
                return
            # return only the generated public signing key
            if self.path == JWKS_PATH:
                self.send_json(200, {"keys": [generated["accessJwk"]]})
                return
            # resolve only the exact presented synthetic token
            if self.path == "/userinfo":
                authorization = self.headers.get("Authorization", "")
                token = authorization.removeprefix("Bearer ")
                subject = token_subjects.get(token)
                if subject == OWNER_SUBJECT:
                    self.send_json(200, {"sub": subject, "email": "anstosa@gmail.com"})
                    return
                if subject == NONOWNER_SUBJECT:
                    self.send_json(200, {"sub": subject, "email": "other@example.com"})
                    return
                if subject in (UNAVAILABLE_SUBJECT, FALLBACK_OWNER_SUBJECT):
                    self.send_json(503, {"error": "fixture_unavailable"})
                    return
                self.send_json(401, {"error": "invalid_token"})
                return
            # require the synthetic management credential for compatibility reads
            if self.path.startswith("/api/v2/users?"):
                if (
                    self.headers.get("Authorization")
                    != "Bearer fixture-management-token"
                ):
                    self.send_json(401, {"error": "invalid_management_token"})
                    return
                self.send_json(
                    200,
                    {
                        "total": 2,
                        "users": [
                            {
                                "user_id": "auth0|fixture-subject",
                                "email": "rider@example.com",
                            },
                            {"user_id": "auth0|fixture-no-email"},
                        ],
                    },
                )
                return
            if self.path.startswith("/api/v2/users-by-email?email="):
                if (
                    self.headers.get("Authorization")
                    != "Bearer fixture-management-token"
                ):
                    self.send_json(401, {"error": "invalid_management_token"})
                    return
                self.send_json(
                    200,
                    [
                        {
                            "user_id": "auth0|fixture-subject",
                            "email": "rider@example.com",
                        }
                    ],
                )
                return
            # expose one bounded refresh-token credential collection
            if self.path == (
                "/api/v2/device-credentials?user_id=auth0%7Cfixture-subject"
            ):
                # require the fixed management token on provider reads
                if (
                    self.headers.get("Authorization")
                    != "Bearer fixture-management-token"
                ):
                    self.send_json(401, {"error": "invalid_management_token"})
                    return
                self.send_json(200, [{"id": "device-fixture"}])
                return
            # expose one bounded tenant-session collection
            if self.path == "/api/v2/users/auth0%7Cfixture-subject/sessions":
                # require the fixed management token on provider reads
                if (
                    self.headers.get("Authorization")
                    != "Bearer fixture-management-token"
                ):
                    self.send_json(401, {"error": "invalid_management_token"})
                    return
                self.send_json(200, [{"id": "session-fixture"}])
                return
            if self.path.startswith("/api/v2/users/"):
                if (
                    self.headers.get("Authorization")
                    != "Bearer fixture-management-token"
                ):
                    self.send_json(401, {"error": "invalid_management_token"})
                    return
                fallback_path = (
                    "/api/v2/users/auth0%7Cfixture-fallback-owner"
                    "?fields=email&include_fields=true"
                )
                unavailable_path = (
                    "/api/v2/users/auth0%7Cfixture-unavailable"
                    "?fields=email&include_fields=true"
                )
                support_path = (
                    "/api/v2/users/auth0%7Cfixture-subject"
                    "?fields=email&include_fields=true"
                )
                if self.path == fallback_path:
                    self.send_json(200, {"email": "anstosa@gmail.com"})
                    return
                if self.path == unavailable_path:
                    self.send_json(503, {"error": "fixture_unavailable"})
                    return
                if self.path == support_path:
                    self.send_json(200, {"email": "rider@example.com"})
                    return
                self.send_json(404, {"error": "fixture_user_not_found"})
                return
            self.send_json(404, {"error": "fixture_not_found"})

        def do_POST(self) -> None:
            """Issue exact Auth0/Google tokens or accept one bounded FCM message."""
            observed.append(self.path)
            try:
                length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(length)
            except ValueError:
                self.send_json(400, {"error": "invalid_request"})
                return
            if self.path == "/token":
                form = urllib.parse.parse_qs(body.decode(), strict_parsing=True)
                assertion = form.get("assertion", [""])
                grant = form.get("grant_type", [""])
                if (
                    grant != ["urn:ietf:params:oauth:grant-type:jwt-bearer"]
                    or len(assertion) != 1
                    or not valid_firebase_assertion(assertion[0], folder)
                ):
                    self.send_json(401, {"error": "invalid_grant"})
                    return
                # reject synthetic oauth before any firebase request can begin
                if oauth_available is not None and not oauth_available():
                    self.send_json(503, {"error": "temporarily_unavailable"})
                    return
                self.send_json(
                    200,
                    {
                        "access_token": "fixture-firebase-access-token",
                        "expires_in": 3600,
                        "token_type": "Bearer",
                    },
                )
                return
            if self.path == "/v1/projects/ferry-fixture/messages:send":
                if (
                    self.headers.get("Authorization")
                    != "Bearer fixture-firebase-access-token"
                ):
                    self.send_json(401, {"error": {"status": "UNAUTHENTICATED"}})
                    return
                try:
                    payload = json.loads(body)
                except json.JSONDecodeError:
                    self.send_json(400, {"error": {"status": "INVALID_ARGUMENT"}})
                    return
                firebase_messages.append(payload)
                # allow a disposable notification scenario to control the receipt
                if firebase_reply is not None:
                    status = firebase_reply(payload)
                    if status is None:
                        self.close_connection = True
                        return
                    if isinstance(status, tuple):
                        http_status, code = status
                        self.send_json(http_status, {"error": {"details": [{
                            "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
                            "errorCode": code
                        }]}})
                        return
                    if status != 200:
                        self.send_json(status, {"error": {"status": "UNAVAILABLE"}})
                        return
                self.send_json(200, {"name": "projects/ferry-fixture/messages/fixture"})
                return
            if self.path != "/oauth/token":
                self.send_json(404, {"error": "fixture_not_found"})
                return
            try:
                payload = json.loads(body)
            except json.JSONDecodeError:
                self.send_json(400, {"error": "invalid_request"})
                return
            expected = {
                "audience": "https://fixture-auth0.invalid/api/v2/",
                "client_id": "fixture-management-client",
                "client_secret": "fixture-management-secret",
                "grant_type": "client_credentials",
            }
            if payload != expected:
                self.send_json(401, {"error": "invalid_client"})
                return
            self.send_json(200, {"access_token": "fixture-management-token"})

        def do_DELETE(self) -> None:
            """Accept only the two exact synthetic credential revocations."""
            observed.append(self.path)
            # require the fixed management token on destructive provider calls
            if self.headers.get("Authorization") != "Bearer fixture-management-token":
                self.send_json(401, {"error": "invalid_management_token"})
                return
            # reject every neighboring management resource
            if self.path not in (
                "/api/v2/device-credentials/device-fixture",
                "/api/v2/sessions/session-fixture",
            ):
                self.send_json(404, {"error": "fixture_not_found"})
                return
            self.send_json(200, {})

        def send_json(self, status: int, payload: object) -> None:
            """Send one compact and completely framed JSON response."""
            body = json.dumps(payload, separators=(",", ":")).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # allow the bounded rust client to retire first
                return

    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    certificates(
        folder,
        f"DNS:{ISSUER_HOST},DNS:oauth2.googleapis.com,DNS:fcm.googleapis.com",
    )
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(folder / "server.crt", folder / "server.key")
    context.set_alpn_protocols(["http/1.1"])
    with FixtureServer(("127.0.0.1", 0), Handler) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            yield server.server_port, observed, firebase_messages
        finally:
            server.shutdown()
            worker.join(timeout=2)
            assert not worker.is_alive()


@contextlib.contextmanager
def application(
    binary: Path,
    dsn: str,
    issuer_port: int,
    issuer_folder: Path,
    application_folder: Path,
    firebase_account: str,
):
    """Launch the private admin fixture behind verified TLS."""
    environment = {
        "LC_ALL": "C",
        "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(issuer_folder / "ca.crt"),
        "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{issuer_port}",
        "FERRY_LOCAL_DATABASE_URL": dsn,
        "FERRY_LOCAL_ENABLE_ACCOUNT_FIXTURE": "1",
        "FERRY_LOCAL_ENABLE_ADMIN_FIXTURE": "1",
        "FERRY_LOCAL_ENABLE_FEATURES": "1",
        "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
        "FERRY_LOCAL_FIREBASE_FIXTURE_CA": str(issuer_folder / "ca.crt"),
        "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT": f"127.0.0.1:{issuer_port}",
        "FERRY_LOCAL_HTTPS_CERT": str(application_folder / "server.crt"),
        "FERRY_LOCAL_HTTPS_KEY": str(application_folder / "server.key"),
        "FERRY_LOCAL_PRODUCTION_HTTP": "1",
        "FIREBASE_PROJECT_ID": "ferry-fixture",
        "FIREBASE_SERVICE_ACCOUNT": firebase_account,
        "BASE_URL": "https://ferry.fyi",
    }
    with subprocess.Popen(
        [binary, "127.0.0.1:0"],
        env=environment,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    ) as process:
        try:
            assert process.stdout is not None
            assert select.select([process.stdout], [], [], 5)[0]
            announcement = process.stdout.readline().strip()
            assert announcement.startswith("listening 127.0.0.1:"), announcement
            yield int(announcement.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=7) == 0
        finally:
            # leave no private listener after an assertion
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)
            diagnostic = process.stderr.read() if process.stderr is not None else ""
            if diagnostic:
                print(diagnostic)


def request(
    port: int,
    ca: Path,
    method: str,
    *,
    proof: str | None = None,
    token: str | None = None,
    target: str = "/api/admin/operations",
    payload: object | None = None,
) -> tuple[int, bytes, dict[str, str]]:
    """Send one verified request with the exact external authority."""
    context = ssl.create_default_context(cafile=str(ca))
    connection = http.client.HTTPSConnection(
        "127.0.0.1", port, context=context, timeout=5
    )
    headers = {"Host": "ferry.fyi"}
    # keep the access token and proof together
    if token is not None:
        headers["Authorization"] = f"DPoP {token}"
    if proof is not None:
        headers["DPoP"] = proof
    body = None
    # encode only explicit JSON mutation payloads
    if payload is not None:
        body = json.dumps(payload, separators=(",", ":")).encode()
        headers["Content-Type"] = "application/json"
    try:
        connection.request(method, target, body=body, headers=headers)
        response = connection.getresponse()
        return response.status, response.read(), dict(response.getheaders())
    finally:
        connection.close()


def check(binary: Path) -> None:
    """Prove signed owner, non-owner, outage, HEAD, and physical SQL behavior."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for the signed admin fixture")
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    revocation = runpy.run_path(str(HERE / "revocation_smoke.py"))
    operation = runpy.run_path(str(HERE / "operation_lease_sql_smoke.py"))
    generated = generate_fixture(node)

    def migrate(dsn: str) -> None:
        """Apply only the admin-owned schema boundaries."""
        feature["migrate_fixture"](dsn)
        operation["migrate"](dsn)
        subprocess.run(
            [
                node,
                "-e",
                r"""
const { Sequelize } = require("sequelize");
const dsn = process.env.FERRY_FIXTURE_DSN;
const target = new URL(dsn);
if (target.hostname !== "127.0.0.1" || target.pathname !== "/fixture") {
  throw new Error("refusing non-fixture admin migration");
}
const database = new Sequelize(dsn, { dialect: "postgres", logging: false });
const files = [
  "20260724000800-create-public-content-controls.js",
  "20260804000100-create-ad-placements.js",
  "20260804000200-create-ad-tracking.js",
  "20260820000100-create-ad-placement-hourly-metrics.js",
  "20260821000100-preserve-ad-cta-labels.js",
  "20260723000100-create-leaderboards.js",
  "20260723000200-add-verbose-leaderboard-notifications.js",
  "20260723000300-add-leaderboard-vessel-sailing-id.js",
  "20260724000100-add-automatic-leaderboard-checkins.js",
  "20260724000900-disable-automatic-leaderboard-checkins.js",
  "20260701000100-create-user-settings.js",
  "20260714000100-add-user-settings-favorite-routes.js",
  "20260724000700-create-notification-controls.js",
  "20260724001000-create-notification-runtime-statuses.js",
  "20260805000100-create-ticket-lookup-controls.js",
  "20260805000200-create-user-tickets.js",
  "20260817000200-create-leaderboard-automatic-enrollments.js",
  "20260817000300-create-leaderboard-automatic-candidate-receipts.js",
  "20260817000400-add-last-observed-at-to-leaderboard-terminal-presences.js",
  "20260817000700-add-expiry-observed-at-to-leaderboard-automatic-enrollments.js",
  "20260817000800-restrict-automatic-receipt-enrollment-deletion.js",
  "20260817000900-store-final-policy-generation-on-automatic-receipts.js",
  "20260823000100-create-supporter-billing.js",
  "20260824000200-default-supporter-badge-visible.js",
  "20260825000100-add-supporter-ads-enabled.js",
  "20261003000400-create-terminal-location-settings.js",
  "20261023000100-create-openai-camera-pipeline-state.js",
  "20261228000100-create-notification-devices-and-trips.js",
  "20261228000400-quarantine-rejected-notification-targets.js",
];
(async () => {
  try {
    for (const file of files) {
      await require("./server/migrations/" + file).up(
        database.getQueryInterface(), Sequelize,
      );
    }
  } finally {
    await database.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
""",
            ],
            cwd=PROJECT,
            env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
            check=True,
            timeout=10,
        )
        subprocess.run(
            [node, "-e", revocation["MIGRATION"]],
            cwd=PROJECT,
            env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
            check=True,
            timeout=10,
        )

    with (
        feature["database"](prepare=migrate) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-admin-http-"
        ) as scratch,
    ):
        root = Path(scratch)
        issuer_folder = root / "issuer"
        application_folder = root / "application"
        issuer_folder.mkdir()
        application_folder.mkdir()
        firebase_account = firebase_service_account(issuer_folder)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            application_folder
        )
        sql = feature["sql"]
        sql(
            container,
            """
            INSERT INTO "AdminOperationStatuses"
              ("operation","status","startedAt","endedAt","leaseToken",
               "leaseExpiresAt","result","error","createdAt","updatedAt")
            VALUES
              ('tide-forecast-refresh','succeeded','2026-11-29T10:00:00Z',
               '2026-11-29T10:00:03.125Z',NULL,NULL,'Completed',NULL,NOW(),NOW()),
              ('wsf-refresh','running','2026-11-29T10:05:00Z',NULL,
               'fixture-token','2026-11-29T10:20:00Z',NULL,NULL,NOW(),NOW());
            """,
        )
        sql(
            container,
            """
            INSERT INTO "AdPlacements"
              ("key","slot","departureTerminalId","arrivalTerminalId","enabled",
               "advertiserName","headline","body","ctaLabel","targetUrl","createdAt","updatedAt")
            VALUES ('home','home',NULL,NULL,TRUE,'Fixture advertiser','Fixture headline',
                    'Fixture body','','https://example.com/',NOW(),NOW());
            INSERT INTO "AdCampaigns"
              ("id","placementKey","slot","departureTerminalId","arrivalTerminalId",
               "reportName","advertiserName","headline","body","ctaLabel","targetUrl",
               "startsAt","endsAt","createdAt","updatedAt")
            VALUES ('11111111-1111-4111-8111-111111111111','home','home',NULL,NULL,
                    'Fixture report','Fixture advertiser','Fixture headline','Fixture body','',
                    'https://example.com/','2026-11-01T00:00:00Z','2026-12-01T00:00:00Z',NOW(),NOW());
            INSERT INTO "AdCampaignDailyMetrics"
              ("businessDate","campaignId","opportunityCount","servedCount","viewableCount","clickCount")
            VALUES ('2026-11-01','11111111-1111-4111-8111-111111111111',10,8,6,2);
            INSERT INTO "AdPlacementDailyMetrics"
              ("businessDate","placementKey","opportunityCount")
            VALUES ('2026-11-01','home',10);
            INSERT INTO "AdPlacementHourlyMetrics"
              ("businessDate","businessHour","placementKey","opportunityCount")
            VALUES ('2026-11-01',9,'home',4);
            INSERT INTO "AdReportShares"
              ("id","campaignId","tokenHash","createdAt","revokedAt")
            VALUES ('22222222-2222-4222-8222-222222222222',
                    '11111111-1111-4111-8111-111111111111',repeat('a',64),NOW(),NULL);
            INSERT INTO "LeaderboardProfiles"
              ("subject","displayName","useFullName","notificationsEnabled","optedOut",
               "verboseNotificationsEnabled","automaticCheckinsEnabled",
               "supporterBadgePreferenceSet","supporterBadgeVisible","createdAt","updatedAt")
            VALUES ('auth0|fixture-subject','Fixture rider',FALSE,TRUE,FALSE,FALSE,FALSE,
                    FALSE,TRUE,NOW(),NOW()),
                   ('auth0|fixture-opted-out','Hidden rider',FALSE,TRUE,TRUE,FALSE,FALSE,
                    FALSE,TRUE,NOW(),NOW());
            INSERT INTO "LeaderboardCheckins"
              ("id","subject","kind","entityId","occurredAt","sailingId","createdAt","updatedAt")
            VALUES (41,'auth0|fixture-subject','terminal','7','2026-11-29T10:00:00Z',NULL,NOW(),NOW()),
                   (42,'auth0|fixture-subject','vessel','144','2026-11-29T11:00:00Z','fixture-sailing',NOW(),NOW());
            INSERT INTO "LeaderboardTerminalPresences"
              ("subject","terminalId","lastCreditedAt","exitedAt","createdAt","updatedAt")
            VALUES ('auth0|fixture-subject','7','2026-11-29T10:00:00Z',NULL,NOW(),NOW());
            INSERT INTO "OpenaiCameraPipelineStates"
              ("key","state","createdAt","updatedAt")
            VALUES ('default',
                    '{"version":1,"lastStartedSlot":null,"lastCompletedAt":null,"cameras":{},"terminals":{}}'::jsonb,
                    NOW(),NOW());
            INSERT INTO "UserSettings"
              ("subject","appMetadata","favoriteRouteIds","createdAt","updatedAt")
            VALUES ('auth0|fixture-subject',
                    '{"fcmToken":"unproven-legacy-token","tickets":[{"id":"private"}],"alertRules":[],"subscribedTerminals":["7"]}'::jsonb,
                    '["sea-bi"]'::jsonb,NOW(),NOW());
            INSERT INTO "NotificationInstallations"
              (id,"capabilityDigest",platform,"providerProject","targetKind",target,subject,"lastSeenAt","expiresAt")
            VALUES ('11111111-1111-4111-8111-111111111111',repeat('1',64),'web','ferry-fixture','fcm-token',
                 'fixture-good-device','auth0|fixture-subject',now(),now()+interval '1 day'),
                ('22222222-2222-4222-8222-222222222222',repeat('2',64),'ios','ferry-fixture','fcm-token',
                 'fixture-unknown-device','auth0|fixture-subject',now(),now()+interval '1 day'),
                ('33333333-3333-4333-8333-333333333333',repeat('3',64),'android','ferry-fixture','fcm-token',
                 'fixture-malformed-device','auth0|fixture-subject',now(),now()+interval '1 day'),
                ('44444444-4444-4444-8444-444444444444',repeat('4',64),'web','ferry-fixture','fcm-token',
                 'fixture-unregistered-device','auth0|fixture-subject',now(),now()+interval '1 day');
            INSERT INTO "NotificationControls"
              ("key","paused","createdAt","updatedAt")
            VALUES ('global',FALSE,NOW(),NOW());
            INSERT INTO "NotificationRuntimeStatuses"
              ("channel","expiresAt","inFlightCount","queuedCount","requestResult","createdAt","updatedAt")
            VALUES ('push',NOW() + INTERVAL '5 minutes',1,2,'accepted',NOW(),NOW());
            """,
        )
        def firebase_reply(payload):
            """Issue distinct accepted, unknown, malformed and permanent receipts."""
            target = payload["message"]["token"]
            return {
                "fixture-good-device": 200,
                "fixture-unknown-device": None,
                "fixture-malformed-device": (400, "INVALID_ARGUMENT"),
                "fixture-unregistered-device": (404, "UNREGISTERED"),
            }[target]

        with issuer(generated, issuer_folder, firebase_reply=firebase_reply) as (
            issuer_port,
            observed,
            firebase_messages,
        ):
            with application(
                binary,
                dsn,
                issuer_port,
                issuer_folder,
                application_folder,
                firebase_account,
            ) as port:
                ca = application_folder / "ca.crt"
                identities = generated["identities"]
                missing = request(port, ca, "GET")
                assert missing[0] == 401 and b'"unauthorized"' in missing[1]
                assert not observed

                nonowner = identities[NONOWNER_SUBJECT]
                denied = request(
                    port,
                    ca,
                    "GET",
                    token=nonowner["token"],
                    proof=nonowner["proofs"]["GET"],
                )
                assert denied[0] == 403, denied
                assert json.loads(denied[1])["body"] == {
                    "error": "Administrator access required"
                }

                unavailable = identities[UNAVAILABLE_SUBJECT]
                failed = request(
                    port,
                    ca,
                    "GET",
                    token=unavailable["token"],
                    proof=unavailable["proofs"]["GET"],
                )
                assert failed[0] == 503, failed
                assert json.loads(failed[1])["body"] == {
                    "error": "Administrator identity verification unavailable"
                }

                fallback_owner = identities[FALLBACK_OWNER_SUBJECT]
                fallback_status, fallback_body, _ = request(
                    port,
                    ca,
                    "GET",
                    token=fallback_owner["token"],
                    proof=fallback_owner["proofs"]["GET"],
                )
                assert fallback_status == 200, (fallback_status, fallback_body)

                owner = identities[OWNER_SUBJECT]
                status, body, headers = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"]["GET"],
                )
                assert status == 200, (status, body)
                payload = json.loads(body)["body"]
                assert len(payload["operations"]) == 19
                states = {state["operation"]: state for state in payload["operations"]}
                tide = states["tide-forecast-refresh"]
                expected_tide = {
                    "canRun": True,
                    "endedAt": "2026-11-29T10:00:03.125Z",
                    "error": None,
                    "leaseExpiresAt": None,
                    "lastRunAt": "2026-11-29T10:00:03.125Z",
                    "operation": "tide-forecast-refresh",
                    "result": "Completed",
                    "startedAt": "2026-11-29T10:00:00.000Z",
                    "status": "succeeded",
                }
                assert {key: tide[key] for key in expected_tide} == expected_tide
                assert states["schedule-refresh"]["status"] == "running"
                assert states["wsf-short-refresh"]["leaseExpiresAt"] == (
                    "2026-11-29T10:20:00.000Z"
                )
                assert states["wsf-notifying-refresh"]["canRun"] is False
                assert headers["cache-control"] == "no-store"
                assert headers["cdn-cache-control"] == "no-store"

                head = request(
                    port,
                    ca,
                    "HEAD",
                    token=owner["token"],
                    proof=owner["proofs"]["HEAD"],
                )
                assert head[0] == 200 and not head[1]
                assert int(head[2]["content-length"]) == len(body)

                # exact canonical run crosses auth and confirmation even on a passive listener
                bad_target = "/api/admin/operations/wsf-long-refresh/run"
                bad = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {bad_target}"],
                    target=bad_target,
                    payload={},
                )
                assert (bad[0], json.loads(bad[1])["body"]["error"]) == (
                    400,
                    "Invalid typed confirmation",
                ), bad

                unknown_target = "/api/admin/operations/fixture-unknown/run"
                unknown = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {unknown_target}"],
                    target=unknown_target,
                    payload={},
                )
                assert (unknown[0], json.loads(unknown[1])["body"]["error"]) == (
                    404,
                    "Unknown admin operation",
                ), unknown

                # confirmation cannot start a provider or alter the incumbent lease in passive mode
                passive_target = "/api/admin/operations/tide-forecast-refresh/run"
                passive = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {passive_target}"],
                    target=passive_target,
                    payload={
                        "action": "run-operation",
                        "target": "operation:tide-forecast-refresh",
                        "confirmation": "CONFIRM run-operation operation:tide-forecast-refresh",
                    },
                )
                assert (passive[0], json.loads(passive[1])["body"]["error"]) == (
                    500,
                    "internal_error",
                ), passive

                wrong_proof = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"]["HEAD"],
                )
                assert wrong_proof[0] == 401
                assert "invalid_dpop_proof" in wrong_proof[2]["www-authenticate"]

                feature_path = "/api/admin/features/leaderboards"
                denied_update = request(
                    port,
                    ca,
                    "PUT",
                    token=nonowner["token"],
                    proof=nonowner["proofs"][f"PUT {feature_path}"],
                    target=feature_path,
                    payload={"enabled": True, "subjects": ["forbidden"]},
                )
                assert denied_update[0] == 403, denied_update
                assert (
                    sql(
                        container,
                        'SELECT "enabled" FROM "FeatureFlags" WHERE "name"=\'leaderboards\';',
                    )
                    == "f"
                )
                feature_update = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {feature_path}"],
                    target=feature_path,
                    payload={"enabled": True, "subjects": ["fixture-subject"]},
                )
                assert feature_update[0] == 200, feature_update
                assert json.loads(feature_update[1])["body"]["enabled"] is True
                assert (
                    sql(
                        container,
                        'SELECT "enabled" FROM "FeatureFlags" WHERE "name"=\'leaderboards\';',
                    )
                    == "t"
                )

                kill_path = f"{feature_path}/kill-switch"
                kill_target = "feature:leaderboards:kill-switch"
                kill = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {kill_path}"],
                    target=kill_path,
                    payload={
                        "action": "set-feature-kill-switch",
                        "target": kill_target,
                        "confirmation": (
                            f"CONFIRM set-feature-kill-switch {kill_target}"
                        ),
                        "enabled": True,
                    },
                )
                assert kill[0] == 200, kill
                assert json.loads(kill[1])["body"]["killSwitch"] is True

                ticket_path = "/api/admin/tickets/settings"
                ticket_target = "ticket-lookup:settings"
                ticket = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {ticket_path}"],
                    target=ticket_path,
                    payload={
                        "action": "save-ticket-lookup-settings",
                        "target": ticket_target,
                        "confirmation": (
                            f"CONFIRM save-ticket-lookup-settings {ticket_target}"
                        ),
                        "selectedUserAgentProfile": "identified-minimal",
                    },
                )
                assert ticket[0] == 200, ticket
                assert (
                    sql(
                        container,
                        'SELECT "userAgentProfile" FROM "TicketLookupControls";',
                    )
                    == "identified-minimal"
                )

                terminal_path = "/api/admin/terminal-locations/1"
                terminal_target = "terminal:1"
                terminal = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {terminal_path}"],
                    target=terminal_path,
                    payload={
                        "action": "save-terminal-locations",
                        "target": terminal_target,
                        "confirmation": (
                            f"CONFIRM save-terminal-locations {terminal_target}"
                        ),
                        "booth": {"latitude": 48.5, "longitude": -122.6},
                        "dock": None,
                    },
                )
                assert terminal[0] == 200, terminal
                assert (
                    sql(
                        container,
                        'SELECT "boothLatitude" FROM "TerminalLocationSettings" WHERE "terminalId"=\'1\';',
                    )
                    == "48.5"
                )

                maintenance_path = "/api/admin/content/maintenance"
                maintenance_target = "site:maintenance"
                maintenance = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {maintenance_path}"],
                    target=maintenance_path,
                    payload={
                        "action": "set-maintenance-banner",
                        "target": maintenance_target,
                        "confirmation": (
                            f"CONFIRM set-maintenance-banner {maintenance_target}"
                        ),
                        "enabled": True,
                        "message": "Fixture maintenance",
                    },
                )
                assert maintenance[0] == 200, maintenance
                assert (
                    sql(
                        container,
                        'SELECT "maintenanceMessage" FROM "SiteControls" WHERE "key"=\'public\';',
                    )
                    == "Fixture maintenance"
                )

                announcement_path = "/api/admin/content/announcements"
                announcement_target = "announcement:new"
                announcement = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {announcement_path}"],
                    target=announcement_path,
                    payload={
                        "action": "publish-announcement",
                        "target": announcement_target,
                        "confirmation": (
                            f"CONFIRM publish-announcement {announcement_target}"
                        ),
                        "title": "Fixture notice",
                        "body": "Fixture body",
                        "published": True,
                    },
                )
                assert announcement[0] == 201, announcement
                assert json.loads(announcement[1])["body"]["title"] == "Fixture notice"
                assert (
                    sql(
                        container,
                        'SELECT COUNT(*) FROM "Announcements" WHERE "published"=TRUE;',
                    )
                    == "1"
                )

                settings_path = "/api/admin/content/settings"
                settings_target = "site:settings"
                settings = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {settings_path}"],
                    target=settings_path,
                    payload={
                        "action": "save-site-settings",
                        "target": settings_target,
                        "confirmation": f"CONFIRM save-site-settings {settings_target}",
                        "maintenance": {
                            "enabled": False,
                            "message": "Combined settings",
                        },
                        "crawlerPolicy": {
                            "aiCrawlers": "disallow",
                            "disallowPaths": ["/account"],
                        },
                        "leaderboardIndexingEnabled": False,
                        "leaderboardSharingEnabled": True,
                    },
                )
                assert settings[0] == 200, settings

                crawler_path = "/api/admin/content/crawler-policy"
                crawler_target = "site:crawler-policy"
                crawler = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {crawler_path}"],
                    target=crawler_path,
                    payload={
                        "action": "update-crawler-policy",
                        "target": crawler_target,
                        "confirmation": (
                            f"CONFIRM update-crawler-policy {crawler_target}"
                        ),
                        "aiCrawlers": "allow",
                        "disallowPaths": ["/logout"],
                    },
                )
                assert crawler[0] == 200, crawler

                discovery_path = "/api/admin/content/leaderboard-discovery"
                discovery_target = "site:leaderboard-discovery"
                discovery = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {discovery_path}"],
                    target=discovery_path,
                    payload={
                        "action": "update-crawler-policy",
                        "target": discovery_target,
                        "confirmation": (
                            f"CONFIRM update-crawler-policy {discovery_target}"
                        ),
                        "indexingEnabled": True,
                        "sharingEnabled": False,
                    },
                )
                assert discovery[0] == 200, discovery

                content_path = "/api/admin/content"
                content = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {content_path}"],
                    target=content_path,
                )
                assert content[0] == 200, content
                content_body = json.loads(content[1])["body"]
                assert content_body["maintenance"] == {
                    "enabled": False,
                    "message": "Combined settings",
                }
                assert content_body["crawlerPolicy"] == {
                    "aiCrawlers": "allow",
                    "disallowPaths": ["/logout"],
                }
                assert content_body["leaderboardIndexingEnabled"] is True
                assert content_body["leaderboardSharingEnabled"] is False
                assert len(content_body["announcements"]) == 1

                openai_camera_path = "/api/admin/openai-cameras"
                openai_camera_status = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {openai_camera_path}"],
                    target=openai_camera_path,
                )
                assert openai_camera_status[0] == 200, openai_camera_status
                openai_camera_body = json.loads(openai_camera_status[1])["body"]
                assert openai_camera_body["storageAvailable"] is True
                assert openai_camera_body["state"] == {
                    "version": 1.0,
                    "lastStartedSlot": None,
                    "lastCompletedAt": None,
                    "cameras": {},
                    "terminals": {},
                }
                assert openai_camera_body["promptVersion"] == "2026-10-23.4"
                assert openai_camera_body["cameras"]
                openai_camera_head = request(
                    port,
                    ca,
                    "HEAD",
                    token=owner["token"],
                    proof=owner["proofs"][f"HEAD {openai_camera_path}"],
                    target=openai_camera_path,
                )
                assert openai_camera_head[0] == 200 and not openai_camera_head[1]
                assert int(openai_camera_head[2]["content-length"]) == len(
                    openai_camera_status[1]
                )

                notification_path = "/api/admin/notifications"
                notification = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {notification_path}"],
                    target=notification_path,
                )
                assert notification[0] == 200, notification
                notification_body = json.loads(notification[1])["body"]
                assert notification_body["policy"] == {"paused": False}
                assert notification_body["inFlight"] == 1.0
                assert notification_body["queued"] == 2.0
                assert notification_body["requestResult"] == "accepted"

                pause_path = "/api/admin/notifications/pause"
                pause_target = "notification-policy:global"
                paused = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {pause_path}"],
                    target=pause_path,
                    payload={
                        "action": "pause-notifications",
                        "target": pause_target,
                        "confirmation": (f"CONFIRM pause-notifications {pause_target}"),
                    },
                )
                assert paused[0] == 200, paused
                assert json.loads(paused[1])["body"] == {"policy": {"paused": True}}

                targeted_send_path = (
                    "/api/admin/notifications/targeted/auth0%7Cfixture-subject/send"
                )
                targeted_send_target = "notification:targeted:auth0|fixture-subject"
                paused_send = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {targeted_send_path}"],
                    target=targeted_send_path,
                    payload={
                        "action": "send-targeted-notification",
                        "target": targeted_send_target,
                        "confirmation": (
                            f"CONFIRM send-targeted-notification {targeted_send_target}"
                        ),
                        "title": "Paused fixture",
                        "body": "Must not reach FCM",
                    },
                )
                assert paused_send[0] == 200, paused_send
                assert json.loads(paused_send[1])["body"] == {
                    "acceptedCount": 0.0,
                    "delivery": "not-confirmed",
                    "notSubmittedCount": 4.0,
                    "recipientCount": 4.0,
                    "unknownCount": 0.0,
                }
                assert not firebase_messages

                resume_path = "/api/admin/notifications/resume"
                resumed = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {resume_path}"],
                    target=resume_path,
                    payload={
                        "action": "resume-notifications",
                        "target": pause_target,
                        "confirmation": (
                            f"CONFIRM resume-notifications {pause_target}"
                        ),
                    },
                )
                assert resumed[0] == 200, resumed
                assert json.loads(resumed[1])["body"] == {"policy": {"paused": False}}

                preview_payload = {"title": "Fixture", "body": "Preview only"}
                broadcast_preview_path = "/api/admin/notifications/broadcast/preview"
                broadcast_preview = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {broadcast_preview_path}"],
                    target=broadcast_preview_path,
                    payload=preview_payload,
                )
                assert broadcast_preview[0] == 200, broadcast_preview
                assert json.loads(broadcast_preview[1])["body"] == {
                    "recipientCount": 4.0
                }

                targeted_preview_path = (
                    "/api/admin/notifications/targeted/auth0%7Cfixture-subject/preview"
                )
                targeted_preview = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {targeted_preview_path}"],
                    target=targeted_preview_path,
                    payload=preview_payload,
                )
                assert targeted_preview[0] == 200, targeted_preview
                assert json.loads(targeted_preview[1])["body"] == {
                    "recipientCount": 4.0
                }

                test_preview_path = "/api/admin/notifications/test/preview"
                test_preview = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {test_preview_path}"],
                    target=test_preview_path,
                    payload=preview_payload,
                )
                assert test_preview[0] == 200, test_preview
                assert json.loads(test_preview[1])["body"] == {"recipientCount": 0.0}

                broadcast_send_path = "/api/admin/notifications/broadcast/send"
                broadcast_send_target = "notification:broadcast"
                denied_send = request(
                    port,
                    ca,
                    "POST",
                    token=nonowner["token"],
                    proof=nonowner["proofs"][f"POST {broadcast_send_path}"],
                    target=broadcast_send_path,
                    payload={
                        "action": "send-broadcast-notification",
                        "target": broadcast_send_target,
                        "confirmation": (
                            "CONFIRM send-broadcast-notification "
                            f"{broadcast_send_target}"
                        ),
                        "title": "Denied fixture",
                        "body": "Must not reach FCM",
                    },
                )
                assert denied_send[0] == 403, denied_send
                assert not firebase_messages
                broadcast_send = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {broadcast_send_path}"],
                    target=broadcast_send_path,
                    payload={
                        "action": "send-broadcast-notification",
                        "target": broadcast_send_target,
                        "confirmation": (
                            "CONFIRM send-broadcast-notification "
                            f"{broadcast_send_target}"
                        ),
                        "title": " Fixture title ",
                        "body": " Fixture body ",
                    },
                )
                assert broadcast_send[0] == 200, broadcast_send
                assert json.loads(broadcast_send[1])["body"] == {
                    "acceptedCount": 1.0,
                    "delivery": "not-confirmed",
                    "notSubmittedCount": 2.0,
                    "recipientCount": 4.0,
                    "unknownCount": 1.0,
                }
                assert [item["message"]["token"] for item in firebase_messages] == [
                    "fixture-good-device", "fixture-unknown-device",
                    "fixture-malformed-device", "fixture-unregistered-device",
                ]
                for item in firebase_messages:
                    message = item["message"]
                    ttl = message["webpush"]["headers"]["TTL"]
                    assert 0 < int(ttl) <= 300
                    assert message["android"] == {"priority": "high", "ttl": f"{ttl}s"}
                    assert 0 < int(message["apns"]["headers"]["apns-expiration"]) - int(time.time()) <= 300
                    assert message["webpush"]["fcm_options"]["link"] == "https://ferry.fyi"
                    assert message["data"] == {
                        "body": "Fixture body", "title": "Fixture title",
                        "type": "admin-notice", "url": "https://ferry.fyi",
                    }
                    assert message["notification"] == {"body": "Fixture body", "title": "Fixture title"}
                assert sql(container, """SELECT string_agg(target,',' ORDER BY id)
                    FROM "NotificationInstallations" WHERE subject='auth0|fixture-subject'
                    AND "targetRejectedAt" IS NULL""") == (
                    "fixture-good-device,fixture-unknown-device,fixture-malformed-device"
                )
                assert sql(container, """SELECT target FROM "NotificationInstallations"
                    WHERE "targetRejectedAt" IS NOT NULL""") == "fixture-unregistered-device"

                users_path = "/api/admin/users?page=0&query=fixture"
                users = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {users_path}"],
                    target=users_path,
                )
                assert users[0] == 200, users
                users_body = json.loads(users[1])["body"]
                assert users_body == {
                    "items": [
                        {
                            "email": "rider@example.com",
                            "subject": "auth0|fixture-subject",
                        },
                        {"subject": "auth0|fixture-no-email"},
                    ],
                    "page": 0.0,
                    "pageSize": 25.0,
                    "total": 2.0,
                }

                email_lookup_path = "/api/admin/users/lookup?email=rider%40example.com"
                email_lookup = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {email_lookup_path}"],
                    target=email_lookup_path,
                )
                assert email_lookup[0] == 200, email_lookup
                support = json.loads(email_lookup[1])["body"]
                assert support["subject"] == "auth0|fixture-subject"
                assert support["settings"] == {
                    "alertRules": [],
                    "alertSubscriptions": {},
                    "favoriteRouteIds": ["sea-bi"],
                    "hasPushToken": True,
                    "subscribedTerminalIds": ["7"],
                    "ticketCount": 1.0,
                }
                assert support["leaderboard"]["checkins"] == {
                    "terminal": 1.0,
                    "total": 2.0,
                    "vessel": 1.0,
                }

                subject_lookup_path = (
                    "/api/admin/users/lookup?subject=auth0%7Cfixture-subject"
                )
                # leave only expired, other-project, and rejected account destinations
                sql(container, """
                    UPDATE "NotificationInstallations"
                    SET "lastSeenAt"=now()-interval '2 days', "expiresAt"=now()-interval '1 day'
                    WHERE target='fixture-good-device';
                    UPDATE "NotificationInstallations" SET "providerProject"='other-fixture'
                    WHERE target='fixture-unknown-device';
                    UPDATE "NotificationInstallations" SET subject=NULL
                    WHERE target='fixture-malformed-device';
                """)
                subject_lookup = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {subject_lookup_path}"],
                    target=subject_lookup_path,
                )
                assert subject_lookup[0] == 200, subject_lookup
                unready = json.loads(subject_lookup[1])["body"]
                assert unready["subject"] == "auth0|fixture-subject"
                assert unready["settings"]["hasPushToken"] is False
                assert b"fixture-unregistered-device" not in subject_lookup[1]

                leaderboard_metrics_path = "/api/admin/leaderboards/metrics"
                leaderboard_metrics = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {leaderboard_metrics_path}"],
                    target=leaderboard_metrics_path,
                )
                assert leaderboard_metrics[0] == 200, leaderboard_metrics
                assert json.loads(leaderboard_metrics[1])["body"] == {
                    "optedOutProfiles": 1.0,
                    "participants": 1.0,
                    "terminalCheckins": 1.0,
                    "vesselCheckins": 1.0,
                }

                leaderboard_subject = "auth0|fixture-subject"
                leaderboard_subject_url = "auth0%7Cfixture-subject"
                leaderboard_subject_path = (
                    "/api/admin/leaderboards/subjects/"
                    f"{leaderboard_subject_url}?limit=1&offset=0"
                )
                leaderboard_subject_state = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {leaderboard_subject_path}"],
                    target=leaderboard_subject_path,
                )
                assert leaderboard_subject_state[0] == 200, leaderboard_subject_state
                subject_body = json.loads(leaderboard_subject_state[1])["body"]
                assert subject_body["checkinsTotal"] == 2.0
                assert subject_body["checkins"] == [
                    {
                        "entityId": "144",
                        "id": "42",
                        "kind": "vessel",
                        "occurredAt": "2026-11-29T11:00:00.000Z",
                        "sailingId": "fixture-sailing",
                    }
                ], subject_body
                assert subject_body["profile"]["displayName"] == "Fixture rider"
                assert subject_body["terminalPresence"] == [
                    {
                        "exitedAt": None,
                        "lastCreditedAt": "2026-11-29T10:00:00.000Z",
                        "terminalId": "7",
                    }
                ]

                hide_path = (
                    f"/api/admin/leaderboards/subjects/{leaderboard_subject_url}/hide"
                )
                subject_target = f"user:{leaderboard_subject}"
                denied_hide = request(
                    port,
                    ca,
                    "POST",
                    token=nonowner["token"],
                    proof=nonowner["proofs"][f"POST {hide_path}"],
                    target=hide_path,
                    payload={
                        "action": "hide-leaderboard-profile",
                        "target": subject_target,
                        "confirmation": (
                            f"CONFIRM hide-leaderboard-profile {subject_target}"
                        ),
                    },
                )
                assert denied_hide[0] == 403, denied_hide
                assert (
                    sql(
                        container,
                        'SELECT "optedOut" FROM "LeaderboardProfiles" '
                        "WHERE \"subject\"='auth0|fixture-subject';",
                    )
                    == "f"
                )
                hidden = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {hide_path}"],
                    target=hide_path,
                    payload={
                        "action": "hide-leaderboard-profile",
                        "target": subject_target,
                        "confirmation": (
                            f"CONFIRM hide-leaderboard-profile {subject_target}"
                        ),
                    },
                )
                assert hidden[0] == 200, hidden
                assert json.loads(hidden[1])["body"] == {
                    "hidden": True,
                    "subject": leaderboard_subject,
                }

                opt_out_path = (
                    "/api/admin/leaderboards/subjects/"
                    f"{leaderboard_subject_url}/opt-out"
                )
                opted_out = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {opt_out_path}"],
                    target=opt_out_path,
                    payload={
                        "action": "opt-out-user",
                        "target": subject_target,
                        "confirmation": f"CONFIRM opt-out-user {subject_target}",
                    },
                )
                assert opted_out[0] == 200, opted_out

                delete_checkin_path = "/api/admin/leaderboards/checkins/41"
                checkin_target = "checkin:41"
                deleted_checkin = request(
                    port,
                    ca,
                    "DELETE",
                    token=owner["token"],
                    proof=owner["proofs"][f"DELETE {delete_checkin_path}"],
                    target=delete_checkin_path,
                    payload={
                        "action": "delete-checkin",
                        "target": checkin_target,
                        "confirmation": f"CONFIRM delete-checkin {checkin_target}",
                    },
                )
                assert deleted_checkin[0] == 200, deleted_checkin
                assert json.loads(deleted_checkin[1])["body"] == {
                    "deleted": True,
                    "id": "41",
                }

                reset_path = (
                    f"/api/admin/leaderboards/subjects/{leaderboard_subject_url}/reset"
                )
                reset = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {reset_path}"],
                    target=reset_path,
                    payload={
                        "action": "reset-leaderboard-profile",
                        "target": subject_target,
                        "confirmation": (
                            f"CONFIRM reset-leaderboard-profile {subject_target}"
                        ),
                    },
                )
                assert reset[0] == 200, reset
                assert json.loads(reset[1])["body"] == {
                    "deletedCheckins": 1.0,
                    "subject": leaderboard_subject,
                }
                assert (
                    sql(
                        container,
                        'SELECT COUNT(*) FROM "LeaderboardTerminalPresences";',
                    )
                    == "0"
                )

                ads_path = "/api/admin/ads"
                ads = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {ads_path}"],
                    target=ads_path,
                )
                assert ads[0] == 200, ads
                ads_body = json.loads(ads[1])["body"]
                assert ads_body["adsEnabled"] is False
                assert ads_body["placements"][0]["key"] == "home"

                global_path = "/api/admin/ads/global"
                global_target = "ads:global"
                denied_ads = request(
                    port,
                    ca,
                    "PUT",
                    token=nonowner["token"],
                    proof=nonowner["proofs"][f"PUT {global_path}"],
                    target=global_path,
                    payload={
                        "action": "save-ad-settings",
                        "target": global_target,
                        "confirmation": f"CONFIRM save-ad-settings {global_target}",
                        "adsEnabled": True,
                    },
                )
                assert denied_ads[0] == 403, denied_ads
                enable_ads = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {global_path}"],
                    target=global_path,
                    payload={
                        "action": "save-ad-settings",
                        "target": global_target,
                        "confirmation": f"CONFIRM save-ad-settings {global_target}",
                        "adsEnabled": True,
                    },
                )
                assert enable_ads[0] == 200, enable_ads
                assert json.loads(enable_ads[1])["body"]["adsEnabled"] is True

                placement_path = "/api/admin/ads/placements/home"
                placement_target = "ad:home"
                placement = request(
                    port,
                    ca,
                    "PUT",
                    token=owner["token"],
                    proof=owner["proofs"][f"PUT {placement_path}"],
                    target=placement_path,
                    payload={
                        "action": "save-ad-settings",
                        "target": placement_target,
                        "confirmation": f"CONFIRM save-ad-settings {placement_target}",
                        "advertiserName": " Updated advertiser ",
                        "arrivalTerminalId": None,
                        "body": " Updated body ",
                        "departureTerminalId": None,
                        "enabled": True,
                        "headline": " Updated headline ",
                        "key": "home",
                        "slot": "home",
                        "targetUrl": "https://example.org",
                    },
                )
                assert placement[0] == 200, placement
                assert (
                    json.loads(placement[1])["body"]["placements"][0]["targetUrl"]
                    == "https://example.org/"
                )

                schedule_path = "/api/admin/ads/campaigns"
                schedule_target = "ad-campaign:home"
                scheduled = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {schedule_path}"],
                    target=schedule_path,
                    payload={
                        "action": "schedule-ad-campaign",
                        "target": schedule_target,
                        "confirmation": (
                            f"CONFIRM schedule-ad-campaign {schedule_target}"
                        ),
                        "placementKey": "home",
                        "reportName": "Scheduled fixture",
                        "startsAt": "2027-01-01T00:00:00.000Z",
                        "endsAt": "2027-01-02T00:00:00.000Z",
                    },
                )
                assert scheduled[0] == 201, scheduled
                assert json.loads(scheduled[1])["body"]["placementKey"] == "home"

                campaigns_path = "/api/admin/ads/campaigns?placementKey=home"
                campaigns = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {campaigns_path}"],
                    target=campaigns_path,
                )
                assert campaigns[0] == 200, campaigns
                assert len(json.loads(campaigns[1])["body"]) == 2

                campaign_id = "11111111-1111-4111-8111-111111111111"
                report_path = f"/api/admin/ads/reports/campaigns/{campaign_id}"
                report = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {report_path}"],
                    target=report_path,
                )
                assert report[0] == 200, report
                assert json.loads(report[1])["body"]["totals"]["clickCount"] == "2"

                csv_path = f"{report_path}.csv"
                csv = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {csv_path}"],
                    target=csv_path,
                )
                assert csv[0] == 200, csv
                assert '"date","placement"' in json.loads(csv[1])["body"], csv

                inventory_path = (
                    "/api/admin/ads/reports/inventory?startDate=2026-11-01"
                    "&endDate=2026-11-07&placementKey=home"
                )
                inventory = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {inventory_path}"],
                    target=inventory_path,
                )
                assert inventory[0] == 200, inventory
                inventory_body = json.loads(inventory[1])["body"]
                assert inventory_body["totalOpportunityCount"] == "10"
                assert inventory_body["selectedPlacement"]["hourOfDay"][9] == {
                    "hour": 9.0,
                    "opportunityCount": "4",
                }

                shares_path = f"/api/admin/ads/campaigns/{campaign_id}/shares"
                shares = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"][f"GET {shares_path}"],
                    target=shares_path,
                )
                assert shares[0] == 200 and len(json.loads(shares[1])["body"]) == 1
                share_target = f"ad-campaign:{campaign_id}:share"
                created_share = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {shares_path}"],
                    target=shares_path,
                    payload={
                        "action": "create-ad-report-share",
                        "target": share_target,
                        "confirmation": (
                            f"CONFIRM create-ad-report-share {share_target}"
                        ),
                    },
                )
                assert created_share[0] == 201, created_share
                assert json.loads(created_share[1])["body"]["url"].startswith(
                    "https://ferry.fyi/ad-reports/#adr_"
                )

                share_id = "22222222-2222-4222-8222-222222222222"
                revoke_path = f"/api/admin/ads/shares/{share_id}/revoke"
                revoke_target = f"ad-report-share:{share_id}"
                revoked = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {revoke_path}"],
                    target=revoke_path,
                    payload={
                        "action": "revoke-ad-report-share",
                        "target": revoke_target,
                        "confirmation": (
                            f"CONFIRM revoke-ad-report-share {revoke_target}"
                        ),
                    },
                )
                assert revoked[0] == 200, revoked
                assert json.loads(revoked[1])["body"]["revokedAt"] is not None

                end_path = f"/api/admin/ads/campaigns/{campaign_id}/end"
                end_target = f"ad-campaign:{campaign_id}:end"
                ended = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {end_path}"],
                    target=end_path,
                    payload={
                        "action": "end-ad-campaign",
                        "target": end_target,
                        "confirmation": f"CONFIRM end-ad-campaign {end_target}",
                    },
                )
                assert ended[0] == 200, ended
                assert json.loads(ended[1])["body"]["endedEarlyAt"] is not None

                force_sign_out_path = (
                    "/api/admin/users/auth0%7Cfixture-subject/force-sign-out"
                )
                user_target = "user:auth0|fixture-subject"
                denied_force_sign_out = request(
                    port,
                    ca,
                    "POST",
                    token=nonowner["token"],
                    proof=nonowner["proofs"][f"POST {force_sign_out_path}"],
                    target=force_sign_out_path,
                    payload={
                        "action": "force-sign-out",
                        "target": user_target,
                        "confirmation": f"CONFIRM force-sign-out {user_target}",
                    },
                )
                assert denied_force_sign_out[0] == 403, denied_force_sign_out
                assert (
                    sql(container, 'SELECT count(*) FROM "AdminSessionRevocations";')
                    == "0"
                )
                force_sign_out = request(
                    port,
                    ca,
                    "POST",
                    token=owner["token"],
                    proof=owner["proofs"][f"POST {force_sign_out_path}"],
                    target=force_sign_out_path,
                    payload={
                        "action": "force-sign-out",
                        "target": user_target,
                        "confirmation": f"CONFIRM force-sign-out {user_target}",
                    },
                )
                assert force_sign_out[0] == 200, force_sign_out
                force_sign_out_body = json.loads(force_sign_out[1])["body"]
                assert force_sign_out_body["applicationTokens"]["status"] == "complete"
                assert force_sign_out_body["auth0"] == {
                    "deviceCredentials": "complete",
                    "sessions": "complete",
                    "status": "complete",
                }
                assert force_sign_out_body["status"] == "complete"
                assert (
                    sql(container, 'SELECT count(*) FROM "AdminSessionRevocations";')
                    == "1"
                )

                delete_user_path = "/api/admin/users/auth0%7Cfixture-subject"
                denied_delete_user = request(
                    port,
                    ca,
                    "DELETE",
                    token=nonowner["token"],
                    proof=nonowner["proofs"][f"DELETE {delete_user_path}"],
                    target=delete_user_path,
                    payload={
                        "action": "delete-user-data",
                        "target": user_target,
                        "confirmation": f"CONFIRM delete-user-data {user_target}",
                    },
                )
                assert denied_delete_user[0] == 403, denied_delete_user
                assert (
                    sql(
                        container,
                        'SELECT count(*) FROM "UserSettings" WHERE "subject"='
                        "'auth0|fixture-subject';",
                    )
                    == "1"
                )
                deleted_user = request(
                    port,
                    ca,
                    "DELETE",
                    token=owner["token"],
                    proof=owner["proofs"][f"DELETE {delete_user_path}"],
                    target=delete_user_path,
                    payload={
                        "action": "delete-user-data",
                        "target": user_target,
                        "confirmation": f"CONFIRM delete-user-data {user_target}",
                    },
                )
                assert deleted_user[0] == 200, deleted_user
                assert json.loads(deleted_user[1])["body"] == {
                    "auth0Identity": "retained",
                    "status": "complete",
                }
                assert (
                    sql(
                        container,
                        'SELECT count(*) FROM "UserSettings" WHERE "subject"='
                        "'auth0|fixture-subject';",
                    )
                    == "0"
                )
                assert (
                    sql(
                        container,
                        'SELECT count(*) FROM "LeaderboardProfiles" WHERE "subject"='
                        "'auth0|fixture-subject';",
                    )
                    == "0"
                )

                sql(container, 'DROP TABLE "AdminOperationStatuses";')
                storage_failed = request(
                    port,
                    ca,
                    "GET",
                    token=owner["token"],
                    proof=owner["proofs"]["GET"],
                )
                assert storage_failed[0] == 500
                assert json.loads(storage_failed[1])["body"] == {
                    "error": "internal_error"
                }

            # the accepted owner push performs one additional authenticated identity lookup
            assert observed.count("/userinfo") == 12, (
                observed.count("/userinfo"),
                observed,
            )
            assert observed.count("/oauth/token") == 6
            assert (
                observed.count(
                    "/api/v2/device-credentials?user_id=auth0%7Cfixture-subject"
                )
                == 1
            )
            assert observed.count("/api/v2/users/auth0%7Cfixture-subject/sessions") == 1
            assert observed.count("/api/v2/device-credentials/device-fixture") == 1
            assert observed.count("/api/v2/sessions/session-fixture") == 1
            assert observed.count("/token") == 1
            assert observed.count("/v1/projects/ferry-fixture/messages:send") == 4
            assert observed.count(DISCOVERY_PATH) == observed.count(JWKS_PATH)
    print(
        "Admin HTTP: signed owner gate, settings/content/ads/leaderboard/user mutations, "
        "signed Firebase notifications, directory/support reads, physical PostgreSQL, HEAD, DPoP, and storage failure passed"
    )
