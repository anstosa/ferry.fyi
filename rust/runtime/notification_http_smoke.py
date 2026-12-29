"""Exercise notification HTTP custody over fixture-only PostgreSQL and Firebase TLS."""

import base64
import gzip
import http.client
import json
import runpy
import secrets
import shutil
import ssl
import tempfile
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
PATH = "/api/notifications"
CAPABILITY = "X-Ferry-Notification-Capability"


def credential():
    """Generate one synthetic installation capability."""
    return base64.urlsafe_b64encode(secrets.token_bytes(32)).decode().rstrip("=")


def verify_replacement(request, sql, messages, identity, hint):
    """Re-prove the same capability and reject every delayed predecessor mutation."""
    installation = PATH + "/installation"
    account = PATH + "/account"
    registration = PATH + "/registration-challenges"
    device = credential()

    def verify(attempt):
        """Drive real setup transport and confirm its captured nonce once."""
        request("POST", registration, 202, payload=attempt, device=device)
        return request("POST", registration + "/confirm", 200, device=device,
                       payload={"attemptId": attempt["attemptId"], "nonce": messages[-1]["message"]["data"]["nonce"]})

    first = {"attemptId": str(uuid.uuid4()), "platform": "web", "target": "fixture-recreated-device"}
    original = verify(first)
    original_id = original["installationId"]
    sql(f'''UPDATE "NotificationInstallations" SET "expiresAt"=now()-interval '1 minute',
            "lastSeenAt"=now()-interval '2 minutes' WHERE id='{original_id}';
           UPDATE "NotificationRegistrationChallenges" SET "createdAt"=now()-interval '3 minutes',
            "consumedAt"=now()-interval '2 minutes 30 seconds',"expiresAt"=now()-interval '1 minute'
            WHERE id='{first["attemptId"]}';''')
    replacement = verify({**first, "attemptId": str(uuid.uuid4())})
    replacement_id = replacement["installationId"]
    assert replacement_id != original_id
    assert replacement["tokenRevision"] == replacement["bindingRevision"] == 1
    old_token = {"expectedInstallationId": original_id, "expectedTokenRevision": 1}
    old_binding = {"expectedInstallationId": original_id, "expectedBindingRevision": 1}
    stale = {"error": "conflict"}
    receipts = len(messages)
    assert request("POST", registration, 409, payload=first, device=device) == stale
    assert request("PUT", account, 409, payload=old_binding, device=device, identity=identity) == stale
    assert request("DELETE", account, 409, payload=old_binding, device=device) == stale
    assert request("PUT", installation, 409, payload={**old_token, "target": first["target"]}, device=device) == stale
    assert request("DELETE", installation, 409, payload=old_token, device=device) == stale
    assert request("POST", registration, 409, payload={**first, **old_token, "attemptId": str(uuid.uuid4())}, device=device) == stale
    assert request("PUT", PATH + "/current-trip", 409,
                   payload={**hint, "expectedInstallationId": original_id}, device=device) == stale
    assert len(messages) == receipts and request("GET", installation, 200, device=device) == replacement

    # fence an earlier initial bind even though the replacement is still unbound
    fence = {"expectedInstallationId": replacement_id, "expectedBindingRevision": 1}
    request("DELETE", account, 204, payload=fence, device=device)
    request("DELETE", account, 204, payload=fence, device=device)
    unbound = request("GET", installation, 200, device=device)
    assert unbound["bindingRevision"] == 2 and not unbound["accountBound"]
    assert request("PUT", account, 409, payload=fence, device=device, identity=identity) == stale
    assert request("DELETE", account, 409, payload={**fence, "expectedBindingRevision": 3}, device=device) == stale
    bound = request("PUT", account, 200, payload={**fence, "expectedBindingRevision": 2}, device=device, identity=identity)
    assert bound["bindingRevision"] == 3 and bound["accountBound"]
    assert request("DELETE", account, 409, payload=fence, device=device) == stale
    assert request("DELETE", account, 409, payload={**old_binding, "expectedBindingRevision": 3}, device=device) == stale
    assert request("GET", installation, 200, device=device) == bound


