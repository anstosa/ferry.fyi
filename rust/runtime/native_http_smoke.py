"""Exercise scoped native config, receipts, status and revoke against real PostgreSQL."""

import base64
import hashlib
import hmac
import http.client
import json
import runpy
import ssl
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
SECRET = b"isolated-native-key-only-2026-fixture"
TOKEN = base64.urlsafe_b64encode(b"n" * 32).decode().rstrip("=")
DIGEST = hmac.new(SECRET, TOKEN.encode(), hashlib.sha256).hexdigest()
STATUS = "/api/leaderboards/native/status"
REVOKE = "/api/leaderboards/native/enrollment"
CONFIG = "/api/leaderboards/native/config"
CANDIDATES = "/api/leaderboards/native/candidates"
SUBJECT = "native|fixture"
ENROLLMENT = "8e8108e4-b3d1-42b9-89c9-5325c7af8585"
RETIRED_ENROLLMENT = "49a4282d-1762-44e3-8c72-f1dfe6ef9c95"
TERMINALS = sorted(
    [
        "1",
        "3",
        "4",
        "5",
        "7",
        "8",
        "9",
        "10",
        "11",
        "12",
        "13",
        "14",
        "15",
        "16",
        "17",
        "18",
        "20",
        "21",
        "22",
    ]
)
REGION_JSON = json.dumps(
    [
        {
            "latitudeE7": 470000000,
            "longitudeE7": -1220000000,
            "radiusMillimeters": 180000,
            "terminalId": terminal,
        }
        for terminal in TERMINALS
    ],
    separators=(",", ":"),
)
REGION_HASH = hashlib.sha256(REGION_JSON.encode()).hexdigest()


def request(
    port: int,
    cert: Path,
    method: str,
    path: str,
    token: str | None,
    origin: str | None = None,
    payload: bytes | None = None,
) -> tuple[int, bytes, dict[str, str]]:
    """Send only one raw native request without following redirects."""
    client = http.client.HTTPSConnection(
        "127.0.0.1", port, context=ssl.create_default_context(cafile=cert), timeout=8
    )
    try:
        headers = {"Host": "ferry.fyi"}
        # keep test credentials out of paths and diagnostics
        if token is not None:
            headers["Authorization"] = f"Bearer {token}"
        if origin is not None:
            headers["Origin"] = origin
        # body presence independently selects the native candidate representation
        if payload is not None:
            headers["Content-Type"] = "application/json"
        client.request(method, path, body=payload, headers=headers)
        result = client.getresponse()
        return (
            result.status,
            result.read(),
            {key.lower(): value for key, value in result.getheaders()},
        )
    finally:
        client.close()


