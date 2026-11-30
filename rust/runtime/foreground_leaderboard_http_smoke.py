"""Exercise authenticated foreground leaderboards through physical PostgreSQL."""

import json
import runpy
import shutil
import subprocess
import tempfile
from datetime import UTC, datetime, timedelta
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
SUBJECT = "auth0|fixture-foreground"
TERMINAL_ID = "7"
VESSEL_ID = "999"
PATHS = {
    "/api/leaderboards/account": ["DELETE"],
    "/api/leaderboards/preferences": ["GET", "HEAD", "PUT"],
    f"/api/leaderboards/checkins/terminals/{TERMINAL_ID}/status": ["GET"],
    f"/api/leaderboards/checkins/vessels/{VESSEL_ID}/status": ["GET"],
    "/api/leaderboards/checkins/vessels": ["POST"],
    "/api/leaderboards/checkins/terminals": ["POST"],
    "/api/leaderboards/presence/terminals": ["POST"],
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
  accessJwk.kid = "fixture-foreground-key";
  accessJwk.use = "sig";
  const thumbprint = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const token = await new jose.SignJWT({
    client_id: "fixture-foreground-client", cnf: { jkt: thumbprint },
    jti: "fixture-foreground-token",
  })
    .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
    .setIssuer("https://fixture-auth0.invalid/")
    .setAudience("https://ferry.fyi/api")
    .setSubject("auth0|fixture-foreground")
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
  process.stderr.write("synthetic foreground auth generation failed\n");
  process.exitCode = 1;
});
"""


def generate_fixture(node: str) -> dict[str, object]:
    """Generate one signed subject and exact method-and-target DPoP proofs."""
    result = subprocess.run(
        [node, "-e", ORACLE, json.dumps(PATHS, separators=(",", ":"))],
        cwd=PROJECT,
        env={"LC_ALL": "C"},
        capture_output=True,
        text=True,
        check=True,
        timeout=8,
    )
    fixture = json.loads(result.stdout)
    assert set(fixture) == {"accessJwk", "proofs", "token"}
    return fixture


def iso(value: datetime) -> str:
    """Emit the UTC millisecond form sent by browser foreground observations."""
    return value.isoformat(timespec="milliseconds").replace("+00:00", "Z")


def body(response: tuple[int, bytes, dict[str, str]]) -> object:
    """Return only the installed API envelope body."""
    return json.loads(response[1])["body"]


def check(binary: Path) -> None:
    """Prove profile, terminal, vessel, chronology, and anonymization behavior."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for the signed foreground fixture")
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    account = runpy.run_path(str(HERE / "account_http_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    generated = generate_fixture(node)
    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-foreground-leaderboard-"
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
            """
            UPDATE "FeatureFlags"
               SET "enabled"=TRUE, "killSwitch"=FALSE, "updatedAt"=NOW()
             WHERE "name"='leaderboards';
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
                {"FERRY_LOCAL_ENABLE_FOREGROUND_LEADERBOARD_FIXTURE": "1"},
            ) as port,
        ):
            ca = application_folder / "ca.crt"
            token = generated["token"]
            proofs = generated["proofs"]

            missing = account["request"](
                port, ca, "GET", "/api/leaderboards/preferences"
            )
            assert missing[0] == 401 and not observed
            assert sql(container, 'SELECT count(*) FROM "LeaderboardProfiles";') == "0"

            preferences = account["request"](
                port,
                ca,
                "GET",
                "/api/leaderboards/preferences",
                token=token,
                proof=proofs["/api/leaderboards/preferences"]["GET"],
            )
            assert preferences[0] == 200, preferences[:2]
            assert body(preferences) == {
                "automaticCheckinsEnabled": False,
                "displayName": "",
                "notificationsEnabled": True,
                "optedOut": False,
                "supporterBadgeVisible": True,
                "useFullName": False,
                "verboseNotificationsEnabled": False,
            }
            assert preferences[2]["cache-control"] == "no-store"

            head = account["request"](
                port,
                ca,
                "HEAD",
                "/api/leaderboards/preferences",
                token=token,
                proof=proofs["/api/leaderboards/preferences"]["HEAD"],
            )
            assert head[0] == 200 and not head[1]
            assert int(head[2]["content-length"]) == len(preferences[1])

            invalid = account["request"](
                port,
                ca,
                "PUT",
                "/api/leaderboards/preferences",
                payload={"displayName": "Ada", "initials": "AL"},
                token=token,
                proof=proofs["/api/leaderboards/preferences"]["PUT"],
            )
            assert invalid[0] == 400
            assert body(invalid) == {"error": "Invalid leaderboard preferences"}

            updated = account["request"](
                port,
                ca,
                "PUT",
                "/api/leaderboards/preferences",
                payload={
                    "displayName": "  Ada   Lovelace ",
                    "notificationsEnabled": True,
                    "supporterBadgeVisible": False,
                    "verboseNotificationsEnabled": True,
                },
                token=token,
                proof=proofs["/api/leaderboards/preferences"]["PUT"],
            )
            assert updated[0] == 200, updated[:2]
            assert body(updated)["displayName"] == "Ada Lovelace"
            assert body(updated)["supporterBadgeVisible"] is False

            terminal_status_path = (
                f"/api/leaderboards/checkins/terminals/{TERMINAL_ID}/status"
            )
            empty = account["request"](
                port,
                ca,
                "GET",
                terminal_status_path,
                token=token,
                proof=proofs[terminal_status_path]["GET"],
            )
            assert empty[0] == 200 and body(empty) == {"checkedIn": False}

            observed_at = datetime.now(UTC)
            entry_payload = {
                "accuracyMeters": 5,
                "latitude": 47.602501,
                "longitude": -122.340472,
                "observedAt": iso(observed_at),
                "terminalId": TERMINAL_ID,
            }
            entry = account["request"](
                port,
                ca,
                "POST",
                "/api/leaderboards/checkins/terminals",
                payload=entry_payload,
                token=token,
                proof=proofs["/api/leaderboards/checkins/terminals"]["POST"],
            )
            assert entry[0] == 201, entry[:2]
            assert body(entry)["credited"] is True
            assert body(entry)["notification"] == {
                "action": "replace",
                "kind": "checkin",
                "terminalId": TERMINAL_ID,
            }

            active = account["request"](
                port,
                ca,
                "GET",
                terminal_status_path,
                token=token,
                proof=proofs[terminal_status_path]["GET"],
            )
            assert body(active) == {"checkedIn": True}

            replay = account["request"](
                port,
                ca,
                "POST",
                "/api/leaderboards/checkins/terminals",
                payload=entry_payload,
                token=token,
                proof=proofs["/api/leaderboards/checkins/terminals"]["POST"],
            )
            assert replay[0] == 422 and body(replay)["reason"] == "STALE_LOCATION"

            exit_payload = {
                **entry_payload,
                "latitude": 47.612501,
                "observedAt": iso(observed_at + timedelta(seconds=1)),
            }
            exited = account["request"](
                port,
                ca,
                "POST",
                "/api/leaderboards/presence/terminals",
                payload=exit_payload,
                token=token,
                proof=proofs["/api/leaderboards/presence/terminals"]["POST"],
            )
            assert exited[0] == 200 and body(exited) == {"recorded": True}

            cooldown_payload = {
                **entry_payload,
                "observedAt": iso(observed_at + timedelta(seconds=2)),
            }
            cooldown = account["request"](
                port,
                ca,
                "POST",
                "/api/leaderboards/checkins/terminals",
                payload=cooldown_payload,
                token=token,
                proof=proofs["/api/leaderboards/checkins/terminals"]["POST"],
            )
            assert cooldown[0] == 200 and body(cooldown)["reason"] == "COOLDOWN"
            assert body(cooldown)["cooldownEndsAt"].endswith("Z")

            now_ms = int(datetime.now(UTC).timestamp() * 1000)
            departed = now_ms // 1000 - 60
            sailing_id = f"{VESSEL_ID}:{departed}:7:3"
            sql(
                container,
                f"""
                INSERT INTO "LeaderboardVesselVerificationSnapshots" (
                  "vesselId","sailingId","minuteBucketStartMs","sourceObservedAtMs",
                  "receivedAtMs","retainUntilMs","latitude","longitude","isAtDock",
                  "inService","inMaintenance","departingTerminalId","arrivingTerminalId",
                  "departedAtSeconds","speedKnots","headingDegrees"
                ) VALUES (
                  '{VESSEL_ID}','{sailing_id}',{now_ms // 60000 * 60000},{now_ms},
                  {now_ms},{now_ms + 86400000},47.6200,-122.4300,FALSE,TRUE,FALSE,
                  7,3,{departed},12,270
                );
                """,
            )
            vessel_payload = {
                "accuracyMeters": 5,
                "latitude": 47.6200,
                "longitude": -122.4300,
                "observedAt": iso(datetime.now(UTC)),
                "sailingId": sailing_id,
                "vesselId": VESSEL_ID,
            }
            vessel = account["request"](
                port,
                ca,
                "POST",
                "/api/leaderboards/checkins/vessels",
                payload=vessel_payload,
                token=token,
                proof=proofs["/api/leaderboards/checkins/vessels"]["POST"],
            )
            assert vessel[0] == 201, vessel[:2]
            assert body(vessel) == {"credited": True, "sailingId": sailing_id}

            vessel_status_path = (
                f"/api/leaderboards/checkins/vessels/{VESSEL_ID}/status"
            )
            vessel_status = account["request"](
                port,
                ca,
                "GET",
                vessel_status_path,
                token=token,
                proof=proofs[vessel_status_path]["GET"],
            )
            assert vessel_status[0] == 200
            assert body(vessel_status) == {"checkedIn": True}

            duplicate = account["request"](
                port,
                ca,
                "POST",
                "/api/leaderboards/checkins/vessels",
                payload=vessel_payload,
                token=token,
                proof=proofs["/api/leaderboards/checkins/vessels"]["POST"],
            )
            assert duplicate[0] == 200
            assert body(duplicate) == {
                "credited": False,
                "reason": "SAILING_ALREADY_CREDITED",
                "sailingId": sailing_id,
            }

            deleted = account["request"](
                port,
                ca,
                "DELETE",
                "/api/leaderboards/account",
                token=token,
                proof=proofs["/api/leaderboards/account"]["DELETE"],
            )
            assert deleted[0] == 204 and not deleted[1]
            assert (
                sql(
                    container,
                    f"""SELECT count(*) FROM "LeaderboardProfiles" WHERE "subject"='{SUBJECT}';""",
                )
                == "0"
            )
            assert (
                sql(
                    container,
                    f"""SELECT count(*) FROM "LeaderboardTerminalPresences" WHERE "subject"='{SUBJECT}';""",
                )
                == "0"
            )
            retained = sql(
                container,
                """SELECT count(*)::text || '|' || bool_and("subject" LIKE 'deleted:%')::text FROM "LeaderboardCheckins";""",
            )
            assert retained == "2|true", retained
    print(
        "Foreground leaderboard HTTP: signed profile/HEAD, strict update, terminal chronology, "
        "vessel stability/offshore credit, status, duplicate, and anonymization passed"
    )


if __name__ == "__main__":
    raise SystemExit("supply a linked binary through check(binary)")