def check(binary: Path) -> None:
    """Run the actual dispatcher, request policy, SQL, and provider boundaries."""
    admin = runpy.run_path(str(HERE / "admin_http_smoke.py"))
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    node = shutil.which("node")
    assert node
    generated = admin["generate_fixture"](node)
    identities = generated["identities"]
    owner = identities[admin["OWNER_SUBJECT"]]
    rider = identities[admin["NONOWNER_SUBJECT"]]

    with (
        feature["database"](image_tag="postgres:16-bookworm", prepare=schema["migrate"]) as (container, dsn),
        tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-notification-http-") as temporary,
    ):
        root = Path(temporary)
        issuer = root / "issuer"
        application = root / "application"
        issuer.mkdir()
        application.mkdir()
        firebase_account = admin["firebase_service_account"](issuer)
        certificates(application)
        oauth_enabled = False

        def sql(statement):
            """Use only the owned disposable PostgreSQL connection."""
            return feature["sql"](container, statement)

        def provider_reply(payload):
            """Simulate a definitive rejection and an uncertain provider receipt."""
            target = payload["message"]["token"]
            if target == "fixture-retry-paused":
                sql('UPDATE "NotificationControls" SET paused=true WHERE key=\'global\'')
                return 503
            if target == "fixture-unknown-receipt":
                return None
            return 200

        def oauth_available():
            """Allow the loopback token exchange only after the failed setup test."""
            return oauth_enabled

        with (
            admin["issuer"](generated, issuer, firebase_reply=provider_reply,
                            oauth_available=oauth_available) as (issuer_port, provider_paths, messages),
            admin["application"](binary, dsn, issuer_port, issuer, application, firebase_account) as port,
        ):
            tls = ssl.create_default_context(cafile=str(application / "ca.crt"))
            capability = credential()
            source_ip = "127.0.0.1"

            def request(method, target, status, *, payload=None, device=capability, identity=None, extra=None):
                """Call one physical route and return only the private response body."""
                headers = {"Host": "ferry.fyi"}
                if device is not None:
                    headers[CAPABILITY] = device
                if identity:
                    headers["Authorization"] = "DPoP " + identity["token"]
                    headers["DPoP"] = identity["proofs"][f"{method} {target}"]
                body = None
                if payload is not None:
                    body = payload if isinstance(payload, bytes) else json.dumps(payload).encode()
                    headers["Content-Type"] = "application/json"
                headers.update(extra or {})
                conn = http.client.HTTPSConnection(
                    "127.0.0.1", port, context=tls, timeout=12, source_address=(source_ip, 0)
                )
                try:
                    conn.request(method, target, body=body, headers=headers)
                    response = conn.getresponse()
                    output = response.read()
                    assert response.status == status, (method, target, response.status, status, output[:400])
                    if method != "OPTIONS":
                        assert response.getheader("Cache-Control") == "no-store"
                    if not output:
                        return None
                    envelope = json.loads(output)
                    return envelope["body"]
                finally:
                    conn.close()

            registration = PATH + "/registration-challenges"
            confirm = registration + "/confirm"
            installation = PATH + "/installation"
            account = PATH + "/account"
            current_trip = PATH + "/current-trip"
            starting = {"attemptId": str(uuid.uuid4()), "platform": "android", "target": "fixture-device-target"}

            def refused(error, response):
                """Require the typed original cooldown only for an exact known no-send."""
                assert response == {"error": error, "proofDisposition": "not-submitted",
                                    "retryAtMs": response["retryAtMs"]}
                assert int(time.time() * 1000) < response["retryAtMs"] <= int(time.time() * 1000) + 120_000
                return response

            # oauth rejection consumes rate budget without fcm admission or false pending replay
            source_ip = "127.0.0.4"
            no_oauth = {"attemptId": str(uuid.uuid4()), "platform": "web", "target": "fixture-oauth-unavailable"}
            no_oauth_device = credential()
            failed_oauth = refused("unavailable", request("POST", registration, 503, payload=no_oauth, device=no_oauth_device))
            oauth_enabled = True
            assert request("POST", registration, 503, payload=no_oauth, device=no_oauth_device) == failed_oauth
            assert provider_paths.count("/token") == 1 and not messages
            assert sql('SELECT sum(count) FROM "ProviderActionWindows" WHERE action=\'notification-registration-proof\'') == "2"
            source_ip = "127.0.0.1"
            assert request("GET", installation, 401, device=None) == {"error": "unauthorized"}
            assert request("GET", installation, 200) == {"status": "unregistered"}
            assert request("PUT", account, 401, payload={"expectedBindingRevision": 1}) == {"error": "unauthorized"}
            request("POST", registration, 403, payload=starting, extra={"Origin": "https://foreign.invalid"})
            request("OPTIONS", account, 403, extra={
                "Origin": "https://foreign.invalid",
                "Access-Control-Request-Method": "PUT",
                "Access-Control-Request-Headers": CAPABILITY,
            })
            assert request("POST", registration, 400, payload={**starting, "title": "forged"}) == {"error": "invalid_request"}
            assert request("POST", registration, 413, payload={**starting, "target": "T" * 8192}) is None
            assert request("POST", registration, 415, payload=gzip.compress(json.dumps(starting).encode()),
                           extra={"Content-Encoding": "gzip"}) == {"error": "unsupported_media_type"}
            assert messages == []

            pending = {"status": "pending", "attemptId": starting["attemptId"]}
            assert request("POST", registration, 202, payload=starting) == pending
            assert request("POST", registration, 202, payload=starting) == pending
            assert len(messages) == 1
            message = messages[0]["message"]
            assert message["token"] == starting["target"]
            data = message["data"]
            assert data == {
                "attemptId": starting["attemptId"],
                "body": "Ferry FYI is verifying that this device can receive notifications.",
                "nonce": data["nonce"],
                "title": "Set up Ferry FYI notifications",
                "type": "notification-registration-proof",
                "url": "/",
            }
            assert message["notification"] == {"body": data["body"], "title": data["title"]}
            assert 0 < int(message["android"]["ttl"].removesuffix("s")) <= 120
            assert request("GET", installation, 200) == {"status": "unregistered"}
            assert request("POST", confirm, 404, payload={"attemptId": starting["attemptId"], "nonce": credential()}) == {"error": "not_found"}
            assert request("POST", confirm, 404, payload={"attemptId": starting["attemptId"], "nonce": data["nonce"]}, device=credential()) == {"error": "not_found"}
            receipt = {"attemptId": starting["attemptId"], "nonce": data["nonce"]}
            ready = request("POST", confirm, 200, payload=receipt)
            assert ready["accountBound"] is False
            assert ready["tokenRevision"] == ready["bindingRevision"] == 1
            assert set(ready) == {"accountBound", "bindingRevision", "expiresAtMs", "installationId", "status", "tokenRevision"}
            assert request("POST", confirm, 404, payload=receipt) == {"error": "not_found"}
            assert request("POST", registration, 200, payload=starting) == ready
            assert request("HEAD", installation, 200) is None
            assert request("GET", installation, 200, device=credential()) == {"status": "unregistered"}
            generation = {"expectedInstallationId": ready["installationId"]}
            token_revision = {**generation, "expectedTokenRevision": 1}
            assert request("PUT", installation, 400, payload={"expectedTokenRevision": 1, "target": starting["target"]}) == {"error": "invalid_request"}
            assert request("PUT", installation, 409, payload={**token_revision, "target": "unproven"}) == {"error": "conflict"}
            assert request("PUT", installation, 200, payload={**token_revision, "target": starting["target"]})["tokenRevision"] == 1

            # permit elapsed challenges to be retired without extending the anonymous permission
            sql('UPDATE "NotificationRegistrationChallenges" SET "createdAt"=now()-interval \'3 minutes\', "consumedAt"=now()-interval \'2 minutes 30 seconds\', "expiresAt"=now()-interval \'1 minute\' WHERE "consumedAt" IS NOT NULL')
            rotation = {"attemptId": str(uuid.uuid4()), "platform": "android", "target": "fixture-device-rotated", **token_revision}
            assert request("POST", registration, 400, payload={key: value for key, value in rotation.items()
                                                                if key != "expectedInstallationId"}) == {"error": "invalid_request"}
            sql('UPDATE "NotificationControls" SET paused=true WHERE key=\'global\'')
            paused = {"attemptId": str(uuid.uuid4()), "platform": "web", "target": "fixture-device-paused"}
            paused_device = credential()
            paused_proof = refused("paused", request("POST", registration, 503, payload=paused, device=paused_device))
            assert len(messages) == 1
            sql('UPDATE "NotificationControls" SET paused=false WHERE key=\'global\'')
            assert request("POST", registration, 503, payload=paused, device=paused_device) == paused_proof
            assert request("POST", registration, 429, payload={**paused, "attemptId": str(uuid.uuid4())},
                           device=paused_device) == {"error": "rate_limited"}
            request("POST", registration, 202, payload=rotation)
            rotated = request("POST", confirm, 200, payload={"attemptId": rotation["attemptId"], "nonce": messages[1]["message"]["data"]["nonce"]})
            assert rotated["installationId"] == ready["installationId"]
            assert rotated["tokenRevision"] == 2
            assert request("DELETE", installation, 409, payload=token_revision) == {"error": "conflict"}

            hint = {**generation, "vesselId": "1", "departureTerminalId": "7", "arrivalTerminalId": "3", "departedAt": int(time.time()) - 30}
            assert request("PUT", current_trip, 400, payload={**hint, "latitude": 0}) == {"error": "invalid_request"}
            assert request("PUT", current_trip, 409, payload=hint) == {"error": "trip_unavailable"}

            # add an independent trip to verify account and trip custody stay separate
            trip_id = str(uuid.uuid4())
            device_id = ready["installationId"]
            sql(f"""INSERT INTO "NotificationCurrentTrips"
                (id,"installationId","crossingKey","serviceDate","scheduledDepartureAt","vesselId",
                 "departureTerminalId","arrivalTerminalId","departedAt","lastUnderwaySourceAt","expiresAt")
                VALUES ('{trip_id}','{device_id}','fixture:7:3:1',current_date,now(),'1','7','3',
                  now()-interval '1 minute',now(),now()+interval '1 hour')""")
            request("DELETE", current_trip, 204, payload={"tripId": trip_id}, device=credential())
            assert sql(f'SELECT count(*) FROM "NotificationCurrentTrips" WHERE id=\'{trip_id}\'') == "1"

            # use a second loopback source for the independent account flow
            source_ip = "127.0.0.2"
            bound = request("PUT", account, 200, payload={**generation, "expectedBindingRevision": 1}, identity=rider)
            assert bound["accountBound"] and bound["bindingRevision"] == 2
            assert request("DELETE", account, 409, payload={**generation, "expectedBindingRevision": 1}) == {"error": "conflict"}
            exact = {"channels": ["sailing-updates"], "date": "2026-12-28", "daysOfWeek": [1],
                     "endTime": "11:00", "id": "notification-fixture-exact", "routeKey": "3:7",
                     "startTime": "11:00", "terminalIds": ["7"]}
            request("POST", "/api/user", 200, payload={"app_metadata": {"alertRules": [exact], "fcmToken": "unproven"}}, identity=rider)
            assert sql('SELECT count(*) FROM "NotificationFollowRuleRevisions"') == "1"
            assert sql('SELECT count(*) FROM "UserSettings" WHERE "appMetadata" ? \'fcmToken\'') == "0"
            request("POST", "/api/user", 200, payload={"app_metadata": {"alertRules": []}}, identity=rider)
            assert sql('SELECT count(*) FROM "NotificationFollowRuleRevisions"') == "0"

            request("DELETE", account, 204, payload={**generation, "expectedBindingRevision": 2})
            assert request("GET", installation, 200)["accountBound"] is False
            assert sql(f'SELECT count(*) FROM "NotificationCurrentTrips" WHERE id=\'{trip_id}\'') == "1"
            request("DELETE", account, 204, payload={**generation, "expectedBindingRevision": 2})
            rebound = request("PUT", account, 200, payload={**generation, "expectedBindingRevision": 3}, identity=rider)
            assert rebound["bindingRevision"] == 4
            force = "/api/admin/users/auth0%7Cfixture-nonowner/force-sign-out"
            force_target = "user:auth0|fixture-nonowner"
            request("POST", force, 200, identity=owner, payload={
                "action": "force-sign-out", "target": force_target,
                "confirmation": f"CONFIRM force-sign-out {force_target}",
            })
            assert request("GET", installation, 200)["accountBound"] is False
            assert request("PUT", account, 401, payload={**generation, "expectedBindingRevision": 5}, identity=rider) == {"error": "unauthorized"}
            assert sql(f'SELECT count(*) FROM "NotificationCurrentTrips" WHERE id=\'{trip_id}\'') == "1"
            request("DELETE", current_trip, 204, payload={"tripId": trip_id})
            request("DELETE", installation, 204, payload={**generation, "expectedTokenRevision": 2})
            request("DELETE", installation, 204, payload={**generation, "expectedTokenRevision": 2})
            assert request("GET", installation, 200) == {"status": "unregistered"}
            # erase a separate account's bound device and its trip
            deletion_target = "user:auth0|fixture-subject"
            deletion_path = "/api/admin/users/auth0%7Cfixture-subject"
            sql('''INSERT INTO "UserSettings"
                  (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
                VALUES ('auth0|fixture-subject','{}','[]',now(),now());
                WITH device AS (
                  INSERT INTO "NotificationInstallations"
                    ("capabilityDigest",platform,"providerProject","targetKind",target,subject,"lastSeenAt","expiresAt")
                  VALUES (repeat('a',64),'web','ferry-fixture','fcm-token','fixture-delete-device',
                    'auth0|fixture-subject',now(),now()+interval '1 day') RETURNING id
                ) INSERT INTO "NotificationCurrentTrips"
                  ("installationId","crossingKey","serviceDate","scheduledDepartureAt","vesselId",
                   "departureTerminalId","arrivalTerminalId","departedAt","lastUnderwaySourceAt","expiresAt")
                SELECT id,'fixture:7:3:2',current_date,now(),'1','7','3',
                  now()-interval '1 minute',now(),now()+interval '1 hour' FROM device''')
            request("DELETE", deletion_path, 200, identity=owner, payload={
                "action": "delete-user-data", "target": deletion_target,
                "confirmation": f"CONFIRM delete-user-data {deletion_target}",
            })
            assert sql('SELECT count(*) FROM "NotificationInstallations"') == "0"
            assert sql('SELECT count(*) FROM "NotificationCurrentTrips"') == "0"
            assert len(messages) == 2

            # a transient provider refusal must recheck pause before another submission
            source_ip = "127.0.0.3"
            retry = {"attemptId": str(uuid.uuid4()), "platform": "ios", "target": "fixture-retry-paused"}
            retry_device = credential()
            stopped_retry = refused("paused", request("POST", registration, 503, payload=retry, device=retry_device))
            assert len(messages) == 3
            sql('UPDATE "NotificationControls" SET paused=false WHERE key=\'global\'')
            assert request("POST", registration, 503, payload=retry, device=retry_device) == stopped_retry
            assert len(messages) == 3
            # observed possession supersedes a no-send settlement from the final retry gate
            won = request("POST", confirm, 200, device=retry_device, payload={
                "attemptId": retry["attemptId"], "nonce": messages[-1]["message"]["data"]["nonce"]
            })
            assert request("POST", registration, 200, payload=retry, device=retry_device) == won
            assert len(messages) == 3

            # an ambiguous transport receipt remains confirmable without physical replay
            unknown = {"attemptId": str(uuid.uuid4()), "platform": "web", "target": "fixture-unknown-receipt"}
            unknown_device = credential()
            assert request("POST", registration, 202, payload=unknown, device=unknown_device) == {
                "status": "pending", "attemptId": unknown["attemptId"],
            }
            assert len(messages) == 4

            # replay of the unknown attempt neither resends nor changes its typed pending result
            assert request("POST", registration, 202, payload=unknown, device=unknown_device) == {
                "status": "pending", "attemptId": unknown["attemptId"]
            }
            unknown_receipt = {"attemptId": unknown["attemptId"], "nonce": messages[-1]["message"]["data"]["nonce"]}
            unknown_ready = request("POST", confirm, 200, payload=unknown_receipt, device=unknown_device)
            assert unknown_ready["status"] == "ready"
            assert request("POST", registration, 200, payload=unknown, device=unknown_device) == unknown_ready
            assert len(messages) == 4

            # a new proof after the recorded cooldown can recover the oauth outage
            source_ip = "127.0.0.5"
            sql(f'''UPDATE "NotificationRegistrationChallenges" SET "createdAt"=now()-interval '3 minutes',
                    "expiresAt"=now()-interval '1 minute' WHERE id='{no_oauth["attemptId"]}' ''')
            recovery = {**no_oauth, "attemptId": str(uuid.uuid4())}
            request("POST", registration, 202, payload=recovery, device=no_oauth_device)
            recovered = request("POST", confirm, 200, device=no_oauth_device,
                                payload={"attemptId": recovery["attemptId"], "nonce": messages[-1]["message"]["data"]["nonce"]})
            assert recovered["tokenRevision"] == 1 and len(messages) == 5

            verify_replacement(request, sql, messages, owner, hint)

    print("Notification HTTP: capability, proof, rotation, physical retry pause, uncertain receipt, account/rule revisions, sign-out, erasure, and independent trip custody passed")


if __name__ == "__main__":
    raise SystemExit("call check(binary) from the runtime verification harness")
