"""Exercise authenticated account reads through signed TLS and physical PostgreSQL."""

import contextlib
import http.client
import json
import runpy
import select
import shutil
import signal
import ssl
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
ISSUER_HOST = "fixture-auth0.invalid"
SUBJECT = "auth0|fixture-account"
OTHER_SUBJECT = "auth0|fixture-private-neighbor"
PATHS = (
    "/api/user",
    "/api/user/email-verification",
    "/api/user/tickets/email/erase",
    "/api/supporter",
    "/api/supporter/preferences",
    "/api/supporter/reconcile",
    "/api/supporter/management",
    "/api/tickets/keep",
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
  accessJwk.kid = "fixture-account-key";
  accessJwk.use = "sig";
  const thumbprint = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const token = await new jose.SignJWT({
    client_id: "fixture-account-client", cnf: { jkt: thumbprint },
    jti: "fixture-account-token",
  })
    .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
    .setIssuer("https://fixture-auth0.invalid/")
    .setAudience("https://ferry.fyi/api")
    .setSubject("auth0|fixture-account")
    .setIssuedAt(1800000000).setNotBefore(1700000000).setExpirationTime(2000000000)
    .sign(accessKeys.privateKey);
  const tokenHash = jose.base64url.encode(
    crypto.createHash("sha256").update(token, "ascii").digest(),
  );
  const proofs = {};
  for (const path of [
    "/api/user",
    "/api/user/email-verification",
    "/api/user/tickets/email/erase",
    "/api/supporter",
    "/api/supporter/preferences",
    "/api/supporter/reconcile",
    "/api/supporter/management",
    "/api/tickets/keep",
  ]) {
    proofs[path] = {};
    const methods = path === "/api/user"
      ? ["GET", "HEAD", "POST", "DELETE"]
      : path === "/api/user/email-verification"
        ? ["GET", "HEAD", "POST"]
      : path === "/api/supporter"
        ? ["GET", "HEAD"]
        : path === "/api/supporter/preferences"
          ? ["PUT"]
          : path.startsWith("/api/tickets/")
            ? ["DELETE"]
            : ["POST"];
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
  process.stderr.write("synthetic account auth generation failed\n");
  process.exitCode = 1;
});
"""


def generate_fixture(node: str) -> dict[str, object]:
    """Generate one token and route-and-method-bound proof set."""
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


@contextlib.contextmanager
def application(
    binary: Path,
    dsn: str,
    issuer_port: int,
    issuer_folder: Path,
    application_folder: Path,
    extra_environment: dict[str, str] | None = None,
):
    """Launch only the signed account fixture on a loopback TLS listener."""
    environment = {
        "LC_ALL": "C",
        "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(issuer_folder / "ca.crt"),
        "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{issuer_port}",
        "FERRY_LOCAL_DATABASE_URL": dsn,
        "FERRY_LOCAL_ENABLE_ACCOUNT_FIXTURE": "1",
        "FERRY_LOCAL_ENABLE_FEATURES": "1",
        "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
        "FERRY_LOCAL_HTTPS_CERT": str(application_folder / "server.crt"),
        "FERRY_LOCAL_HTTPS_KEY": str(application_folder / "server.key"),
        "FERRY_LOCAL_PRODUCTION_HTTP": "1",
    }
    # extend only explicitly requested fixture capabilities
    if extra_environment:
        environment.update(extra_environment)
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
            assert process.wait(timeout=8) == 0
        finally:
            # retire any fixture process after a failed assertion
            if process.poll() is None:
                process.kill()
                process.wait(timeout=4)


def request(
    port: int,
    ca: Path,
    method: str,
    target: str,
    *,
    payload: object | None = None,
    proof: str | None = None,
    token: str | None = None,
) -> tuple[int, bytes, dict[str, str]]:
    """Send one request with the exact externally verified authority."""
    context = ssl.create_default_context(cafile=str(ca))
    connection = http.client.HTTPSConnection(
        "127.0.0.1", port, context=context, timeout=5
    )
    headers = {"Host": "ferry.fyi"}
    # bind the access token and proof as one DPoP credential
    if token is not None:
        headers["Authorization"] = f"DPoP {token}"
    if proof is not None:
        headers["DPoP"] = proof
    body = None
    # encode only explicitly supplied JSON request bodies
    if payload is not None:
        body = json.dumps(payload, separators=(",", ":")).encode()
        headers["Content-Type"] = "application/json"
    try:
        connection.request(method, target, body=body, headers=headers)
        response = connection.getresponse()
        return response.status, response.read(), dict(response.getheaders())
    finally:
        connection.close()


@contextlib.contextmanager
def pending_mail_lock(feature: dict, container: str):
    """hold optional mail preflight at a real database lock boundary"""
    command = feature["docker_command"](
        "exec", "-i", container, "psql", "-X", "-q", "-At",
        "-v", "ON_ERROR_STOP=1", "-U", "postgres", "-d", "fixture"
    )
    with subprocess.Popen(
        command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True, bufsize=1
    ) as blocker:
        try:
            assert blocker.stdin is not None and blocker.stdout is not None
            blocker.stdin.write(
                "BEGIN; LOCK TABLE ticket_email_pending IN ACCESS EXCLUSIVE MODE; "
                "SELECT 'locked';\n"
            )
            blocker.stdin.flush()
            assert select.select([blocker.stdout], [], [], 4)[0]
            assert blocker.stdout.readline().strip() == "locked"
            yield
        finally:
            # release only this disposable fixture session
            if blocker.poll() is None:
                assert blocker.stdin is not None
                blocker.stdin.write("ROLLBACK;\n\\q\n")
                blocker.stdin.flush()
                assert blocker.wait(timeout=4) == 0


def check_bootstrap_deadline(binary: Path) -> None:
    """keep optional mail contention from delaying authenticated account reads"""
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    generated = generate_fixture(shutil.which("node"))
    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-account-budget-") as scratch
    ):
        root = Path(scratch)
        issuer_folder = root / "issuer"
        application_folder = root / "application"
        issuer_folder.mkdir()
        application_folder.mkdir()
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](application_folder)
        with auth["issuer"](generated, issuer_folder) as (issuer_port, _observed):
            # optional mail contention must fit the account bootstrap budget
            with application(
                binary, dsn, issuer_port, issuer_folder, application_folder,
                extra_environment={
                    "FERRY_LOCAL_ENABLE_TICKET_EMAIL_FIXTURE": "1",
                    "TICKET_EMAIL_PROCESS_ENABLED": "1",
                    "TICKET_EMAIL_RENDER_PAUSED": "1",
                    "TICKET_EMAIL_SCHEDULER_ACK": "1",
                    "TICKET_EMAIL_REPLAY_SECRET": "disposable-ticket-replay-k3y-" * 2
                }
            ) as mail_port:
                with pending_mail_lock(feature, container):
                    started = time.monotonic()
                    result = request(
                        mail_port, application_folder / "ca.crt", "GET", "/api/user",
                        token=generated["token"], proof=generated["proofs"]["/api/user"]["GET"]
                    )
                    elapsed = time.monotonic() - started
                    assert result[0] == 200, result[:2]
                    assert elapsed < 2, f"optional mail preflight delayed account {elapsed:.2f}s"
                recovered = request(
                    mail_port, application_folder / "ca.crt", "GET", "/api/user",
                    token=generated["token"], proof=generated["proofs"]["/api/user"]["GET"]
                )
                assert recovered[0] == 200, recovered[:2]

                print(f"Account read under optional mail lock: {elapsed:.2f}s")


def check_verification_quota(
    port: int, ca: Path, generated: dict, observed: list[str]
) -> None:
    """Exhaust the installed quota with rejected requests before presenting a valid proof."""
    path = "/api/user/email-verification"
    # rejected authentication spends the same process ip budget as an accepted command
    for remaining in reversed(range(30)):
        status, _, headers = request(port, ca, "POST", path, payload={})
        assert status == 401 and "www-authenticate" in headers, (status, headers)
        assert headers["ratelimit"].startswith(f'"sensitive-lookup"; r={remaining};')
    # the valid signed request must hit the quota even with a cold issuer cache
    status, body, headers = request(
        port,
        ca,
        "POST",
        path,
        payload={},
        token=generated["token"],
        proof=generated["proofs"][path]["POST"],
    )
    assert status == 429 and json.loads(body)["body"] == {"error": "rate_limited"}
    assert isinstance(json.loads(body)["wsfStatus"]["offline"], bool)
    assert headers["cache-control"] == "no-store"
    assert headers["ratelimit"].startswith('"sensitive-lookup"; r=0;')
    assert headers["ratelimit-policy"].startswith('"sensitive-lookup"; q=30; w=60;')
    assert int(headers["retry-after"]) > 0
    assert "www-authenticate" not in headers and not observed


def check(binary: Path) -> None:
    """Prove private settings, normalization, supporter projection, HEAD, and isolation."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for the signed account fixture")
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    generated = generate_fixture(node)

    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-account-http-"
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
            INSERT INTO "UserSettings"
              ("subject", "appMetadata", "favoriteRouteIds", "createdAt", "updatedAt")
            VALUES
              ('{SUBJECT}',
               '{{"alertSubscriptions":{{"5:14":["delays"]}},"subscribedTerminals":["14"],"tickets":["abc"]}}'::jsonb,
               '["9","3","9"]'::jsonb, NOW(), NOW()),
              ('{OTHER_SUBJECT}', '{{"tickets":["private-neighbor"]}}'::jsonb,
               '["999"]'::jsonb, NOW(), NOW());
            """,
        )
        verification_profile = {
            "user_id": SUBJECT,
            "email": "rider@example.test",
            "email_verified": False,
        }
        with auth["issuer"](
            generated,
            issuer_folder,
            delete_statuses=[500, 204],
            account_email_verification=verification_profile,
        ) as (
            issuer_port,
            observed,
        ):
            # isolate the exhausted process quota from the account action controls
            with application(
                binary, dsn, issuer_port, issuer_folder, application_folder
            ) as quota_port:
                check_verification_quota(
                    quota_port, application_folder / "ca.crt", generated, observed
                )
            with application(
                binary, dsn, issuer_port, issuer_folder, application_folder
            ) as port:
                ca = application_folder / "ca.crt"
                token = generated["token"]
                proofs = generated["proofs"]

                missing = request(port, ca, "GET", "/api/user")
                assert missing[0] == 401 and b'"unauthorized"' in missing[1]
                assert not observed
                assert (
                    sql(container, 'SELECT count(*) FROM "SupporterCustomers";') == "0"
                )

                # verify exact proof binding, the private read, and a single scoped provider send
                path = "/api/user/email-verification"
                missing = request(port, ca, "POST", path, payload={})
                assert missing[0] == 401 and not observed, missing[:2]
                wrong_proof = request(
                    port, ca, "GET", path, token=token, proof=proofs["/api/user"]["GET"]
                )
                assert wrong_proof[0] == 401, wrong_proof[:2]
                assert "invalid_dpop_proof" in wrong_proof[2]["www-authenticate"]
                assert (
                    wrong_proof[2]["access-control-expose-headers"]
                    == "WWW-Authenticate"
                )
                current = request(
                    port, ca, "GET", path, token=token, proof=proofs[path]["GET"]
                )
                assert current[0] == 200, current[:2]
                assert isinstance(json.loads(current[1])["wsfStatus"]["offline"], bool)
                assert json.loads(current[1])["body"] == {
                    "email": "rider@example.test",
                    "verified": False,
                }
                assert current[2]["cache-control"] == "no-store"
                head = request(
                    port, ca, "HEAD", path, token=token, proof=proofs[path]["HEAD"]
                )
                assert (
                    head[0] == 200
                    and not head[1]
                    and int(head[2]["content-length"]) == len(current[1])
                )
                forged = request(
                    port,
                    ca,
                    "POST",
                    path,
                    payload={"user_id": OTHER_SUBJECT},
                    token=token,
                    proof=proofs[path]["POST"],
                )
                assert forged[0] == 400, forged[:2]
                assert json.loads(forged[1])["body"] == {
                    "error": "invalid_email_verification_request"
                }
                assert isinstance(json.loads(forged[1])["wsfStatus"]["offline"], bool)
                assert (
                    "ratelimit" in forged[2]
                    and forged[2]["cache-control"] == "no-store"
                )
                assert "/api/v2/jobs/verification-email" not in observed
                sent = request(
                    port,
                    ca,
                    "POST",
                    path,
                    payload={},
                    token=token,
                    proof=proofs[path]["POST"],
                )
                assert sent[0] == 200 and json.loads(sent[1])["body"] == {
                    "status": "sent"
                }, sent[:2]
                assert sent[2]["cache-control"] == "no-store" and "ratelimit" in sent[2]
                repeated = request(
                    port,
                    ca,
                    "POST",
                    path,
                    payload={},
                    token=token,
                    proof=proofs[path]["POST"],
                )
                assert repeated[0] == 429 and int(repeated[2]["retry-after"]) > 0, (
                    repeated[:2]
                )
                assert json.loads(repeated[1])["body"] == {
                    "error": "email_verification_rate_limited"
                }
                assert '"sensitive-lookup"; r=0;' not in repeated[2]["ratelimit"]
                assert observed.count("/api/v2/jobs/verification-email") == 1
                verification_profile["email_verified"] = True
                fresh = request(
                    port, ca, "GET", path, token=token, proof=proofs[path]["GET"]
                )
                assert (
                    fresh[0] == 200 and json.loads(fresh[1])["body"]["verified"] is True
                ), fresh[:2]

                # authenticate against the erasure path itself before checking dev custody
                erase_path = "/api/user/tickets/email/erase"
                missing = request(port, ca, "POST", erase_path, payload={})
                assert missing[0] == 401 and b'"unauthorized"' in missing[1], missing[:2]
                mismatched = request(
                    port, ca, "POST", erase_path, payload={}, token=token,
                    proof=proofs["/api/user"]["POST"],
                )
                assert mismatched[0] == 401, mismatched[:2]
                unavailable = request(
                    port, ca, "POST", erase_path, payload={}, token=token,
                    proof=proofs[erase_path]["POST"],
                )
                assert unavailable[0] == 503 and b'"ticket_email_unavailable"' in unavailable[1], unavailable[:2]

                status, body, headers = request(
                    port,
                    ca,
                    "GET",
                    "/api/user",
                    token=token,
                    proof=proofs["/api/user"]["GET"],
                )
                assert status == 200, (status, body)
                user = json.loads(body)["body"]
                assert user["user_id"] == SUBJECT
                assert user["favoriteRouteIds"] == ["3", "9"]
                assert user["app_metadata"]["tickets"] == ["abc"]
                assert len(user["app_metadata"]["alertRules"]) == 2
                assert user["supporter"] == {
                    "active": False,
                    "activeUntil": None,
                    "adsEnabled": False,
                    "lifecycleState": "none",
                    "resolved": True,
                    "revision": "v1:0:2",
                }, user
                assert b"private-neighbor" not in body and b'"999"' not in body
                assert headers["cache-control"] == "no-store"
                assert headers["strict-transport-security"] == "max-age=15552000"
                assert (
                    sql(container, 'SELECT count(*) FROM "SupporterCustomers";') == "0"
                )
                assert (
                    sql(
                        container,
                        f"""SELECT ("appMetadata" ? 'alertRules')::text || '|' ||
                               ("appMetadata" ? 'alertSubscriptions')::text || '|' ||
                               ("appMetadata" ? 'subscribedTerminals')::text
                          FROM "UserSettings" WHERE "subject" = '{SUBJECT}';""",
                    )
                    == "true|false|false"
                )

                user_head = request(
                    port,
                    ca,
                    "HEAD",
                    "/api/user",
                    token=token,
                    proof=proofs["/api/user"]["HEAD"],
                )
                assert user_head[0] == 200 and not user_head[1]
                assert int(user_head[2]["content-length"]) == len(body)

                sql(
                    container,
                    f"""
                    INSERT INTO "UserTickets"
                      ("subject","ticketId","ticketData","sourceUpdatedAt","createdAt","updatedAt")
                    VALUES
                      ('{SUBJECT}','abc','{{}}'::jsonb,NOW(),NOW(),NOW()),
                      ('{SUBJECT}','keep','{{}}'::jsonb,NOW(),NOW(),NOW()),
                      ('{SUBJECT}','stale','{{}}'::jsonb,NOW(),NOW(),NOW()),
                      ('{OTHER_SUBJECT}','private-ticket','{{}}'::jsonb,NOW(),NOW(),NOW());
                    """,
                )
                updated = request(
                    port,
                    ca,
                    "POST",
                    "/api/user",
                    payload={
                        "app_metadata": {
                            "blocked": True,
                            "fcmToken": "fixture-token",
                            "tickets": [
                                "qr:https%3A%2F%2Ffixture.invalid%2Fticket%3FVisualID%3Dabc",
                                "keep",
                            ],
                        },
                        "blocked": True,
                        "favoriteRouteIds": ["10", "2", "10"],
                        "user_metadata": {"isAuthenticated": False},
                    },
                    token=token,
                    proof=proofs["/api/user"]["POST"],
                )
                assert updated[0] == 200, updated[:2]
                updated_user = json.loads(updated[1])["body"]
                assert updated_user["favoriteRouteIds"] == ["10", "2"]
                assert "fcmToken" not in updated_user["app_metadata"]
                assert updated_user["app_metadata"]["tickets"] == [
                    "qr:https%3A%2F%2Ffixture.invalid%2Fticket%3FVisualID%3Dabc",
                    "keep",
                ]
                assert "blocked" not in updated_user["app_metadata"]
                assert (
                    sql(
                        container,
                        f"""SELECT string_agg("ticketId", ',' ORDER BY "ticketId")
                          FROM "UserTickets" WHERE "subject" = '{SUBJECT}';""",
                    )
                    == "abc,keep"
                )
                assert (
                    sql(
                        container,
                        f"""SELECT string_agg("ticketId", ',' ORDER BY "ticketId")
                          FROM "UserTickets" WHERE "subject" = '{OTHER_SUBJECT}';""",
                    )
                    == "private-ticket"
                )
                # unauthenticated forgetting cannot mutate rows even with a valid key
                forget_path = "/api/tickets/keep"
                assert request(port, ca, "DELETE", forget_path)[0] == 401
                assert (
                    sql(
                        container,
                        """SELECT count(*) FROM "UserTickets" WHERE "ticketId"='keep';""",
                    )
                    == "1"
                )
                assert request(
                    port,
                    ca,
                    "DELETE",
                    forget_path,
                    token=token,
                    proof=proofs[forget_path]["DELETE"],
                )[:2] == (204, b"")
                assert (
                    sql(
                        container,
                        """SELECT count(*) FROM "UserTickets" WHERE "ticketId"='keep';""",
                    )
                    == "0"
                )
                assert (
                    sql(
                        container,
                        f"""SELECT "favoriteRouteIds"::text FROM "UserSettings"
                          WHERE "subject" = '{SUBJECT}';""",
                    )
                    == '["10", "2"]'
                )

                supporter_status, supporter_body, supporter_headers = request(
                    port,
                    ca,
                    "GET",
                    "/api/supporter",
                    token=token,
                    proof=proofs["/api/supporter"]["GET"],
                )
                assert supporter_status == 200, (supporter_status, supporter_body)
                supporter = json.loads(supporter_body)["body"]
                assert supporter == {
                    "active": False,
                    "activeUntil": None,
                    "adsEnabled": False,
                    "appUserId": supporter["appUserId"],
                    "checkoutAvailability": {
                        "android": False,
                        "ios": False,
                        "web": False,
                    },
                    "degradedCode": None,
                    "lastReconciledAt": None,
                    "lastVerifiedAt": None,
                    "lifecycleState": "none",
                    "resolved": True,
                    "revision": "v1:0:2",
                    "sources": [],
                    "supporterBadgeVisible": False,
                }
                assert supporter_headers["cache-control"] == "no-store"
                assert supporter_headers["x-robots-tag"] == (
                    "noindex, noarchive, nofollow"
                )
                customer_id = sql(
                    container,
                    f"""SELECT "id"::text FROM "SupporterCustomers"
                         WHERE "subject" = '{SUBJECT}';""",
                )
                assert customer_id == supporter["appUserId"]
                assert (
                    sql(container, 'SELECT count(*) FROM "SupporterCustomers";') == "1"
                )

                preference = request(
                    port,
                    ca,
                    "PUT",
                    "/api/supporter/preferences",
                    payload={"adsEnabled": True},
                    token=token,
                    proof=proofs["/api/supporter/preferences"]["PUT"],
                )
                assert preference[0] == 200, preference[:2]
                assert json.loads(preference[1])["body"]["adsEnabled"] is True
                assert (
                    sql(
                        container,
                        f"""SELECT "adsEnabled"::text || '|' ||
                                   "runtimeProjectionGeneration"::text
                              FROM "SupporterCustomers" WHERE "subject" = '{SUBJECT}';""",
                    )
                    == "true|1"
                )

                reconcile = request(
                    port,
                    ca,
                    "POST",
                    "/api/supporter/reconcile",
                    token=token,
                    proof=proofs["/api/supporter/reconcile"]["POST"],
                )
                assert reconcile[0] == 202, reconcile[:2]
                assert b'"verification":"pending"' in reconcile[1]

                management = request(
                    port,
                    ca,
                    "POST",
                    "/api/supporter/management",
                    token=token,
                    proof=proofs["/api/supporter/management"]["POST"],
                )
                assert management[0] == 500, management[:2]
                assert b'"internal_error"' in management[1]
                assert (
                    sql(container, 'SELECT count(*) FROM "ProviderActionWindows";')
                    == "0"
                )

                current_supporter = request(
                    port,
                    ca,
                    "GET",
                    "/api/supporter",
                    token=token,
                    proof=proofs["/api/supporter"]["GET"],
                )
                assert current_supporter[0] == 200

                supporter_head = request(
                    port,
                    ca,
                    "HEAD",
                    "/api/supporter",
                    token=token,
                    proof=proofs["/api/supporter"]["HEAD"],
                )
                assert supporter_head[0] == 200 and not supporter_head[1]
                assert int(supporter_head[2]["content-length"]) == len(
                    current_supporter[1]
                )
                assert (
                    sql(container, 'SELECT count(*) FROM "SupporterCustomers";') == "1"
                )

                sql(
                    container,
                    f"""
                    INSERT INTO "SupporterEntitlements"
                      ("customerId","providerProjectKey","environment",
                       "entitlementIdentifier","accessState","lifecycleState",
                       "activeUntil","lastVerifiedAt","lastReconciledAt","sourceCount",
                       "reconcileGeneration","createdAt","updatedAt")
                    VALUES
                      ('{customer_id}','revenuecat-primary','production',
                       'ferry_fyi_supporter','active','active','2030-01-01T00:00:00Z',
                       '2026-11-29T20:00:00Z','2026-11-29T19:59:00Z',1,1,NOW(),NOW());
                    INSERT INTO "SupporterEntitlements"
                      ("customerId","providerProjectKey","environment",
                       "entitlementIdentifier","accessState","lifecycleState",
                       "activeUntil","lastVerifiedAt","lastReconciledAt","sourceCount",
                       "reconcileGeneration","createdAt","updatedAt")
                    VALUES
                      ('{customer_id}','revenuecat-primary','sandbox',
                       'ferry_fyi_supporter','inactive','expired','2026-11-30T00:00:00Z',
                       '2026-12-01T20:00:00Z','2026-12-01T19:59:00Z',1,2,NOW(),NOW());
                    INSERT INTO "SupporterSubscriptions"
                      ("providerProjectKey","providerSubscriptionId","customerId","store",
                       "productIdentifier","planInterval","environment","lifecycleState",
                       "willRenew","startsAt","currentPeriodEndsAt","providerUpdatedAt",
                       "createdAt","updatedAt")
                    VALUES
                      ('revenuecat-primary','fixture-subscription','{customer_id}','app_store',
                       'supporter_monthly','month','production','active',TRUE,
                       '2026-01-01T00:00:00Z','2030-01-01T00:00:00Z',
                       '2026-11-29T20:00:00Z',NOW(),NOW());
                    """,
                )
                active = request(
                    port,
                    ca,
                    "GET",
                    "/api/supporter",
                    token=token,
                    proof=proofs["/api/supporter"]["GET"],
                )
                assert active[0] == 200, active[:2]
                active_body = json.loads(active[1])["body"]
                # newest verification can belong to another provider scope
                assert active_body["lastVerifiedAt"] == "2026-12-01T20:00:00.000Z"
                assert active_body["lastReconciledAt"] == "2026-12-01T19:59:00.000Z"
                assert active_body["active"] is True
                assert active_body["activeUntil"] == "2030-01-01T00:00:00.000Z"
                assert active_body["supporterBadgeVisible"] is True
                assert active_body["sources"] == [
                    {
                        "activeUntil": "2030-01-01T00:00:00.000Z",
                        "lifecycleState": "active",
                        "planInterval": "month",
                        "productIdentifier": "supporter_monthly",
                        "store": "app_store",
                        "willRenew": True,
                    }
                ]

                sql(
                    container,
                    f"""
                    INSERT INTO "FeatureFlagAllowlists"
                      ("name","subject","createdAt","updatedAt")
                    VALUES
                      ('leaderboards','{SUBJECT}',NOW(),NOW()),
                      ('automaticLeaderboardCheckins','{SUBJECT}',NOW(),NOW()),
                      ('leaderboards','{OTHER_SUBJECT}',NOW(),NOW());
                    INSERT INTO "LeaderboardProfiles"
                      ("subject","displayName","createdAt","updatedAt")
                    VALUES
                      ('{SUBJECT}','private account',NOW(),NOW()),
                      ('{OTHER_SUBJECT}','private neighbor',NOW(),NOW());
                    INSERT INTO "LeaderboardTerminalPresences"
                      ("subject","terminalId","createdAt","updatedAt")
                    VALUES ('{SUBJECT}','5',NOW(),NOW());
                    INSERT INTO "LeaderboardCheckins"
                      ("subject","kind","entityId","occurredAt","createdAt","updatedAt")
                    VALUES
                      ('{SUBJECT}','terminal','5',NOW(),NOW(),NOW()),
                      ('{OTHER_SUBJECT}','terminal','14',NOW(),NOW(),NOW());
                    """,
                )
                management_before = observed.count("/oauth/token")
                invalid_delete = request(
                    port,
                    ca,
                    "DELETE",
                    "/api/user",
                    payload={"confirmation": "delete"},
                    token=token,
                    proof=proofs["/api/user"]["DELETE"],
                )
                assert invalid_delete[0] == 400, invalid_delete[:2]
                assert b'"confirmation_required"' in invalid_delete[1]
                assert observed.count("/oauth/token") == management_before
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "UserSettings" WHERE "subject"='{SUBJECT}';""",
                    )
                    == "1"
                )

                billing_guard = request(
                    port,
                    ca,
                    "DELETE",
                    "/api/user",
                    payload={"confirmation": "DELETE"},
                    token=token,
                    proof=proofs["/api/user"]["DELETE"],
                )
                assert billing_guard[0] == 409, billing_guard[:2]
                assert (
                    b'"continuing_billing_acknowledgement_required"' in billing_guard[1]
                )
                assert observed.count("/oauth/token") == management_before
                assert (
                    sql(
                        container,
                        f"""SELECT "subject" FROM "SupporterCustomers" WHERE "id"='{customer_id}';""",
                    )
                    == SUBJECT
                )

                provider_failure = request(
                    port,
                    ca,
                    "DELETE",
                    "/api/user",
                    payload={
                        "confirmation": "DELETE",
                        "continuingBillingAcknowledged": True,
                    },
                    token=token,
                    proof=proofs["/api/user"]["DELETE"],
                )
                assert provider_failure[0] == 500, provider_failure[:2]
                assert b'"internal_error"' in provider_failure[1]
                assert observed.count("/oauth/token") == management_before + 1
                assert observed.count("/api/v2/users/auth0%7Cfixture-account") == 1
                assert (
                    sql(
                        container,
                        f"""SELECT "subject" FROM "SupporterCustomers" WHERE "id"='{customer_id}';""",
                    )
                    == SUBJECT
                )
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "UserSettings" WHERE "subject"='{SUBJECT}';""",
                    )
                    == "1"
                )
                assert (
                    sql(container, 'SELECT count(*) FROM "AdminSessionRevocations";')
                    == "0"
                )

                deleted = request(
                    port,
                    ca,
                    "DELETE",
                    "/api/user",
                    payload={
                        "confirmation": "DELETE",
                        "continuingBillingAcknowledged": True,
                    },
                    token=token,
                    proof=proofs["/api/user"]["DELETE"],
                )
                assert deleted[0] == 200, deleted[:2]
                assert json.loads(deleted[1])["body"] == {"status": "complete"}
                assert deleted[2]["cache-control"] == "no-store"
                assert observed.count("/oauth/token") == management_before + 2
                assert observed.count("/api/v2/users/auth0%7Cfixture-account") == 2
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "UserSettings" WHERE "subject"='{SUBJECT}';""",
                    )
                    == "0"
                )
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "UserTickets" WHERE "subject"='{SUBJECT}';""",
                    )
                    == "0"
                )
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "FeatureFlagAllowlists" WHERE "subject"='{SUBJECT}';""",
                    )
                    == "0"
                )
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
                assert sql(
                    container,
                    """SELECT "subject" FROM "LeaderboardCheckins" WHERE "entityId"='5';""",
                ).startswith("deleted:")
                assert (
                    sql(
                        container,
                        f"""SELECT ("subject" IS NULL)::text || '|' ||
                                   ("detachedAt" IS NOT NULL)::text || '|' ||
                                   "runtimeProjectionGeneration"::text
                              FROM "SupporterCustomers" WHERE "id"='{customer_id}';""",
                    )
                    == "true|true|2"
                )
                assert (
                    sql(
                        container,
                        """SELECT "serverPolicyGeneration" FROM "FeatureFlags"
                           WHERE "name"='automaticLeaderboardCheckins';""",
                    )
                    == "1"
                )
                assert (
                    sql(container, 'SELECT count(*) FROM "AdminSessionRevocations";')
                    == "1"
                )
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "UserSettings" WHERE "subject"='{OTHER_SUBJECT}';""",
                    )
                    == "1"
                )
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "LeaderboardCheckins" WHERE "subject"='{OTHER_SUBJECT}';""",
                    )
                    == "1"
                )

                wrong_proof = request(
                    port,
                    ca,
                    "GET",
                    "/api/user",
                    token=token,
                    proof=proofs["/api/supporter"]["GET"],
                )
                assert wrong_proof[0] == 401
                assert "invalid_dpop_proof" in wrong_proof[2]["www-authenticate"]

            assert observed.count(auth["DISCOVERY_PATH"]) == observed.count(
                auth["JWKS_PATH"]
            )
            assert observed.count(auth["DISCOVERY_PATH"]) >= 1
    check_bootstrap_deadline(binary)
    print(
        "Authenticated account HTTP: private normalization, typed update and ticket prune, "
        "no-allocation user summary, revocation-checked supporter allocation, preference commit, "
        "pending reconcile fallback, management rollback, active projection, exact-confirmation "
        "account deletion, billing guard, Auth0 binding, HEAD, and isolation passed"
    )


if __name__ == "__main__":
    raise SystemExit("supply a linked binary through check(binary)")
