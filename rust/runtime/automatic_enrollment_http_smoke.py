"""Exercise authenticated automatic-enrollment routes through PostgreSQL."""

import base64
import hashlib
import hmac
import json
import runpy
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
SUBJECT = "auth0|fixture-enrollment-account"
ACTIVE_ID = "123e4567-e89b-42d3-a456-426614174000"
DISABLE_ID = "223e4567-e89b-42d3-a456-426614174000"
EXPIRED_ID = "323e4567-e89b-42d3-a456-426614174000"
LIST_PATH = "/api/leaderboards/automatic/enrollments"
DISABLE_PATH = "/api/leaderboards/automatic/disable"
REVOKE_PATH = f"{LIST_PATH}/{ACTIVE_ID}"
HEALTH_PATH = f"{REVOKE_PATH}/health"
ROTATE_PATH = f"{REVOKE_PATH}/rotate"
ACKNOWLEDGE_PATH = f"{REVOKE_PATH}/rotation/acknowledge"
ACTIVE_NONCE = base64.urlsafe_b64encode(b"h" * 32).decode().rstrip("=")
CREATE_NONCE = base64.urlsafe_b64encode(b"c" * 32).decode().rstrip("=")
ACTIVE_NONCE_HASH = hashlib.sha256(ACTIVE_NONCE.encode()).hexdigest()
TOKEN_KEY = b"isolated-native-key-only-2026-fixture"
PATHS = {
    LIST_PATH: ["GET", "HEAD", "POST"],
    DISABLE_PATH: ["POST"],
    REVOKE_PATH: ["DELETE"],
    HEALTH_PATH: ["PUT"],
    ROTATE_PATH: ["POST"],
    ACKNOWLEDGE_PATH: ["POST"],
}
ORACLE = r"""
const crypto = require("node:crypto");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");
(async () => {
  const paths = JSON.parse(process.argv[1]);
  const accessKeys = await jose.generateKeyPair("RS256", { modulusLength: 2048 });
  const proofKeys = await jose.generateKeyPair("ES256");
  const accessJwk = await jose.exportJWK(accessKeys.publicKey);
  const proofJwk = await jose.exportJWK(proofKeys.publicKey);
  accessJwk.alg = "RS256";
  accessJwk.kid = "fixture-enrollment-account-key";
  accessJwk.use = "sig";
  const thumbprint = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const token = await new jose.SignJWT({
    client_id: "fixture-enrollment-account-client", cnf: { jkt: thumbprint },
    jti: "fixture-enrollment-account-token",
  })
    .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
    .setIssuer("https://fixture-auth0.invalid/")
    .setAudience("https://ferry.fyi/api")
    .setSubject("auth0|fixture-enrollment-account")
    .setIssuedAt(1800000000).setNotBefore(1700000000).setExpirationTime(2000000000)
    .sign(accessKeys.privateKey);
  const tokenHash = jose.base64url.encode(
    crypto.createHash("sha256").update(token, "ascii").digest(),
  );
  const proofs = {};
  for (const [path, methods] of Object.entries(paths)) {
    proofs[path] = {};
    for (const method of methods) {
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
  process.stderr.write("synthetic enrollment-account auth generation failed\n");
  process.exitCode = 1;
});
"""


def generate_fixture(node: str) -> dict[str, object]:
    """Generate one signed subject and exact enrollment-route proofs."""
    result = subprocess.run(
        [node, "-e", ORACLE, json.dumps(PATHS, separators=(",", ":"))],
        cwd=PROJECT,
        env={"LC_ALL": "C"},
        capture_output=True,
        text=True,
        check=True,
        timeout=8,
    )
    return json.loads(result.stdout)


def body(response: tuple[int, bytes, dict[str, str]]) -> object:
    """Return only the installed ordinary API body."""
    return json.loads(response[1])["body"]


