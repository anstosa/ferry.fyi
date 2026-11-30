"""Exercise production RevenueCat custody against disposable PostgreSQL and loopback TLS."""

import contextlib
import hashlib
import hmac
import http.client
import http.server
import json
import runpy
import select
import signal
import ssl
import subprocess
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
HOST = "api.revenuecat.com"
PROJECT = "fixture-project"
API_KEY = "fixture-v2-secret"
WEBHOOK_AUTHORIZATION = "Bearer fixture-production-webhook"
WEBHOOK_SECRET = b"fixture-production-hmac"
CUSTOMER_ID = "7b16dbdb-d7dd-4eec-9ddf-88dfec7407ea"
EVENT_ID = "fixture-production-event"
SUBSCRIPTION_ID = "fixture-production-subscription"
MANAGEMENT_URL = "https://billing.revenuecat.com/app/subscription?token=fixture"


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire every bounded RevenueCat fixture handler during cleanup."""

    daemon_threads = True


@contextlib.contextmanager
def provider(folder: Path, before_first_list):
    """Serve exact fixed-authority subscription and management responses over TLS."""
    observed: list[tuple[str, dict[str, str]]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Record only expected RevenueCat v2 GET requests."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep provider request data out of smoke output."""

        def do_GET(self) -> None:
            """Verify fixed headers and return one bounded provider document."""
            headers = {
                name: self.headers.get(name, "")
                for name in (
                    "Host",
                    "Authorization",
                    "Accept",
                    "Accept-Encoding",
                    "Connection",
                )
            }
            observed.append((self.path, headers))
            # the first provider read must follow durable webhook persistence
            if self.path.startswith("/v2/projects/") and "/customers/" in self.path:
                if sum("/customers/" in path for path, _ in observed) == 1:
                    before_first_list()
                self.send_json(200, subscription_page())
                return
            # the management endpoint is the only other admitted provider target
            if self.path == (
                f"/v2/projects/{PROJECT}/subscriptions/{SUBSCRIPTION_ID}"
                "/authenticated_management_url"
            ):
                self.send_json(200, {"management_url": MANAGEMENT_URL})
                return
            self.send_json(404, {})

        def send_json(self, status: int, payload: object) -> None:
            """Send one fully framed compact JSON response."""
            body = json.dumps(payload, separators=(",", ":")).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

    certificate = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    certificate(folder, f"DNS:{HOST}")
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


def subscription_page() -> dict[str, object]:
    """Return one source-shaped active RevenueCat Billing subscription."""
    return {
        "items": [
            {
                "auto_renewal_status": "will_renew",
                "current_period_ends_at": 1_893_456_000_000,
                "entitlements": {
                    "items": [
                        {
                            "lookup_key": "ferry_fyi_supporter",
                            "products": {
                                "items": [
                                    {
                                        "id": "product-monthly",
                                        "state": "active",
                                        "store_identifier": "supporter_monthly",
                                        "subscription": {"duration": "P1M"},
                                    }
                                ]
                            },
                            "state": "active",
                        }
                    ]
                },
                "gives_access": True,
                "id": SUBSCRIPTION_ID,
                "product_id": "product-monthly",
                "starts_at": 1_767_225_600_000,
                "status": "active",
                "store": "rc_billing",
                "updated_at": 1_795_977_600_000,
            }
        ],
        "next_page": None,
        "object": "list",
    }


