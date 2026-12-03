"""Verify ECS/WIF authentication and privacy-bounded Google Monitoring writes."""

import hashlib
import hmac
import json
import runpy
import ssl
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import parse_qsl, unquote

HERE = Path(__file__).resolve().parent
ACCESS = "ASIADISPOSABLEFERRYWIF"
SECRET = "disposable-signing-key-verified-only-locally"
SESSION = "fixture-task-role-token"
GOOGLE = "fixture-google-monitoring-token"
PROVIDER = "//iam.googleapis.com/projects/123456/locations/global/workloadIdentityPools/fixture-pool/providers/fixture-provider"
SCOPE = "https://www.googleapis.com/auth/monitoring.write"


def signature(amz: str) -> str:
    """Independently reconstruct the prescribed SigV4 identity token."""

    def digest(value: str) -> str:
        """Hash the exact UTF-8 canonical string."""
        return hashlib.sha256(value.encode()).hexdigest()

    host = "sts.us-west-2.amazonaws.com"
    query = "Action=GetCallerIdentity&Version=2011-06-15"
    signed = "host;x-amz-date;x-amz-security-token;x-goog-cloud-target-resource"
    date = amz[:8]
    headers = (
        f"host:{host}\nx-amz-date:{amz}\nx-amz-security-token:{SESSION}\n"
        f"x-goog-cloud-target-resource:{PROVIDER}\n"
    )
    canonical = "\n".join(("POST", "/", query, headers, signed, digest("")))
    scope = f"{date}/us-west-2/sts/aws4_request"
    to_sign = "\n".join(("AWS4-HMAC-SHA256", amz, scope, digest(canonical)))
    key = f"AWS4{SECRET}".encode()
    for stage in (date, "us-west-2", "sts", "aws4_request"):
        key = hmac.digest(key, stage.encode(), "sha256")
    auth = hmac.new(key, to_sign.encode(), "sha256").hexdigest()
    return (
        f"AWS4-HMAC-SHA256 Credential={ACCESS}/{scope}, "
        f"SignedHeaders={signed}, Signature={auth}"
    )


def check(binary: Path) -> None:
    """Allow no unmarked storage, ambient credentials or external provider connection."""
    smoke = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    fixture = smoke["Fixture"]
    serve = smoke["server"]
    features = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    ecs_calls = []
    sts_calls = []
    writes = []

    class Ecs(fixture):
        """Return only the inert fixed metadata credential set."""

        def do_GET(self) -> None:
            """Verify destination and path before issuing disposable credentials."""
            assert self.path == "/v2/credentials/marked-google-wif"
            assert self.headers["Host"] == "169.254.170.2"
            ecs_calls.append(self.path)
            self.json(
                {
                    "AccessKeyId": ACCESS,
                    "SecretAccessKey": SECRET,
                    "Token": SESSION,
                    "Expiration": "2099-01-01T00:00:00Z",
                }
            )

    class Google(fixture):
        """Check signed STS and origin-free Monitoring messages separately."""

        def do_POST(self) -> None:
            """Respond without exposing any received credential in logs."""
            host = self.headers["Host"]
            if host == "sts.googleapis.com":
                assert self.path == "/v1/token" and not self.headers.get(
                    "Authorization"
                )
                assert (
                    self.headers["Content-Type"] == "application/x-www-form-urlencoded"
                )
                fields = dict(parse_qsl(self.payload().decode()))
                assert fields["audience"] == PROVIDER and fields["scope"] == SCOPE
                assert (
                    fields["subject_token_type"]
                    == "urn:ietf:params:aws:token-type:aws4_request"
                )
                assert fields["subject_token"].startswith("%7B%22headers%22")
                subject = json.loads(unquote(fields["subject_token"]))
                assert subject["method"] == "POST"
                assert (
                    subject["url"]
                    == "https://sts.us-west-2.amazonaws.com?Action=GetCallerIdentity&Version=2011-06-15"
                )
                headers = {
                    header["key"]: header["value"] for header in subject["headers"]
                }
                assert headers["x-goog-cloud-target-resource"] == PROVIDER
                assert headers["Authorization"] == signature(headers["x-amz-date"])
                sts_calls.append(self.path)
                self.json({"access_token": GOOGLE, "expires_in": 3600})
                return
            assert host == "monitoring.googleapis.com"
            assert self.path == "/v3/projects/ferry-disposable/timeSeries"
            assert self.headers["Authorization"] == f"Bearer {GOOGLE}"
            body = json.loads(self.payload())
            assert set(body) == {"timeSeries"}
            written = body["timeSeries"]
            sku_counts = {}
            for item in written:
                assert set(item) == {"metric", "points", "resource"}
                labels = item["metric"]["labels"]
                assert set(labels) == {"sku"}
                assert item["resource"] == {
                    "labels": {"project_id": "ferry-disposable"},
                    "type": "global",
                }
                [point] = item["points"]
                assert point["interval"]["endTime"].endswith("Z")
                sku_counts[labels["sku"]] = point["value"]["int64Value"]
            assert sku_counts == {
                "autocomplete_requests": "0",
                "compute_routes_essentials": "4",
                "compute_routes_pro": "0",
            }
            writes.append(sku_counts)
            self.json({})

    with (
        features["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-monitoring-"
        ) as temporary,
    ):
        folder = Path(temporary)
        certificates(folder, "DNS:sts.googleapis.com,DNS:monitoring.googleapis.com")
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(folder / "server.crt", folder / "server.key")
        features["sql"](
            container,
            """
            INSERT INTO "GoogleRoutesUsageMonths"
              ("month","sku","attemptCount","successCount","knownFailureCount","createdAt","updatedAt")
            VALUES (to_char(now() AT TIME ZONE 'America/Los_Angeles','YYYY-MM'),'compute_routes_essentials',4,2,1,now(),now());
            """,
        )
        with serve(Google, tls) as google, serve(Ecs) as ecs:
            subprocess.run(
                [binary, "--verify-disposable-google-monitoring"],
                env={
                    "LC_ALL": "C",
                    "FERRY_LOCAL_DATABASE_URL": dsn,
                    "FERRY_LOCAL_GOOGLE_MONITORING_FIXTURE_ENDPOINT": f"127.0.0.1:{google}",
                    "FERRY_LOCAL_GOOGLE_MONITORING_FIXTURE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_GOOGLE_MONITORING_ECS_FIXTURE": f"127.0.0.1:{ecs}",
                },
                timeout=15,
                check=True,
            )
    assert len(ecs_calls) == len(sts_calls) == 1 and len(writes) == 2
    print(
        "Google Monitoring: typed SQL, exact SigV4 exchange, token reuse, zero heartbeats and owner-loss fence passed"
    )