def check(binary: Path) -> None:
    """Prove account and credential lifecycle routes with physical custody."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for the signed enrollment fixture")
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    account = runpy.run_path(str(HERE / "account_http_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    native = runpy.run_path(str(HERE / "native_http_smoke.py"))
    generated = generate_fixture(node)
    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-enrollment-account-"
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
        sql = feature["sql"]
        sql(
            container,
            f"""
            UPDATE "FeatureFlags"
               SET "enabled"=TRUE, "killSwitch"=FALSE, "updatedAt"=NOW()
             WHERE "name" IN ('leaderboards','automaticLeaderboardCheckins');
            INSERT INTO "LeaderboardProfiles" (
              "subject","automaticCheckinsEnabled","displayName","notificationsEnabled",
              "optedOut","supporterBadgePreferenceSet","supporterBadgeVisible","useFullName",
              "verboseNotificationsEnabled","createdAt","updatedAt"
            ) VALUES ('{SUBJECT}',TRUE,'',TRUE,FALSE,FALSE,TRUE,FALSE,FALSE,NOW(),NOW());
            INSERT INTO "LeaderboardAutomaticEnrollments" (
              "enrollmentId","subject","platform","capabilityVersion",
              "installationNonceHash","currentTokenDigest","predecessorTokenDigest","scopes",
              "detectorEnabled","health","healthUpdatedAt","tokenIssuedAt","tokenExpiresAt",
              "tokenRotatedAt","predecessorValidUntil","predecessorAcknowledgedAt","revokedAt",
              "createdAt","updatedAt"
            ) VALUES
              ('{ACTIVE_ID}','{SUBJECT}','ios',1,'{ACTIVE_NONCE_HASH}',repeat('a',64),NULL,
               ARRAY['automatic-checkins:config:read','automatic-checkins:status:read','automatic-checkins:candidates:write','automatic-checkins:enrollment:revoke'],
               TRUE,'healthy',NOW(),NOW()-INTERVAL '24 day',NOW()+INTERVAL '6 day',NULL,NULL,NULL,NULL,NOW(),NOW()),
              ('{DISABLE_ID}','{SUBJECT}','ios',1,repeat('2',64),repeat('b',64),NULL,
               ARRAY['automatic-checkins:config:read','automatic-checkins:status:read','automatic-checkins:candidates:write','automatic-checkins:enrollment:revoke'],
               TRUE,'healthy',NOW(),NOW()-INTERVAL '1 hour',NOW()+INTERVAL '30 day',NULL,NULL,NULL,NULL,NOW(),NOW()),
              ('{EXPIRED_ID}','{SUBJECT}','android',1,repeat('3',64),repeat('c',64),NULL,
               ARRAY['automatic-checkins:config:read','automatic-checkins:status:read','automatic-checkins:candidates:write','automatic-checkins:enrollment:revoke'],
               TRUE,'pending',NOW()-INTERVAL '2 day',NOW()-INTERVAL '2 day',NOW()-INTERVAL '1 day',NULL,NULL,NULL,NULL,NOW(),NOW());
            INSERT INTO "LeaderboardAutomaticTerminalConfigs" (
              "configGeneration","schemaVersion","regionJson","contentHash",
              "generatedAt","activatedAt","retainUntil"
            ) VALUES (
              7,1,'{native["REGION_JSON"]}','{native["REGION_HASH"]}',
              NOW()-INTERVAL '2 day',NOW()-INTERVAL '1 day',NOW()+INTERVAL '7 day'
            );
            """,
        )
        with (
            auth["issuer"](generated, issuer_folder) as (issuer_port, observed),
            account["application"](
                binary,
                dsn,
                issuer_port,
                issuer_folder,
                application_folder,
                {"FERRY_LOCAL_ENABLE_NATIVE_FIXTURE": "1"},
            ) as port,
        ):
            ca = application_folder / "ca.crt"
            token = generated["token"]
            proofs = generated["proofs"]

            missing = account["request"](port, ca, "GET", LIST_PATH)
            assert missing[0] == 401 and not observed

            listed = account["request"](
                port,
                ca,
                "GET",
                LIST_PATH,
                token=token,
                proof=proofs[LIST_PATH]["GET"],
            )
            assert listed[0] == 200, listed[:2]
            listed_body = body(listed)
            assert listed_body["schemaVersion"] == 1
            assert listed_body["serverPolicyGeneration"] == 1
            devices = {
                item["enrollmentId"]: item for item in listed_body["enrollments"]
            }
            assert devices[ACTIVE_ID]["active"] is True
            assert devices[EXPIRED_ID]["active"] is False
            assert devices[EXPIRED_ID]["health"] == "disabled"

            head = account["request"](
                port,
                ca,
                "HEAD",
                LIST_PATH,
                token=token,
                proof=proofs[LIST_PATH]["HEAD"],
            )
            assert head[0] == 200 and not head[1]
            assert int(head[2]["content-length"]) == len(listed[1])

            health = account["request"](
                port,
                ca,
                "PUT",
                HEALTH_PATH,
                payload={
                    "schemaVersion": 1,
                    "installationNonce": ACTIVE_NONCE,
                    "detectorEnabled": False,
                    "health": "degraded",
                },
                token=token,
                proof=proofs[HEALTH_PATH]["PUT"],
            )
            assert health[0] == 200, health[:2]
            health_body = body(health)
            assert health_body["enrollment"]["enrollmentId"] == ACTIVE_ID
            assert health_body["enrollment"]["health"] == "degraded"
            assert health_body["serverPolicyGeneration"] == 2

            rotated = account["request"](
                port,
                ca,
                "POST",
                ROTATE_PATH,
                payload={
                    "schemaVersion": 1,
                    "installationNonce": ACTIVE_NONCE,
                },
                token=token,
                proof=proofs[ROTATE_PATH]["POST"],
            )
            assert rotated[0] == 200, rotated[:2]
            rotated_body = body(rotated)
            assert rotated_body["enrollmentId"] == ACTIVE_ID
            assert rotated_body["serverPolicyGeneration"] == 2
            rotated_token = rotated_body["bearerToken"]
            assert len(rotated_token) == 43
            rotated_digest = hmac.new(
                TOKEN_KEY, rotated_token.encode(), hashlib.sha256
            ).hexdigest()
            rotation_state = sql(
                container,
                f"""SELECT "currentTokenDigest" || '|' || "predecessorTokenDigest"
                FROM "LeaderboardAutomaticEnrollments"
                WHERE "enrollmentId"='{ACTIVE_ID}';""",
            )
            assert rotation_state == f"{rotated_digest}|{'a' * 64}", rotation_state

            acknowledged = account["request"](
                port,
                ca,
                "POST",
                ACKNOWLEDGE_PATH,
                payload={
                    "schemaVersion": 1,
                    "installationNonce": ACTIVE_NONCE,
                },
                token=token,
                proof=proofs[ACKNOWLEDGE_PATH]["POST"],
            )
            assert acknowledged[0] == 200, acknowledged[:2]
            assert body(acknowledged)["serverPolicyGeneration"] == 2
            assert (
                sql(
                    container,
                    f"""SELECT ("predecessorAcknowledgedAt" IS NOT NULL)::text || '|' ||
                    ("predecessorValidUntil" <= NOW())::text
                    FROM "LeaderboardAutomaticEnrollments"
                    WHERE "enrollmentId"='{ACTIVE_ID}';""",
                )
                == "true|true"
            )

            created = account["request"](
                port,
                ca,
                "POST",
                LIST_PATH,
                payload={
                    "schemaVersion": 1,
                    "capabilityVersion": 1,
                    "platform": "ios",
                    "installationNonce": CREATE_NONCE,
                },
                token=token,
                proof=proofs[LIST_PATH]["POST"],
            )
            assert created[0] == 201, created[:2]
            created_body = body(created)
            assert created_body["serverPolicyGeneration"] == 3
            assert created_body["urls"]["status"] == (
                "https://ferry.fyi/api/leaderboards/native/status"
            )
            created_token = created_body["bearerToken"]
            created_digest = hmac.new(
                TOKEN_KEY, created_token.encode(), hashlib.sha256
            ).hexdigest()
            created_state = sql(
                container,
                f"""SELECT "currentTokenDigest" || '|' || "installationNonceHash"
                FROM "LeaderboardAutomaticEnrollments"
                WHERE "enrollmentId"='{created_body["enrollmentId"]}';""",
            )
            assert created_state == (
                f"{created_digest}|{hashlib.sha256(CREATE_NONCE.encode()).hexdigest()}"
            ), created_state
            assert created_token not in created_state

            revoked = account["request"](
                port,
                ca,
                "DELETE",
                REVOKE_PATH,
                token=token,
                proof=proofs[REVOKE_PATH]["DELETE"],
            )
            assert revoked[0] == 204 and not revoked[1]

            mismatch = account["request"](
                port,
                ca,
                "POST",
                DISABLE_PATH,
                payload={"expectedSubject": "auth0|other"},
                token=token,
                proof=proofs[DISABLE_PATH]["POST"],
            )
            assert mismatch[0] == 409
            assert body(mismatch) == {"error": "automatic_cleanup_subject_changed"}

            disabled = account["request"](
                port,
                ca,
                "POST",
                DISABLE_PATH,
                payload={"expectedSubject": SUBJECT},
                token=token,
                proof=proofs[DISABLE_PATH]["POST"],
            )
            assert disabled[0] == 200, disabled[:2]
            assert body(disabled) == {
                "disabled": True,
                "schemaVersion": 1,
                "serverPolicyGeneration": 5,
            }
            state = sql(
                container,
                f"""SELECT "automaticCheckinsEnabled"::text || '|' ||
                count(*) FILTER (WHERE "revokedAt" IS NULL)::text
                FROM "LeaderboardProfiles" CROSS JOIN "LeaderboardAutomaticEnrollments"
                WHERE "LeaderboardProfiles"."subject"='{SUBJECT}'
                  AND "LeaderboardAutomaticEnrollments"."subject"='{SUBJECT}'
                GROUP BY "automaticCheckinsEnabled";""",
            )
            assert state == "false|0", state
    print(
        "Automatic enrollment HTTP: signed list/HEAD, health, rotation/acknowledgement, "
        "credential creation, digest custody, revoke, disable, generation, and isolation passed"
    )


if __name__ == "__main__":
    raise SystemExit("supply a linked binary through check(binary)")