@contextlib.contextmanager
def application(
    binary: Path,
    dsn: str,
    issuer_port: int,
    issuer_folder: Path,
    application_folder: Path,
    provider_port: int,
    provider_folder: Path,
):
    """Launch only the signed production-shaped RevenueCat fixture."""
    environment = {
        "LC_ALL": "C",
        "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(issuer_folder / "ca.crt"),
        "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{issuer_port}",
        "FERRY_LOCAL_DATABASE_URL": dsn,
        "FERRY_LOCAL_ENABLE_FEATURES": "1",
        "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
        "FERRY_LOCAL_ENABLE_REVENUECAT_PRODUCTION_FIXTURE": "1",
        "FERRY_LOCAL_HTTPS_CERT": str(application_folder / "server.crt"),
        "FERRY_LOCAL_HTTPS_KEY": str(application_folder / "server.key"),
        "FERRY_LOCAL_PRODUCTION_HTTP": "1",
        "FERRY_LOCAL_REVENUECAT_FIXTURE_CA": str(provider_folder / "ca.crt"),
        "FERRY_LOCAL_REVENUECAT_FIXTURE_ENDPOINT": f"127.0.0.1:{provider_port}",
        "FERRY_LOCAL_REVENUECAT_FIXTURE_PROJECT": PROJECT,
        "FERRY_LOCAL_REVENUECAT_FIXTURE_KEY": API_KEY,
        "REVENUECAT_PRODUCTION_WEBHOOK_AUTHORIZATION": WEBHOOK_AUTHORIZATION,
        "REVENUECAT_PRODUCTION_WEBHOOK_HMAC_SECRET": WEBHOOK_SECRET.decode(),
        "REVENUECAT_PROJECT_ID": PROJECT,
        "REVENUECAT_V2_SECRET_API_KEY": API_KEY,
        "SUPPORTER_ACTION_HMAC_SECRET": "fixture-supporter-action-hmac",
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
            assert process.wait(timeout=12) == 0
        finally:
            # retire any fixture process after a failed assertion
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def webhook_signature(body: bytes, timestamp: int) -> str:
    """Sign one exact production webhook representation."""
    digest = hmac.new(
        WEBHOOK_SECRET, f"{timestamp}.".encode() + body, hashlib.sha256
    ).hexdigest()
    return f"t={timestamp},v1={digest}"


def request(
    port: int,
    ca: Path,
    method: str,
    target: str,
    *,
    body: bytes | None = None,
    headers: dict[str, str] | None = None,
) -> tuple[int, bytes, dict[str, str]]:
    """Send one verified application request without redirects or retries."""
    context = ssl.create_default_context(cafile=str(ca))
    connection = http.client.HTTPSConnection(
        "127.0.0.1", port, context=context, timeout=8
    )
    request_headers = {"Host": "ferry.fyi", **(headers or {})}
    try:
        connection.request(method, target, body=body, headers=request_headers)
        response = connection.getresponse()
        return (
            response.status,
            response.read(),
            {name.lower(): value for name, value in response.getheaders()},
        )
    finally:
        connection.close()


def poll(sql, statement: str, expected: str, timeout: float = 8) -> None:
    """Wait for one asynchronous durable state without hiding its final value."""
    deadline = time.monotonic() + timeout
    while True:
        value = sql(statement)
        # stop only on the exact requested terminal state
        if value == expected:
            return
        if time.monotonic() >= deadline:
            raise AssertionError(f"expected {expected!r}, observed {value!r}")
        time.sleep(0.05)


def check(binary: Path) -> None:
    """Prove webhook-to-worker projection, reconcile, and management end to end."""
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    account = runpy.run_path(str(HERE / "account_http_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    node = account["shutil"].which("node")
    if node is None:
        raise RuntimeError("Node is required for the signed RevenueCat fixture")
    generated = account["generate_fixture"](node)
    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-revenuecat-production-"
        ) as scratch,
    ):
        root = Path(scratch)
        issuer_folder = root / "issuer"
        application_folder = root / "application"
        provider_folder = root / "provider"
        issuer_folder.mkdir()
        application_folder.mkdir()
        provider_folder.mkdir()
        certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
        certificates(application_folder)
        raw_sql = feature["sql"]
        raw_sql(
            container,
            f"""
            INSERT INTO "SupporterCustomers"
              ("id","subject","runtimeProjectionGeneration","createdAt","updatedAt")
            VALUES
              ('{CUSTOMER_ID}','{account["SUBJECT"]}',0,NOW(),NOW());
            """,
        )

        def sql(statement: str) -> str:
            """Query only the owned disposable RevenueCat database."""
            return raw_sql(container, statement)

        def before_first_list() -> None:
            """Require durable event and target state before provider access."""
            assert (
                sql(
                    f"""
                    SELECT e."status" || '|' || t."status"
                      FROM "RevenueCatWebhookEvents" e
                      JOIN "RevenueCatWebhookEventTargets" t
                        ON t."eventId" = e."eventId"
                       AND t."providerProjectKey" = e."providerProjectKey"
                     WHERE e."eventId" = '{EVENT_ID}';
                    """
                )
                == "processing|pending"
            )

        with (
            provider(provider_folder, before_first_list) as (
                provider_port,
                observed,
            ),
            auth["issuer"](generated, issuer_folder) as (issuer_port, _observed),
            application(
                binary,
                dsn,
                issuer_port,
                issuer_folder,
                application_folder,
                provider_port,
                provider_folder,
            ) as port,
        ):
            ca = application_folder / "ca.crt"
            now_seconds = int(time.time())
            webhook_body = json.dumps(
                {
                    "event": {
                        "app_id": "fixture-app",
                        "app_user_id": CUSTOMER_ID,
                        "environment": "PRODUCTION",
                        "event_timestamp_ms": now_seconds * 1000,
                        "id": EVENT_ID,
                        "type": "TEST",
                    }
                },
                separators=(",", ":"),
            ).encode()
            webhook_headers = {
                "Authorization": WEBHOOK_AUTHORIZATION,
                "Content-Type": "application/json",
                "X-RevenueCat-Webhook-Signature": webhook_signature(
                    webhook_body, now_seconds
                ),
            }
            status, body, headers = request(
                port,
                ca,
                "POST",
                "/api/supporter/revenuecat/webhook/production",
                body=webhook_body,
                headers=webhook_headers,
            )
            assert status == 200 and json.loads(body) == {
                "duplicate": False,
                "received": True,
            }, (status, body)
            assert headers["cache-control"] == "no-store"
            poll(
                sql,
                f"""
                        SELECT e."status" || '|' || e."attemptCount"::text || '|' ||
                               t."status" || '|' || w."state" || '|' ||
                               w."requestedGeneration"::text || '|' ||
                               w."claimedGeneration"::text || '|' ||
                               w."completedGeneration"::text
                          FROM "RevenueCatWebhookEvents" e
                          JOIN "RevenueCatWebhookEventTargets" t
                            ON t."eventId" = e."eventId"
                           AND t."providerProjectKey" = e."providerProjectKey"
                          JOIN "SupporterReconcileWorks" w
                            ON w."customerId" = t."customerId"
                           AND w."environment" = t."environment"
                           AND w."providerProjectKey" = t."providerProjectKey"
                         WHERE e."eventId" = '{EVENT_ID}';
                        """,
                "succeeded|1|succeeded|idle|1|1|1",
            )
            assert (
                sql(
                    f"""
                            SELECT c."runtimeProjectionGeneration"::text || '|' ||
                                   s."store" || '|' || s."productIdentifier" || '|' ||
                                   s."planInterval" || '|' || s."lifecycleState" || '|' ||
                                   s."willRenew"::text || '|' || e."accessState" || '|' ||
                                   e."lifecycleState" || '|' || e."sourceCount"::text || '|' ||
                                   e."reconcileGeneration"::text
                              FROM "SupporterCustomers" c
                              JOIN "SupporterSubscriptions" s ON s."customerId" = c."id"
                              JOIN "SupporterEntitlements" e ON e."customerId" = c."id"
                             WHERE c."id" = '{CUSTOMER_ID}';
                            """
                )
                == "1|rc_billing|supporter_monthly|month|active|true|active|active|1|1"
            )
            assert len(observed) == 1

            duplicate = request(
                port,
                ca,
                "POST",
                "/api/supporter/revenuecat/webhook/production",
                body=webhook_body,
                headers=webhook_headers,
            )
            assert duplicate[0] == 200 and json.loads(duplicate[1]) == {
                "duplicate": True,
                "received": True,
            }
            time.sleep(0.2)
            assert len(observed) == 1

            token = generated["token"]
            proofs = generated["proofs"]
            reconcile = account["request"](
                port,
                ca,
                "POST",
                "/api/supporter/reconcile",
                token=token,
                proof=proofs["/api/supporter/reconcile"]["POST"],
            )
            assert reconcile[0] == 200, reconcile[:2]
            reconcile_body = json.loads(reconcile[1])["body"]
            assert reconcile_body["verification"] == "complete"
            assert reconcile_body["status"]["active"] is True
            assert len(observed) == 2
            assert (
                sql(
                    f"""
                            SELECT "state" || '|' || "requestedGeneration"::text || '|' ||
                                   "claimedGeneration"::text || '|' ||
                                   "completedGeneration"::text || '|' || "attemptCount"::text
                              FROM "SupporterReconcileWorks"
                             WHERE "customerId" = '{CUSTOMER_ID}';
                            """
                )
                == "idle|2|2|2|2"
            )
            assert (
                sql(
                    f'SELECT "runtimeProjectionGeneration" FROM "SupporterCustomers" '
                    f"WHERE \"id\" = '{CUSTOMER_ID}';"
                )
                == "1"
            )

            management = account["request"](
                port,
                ca,
                "POST",
                "/api/supporter/management",
                token=token,
                proof=proofs["/api/supporter/management"]["POST"],
            )
            assert management[0] == 200, management[:2]
            assert json.loads(management[1])["body"] == {
                "expiresAt": None,
                "oneTime": True,
                "url": MANAGEMENT_URL,
            }
            assert (
                sql(
                    """
                            SELECT count(*)::text || '|' ||
                                   string_agg("principalKind", ',' ORDER BY "principalKind")
                              FROM "ProviderActionWindows"
                             WHERE "action" = 'revenuecat_management_url_v1';
                            """
                )
                == "2|account,ip"
            )

        list_path = (
            f"/v2/projects/{PROJECT}/customers/{CUSTOMER_ID}/subscriptions"
            "?environment=production&limit=100"
        )
        management_path = (
            f"/v2/projects/{PROJECT}/subscriptions/{SUBSCRIPTION_ID}"
            "/authenticated_management_url"
        )
        assert [path for path, _headers in observed] == [
            list_path,
            list_path,
            management_path,
        ]
        for _path, headers in observed:
            # every provider request stays fixed-origin and credential-bound
            assert headers == {
                "Host": HOST,
                "Authorization": f"Bearer {API_KEY}",
                "Accept": "application/json",
                "Accept-Encoding": "identity",
                "Connection": "close",
            }
    print(
        "RevenueCat production: after-ack durable worker, fenced projection, duplicate no-op, "
        "authenticated reconcile, and admitted one-time management passed"
    )


if __name__ == "__main__":
    raise SystemExit("supply a linked binary through check(binary)")