def check(binary: Path) -> None:
    """Verify native contracts through the real stores and fixture-only TLS listener."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    tls = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
    with (
        fixture["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-native-http-"
        ) as scratch,
    ):
        folder = Path(scratch)
        sql = fixture["sql"]
        sql(
            container,
            f"""
            INSERT INTO "FeatureFlags" ("name","enabled","killSwitch","serverPolicyGeneration","createdAt","updatedAt")
            VALUES ('leaderboards',TRUE,FALSE,0,NOW(),NOW()),
                   ('automaticLeaderboardCheckins',TRUE,FALSE,27,NOW(),NOW())
            ON CONFLICT ("name") DO UPDATE SET "enabled"=EXCLUDED."enabled",
              "killSwitch"=EXCLUDED."killSwitch", "serverPolicyGeneration"=EXCLUDED."serverPolicyGeneration";
            INSERT INTO "LeaderboardProfiles" ("subject","automaticCheckinsEnabled","createdAt","updatedAt")
            VALUES ('{SUBJECT}',TRUE,NOW(),NOW()), ('retired|fixture',FALSE,NOW(),NOW());
            INSERT INTO "LeaderboardAutomaticEnrollments"
                ("enrollmentId","subject","platform","capabilityVersion","installationNonceHash",
                 "currentTokenDigest","detectorEnabled","health","healthUpdatedAt","tokenIssuedAt",
                 "tokenExpiresAt","createdAt","updatedAt")
            VALUES
                ('{ENROLLMENT}','{SUBJECT}','ios',1,repeat('a',64),'{DIGEST}',TRUE,'healthy',
                 NOW(),NOW()-INTERVAL '1 day',NOW()+INTERVAL '2 days',NOW(),NOW());
            INSERT INTO "LeaderboardAutomaticTerminalConfigs"
                ("configGeneration","schemaVersion","regionJson","contentHash",
                 "generatedAt","activatedAt","retainUntil")
            VALUES
                (7,1,'{REGION_JSON}','{REGION_HASH}',
                 NOW()-INTERVAL '2 days',NOW()-INTERVAL '1 day',NOW()+INTERVAL '7 days'),
                (8,1,'{REGION_JSON}','{REGION_HASH}',
                 NOW(),NOW()+INTERVAL '1 day',NOW()+INTERVAL '8 days'),
                (6,1,'{REGION_JSON}','{REGION_HASH}',
                 NOW()-INTERVAL '30 days',NOW()-INTERVAL '29 days',NOW()-INTERVAL '20 days');
            INSERT INTO "LeaderboardAutomaticEnrollments"
                ("enrollmentId","subject","platform","capabilityVersion","installationNonceHash",
                 "currentTokenDigest","detectorEnabled","health","healthUpdatedAt","tokenIssuedAt",
                 "tokenExpiresAt","createdAt","updatedAt")
            VALUES
                ('{RETIRED_ENROLLMENT}','retired|fixture','ios',1,repeat('b',64),
                 repeat('d',64),FALSE,'disabled',NOW(),NOW()-INTERVAL '20 days',
                 NOW()-INTERVAL '19 days',NOW()-INTERVAL '20 days',NOW());
            INSERT INTO "LeaderboardAutomaticCandidateReceipts"
                ("enrollmentId","candidateKey","payloadDigest","state","outcome","attemptCount",
                 "expiresAt","createdAt","updatedAt")
            VALUES
                ('{RETIRED_ENROLLMENT}',repeat('e',64),repeat('f',64),'retryable',
                 'temporarily_unavailable',1,NOW()-INTERVAL '10 days',
                 NOW()-INTERVAL '11 days',NOW()-INTERVAL '11 days');
            INSERT INTO "CapacityObservations"
                ("pollId","allocationGroupId","departureId","arrivalId","departureTime",
                 "receivedAt","driveUpSpaces","driveUpDisplayed","reservableDisplayed","isCancelled",
                 "reportingStateAtReceipt","sourceKind","usableForFillLabel","modelInputSchemaVersion")
            SELECT '1f5c28b5-d160-458a-9ce4-fa988bbe083b',
                   'b18f36ba-7271-4d7d-862f-ca701ece947a','7','9',as_of,
                   1800000000 - 400 * 86400 + offset_in_seconds,0,TRUE,FALSE,FALSE,
                   'active','wsf-direct',TRUE,'fixture'
              FROM (VALUES (100,-1), (101,0), (102,1)) AS fixture(as_of,offset_in_seconds);
            """,
        )
        retention = subprocess.run(
            [binary, "--verify-disposable-native-retention"],
            env={"FERRY_LOCAL_DATABASE_URL": dsn, "LC_ALL": "C"},
            capture_output=True,
            check=False,
            text=True,
            timeout=12,
        )
        assert retention.returncode == 0, retention.stderr
        capacity = subprocess.run(
            [binary, "--verify-disposable-capacity-retention"],
            env={"FERRY_LOCAL_DATABASE_URL": dsn, "LC_ALL": "C"},
            capture_output=True,
            check=False,
            text=True,
            timeout=8,
        )
        assert capacity.returncode == 0, capacity.stderr
        assert (
            sql(
                container,
                """SELECT string_agg("departureTime"::text, ',' ORDER BY "departureTime") FROM "CapacityObservations";""",
            )
            == "101,102"
        )
        tls["certificates"](folder, "IP:127.0.0.1")
        options = {
            "FERRY_LOCAL_ENABLE_NATIVE_FIXTURE": "1",
            "FERRY_LOCAL_ENABLE_WSF_SEED": "1",
            "FERRY_LOCAL_HTTPS_CERT": str(folder / "server.crt"),
            "FERRY_LOCAL_HTTPS_KEY": str(folder / "server.key"),
        }
        cert = folder / "ca.crt"
        app = fixture["application"]
        with app(binary, dsn, False, tls_options=options) as port:
            status, _, headers = request(port, cert, "GET", STATUS, None)
            assert status == 401 and headers["www-authenticate"].startswith("Bearer")
            assert "no-store" in headers["cache-control"]
            assert (
                request(port, cert, "GET", STATUS, TOKEN, "https://elsewhere.invalid")[
                    0
                ]
                == 403
            )

            status, body, headers = request(port, cert, "GET", STATUS, TOKEN)
            assert status == 200, (status, body, headers)
            value = json.loads(body)
            assert value["automaticEnabled"] is True
            assert value["serverPolicyGeneration"] == 27
            assert SUBJECT.encode() not in body and ENROLLMENT.encode() not in body

            status, empty, head = request(port, cert, "HEAD", STATUS, TOKEN)
            assert status == 404 and empty == b"", (status, head)
            assert "no-store" in head["cache-control"]

            status, body, _ = request(port, cert, "GET", CONFIG, TOKEN)
            assert status == 200, (status, body)
            config = json.loads(body)
            assert config["configGeneration"] == 7
            assert config["contentHash"] == REGION_HASH
            assert config["serverPolicyGeneration"] == 27
            assert config["detectors"] == {
                "terminalEnabled": True,
                "vesselEnabled": False,
            }
            assert [region["terminalId"] for region in config["regions"]] == TERMINALS
            assert config["urls"]["candidates"] == f"https://ferry.fyi{CANDIDATES}"

            # parser and semantic rejections happen before bearer authentication
            broken = request(port, cert, "POST", CANDIDATES, None, payload=b"{")
            assert broken[0] == 400, broken
            semantic = request(port, cert, "POST", CANDIDATES, None, payload=b"[]")
            assert semantic[0] == 422, semantic
            payload = json.dumps(
                {
                    "schemaVersion": 1,
                    "kind": "terminal",
                    "candidateId": base64.urlsafe_b64encode(b"d" * 16)
                    .decode()
                    .rstrip("="),
                    "capturedAtMs": time.time_ns() // 1_000_000,
                    "accuracyMillimeters": 25000,
                    "latitudeE7": 470000000,
                    "longitudeE7": -1220000000,
                    "terminalId": "7",
                    "configGeneration": 7,
                },
                separators=(",", ":"),
            ).encode()
            first = request(port, cert, "POST", CANDIDATES, TOKEN, payload=payload)
            assert first[0] == 201, first
            assert json.loads(first[1])["outcome"] == "credited", first
            second = request(port, cert, "POST", CANDIDATES, TOKEN, payload=payload)
            assert second[:2] == first[:2], second

            status, body, _ = request(port, cert, "DELETE", REVOKE, TOKEN)
            assert status == 200, (status, body)
            assert json.loads(body) == {
                "schemaVersion": 1,
                "revoked": True,
                "serverPolicyGeneration": 28,
            }
            again = request(port, cert, "GET", STATUS, TOKEN)
            assert (
                again[0] == 401
                and json.loads(again[1])["error"] == "enrollment_revoked"
            )

        assert (
            sql(
                container,
                f"""SELECT "health" || '|' || ("revokedAt" IS NOT NULL)::text ||
                       '|' || "detectorEnabled"::text FROM "LeaderboardAutomaticEnrollments"
                  WHERE "enrollmentId"='{ENROLLMENT}';""",
            )
            == "disabled|true|false"
        )
        assert (
            sql(
                container,
                f"""SELECT (SELECT count(*) FROM "LeaderboardCheckins" WHERE "subject"='{SUBJECT}')
                       || '|' ||
                       (SELECT count(*) FROM "LeaderboardAutomaticCandidateReceipts"
                        WHERE "enrollmentId"='{ENROLLMENT}' AND "state"='final_credited');""",
            )
            == "1|1"
        )
    print(
        "Native HTTP: guarded bearer, canonical config, terminal credit and replay, status and fenced revoke passed"
    )
