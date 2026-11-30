"""Exercise the fixture-only sealed RevenueCat sandbox HTTP owner."""

import gzip
import hashlib
import hmac
import http.client
import runpy
from pathlib import Path

HERE = Path(__file__).resolve().parent
AUTHORIZATION = "Bearer disposable-revenuecat-fixture"
SECRET = b"local-revenuecat-hmac-fixture-only"
TIMESTAMP = 1_800_000_000
BODY = (
    b'{"event":{"id":"fixture-http","type":"TEST","event_timestamp_ms":'
    b'1800000001234,"environment":"sandbox"},"private":"signed-not-stored"}\r\n'
)


def signature(body: bytes) -> str:
    """Sign the exact representation bytes using the fixed fixture vector."""
    digest = hmac.new(
        SECRET, str(TIMESTAMP).encode() + b"." + body, hashlib.sha256
    ).hexdigest()
    return f"t={TIMESTAMP},v1={digest}"


def request(
    port: int,
    path: str,
    body: bytes,
    *,
    signed_body: bytes | None = None,
    encoding: str | None = None,
    valid_signature: bool = True,
) -> tuple[int, bytes, dict[str, str]]:
    """Send one raw POST without normalizing or reserializing its body."""
    signed = body if signed_body is None else signed_body
    webhook_signature = signature(signed)
    # A wrong same-width tag reaches the route-owned signature refusal.
    if not valid_signature:
        webhook_signature = webhook_signature[:-1] + (
            "0" if webhook_signature[-1] != "0" else "1"
        )
    headers = {
        "Authorization": AUTHORIZATION,
        "Content-Type": "application/json",
        "X-RevenueCat-Webhook-Signature": webhook_signature,
    }
    # Only explicit codec cases carry a content-encoding field.
    if encoding is not None:
        headers["Content-Encoding"] = encoding
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        connection.request("POST", path, body=body, headers=headers)
        response = connection.getresponse()
        return (
            response.status,
            response.read(),
            {name.lower(): value for name, value in response.getheaders()},
        )
    finally:
        connection.close()


def assert_common(headers: dict[str, str], remaining: int, limit: int = 3) -> None:
    """Require the route-owned cache, entity and exact limiter response fields."""
    assert headers["cache-control"] == "no-store"
    assert headers["content-type"] == "application/json; charset=utf-8"
    assert headers["ratelimit"].startswith(f'"revenuecat-webhook"; r={remaining}; t=')
    assert headers["ratelimit-policy"].startswith(
        f'"revenuecat-webhook"; q={limit}; w=60; pk=:'
    )
    assert headers["etag"].startswith('"')


def check(binary: Path) -> None:
    """Prove sealed routing, framing, auth, dedupe, storage, and rate refusal."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    inbox = runpy.run_path(str(HERE / "revenuecat_inbox_smoke.py"))
    with fixture["database"](prepare=inbox["migrate"]) as (container, dsn):
        application = fixture["application"]
        enabled = {"FERRY_LOCAL_ENABLE_REVENUECAT_SANDBOX_FIXTURE": "1"}

        # The route remains unavailable without its explicit fixture admission.
        with application(binary, dsn, False) as port:
            status, _, _ = request(
                port, "/api/supporter/revenuecat/webhook/sandbox", BODY
            )
            assert status == 503

        with application(binary, dsn, False, tls_options=enabled) as port:
            # The production sibling stays unavailable and does not spend sandbox quota.
            status, _, _ = request(
                port, "/api/supporter/revenuecat/webhook/production", BODY
            )
            assert status == 503

            status, response, headers = request(
                port,
                "/api/supporter/revenuecat/webhook/sandbox",
                BODY,
                valid_signature=False,
            )
            assert status == 401
            assert response == b'{"error":"invalid_webhook_signature"}'
            assert_common(headers, 2)

            status, response, headers = request(
                port, "/api/supporter/revenuecat/webhook/sandbox", BODY
            )
            assert status == 200
            assert response == b'{"duplicate":false,"received":true}'
            assert_common(headers, 1)
            assert headers["content-length"] == str(len(response))

            status, response, headers = request(
                port, "/api/supporter/revenuecat/webhook/sandbox", BODY
            )
            assert status == 200
            assert response == b'{"duplicate":true,"received":true}'
            assert_common(headers, 0)

            status, response, headers = request(
                port, "/api/supporter/revenuecat/webhook/sandbox", BODY
            )
            assert status == 429
            assert response == b'{"error":"rate_limited"}'
            assert_common(headers, 0)
            assert int(headers["retry-after"]) > 0

        # A fresh process proves malformed and valid compressed framing independently.
        with application(binary, dsn, False, tls_options=enabled) as port:
            status, _, headers = request(
                port,
                "/api/supporter/revenuecat/webhook/sandbox",
                b"not-a-gzip-stream",
                signed_body=BODY,
                encoding="gzip",
            )
            assert status == 400
            assert headers["cache-control"] == "no-store"
            compressed = gzip.compress(BODY, mtime=0)
            status, response, headers = request(
                port,
                "/api/supporter/revenuecat/webhook/sandbox",
                compressed,
                signed_body=BODY,
                encoding="gzip",
            )
            assert status == 200
            assert response == b'{"duplicate":true,"received":true}'
            assert_common(headers, 1)

        sql = fixture["sql"]
        digest = hashlib.sha256(BODY).hexdigest()
        event = sql(
            container,
            """
            SELECT "eventId" || '|' || "environment" || '|' || "eventType" || '|' ||
                   "status" || '|' || "bodyHash" || '|' ||
                   ("processedAt" IS NOT NULL)::text
              FROM "RevenueCatWebhookEvents";
            """,
        )
        assert event == f"fixture-http|sandbox|TEST|succeeded|{digest}|true"
        assert (
            sql(
                container,
                """
                SELECT (SELECT COUNT(*) FROM "RevenueCatWebhookEvents")::text || '|' ||
                       (SELECT COUNT(*) FROM "RevenueCatWebhookEventTargets")::text || '|' ||
                       (SELECT COUNT(*) FROM "SupporterReconcileWorks")::text;
                """,
            )
            == "1|0|0"
        )
    print(
        "RevenueCat sandbox HTTP: sealed raw framing, exact-byte auth, durable dedupe, "
        "production refusal, draft-8 rate limit, and no deferred provider passed"
    )
