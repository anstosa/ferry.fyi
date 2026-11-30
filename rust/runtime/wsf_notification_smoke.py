"""Verify physical WSF recipient SQL and both shared Firebase queue paths."""

import json
import runpy
import ssl
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import parse_qs

HERE = Path(__file__).resolve().parent


def check(binary: Path) -> None:
    """Use only a marked PostgreSQL database and loopback TLS provider."""
    admin = runpy.run_path(str(HERE / "admin_http_smoke.py"))
    fixture = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    features = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    messages: list[dict[str, object]] = []
    oauth_calls = 0

    class Firebase(fixture["Fixture"]):
        """Accept only the fixed OAuth and Firebase Messaging authorities."""

        def do_POST(self) -> None:
            """Validate signed OAuth exchange and retain sanitized message JSON."""
            nonlocal oauth_calls
            host = self.headers["Host"]
            if host == "oauth2.googleapis.com":
                assert self.path == "/token"
                assert (
                    self.headers["Content-Type"] == "application/x-www-form-urlencoded"
                )
                fields = parse_qs(self.payload().decode(), strict_parsing=True)
                assert fields["grant_type"] == [
                    "urn:ietf:params:oauth:grant-type:jwt-bearer"
                ]
                assert admin["valid_firebase_assertion"](fields["assertion"][0], folder)
                oauth_calls += 1
                self.json({"access_token": "fixture-wsf-token", "expires_in": 3600})
                return
            assert host == "fcm.googleapis.com"
            assert self.path == "/v1/projects/ferry-fixture/messages:send"
            assert self.headers["Authorization"] == "Bearer fixture-wsf-token"
            messages.append(json.loads(self.payload()))
            self.json({"name": f"fixture/messages/{len(messages)}"})

    with (
        features["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-wsf-notifications-"
        ) as temporary,
    ):
        folder = Path(temporary)
        service_account = admin["firebase_service_account"](folder)
        certificates(folder, "DNS:oauth2.googleapis.com,DNS:fcm.googleapis.com")
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")
        features["sql"](
            container,
            r"""
            INSERT INTO "UserSettings" ("subject","appMetadata","createdAt","updatedAt")
            VALUES (
              'auth0|wsf-fixture',
              '{"alertRules":[{"channels":["cancellations","service-alerts"],"daysOfWeek":[1,2,3,4,5,6,7],"endTime":"24:00","id":"wsf-fixture","routeKey":"3:7","startTime":"00:00","terminalIds":["7","3"]}],"fcmToken":"fixture-wsf-recipient"}'::jsonb,
              NOW(), NOW()
            );
            """,
        )
        with fixture["server"](Firebase, context) as endpoint:
            result = subprocess.run(
                [binary, "--verify-disposable-wsf-notifications"],
                env={
                    "BASE_URL": "https://ferry.fyi",
                    "FERRY_LOCAL_DATABASE_URL": dsn,
                    "FERRY_LOCAL_FIREBASE_FIXTURE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT": f"127.0.0.1:{endpoint}",
                    "FIREBASE_PROJECT_ID": "ferry-fixture",
                    "FIREBASE_SERVICE_ACCOUNT": service_account,
                    "LC_ALL": "C",
                },
                check=False,
                capture_output=True,
                text=True,
                timeout=20,
            )
            if result.returncode != 0:
                raise RuntimeError(
                    "WSF notification fixture failed before expected provider receipts: "
                    f"oauth={oauth_calls}, messages={len(messages)}, stderr={result.stderr!r}"
                )
        statuses = features["sql"](
            container,
            'SELECT "queuedCount","inFlightCount","requestResult" '
            'FROM "NotificationRuntimeStatuses" WHERE "channel"=\'push\';',
        )
    assert oauth_calls == 1
    assert len(messages) == 2
    cancellation, bulletin = (message["message"] for message in messages)
    for message in (cancellation, bulletin):
        assert message["token"] == "fixture-wsf-recipient"
        assert message["data"]["userId"] == "auth0|wsf-fixture"
        assert message["android"] == {"priority": "high"}
        assert message["webpush"]["fcm_options"]["link"].startswith(
            "https://ferry.fyi/"
        )
    assert cancellation["data"]["terminalId"] == "7"
    assert cancellation["data"]["body"] == "Synthetic cancellation"
    assert cancellation["data"]["title"] == "Synthetic route alert"
    assert bulletin["data"] == {
        "body": "Synthetic terminal alert",
        "date": bulletin["data"]["date"],
        "terminalId": "7",
        "title": "Synthetic bulletin",
        "url": "https://ferry.fyi/seattle/alerts",
        "userId": "auth0|wsf-fixture",
    }
    assert "0|0|accepted" in statuses
    print(
        "WSF notifications: ordered recipient SQL, awaited short push, detached bulletin push, shared final policy, and loopback FCM passed"
    )


if __name__ == "__main__":
    raise SystemExit("call check(binary) from the runtime verification harness")
