"""Exercise the composed application auth guard with independent signed fixtures."""

import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
HOST = "fixture-auth0.invalid"
ISSUER = f"https://{HOST}/"
SUBJECT = "fixture-guard-subject"
DISCOVERY_PATH = "/.well-known/openid-configuration"
JWKS_PATH = "/.well-known/jwks.json"
JWKS_URL = f"https://{HOST}{JWKS_PATH}"
KEY_ID = "fixture-guard-key"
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
    client_id: "fixture-guard-client",
    cnf: { jkt: thumbprint },
    jti: "fixture-guard-token",
  })
    .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
    .setIssuer("https://fixture-auth0.invalid/")
    .setAudience("https://ferry.fyi/api")
    .setSubject("fixture-guard-subject")
    .setIssuedAt(1800000000)
    .setNotBefore(1700000000)
    .setExpirationTime(2000000000)
    .sign(accessKeys.privateKey);
  const tokenHash = jose.base64url.encode(
    crypto.createHash("sha256").update(token, "ascii").digest(),
  );
  const proof = await new jose.SignJWT({
    ath: tokenHash,
    htm: "GET",
    htu: "https://ferry.fyi/api/features/me",
    iat: 1800000000,
    jti: crypto.randomUUID(),
  })
    .setProtectedHeader({
      alg: "ES256",
      jwk: proofJwk,
      typ: "application/dpop+jwt",
    })
    .sign(proofKeys.privateKey);
  process.stdout.write(JSON.stringify({ accessJwk, proof, token }));
})().catch(() => {
  process.stderr.write("synthetic JOSE fixture generation failed\n");
  process.exitCode = 1;
});
"""


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire independent TLS handlers without delaying fixture shutdown."""

    daemon_threads = True


def generate_fixture(node: str) -> dict[str, object]:
    """Generate separate RSA access-token and P-256 proof keys with installed JOSE."""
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
    assert set(fixture) == {"accessJwk", "proof", "token"}
    assert isinstance(fixture["accessJwk"], dict)
    assert set(fixture["accessJwk"]) >= {"alg", "e", "kid", "kty", "n", "use"}
    assert fixture["accessJwk"]["kid"] == KEY_ID
    assert "d" not in fixture["accessJwk"]
    assert isinstance(fixture["proof"], str) and isinstance(fixture["token"], str)
    return fixture


def check(binary: Path) -> None:
    """Require signed proof admission before the inclusive physical watermark."""
    database_fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    revocation_fixture = runpy.run_path(str(HERE / "revocation_smoke.py"))
    node = shutil.which("node")
    # require the installed JOSE owner and the original migration for this composition
    if node is None:
        raise RuntimeError("Node is required for the application auth guard fixture")
    generated = generate_fixture(node)
    observed: list[tuple[str, str | None, str | None, str | None]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Serve only the exact discovery and generated public-key resources."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep signed-fixture request details out of diagnostics."""

        def do_GET(self) -> None:
            """Return canonical metadata or the current generated RSA public key."""
            observed.append(
                (
                    self.path,
                    self.headers.get("Host"),
                    self.headers.get("Accept"),
                    self.headers.get("Accept-Encoding"),
                )
            )
            # discovery binds the Rust client to this exact synthetic issuer
            if self.path == DISCOVERY_PATH:
                self.send_json(200, {"issuer": ISSUER, "jwks_uri": JWKS_URL})
                return
            # expose public key material only; private signing keys remain in Node
            if self.path == JWKS_PATH:
                self.send_json(200, {"keys": [generated["accessJwk"]]})
                return
            self.send_json(404, {"error": "fixture_not_found"})

        def send_json(self, status: int, payload: object) -> None:
            """Send one compact, fully framed JSON response."""
            body = json.dumps(payload, separators=(",", ":")).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # a failed fixture process may retire its TLS connection first
                return

    def migrate(dsn: str) -> None:
        """Apply the original revocation migration to the marked disposable schema."""
        subprocess.run(
            [node, "-e", revocation_fixture["MIGRATION"]],
            cwd=PROJECT,
            env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
            check=True,
            timeout=10,
        )

    with (
        database_fixture["database"](prepare=migrate) as (container, dsn),
        tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-auth-guard-") as temp,
    ):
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
            environment = {
                "LC_ALL": "C",
                "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": (
                    f"127.0.0.1:{server.server_port}"
                ),
                "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(folder / "ca.crt"),
                "FERRY_LOCAL_DATABASE_URL": dsn,
            }
            command = [binary, "--verify-disposable-auth0-guard"]
            try:
                positive_input = {
                    "token": generated["token"],
                    "proof": generated["proof"],
                    "revoked": False,
                }
                accepted = subprocess.run(
                    command,
                    env={
                        **environment,
                        "FERRY_LOCAL_AUTH_GUARD_FIXTURE_JSON": json.dumps(
                            positive_input, separators=(",", ":")
                        ),
                    },
                    capture_output=True,
                    check=True,
                    timeout=8,
                )
                assert not accepted.stdout and not accepted.stderr

                subject_hash = revocation_fixture["digest"](SUBJECT)
                database_fixture["sql"](
                    container,
                    f"""
                    INSERT INTO "AdminSessionRevocations"
                      ("subjectHash", "revokedAfter", "expiresAt", "createdAt", "updatedAt")
                    VALUES ('{subject_hash}', to_timestamp(1800000000),
                            to_timestamp(1800000010), now(), now());
                    """,
                )
                revoked_input = {**positive_input, "revoked": True}
                revoked = subprocess.run(
                    command,
                    env={
                        **environment,
                        "FERRY_LOCAL_AUTH_GUARD_FIXTURE_JSON": json.dumps(
                            revoked_input, separators=(",", ":")
                        ),
                    },
                    capture_output=True,
                    check=True,
                    timeout=8,
                )
                assert not revoked.stdout and not revoked.stderr
                assert (
                    database_fixture["sql"](
                        container,
                        'SELECT "subjectHash" FROM "AdminSessionRevocations";',
                    )
                    == subject_hash
                )
            finally:
                server.shutdown()
                worker.join(timeout=2)
            assert not worker.is_alive()

    discovery = (DISCOVERY_PATH, HOST, "application/json", "identity")
    jwks = (JWKS_PATH, HOST, "application/json", "identity")
    assert observed == [discovery, jwks, discovery, jwks] * 2
    print(
        "Application auth guard: generated RS256 token, independent ES256 proof, "
        "exact TLS discovery, and inclusive PostgreSQL revocation passed"
    )
