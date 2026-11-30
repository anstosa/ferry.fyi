"""Verify public anonymous measurement, idempotent rollups and persisted click URLs."""

import hashlib
import http.client
import json
import runpy
import ssl
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
CAMPAIGN = "11111111-1111-4111-8111-111111111111"
SHARE = "adr_marked-disposable-share"


def check(binary: Path) -> None:
    """Send only synthetic requests and read aggregate counts from the marked database."""
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]

    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-public-ads-"
        ) as scratch,
    ):
        folder = Path(scratch)
        certificates(folder, "IP:127.0.0.1")
        sql = feature["sql"]
        sql(
            container,
            f"""
            INSERT INTO "SiteControls"
              ("key","adsEnabled","crawlerPolicy","leaderboardIndexingEnabled","leaderboardSharingEnabled",
               "maintenanceEnabled","maintenanceMessage","createdAt","updatedAt")
            VALUES ('public',TRUE,'{{}}',TRUE,TRUE,FALSE,'',NOW(),NOW())
            ON CONFLICT ("key") DO UPDATE SET "adsEnabled"=TRUE;
            INSERT INTO "AdPlacements"
              ("key","slot","enabled","advertiserName","headline","body","ctaLabel","targetUrl","createdAt","updatedAt")
            VALUES ('home','home',TRUE,'Fixture advertiser','Fixture headline','Fixture body',
                    '','https://example.invalid/',NOW(),NOW());
            INSERT INTO "AdCampaigns"
              ("id","placementKey","slot","reportName","advertiserName","headline","body",
               "ctaLabel","targetUrl","startsAt","endsAt","createdAt","updatedAt")
            VALUES ('{CAMPAIGN}','home','home','Fixture report','Fixture advertiser',
                    'Fixture headline','Fixture body','','https://example.invalid/',
                    NOW()-INTERVAL '1 hour',NOW()+INTERVAL '1 hour',NOW(),NOW());
            INSERT INTO "AdReportShares" ("id","campaignId","tokenHash","createdAt")
            VALUES ('22222222-2222-4222-8222-222222222222','{CAMPAIGN}',
                    '{hashlib.sha256(SHARE.encode()).hexdigest()}',NOW());
            """,
        )

        def post(port: int, path: str, value: dict, origin: str | None = None):
            """Read one private API response without resolving the click destination."""
            connection = http.client.HTTPSConnection(
                "127.0.0.1",
                port,
                context=ssl.create_default_context(cafile=folder / "ca.crt"),
                timeout=6,
            )
            try:
                headers = {"Content-Type": "application/json", "Host": "ferry.fyi"}
                if origin is not None:
                    headers["Origin"] = origin
                connection.request(
                    "POST", path, body=json.dumps(value), headers=headers
                )
                response = connection.getresponse()
                body = response.read()
                # shared documents return unwrapped JSON or CSV
                if not path.startswith("/api/"):
                    return response.status, body
                return response.status, json.loads(body)["body"] if body else None
            finally:
                connection.close()

        options = {
            "FERRY_LOCAL_ENABLE_ADS_FIXTURE": "1",
            "FERRY_LOCAL_ENABLE_ACCOUNT_FIXTURE": "1",
            "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
            "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": "127.0.0.1:1",
            "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(folder / "ca.crt"),
            "FERRY_LOCAL_HTTPS_CERT": str(folder / "server.crt"),
            "FERRY_LOCAL_HTTPS_KEY": str(folder / "server.key"),
            "FERRY_LOCAL_PRODUCTION_HTTP": "1",
        }
        with feature["application"](binary, dsn, True, tls_options=options) as port:
            assert post(port, "/api/ads/exposures", {})[0] == 400
            assert (
                post(
                    port,
                    "/api/ads/exposures",
                    {"placementKey": "home"},
                    "https://wrong.invalid",
                )[0]
                == 403
            )
            assert (
                sql(container, 'SELECT count(*) FROM "AdMeasurementExposures";') == "0"
            )

            status, exposure = post(
                port, "/api/ads/exposures", {"placementKey": "home"}
            )
            assert status == 200, (status, exposure)
            assert exposure["creative"]["campaignId"] == CAMPAIGN
            assert exposure["token"].startswith("adx_") and exposure["expiresAt"]
            token = exposure["token"]

            for event in (
                "opportunity",
                "opportunity",
                "viewable",
                "served",
                "viewable",
            ):
                assert post(
                    port, "/api/ads/measure", {"event": event, "token": token}
                ) == (204, None)
            for _ in range(2):
                status, click = post(
                    port, "/api/ads/click", {"campaignId": CAMPAIGN, "token": token}
                )
                assert status == 200 and click == {
                    "targetUrl": "https://example.invalid/"
                }
            status, body = post(port, "/ad-reports/report-data", {"token": SHARE})
            assert status == 200, (status, body)
            report = json.loads(body)
            assert report["campaign"]["id"] == CAMPAIGN
            assert report["totals"]["viewableCount"] == "1"
            status, csv = post(port, "/ad-reports/report-export", {"token": SHARE})
            assert status == 200 and csv.endswith(b',"home","1","1","1","1"'), (
                status,
                csv,
            )
            sql(container, 'UPDATE "AdReportShares" SET "revokedAt"=NOW();')
            revoked = post(port, "/ad-reports/report-data", {"token": SHARE})
            missing = post(port, "/ad-reports/report-data", {"token": "adr_unknown"})
            assert revoked == missing == (404, b'{"error":"resource_not_found"}')

        assert (
            sql(
                container,
                """
            SELECT concat_ws('|',"opportunityCount","servedCount","viewableCount","clickCount")
              FROM "AdCampaignDailyMetrics";
            """,
            )
            == "1|1|1|1"
        )
        assert (
            sql(container, 'SELECT "opportunityCount" FROM "AdPlacementHourlyMetrics";')
            == "1"
        )
        assert (
            sql(container, 'SELECT "opportunityCount" FROM "AdPlacementDailyMetrics";')
            == "1"
        )
        assert (
            sql(
                container,
                """SELECT count(*) FROM "AdMeasurementExposures" WHERE "tokenHash" ~ '^[a-f0-9]{64}$';""",
            )
            == "1"
        )
    print(
        "Public ads: origin, opaque exposure, counters, persisted click and revoked report sharing passed"
    )
