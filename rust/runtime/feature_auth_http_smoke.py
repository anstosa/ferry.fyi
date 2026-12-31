"""Exercise authenticated feature HTTP through signed loopback and PostgreSQL fixtures."""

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
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
ISSUER_HOST = "fixture-auth0.invalid"
ISSUER = f"https://{ISSUER_HOST}/"
SUBJECT = "fixture-guard-subject"
DISCOVERY_PATH = "/.well-known/openid-configuration"
JWKS_PATH = "/.well-known/jwks.json"
JWKS_URL = f"https://{ISSUER_HOST}{JWKS_PATH}"
ORACLE = r"""
const crypto = require("node:crypto");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");
(async () => {
  const accessKeys = await jose.generateKeyPair("RS256", { modulusLength: 2048 });
  const proofKeys = await jose.generateKeyPair("ES256");
  const accessJwk = await jose.exportJWK(accessKeys.publicKey);
  const proofJwk = await jose.exportJWK(proofKeys.publicKey);
  accessJwk.alg = "RS256";
  accessJwk.kid = "fixture-guard-key";
  accessJwk.use = "sig";
  const thumbprint = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const token = await new jose.SignJWT({
    client_id: "fixture-guard-client", cnf: { jkt: thumbprint },
    jti: "fixture-guard-token",
  })
    .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
    .setIssuer("https://fixture-auth0.invalid/")
    .setAudience("https://ferry.fyi/api")
    .setSubject("fixture-guard-subject")
    .setIssuedAt(1800000000).setNotBefore(1700000000).setExpirationTime(2000000000)
    .sign(accessKeys.privateKey);
  const tokenHash = jose.base64url.encode(
    crypto.createHash("sha256").update(token, "ascii").digest(),
  );
  const proofs = {};
  for (const method of ["GET", "HEAD"]) {
    proofs[method] = await new jose.SignJWT({
      ath: tokenHash, htm: method, htu: "https://ferry.fyi/api/features/me",
      iat: 1800000000, jti: crypto.randomUUID(),
    })
      .setProtectedHeader({ alg: "ES256", jwk: proofJwk, typ: "application/dpop+jwt" })
      .sign(proofKeys.privateKey);
  }
  process.stdout.write(JSON.stringify({ accessJwk, proofs, token }));
})().catch(() => {
  process.stderr.write("synthetic feature auth generation failed\n");
  process.exitCode = 1;
});
"""


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire independent TLS handlers without delaying fixture shutdown."""

    daemon_threads = True


def generate_fixture(node: str) -> dict[str, object]:
    """Generate one RS256 token and method-specific ES256 proof bytes."""
    result = subprocess.run(
        [node, "-e", ORACLE],
        cwd=PROJECT,
        env={"LC_ALL": "C"},
        capture_output=True,
        text=True,
        check=True,
        timeout=8,
    )
    fixture = json.loads(result.stdout)
    assert set(fixture) == {"accessJwk", "proofs", "token"}
    assert set(fixture["proofs"]) == {"GET", "HEAD"}
    return fixture


@contextlib.contextmanager
def issuer(
    generated: dict[str, object],
    folder: Path,
    delete_statuses: list[int] | None = None,
    ios_migration: bool = False,
    account_email_verification: dict[str, object] | None = None,
):
    """Serve only fixed discovery and the generated public signing key over TLS."""
    observed: list[str] = []
    deletion_results = list(delete_statuses or [204])
    linked = [False]

    class Handler(http.server.BaseHTTPRequestHandler):
        """Respond only to the two issuer resources used by the Rust verifier."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep signed request details out of diagnostics."""

        def do_GET(self) -> None:
            """Return canonical metadata or the generated RSA public key."""
            observed.append(self.path)
            # discovery fixes the issuer and in-origin key URL
            if self.path == DISCOVERY_PATH:
                self.send_json(200, {"issuer": ISSUER, "jwks_uri": JWKS_URL})
                return
            # only public key components cross this server boundary
            if self.path == JWKS_PATH:
                self.send_json(200, {"keys": [generated["accessJwk"]]})
                return
            # return only the signed account's synthetic current verification state
            if account_email_verification is not None and self.path == (
                "/api/v2/users/auth0%7Cfixture-account?"
                "fields=user_id%2Cemail%2Cemail_verified&include_fields=true"
            ):
                assert (
                    self.headers.get("Authorization")
                    == "Bearer fixture-management-token"
                )
                self.send_json(200, account_email_verification)
                return
            if ios_migration and self.path == "/userinfo":
                assert self.headers.get("Authorization") == (
                    "Bearer fixture-ios-secondary-token"
                )
                self.send_json(
                    200,
                    {
                        "email": "rider@example.com",
                        "email_verified": True,
                        "sub": "auth0|fixture-ios-database",
                    },
                )
                return
            if ios_migration and self.path.startswith(
                "/api/v2/users/google-oauth2%7Cfixture-ios?"
            ):
                identities = [
                    {
                        "connection": "google-oauth2",
                        "provider": "google-oauth2",
                        "user_id": "fixture-ios",
                    }
                ]
                if linked[0]:
                    identities.append(
                        {
                            "connection": "Username-Password-Authentication",
                            "provider": "auth0",
                            "user_id": "fixture-ios-database",
                        }
                    )
                self.send_json(
                    200,
                    {
                        "email": "  Rider@Example.COM  ",
                        "email_verified": True,
                        "identities": identities,
                        "user_id": "google-oauth2|fixture-ios",
                    },
                )
                return
            if ios_migration and self.path.startswith(
                "/api/v2/users/auth0%7Cfixture-ios-database?"
            ):
                self.send_json(
                    200,
                    {
                        "email": "rider@example.com",
                        "email_verified": True,
                        "identities": [
                            {
                                "connection": "Username-Password-Authentication",
                                "provider": "auth0",
                                "user_id": "fixture-ios-database",
                            }
                        ],
                        "user_id": "auth0|fixture-ios-database",
                    },
                )
                return
            if ios_migration and self.path.startswith("/api/v2/users-by-email?email="):
                self.send_json(
                    200,
                    [
                        {
                            "email": "rider@example.com",
                            "email_verified": False,
                            "identities": [
                                {
                                    "connection": "Username-Password-Authentication",
                                    "provider": "auth0",
                                    "user_id": "fixture-ios-database",
                                }
                            ],
                            "user_id": "auth0|fixture-ios-database",
                        }
                    ],
                )
                return
            self.send_json(404, {"error": "fixture_not_found"})

        def do_POST(self) -> None:
            """Issue only the fixed synthetic management client credential."""
            observed.append(self.path)
            # keep the account fixture ahead of the migration fixture when both are enabled
            verification_subject = None
            if account_email_verification is not None:
                verification_subject = "auth0|fixture-account"
            elif ios_migration:
                verification_subject = "auth0|fixture-ios-database"
            # check the complete provider command for either fixture
            if verification_subject and self.path == "/api/v2/jobs/verification-email":
                assert (
                    self.headers.get("Authorization")
                    == "Bearer fixture-management-token"
                )
                length = int(self.headers.get("Content-Length", "0"))
                assert json.loads(self.rfile.read(length)) == {
                    "user_id": verification_subject
                }
                self.send_json(201, {})
                return
            if ios_migration and self.path == (
                "/api/v2/users/google-oauth2%7Cfixture-ios/identities"
            ):
                assert self.headers.get("Authorization") == (
                    "Bearer fixture-management-token"
                )
                length = int(self.headers.get("Content-Length", "0"))
                assert json.loads(self.rfile.read(length)) == {
                    "provider": "auth0",
                    "user_id": "fixture-ios-database",
                }
                linked[0] = True
                self.send_json(201, {})
                return
            if self.path != "/oauth/token":
                self.send_json(404, {"error": "fixture_not_found"})
                return
            length = int(self.headers.get("Content-Length", "0"))
            payload = json.loads(self.rfile.read(length))
            assert payload == {
                "audience": "https://fixture-auth0.invalid/api/v2/",
                "client_id": "fixture-management-client",
                "client_secret": "fixture-management-secret",
                "grant_type": "client_credentials",
            }
            self.send_json(
                200,
                {"access_token": "fixture-management-token", "expires_in": 300},
            )

        def do_DELETE(self) -> None:
            """Delete only one encoded synthetic management user."""
            observed.append(self.path)
            if (
                not self.path.startswith("/api/v2/users/")
                or self.path == "/api/v2/users/"
                or self.headers.get("Authorization")
                != "Bearer fixture-management-token"
            ):
                self.send_json(404, {"error": "fixture_not_found"})
                return
            status = deletion_results.pop(0) if deletion_results else 204
            if status == 204:
                self.send_empty(status)
            else:
                self.send_json(status, {"error": "fixture_delete_failed"})

        def send_empty(self, status: int) -> None:
            """Send one bodyless and completely framed response."""
            try:
                self.send_response(status)
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # a failing Rust request may retire its fixture socket first
                return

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
                # a failing Rust request may retire its fixture socket first
                return

    fixture = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
    fixture["certificates"](folder, f"DNS:{ISSUER_HOST}")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(folder / "server.crt", folder / "server.key")
    context.set_alpn_protocols(["http/1.1"])
    with FixtureServer(("127.0.0.1", 0), Handler) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            yield server.server_port, observed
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
    app_folder: Path,
):
    """Launch the fixture-only authenticated listener with explicit TLS and database inputs."""
    environment = {
        "LC_ALL": "C",
        "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(issuer_folder / "ca.crt"),
        "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{issuer_port}",
        "FERRY_LOCAL_DATABASE_URL": dsn,
        "FERRY_LOCAL_ENABLE_FEATURES": "1",
        "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
        "FERRY_LOCAL_HTTPS_CERT": str(app_folder / "server.crt"),
        "FERRY_LOCAL_HTTPS_KEY": str(app_folder / "server.key"),
        "FERRY_LOCAL_PRODUCTION_HTTP": "1",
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
            # no fixture listener may survive a failed assertion
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def request(
    port: int,
    ca: Path,
    method: str,
    target: str,
    *,
    proof: str | None = None,
    token: str | None = None,
) -> tuple[int, bytes, dict[str, str]]:
    """Send one verified TLS request with the exact external Host authority."""
    context = ssl.create_default_context(cafile=str(ca))
    connection = http.client.HTTPSConnection(
        "127.0.0.1", port, context=context, timeout=5
    )
    headers = {"Host": "ferry.fyi"}
    # token and proof always travel together in this bound fixture
    if token is not None:
        headers["Authorization"] = f"DPoP {token}"
    if proof is not None:
        headers["DPoP"] = proof
    try:
        connection.request(method, target, headers=headers)
        response = connection.getresponse()
        return response.status, response.read(), dict(response.getheaders())
    finally:
        connection.close()


def check(binary: Path) -> None:
    """Prove auth, revocation, allowlist, HEAD, and fail-closed route isolation."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for the signed feature-auth fixture")
    feature_fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    revocation_fixture = runpy.run_path(str(HERE / "revocation_smoke.py"))
    generated = generate_fixture(node)

    def migrate(dsn: str) -> None:
        """Apply only the feature and revocation migrations used by this route."""
        feature_fixture["migrate_fixture"](dsn)
        subprocess.run(
            [node, "-e", revocation_fixture["MIGRATION"]],
            cwd=PROJECT,
            env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
            check=True,
            timeout=10,
        )

    with (
        feature_fixture["database"](prepare=migrate) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-feature-auth-http-"
        ) as scratch,
    ):
        root = Path(scratch)
        issuer_folder = root / "issuer"
        app_folder = root / "application"
        issuer_folder.mkdir()
        app_folder.mkdir()
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](app_folder)
        sql = feature_fixture["sql"]
        sql(
            container,
            f"""
            INSERT INTO "FeatureFlagAllowlists" ("name", "subject", "createdAt", "updatedAt")
            VALUES ('leaderboards', '{SUBJECT}', NOW(), NOW()),
                   ('automaticLeaderboardCheckins', '{SUBJECT}', NOW(), NOW());
            """,
        )
        with issuer(generated, issuer_folder) as (issuer_port, observed):
            with application(
                binary, dsn, issuer_port, issuer_folder, app_folder
            ) as port:
                app_ca = app_folder / "ca.crt"
                token = generated["token"]
                proofs = generated["proofs"]

                missing = request(port, app_ca, "GET", "/api/features/me")
                assert missing[0] == 401 and b'"unauthorized"' in missing[1]
                assert 'Bearer realm="api"' in missing[2]["www-authenticate"]
                assert not observed

                status, body, headers = request(
                    port,
                    app_ca,
                    "GET",
                    "/api/features/me",
                    token=token,
                    proof=proofs["GET"],
                )
                assert status == 200, (status, body)
                assert json.loads(body)["body"] == {
                    "automaticLeaderboardCheckinsEnabled": True,
                    "leaderboardsEnabled": True,
                }
                assert headers["cache-control"] == "no-store"
                assert headers["strict-transport-security"] == "max-age=15552000"

                head_status, head_body, head_headers = request(
                    port,
                    app_ca,
                    "HEAD",
                    "/api/features/me",
                    token=token,
                    proof=proofs["HEAD"],
                )
                assert head_status == 200 and not head_body
                assert int(head_headers["content-length"]) == len(body)

                wrong_proof = request(
                    port,
                    app_ca,
                    "GET",
                    "/api/features/me",
                    token=token,
                    proof=proofs["HEAD"],
                )
                assert wrong_proof[0] == 401
                assert "invalid_dpop_proof" in wrong_proof[2]["www-authenticate"]

                # the public sibling remains anonymous under the private auth switch
                assert request(port, app_ca, "GET", "/api/features")[0] == 200
                # no other authenticated owner inherits the feature fixture authority
                unrelated_before = len(observed)
                assert request(port, app_ca, "GET", "/api/user")[0] == 503
                assert len(observed) == unrelated_before

                sql(
                    container,
                    """
                    UPDATE "FeatureFlags" SET "killSwitch" = true
                    WHERE "name" = 'leaderboards';
                    """,
                )
                killed = request(
                    port,
                    app_ca,
                    "GET",
                    "/api/features/me",
                    token=token,
                    proof=proofs["GET"],
                )
                assert json.loads(killed[1])["body"] == {
                    "automaticLeaderboardCheckinsEnabled": False,
                    "leaderboardsEnabled": False,
                }

                subject_hash = revocation_fixture["digest"](SUBJECT)
                sql(
                    container,
                    f"""
                    INSERT INTO "AdminSessionRevocations"
                      ("subjectHash", "revokedAfter", "expiresAt", "createdAt", "updatedAt")
                    VALUES ('{subject_hash}', to_timestamp(1800000000),
                            to_timestamp(1800000010), NOW(), NOW());
                    """,
                )
                revoked = request(
                    port,
                    app_ca,
                    "GET",
                    "/api/features/me",
                    token=token,
                    proof=proofs["GET"],
                )
                assert revoked[0] == 401
                assert json.loads(revoked[1])["body"]["error"] == "unauthorized"
                assert "www-authenticate" not in revoked[2]

                sql(container, 'DROP TABLE "AdminSessionRevocations";')
                unavailable = request(
                    port,
                    app_ca,
                    "GET",
                    "/api/features/me",
                    token=token,
                    proof=proofs["GET"],
                )
                assert unavailable[0] == 500
                assert json.loads(unavailable[1])["body"]["error"] == "internal_error"

            assert observed.count(DISCOVERY_PATH) == observed.count(JWKS_PATH)
            assert observed.count(DISCOVERY_PATH) >= 6
    print(
        "Authenticated feature HTTP: signed issuer, DPoP method binding, private allowlists, "
        "HEAD, inclusive revocation, storage failure, and neighboring-route isolation passed"
    )
