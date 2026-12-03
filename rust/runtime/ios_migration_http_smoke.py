"""Exercise authenticated iOS identity migration through fixed Auth0 TLS."""

import json
import runpy
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
SUBJECT = "google-oauth2|fixture-ios"
PATHS = (
    "/api/ios-migration/status",
    "/api/ios-migration/verification-email",
    "/api/ios-migration/link",
)
ORACLE = r"""
const crypto = require("node:crypto");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");
(async () => {
  const accessKeys = await jose.generateKeyPair("RS256", { modulusLength: 2048 });
  const proofKeys = await jose.generateKeyPair("ES256");
  const accessJwk = await jose.exportJWK(accessKeys.publicKey);
  const proofJwk = await jose.exportJWK(proofKeys.publicKey);
  accessJwk.alg = "RS256";
  accessJwk.kid = "fixture-ios-migration-key";
  accessJwk.use = "sig";
  const thumbprint = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const token = await new jose.SignJWT({
    client_id: "fixture-ios-client", cnf: { jkt: thumbprint },
    jti: "fixture-ios-token",
  })
    .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
    .setIssuer("https://fixture-auth0.invalid/")
    .setAudience("https://ferry.fyi/api")
    .setSubject("google-oauth2|fixture-ios")
    .setIssuedAt(1800000000).setNotBefore(1700000000).setExpirationTime(2000000000)
    .sign(accessKeys.privateKey);
  const tokenHash = jose.base64url.encode(
    crypto.createHash("sha256").update(token, "ascii").digest(),
  );
  const methods = {
    "/api/ios-migration/status": ["GET", "HEAD"],
    "/api/ios-migration/verification-email": ["POST"],
    "/api/ios-migration/link": ["POST"],
  };
  const proofs = {};
  for (const [path, verbs] of Object.entries(methods)) {
    proofs[path] = {};
    for (const method of verbs) {
      proofs[path][method] = await new jose.SignJWT({
        ath: tokenHash, htm: method, htu: `https://ferry.fyi${path}`,
        iat: 1800000000, jti: crypto.randomUUID(),
      })
        .setProtectedHeader({ alg: "ES256", jwk: proofJwk, typ: "application/dpop+jwt" })
        .sign(proofKeys.privateKey);
    }
  }
  process.stdout.write(JSON.stringify({ accessJwk, proofs, token }));
})().catch(() => {
  process.stderr.write("synthetic iOS migration auth generation failed\n");
  process.exitCode = 1;
});
"""


def generate_fixture(node: str) -> dict[str, object]:
    """Generate one Google-primary token and exact route-and-method proofs."""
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
    assert set(fixture["proofs"]) == set(PATHS)
    return fixture


def check(binary: Path) -> None:
    """Prove eligibility, verification, linking, idempotency, HEAD, and auth isolation."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for the signed iOS migration fixture")
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    account = runpy.run_path(str(HERE / "account_http_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    generated = generate_fixture(node)
    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (_container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ios-migration-http-"
        ) as scratch,
    ):
        root = Path(scratch)
        issuer_folder = root / "issuer"
        application_folder = root / "application"
        issuer_folder.mkdir()
        application_folder.mkdir()
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            application_folder
        )
        with (
            auth["issuer"](generated, issuer_folder, ios_migration=True) as (
                issuer_port,
                observed,
            ),
            account["application"](
                binary, dsn, issuer_port, issuer_folder, application_folder
            ) as port,
        ):
            ca = application_folder / "ca.crt"
            token = generated["token"]
            proofs = generated["proofs"]

            missing = account["request"](port, ca, "GET", "/api/ios-migration/status")
            assert missing[0] == 401 and not observed

            status = account["request"](
                port,
                ca,
                "GET",
                "/api/ios-migration/status",
                token=token,
                proof=proofs["/api/ios-migration/status"]["GET"],
            )
            assert status[0] == 200, status[:2]
            assert json.loads(status[1])["body"] == {
                "email": "rider@example.com",
                "state": "eligible",
            }
            assert status[2]["cache-control"] == "no-store"

            head = account["request"](
                port,
                ca,
                "HEAD",
                "/api/ios-migration/status",
                token=token,
                proof=proofs["/api/ios-migration/status"]["HEAD"],
            )
            assert head[0] == 200 and not head[1]
            assert int(head[2]["content-length"]) == len(status[1])

            verification = account["request"](
                port,
                ca,
                "POST",
                "/api/ios-migration/verification-email",
                token=token,
                proof=proofs["/api/ios-migration/verification-email"]["POST"],
            )
            assert verification[0] == 200, verification[:2]
            assert json.loads(verification[1])["body"] == {"status": "sent"}
            assert "ratelimit" in verification[2]
            assert observed.count("/api/v2/jobs/verification-email") == 1

            userinfo_before = observed.count("/userinfo")
            invalid = account["request"](
                port,
                ca,
                "POST",
                "/api/ios-migration/link",
                payload={
                    "secondaryAccessToken": "fixture-ios-secondary-token",
                    "extra": True,
                },
                token=token,
                proof=proofs["/api/ios-migration/link"]["POST"],
            )
            assert invalid[0] == 400 and b'"invalid_request"' in invalid[1]
            assert observed.count("/userinfo") == userinfo_before

            linked = account["request"](
                port,
                ca,
                "POST",
                "/api/ios-migration/link",
                payload={"secondaryAccessToken": "fixture-ios-secondary-token"},
                token=token,
                proof=proofs["/api/ios-migration/link"]["POST"],
            )
            assert linked[0] == 200, linked[:2]
            assert json.loads(linked[1])["body"] == {"status": "linked"}
            assert observed.count("/userinfo") == userinfo_before + 1
            assert (
                observed.count("/api/v2/users/google-oauth2%7Cfixture-ios/identities")
                == 1
            )

            complete = account["request"](
                port,
                ca,
                "GET",
                "/api/ios-migration/status",
                token=token,
                proof=proofs["/api/ios-migration/status"]["GET"],
            )
            assert complete[0] == 200, complete[:2]
            assert json.loads(complete[1])["body"] == {
                "email": "rider@example.com",
                "state": "complete",
            }

            already = account["request"](
                port,
                ca,
                "POST",
                "/api/ios-migration/link",
                payload={"secondaryAccessToken": "fixture-ios-secondary-token"},
                token=token,
                proof=proofs["/api/ios-migration/link"]["POST"],
            )
            assert already[0] == 200, already[:2]
            assert json.loads(already[1])["body"] == {"status": "already-linked"}
            assert observed.count("/userinfo") == userinfo_before + 1
            assert (
                observed.count("/api/v2/users/google-oauth2%7Cfixture-ios/identities")
                == 1
            )
    print(
        "Authenticated iOS migration HTTP: eligible status, HEAD, verification email, "
        "strict link shape, token/profile match, link, idempotency, and isolation passed"
    )


if __name__ == "__main__":
    raise SystemExit("supply a linked binary through check(binary)")
