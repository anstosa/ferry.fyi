"""Drive committed WSF replacement, rider stop and pause through real final custody."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import contextlib
import http.client
import http.server
import json
from pathlib import Path
import runpy
import secrets
import ssl
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlsplit
import uuid

HERE = Path(__file__).resolve().parent
CASES = (
    "prepare-policy", "prepare-tls", "pause-tls", "arrival-next", "arrival-next-stop", "arrival-stop",
    "mixed", "enrollment-source", "proof-turn", "late-detector", "arrival-before-expansion",
    "arrival-before-expansion-stop", "proof-priority", "rotate-pending", "rotate-retry",
    "rotate-claimed", "arrival-rotate", "rotate-explicit", "cancel-explicit", "cancel-mixed",
    "ttl-automatic", "ttl-mixed", "rotate-rejected-phase", "rotate-rejected-account"
)
POLICY_LATCH = 938165341


@contextlib.contextmanager
def provider_server(handler, tls):
    """Negotiate TLS on worker threads so a held FCM session never holds the WSF listener."""
    class ProviderFixtureServer(http.server.ThreadingHTTPServer):
        def handle_error(self, request, client_address):
            """A denied provider request closes its negotiated socket without a message."""
            if isinstance(sys.exception(), (ConnectionResetError, ssl.SSLEOFError)):
                return
            super().handle_error(request, client_address)

    with ProviderFixtureServer(("127.0.0.1", 0), handler) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            yield server.server_port
        finally:
            server.shutdown()
            worker.join(timeout=4)
            assert not worker.is_alive()


@contextlib.contextmanager
def sql_latch(feature, container, statement):
    """Keep one marked fixture transaction open until the witness settles."""
    args = feature["docker_command"]("exec", "-i", container, "psql", "-X", "-qAt", "-v", "ON_ERROR_STOP=1", "-U", "postgres", "-d", "fixture")
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True) as process:
        try:
            process.stdin.write(f"BEGIN; {statement}; SELECT 'fixture-held';\n")
            process.stdin.flush()
            while (line := process.stdout.readline()) and line.strip() != "fixture-held":
                pass
            assert line
            yield
        finally:
            process.stdin.close()
            assert process.wait(timeout=5) == 0


def check(binary, scenario):
    """Qualify one interleaving with a fresh marked database and isolated providers."""
    fixture = runpy.run_path(str(HERE / "notification_flow_smoke.py"))
    admin = runpy.run_path(str(HERE / "admin_http_smoke.py"))
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    transport = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    source = runpy.run_path(str(HERE / "wsf_provider_smoke.py"))
    cancelled_capacity = runpy.run_path(str(HERE / "wsf_notification_smoke.py"))["cancelled_capacity"]
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    request, wait, wsf_date = fixture["request"], fixture["wait_for"], fixture["wsf_date"]
    arrival = scenario.startswith("arrival-")
    phase = "arrived" if arrival else "prepare-disembark"
    newer = threading.Event()
    cancelled = threading.Event()
    armed, held, release = threading.Event(), threading.Event(), threading.Event()
    reject_setup, retried_setup = threading.Event(), threading.Event()
    freeze_source, source_released, source_blocked = threading.Event(), threading.Event(), threading.Event()
    burst_held, burst_released = threading.Event(), threading.Event()
    wire_order = []
    phase_targets = []
    wire_phases = []
    wire_account = []
    reject_phase = threading.Event()

    def hold_fcm_handshake(_socket, hostname, _context):
        """Hold one FCM TLS handshake before any application request can be received."""
        if hostname == "fcm.googleapis.com" and armed.is_set():
            armed.clear()
            held.set()
            if not release.wait(4):
                return ssl.ALERT_DESCRIPTION_INTERNAL_ERROR
        return None

    with (
        tempfile.TemporaryDirectory(prefix="ferry-notification-source-", dir="/dev/shm") as temporary,
        feature["database"](image_tag="postgres:16-bookworm", prepare=schema["migrate"]) as (container, dsn)
    ):
        def sql(statement):
            """Use only the verified disposable container for fixture SQL."""
            return feature["sql"](container, statement)

        marker = "SELECT shobj_description(oid,'pg_database') FROM pg_database WHERE datname=current_database()"
        assert sql(marker) == "ferry-runtime-disposable-v1"
        root = Path(temporary)
        provider, listener = root / "provider", root / "listener"
        provider.mkdir(mode=0o700)
        listener.mkdir(mode=0o700)
        account = admin["firebase_service_account"](provider)
        certificates(provider, "DNS:www.wsdot.wa.gov,DNS:oauth2.googleapis.com,DNS:fcm.googleapis.com,DNS:fixture-auth0.invalid")
        certificates(listener)
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(provider / "server.crt", provider / "server.key")
        tls.set_alpn_protocols(["http/1.1"])
        tls.set_servername_callback(hold_fcm_handshake)
        places = json.loads((HERE.parent.parent / "shared/data/wsf-core.json").read_text())["terminals"]
        flow = fixture["Flow"](places, True)
        # exact follow rules identify a scheduled minute
        flow.scheduled = flow.scheduled // 60 * 60
        flow.departed = flow.scheduled + 7
        # the arrival-positive fixture uses a genuinely subsequent departure timestamp
        departure = int(time.time()) + 14 if arrival else flow.scheduled + 60
        base = fixture["providers"](flow, provider, admin, transport, json.loads(source["verbose_vessel"]("Chimacum")))

        class RetrySetup(Exception):
            """Return a known transient result for only the secondary synthetic device."""

        class FixtureReply(Exception):
            """Finish a synthetic provider request with the selected status."""

        class PublicSource(base):
            def payload(self):
                """Allow one fixed setup destination to retry while a phase is due."""
                payload = super().payload()
                if self.headers.get("Host") == "fcm.googleapis.com":
                    message = json.loads(payload)["message"]
                    target = message.get("token")
                    data = message.get("data", {})
                    if target.startswith("fixture-burst-"):
                        assert self.headers.get("Authorization") == "Bearer fixture-flow-oauth"
                        with flow.lock:
                            wire_order.append(target)
                            assert burst_released.is_set() or len(wire_order) == 1
                        burst_held.set()
                        assert burst_released.wait(4), "fixture burst was not released"
                        raise FixtureReply(200)
                    if data.get("phase"):
                        with flow.lock:
                            wire_phases.append((time.time(), message))
                    if scenario == "rotate-rejected-account" and data.get("title", "").endswith("has cancellations"):
                        with flow.lock:
                            wire_account.append(target)
                        raise FixtureReply(404 if target == fixture["TARGETS"]["detector"] else 200)
                    if data.get("phase") and ("rotate" in scenario or scenario == "proof-priority"):
                        with flow.lock:
                            wire_order.append(data["phase"])
                            phase_targets.append(target)
                        if reject_phase.is_set():
                            reject_phase.clear()
                            if scenario == "rotate-rejected-phase":
                                raise FixtureReply(404)
                            set_pause(sql, True)
                            raise FixtureReply(429)
                        if "rotate" in scenario:
                            raise FixtureReply(200)
                    if target == fixture["TARGETS"]["other"] and reject_setup.is_set():
                        retried_setup.set()
                        raise RetrySetup
                return payload

            def do_POST(self):
                """Keep setup retry receipts separate from provider acceptance."""
                try:
                    return super().do_POST()
                except RetrySetup:
                    return self.send_error(429)
                except FixtureReply as reply:
                    if reply.args[0] == 200:
                        return self.json({"name": "projects/ferry-fixture/messages/fixture-turn"})
                    if reply.args[0] == 404:
                        body = json.dumps({"error": {"details": [{
                            "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
                            "errorCode": "UNREGISTERED"
                        }]}}).encode()
                        self.send_response(404)
                        self.send_header("Content-Type", "application/json")
                        self.send_header("Content-Length", str(len(body)))
                        self.end_headers()
                        self.wfile.write(body)
                        return None
                    return self.send_error(reply.args[0])

            def json(self, payload):
                """Publish a second unique schedule slot on the same vessel and directed route."""
                if self.command == "GET" and urlsplit(self.path).path.endswith(f"/schedule/{flow.service_date}/7/3"):
                    times = payload["TerminalCombos"][0]["Times"]
                    times.append({**times[0], "DepartingTime": wsf_date(departure), "ArrivingTime": wsf_date(departure + 1200)})
                return super().json(payload)

            def do_GET(self):
                """Advance the real WSF actor using only a fresh public vessel sample."""
                if cancelled.is_set() and urlsplit(self.path).path.endswith("/terminalsailingspace"):
                    slot = departure if scenario == "rotate-rejected-account" else flow.scheduled
                    return self.json(cancelled_capacity(wsf_date(slot)))
                if self.headers.get("Host") == "www.wsdot.wa.gov" and urlsplit(self.path).path.endswith("/vessellocations"):
                    # hold subsequent refreshes until the late detector has received its phase
                    if freeze_source.is_set():
                        source_blocked.set()
                        if not source_released.wait(12):
                            return self.send_error(503)
                    # retain the near eta while each rotation observation carries a fresh source time
                    if "rotate" in scenario:
                        with flow.lock:
                            if flow.state == "near" and flow.sample is not None:
                                flow.sample = (time.time() - 0.015, flow.sample[1])
                if self.headers.get("Host") == "www.wsdot.wa.gov" and newer.is_set() and urlsplit(self.path).path.endswith("/vessellocations"):
                    return self.json([{
                        "VesselID": 74, "DepartingTerminalID": 7, "ArrivingTerminalID": 3,
                        "AtDock": False, "InService": True, "Latitude": flow.midway["latitude"],
                        "Longitude": flow.midway["longitude"], "Heading": 270, "Speed": 15,
                        "Eta": wsf_date(time.time() + 1200), "LeftDock": wsf_date(departure),
                        "ScheduledDeparture": wsf_date(departure), "TimeStamp": wsf_date(time.time() - 0.04)
                    }])
                return super().do_GET()

        with (
            provider_server(PublicSource, tls) as provider_port,
            fixture["application"](binary, dsn, provider_port, provider, listener, account, sql) as port,
            fixture["relay"](root, port, listener / "ca.crt", flow) as socket
        ):
            capability = secrets.token_urlsafe(32)
            attempt = str(uuid.uuid4())
            request(socket, "POST", fixture["START"], 202,
                    {"attemptId": attempt, "platform": "web", "target": fixture["TARGETS"]["detector"]}, capability)
            proof = request(socket, "GET", "/fixture/receipts")["receipts"][0]["envelope"]["data"]
            ready = request(socket, "POST", fixture["CONFIRM"], 200,
                            {"attemptId": attempt, "nonce": proof["nonce"]}, capability)["body"]

            def enroll(expected=200):
                """Wait for one actual coherent underway publication and its directed schedule."""
                vessel = request(socket, "GET", "/api/vessels")["body"].get("74")
                if not vessel or not vessel.get("departedTime"):
                    return None
                try:
                    result = request(socket, "PUT", fixture["TRIP"], expected, {
                        "expectedInstallationId": ready["installationId"], "vesselId": "74",
                        "departureTerminalId": "7", "arrivalTerminalId": "3", "departedAt": int(vessel["departedTime"])
                    }, capability)
                except AssertionError as error:
                    if "status 409" not in str(error):
                        raise
                    return None
                return result["body"]["tripId"] if expected == 200 else result["body"]["error"]

            if scenario == "late-detector":
                # the next public sample would arrive after the original short window
                with flow.lock:
                    flow.state, flow.sample = "near", (time.time() - 0.04, int(time.time()) + 5)
                try:
                    wait(lambda: sql('SELECT count(*) FROM "NotificationDuePhases"') == "1", "public phase was not staged", 4)
                    freeze_source.set()
                    wait(source_blocked.is_set, "another refresh was not held before enrollment", 4)
                    with flow.lock:
                        published = flow.samples
                    assert sql('SELECT count(*) FROM "NotificationCurrentTrips"') == "0"
                    assert sql('SELECT "explicitEligible" AND "automaticEligible" FROM "NotificationDuePhases"') == "t"
                    deadline = sql('SELECT "expiresAt" FROM "NotificationDuePhases"')
                    wait(enroll, "the first detector could not enroll", 4)
                    wait(lambda: sql('SELECT state FROM "NotificationDeliveryIntents"') == "accepted", "first detector missed the staged phase", 4)
                    assert sql('SELECT "expiresAt" FROM "NotificationDeliveryIntents"') == deadline
                    with flow.lock:
                        assert flow.samples == published
                    assert sum(row["envelope"]["data"].get("phase") == phase for row in request(socket, "GET", "/fixture/receipts")["receipts"]) == 1
                finally:
                    source_released.set()
                print("Notification source fixture late-detector: enrolled and sent once without a second vessel refresh")
                return

            trip = wait(enroll, "actual fixture crossing could not enroll", 6)
            assert flow.enrolled
            joined_cases = {"mixed", "cancel-mixed", "ttl-mixed"}
            # a real exact follow shares the auto claim in the mixed-origin case
            if scenario in joined_cases | {"cancel-explicit"}:
                install_follow(sql, ready["installationId"], flow.scheduled)
            if scenario == "cancel-explicit":
                stop_trip(port, listener / "ca.crt", capability, trip)
            if arrival or scenario in joined_cases | {"cancel-explicit", "ttl-automatic"}:
                set_pause(sql, True)
            if scenario in {"prepare-policy", "mixed"}:
                sql(f'''
                CREATE FUNCTION fixture_hold_policy() RETURNS trigger LANGUAGE plpgsql AS $$
                BEGIN
                  IF EXISTS (SELECT 1 FROM "NotificationDeliveryIntents" WHERE state='admitted') THEN
                    PERFORM pg_advisory_xact_lock({POLICY_LATCH});
                  END IF;
                  RETURN NEW;
                END $$;
                CREATE TRIGGER fixture_hold_policy BEFORE INSERT ON "NotificationControls"
                  FOR EACH ROW EXECUTE FUNCTION fixture_hold_policy();
                ''')

            def lifecycle():
                """Expose only the phase receipts for the synthetic detector, never its setup nonce."""
                return [row for row in request(socket, "GET", "/fixture/receipts")["receipts"]
                        if row["envelope"]["data"].get("phase") == phase]

            def state():
                """Observe current durable state and count only physical attempts."""
                return sql('SELECT state || \'|\' || "attemptCount" FROM "NotificationDeliveryIntents"')

            def burst_proof(index):
                """Admit a distinct ordinary proof at the actual registration HTTP entry point."""
                return request(socket, "POST", fixture["START"], 202, {
                    "attemptId": str(uuid.uuid4()), "platform": "web", "target": f"fixture-burst-{index}"
                }, secrets.token_urlsafe(32))

            def advance():
                """Require the real source transaction to settle independently of final transport."""
                newer.set()
                query = f'''SELECT EXISTS (SELECT 1 FROM "NotificationTripSourceEvidence"
                    WHERE kind='newer' AND key='74' AND "sourceAt"=to_timestamp({departure}))'''
                wait(lambda: sql(query) == "t", "newer fixture departure did not commit", 2)

            def custody_held():
                """Make sure the race begins after exact device/intent custody."""
                assert state() == "admitted|1" and not lifecycle()
                assert sql('SELECT count(*) FROM (SELECT id FROM "NotificationDeliveryIntents" FOR UPDATE SKIP LOCKED) available') == "0"

            def start_rotation():
                """Deliver the replacement proof before any old-target failure."""
                replacement = str(uuid.uuid4())
                target = fixture["TARGETS"]["other"]
                set_pause(sql, False)
                # model elapsed proof cooldown without changing the installation
                sql(f'''UPDATE "NotificationRegistrationChallenges" SET "createdAt"=now()-interval '3 minutes',
                  "consumedAt"=now()-interval '2 minutes',"expiresAt"=now()-interval '1 minute'
                  WHERE id='{attempt}' AND "consumedAt" IS NOT NULL''')
                request(socket, "POST", fixture["START"], 202, {
                    "attemptId": replacement, "platform": "web", "target": target,
                    "expectedInstallationId": ready["installationId"], "expectedTokenRevision": ready["tokenRevision"]
                }, capability)
                nonce = next(row["envelope"]["data"]["nonce"] for row in request(socket, "GET", "/fixture/receipts")["receipts"]
                             if row["envelope"]["data"].get("attemptId") == replacement)
                return replacement, target, nonce

            if scenario.startswith("rotate-rejected-"):
                # keep terminal and cold-admitted work present on the rejected generation
                seed_terminal_phases(sql, trip)
                terminal_rows = '''SELECT id,state,"attemptCount","expectedTokenRevision","expiresAt"
                    FROM "NotificationDeliveryIntents" WHERE "crossingKey" LIKE 'fixture-terminal:%' ORDER BY "crossingKey"'''
                wait(lambda: sql('''SELECT state FROM "NotificationDeliveryIntents" WHERE "crossingKey"='fixture-terminal:cold' ''') == "unknown",
                     "cold admission did not become unknown before rotation")
                terminal_before = sql(terminal_rows)
                old_target = fixture["TARGETS"]["detector"]
                installation = fixture["INSTALLATION"]
                if scenario == "rotate-rejected-account":
                    install_cancellation_consent(sql, ready["installationId"])
                replacement, target, nonce = start_rotation()
                current = request(socket, "GET", installation, 200, capability=capability)["body"]
                assert current["status"] == "ready"
                if scenario == "rotate-rejected-phase":
                    reject_phase.set()
                    flow.qualify("near", 0.04)
                else:
                    # stage an independent ready phase before the account provider rejection
                    set_pause(sql, True)
                    flow.qualify("near", 0.04)
                    pending_phase = f'''FROM "NotificationDeliveryIntents" WHERE "tripId"='{trip}' AND phase='prepare-disembark' '''
                    wait(lambda: sql('SELECT state ' + pending_phase) == "pending", "account rejection lacks a preceding pending phase")
                    sql(f'''UPDATE "NotificationDeliveryIntents" SET "retryAt"=now()+interval '30 seconds'
                        WHERE "tripId"='{trip}' AND phase='prepare-disembark' AND state='pending' ''')
                    pending_snapshot = 'SELECT id,"expiresAt","retryAt","attemptCount" ' + pending_phase
                    pending_before = sql(pending_snapshot)
                    set_pause(sql, False)
                    # the separate scheduled crossing generates a real account cancellation
                    cancelled.set()
                wait(lambda: request(socket, "GET", installation, 200, capability=capability)["body"]["status"] == "target-rejected",
                     "the permanent provider response did not quarantine the target")
                assert request(socket, "GET", installation, 200, capability=capability)["body"] == {
                    **current, "status": "target-rejected"
                }
                assert sql(f'''SELECT count(*) FROM "NotificationRegistrationChallenges" WHERE id='{replacement}'
                   AND "consumedAt" IS NULL AND "expiresAt">clock_timestamp()''') == "1"
                assert sql(f'''SELECT state FROM "NotificationCurrentTrips" WHERE id='{trip}' ''') == "active"
                # the rejected destination cannot be reproved through a competing capability
                request(socket, "POST", fixture["START"], 409, {
                    "attemptId": str(uuid.uuid4()), "platform": "web", "target": old_target
                }, secrets.token_urlsafe(32))
                request(socket, "POST", fixture["START"], 409, {
                    "attemptId": str(uuid.uuid4()), "platform": "web", "target": old_target,
                    "expectedInstallationId": ready["installationId"], "expectedTokenRevision": ready["tokenRevision"]
                }, capability)
                rejected_phase = f'''SELECT state || '|' || "attemptCount" || '|' || "expectedTokenRevision"
                    FROM "NotificationDeliveryIntents" WHERE "tripId"='{trip}' AND phase='prepare-disembark' '''
                # a physically rejected phase is terminal while a different phase can still stage
                rejected_before = None
                if scenario == "rotate-rejected-phase":
                    rejected_before = sql(rejected_phase)
                    assert rejected_before == f"failed|1|{ready['tokenRevision']}"
                    live_phase = "arrived"
                    flow.qualify("dock", 0.04)
                else:
                    live_phase = "prepare-disembark"
                    assert sql(pending_snapshot) == pending_before
                    # make the pending retry eligible while its old target remains quarantined
                    sql(f'''UPDATE "NotificationDeliveryIntents" SET "retryAt"=now()
                        WHERE "tripId"='{trip}' AND phase='{live_phase}' AND state='pending' ''')
                    flow.qualify("near", 0.04)
                live = f'''FROM "NotificationDeliveryIntents" WHERE "tripId"='{trip}' AND phase='{live_phase}' '''
                live_state = '''SELECT state || '|' || "attemptCount" ''' + live
                wait(lambda: sql(live_state) == "pending|0", "quarantine did not retain the next live phase")
                wait(flow.settled_samples, "quarantined destination stayed eligible between source polls")
                phase_before = sql('''SELECT id,"expiresAt" ''' + live)
                trip_deadline = sql(f'''SELECT "expiresAt" FROM "NotificationCurrentTrips" WHERE id='{trip}' ''')
                old_phases = [(old_target, "prepare-disembark")] if scenario == "rotate-rejected-phase" else []

                def physical_phases():
                    """Retain destination revision and phase for every actual wire request."""
                    with flow.lock:
                        return [(message["token"], message["data"]["phase"]) for _, message in wire_phases]

                assert physical_phases() == old_phases
                assert wire_account == ([old_target] if scenario == "rotate-rejected-account" else [])
                confirmed = request(socket, "POST", fixture["CONFIRM"], 200,
                                    {"attemptId": replacement, "nonce": nonce}, capability)["body"]
                assert confirmed["installationId"] == ready["installationId"]
                assert confirmed["tokenRevision"] == ready["tokenRevision"] + 1
                assert confirmed["bindingRevision"] == ready["bindingRevision"]
                assert request(socket, "GET", installation, 200, capability=capability)["body"] == confirmed
                wait(lambda: sql(live_state) == "accepted|1", "verified replacement did not send the retained phase")
                assert sql('''SELECT "expectedTokenRevision" ''' + live) == str(confirmed["tokenRevision"])
                assert sql('''SELECT id,"expiresAt" ''' + live) == phase_before
                assert sql(f'''SELECT "expiresAt" FROM "NotificationCurrentTrips" WHERE id='{trip}' ''') == trip_deadline
                assert sql(terminal_rows) == terminal_before
                assert physical_phases() == [*old_phases, (target, live_phase)]
                assert wire_account == ([old_target] if scenario == "rotate-rejected-account" else [])
                # rotation leaves the physical rejection at its original revision
                if rejected_before is not None:
                    assert sql(rejected_phase) == rejected_before
                print(f"Notification source fixture {scenario}: retained replacement proof, terminal markers and live phase")
                return

            if scenario.startswith(("cancel-", "ttl-")):
                # qualify the exact intended origin before letting it enter physical custody
                flow.qualify("near", 0.04)
                expected_origins = {"cancel-explicit": "false|1", "ttl-automatic": "true|0"}.get(scenario, "true|1")
                origins = '''SELECT (n."tripId" IS NOT NULL)::text || '|' || count(o."intentId")
                  FROM "NotificationDeliveryIntents" n LEFT JOIN "NotificationDeliveryOrigins" o ON o."intentId"=n.id
                  WHERE n.state='pending' GROUP BY n.id'''
                wait(lambda: sql(origins) == expected_origins,
                     "staged origin did not match the fixture case")
                original = sql('SELECT "expiresAt" FROM "NotificationDeliveryIntents"')
                armed.set()
                set_pause(sql, False)
                try:
                    assert held.wait(5), "phase did not reach the held handshake"
                    custody_held()
                    if scenario.startswith("cancel-"):
                        cancelled.set()
                        cancellation = '''SELECT EXISTS (SELECT 1 FROM "NotificationTripSourceEvidence" e
                           JOIN "NotificationDeliveryIntents" n ON n."crossingKey"=e.key WHERE e.kind='cancelled')'''
                        wait(lambda: sql(cancellation) == "t", "public WSF cancellation did not commit during TLS", 2)
                        assert not wire_phases
                    else:
                        # shorten the trip after provider connection setup starts
                        cutoff = int(time.time()) + 40
                        sql(f'''UPDATE "NotificationCurrentTrips" SET "expiresAt"=to_timestamp({cutoff}) WHERE id='{trip}' ''')
                        due = int(sql('SELECT floor(extract(epoch FROM "expiresAt")) FROM "NotificationDuePhases"'))
                        assert due > cutoff + 20, (due, cutoff)
                finally:
                    release.set()
                expected = "accepted|1" if scenario.startswith("ttl-") else "not_submitted|0"
                wait(lambda: state() == expected, "final phase authorization did not settle")
                assert sql('SELECT "expiresAt" FROM "NotificationDeliveryIntents"') == original
                if scenario.startswith("ttl-"):
                    assert len(wire_phases) == 1
                    receipt_time, message = wire_phases[0]
                    effective = cutoff if scenario == "ttl-automatic" else due
                    assert_provider_expiry(message, receipt_time, effective)
                else:
                    assert not wire_phases
                print(f"Notification source fixture {scenario}: {expected}, {len(wire_phases)} physical FCM request(s)")
                return

            if scenario.startswith("arrival-before-expansion"):
                # stage the old arrival while expansion cannot acquire the installation
                with ThreadPoolExecutor(max_workers=1) as worker:
                    with sql_latch(feature, container, f'''SELECT id FROM "NotificationInstallations"
                        WHERE id='{ready["installationId"]}' FOR UPDATE'''):
                        flow.qualify("dock", 0.04)
                        deadline = wait(lambda: sql('SELECT "expiresAt" FROM "NotificationDuePhases" WHERE phase=\'arrived\' AND "automaticEligible"'),
                                        "automatic arrival did not stage while custody was held")
                        assert state() == ""
                        wait(lambda: time.time() > departure + 0.05, "next fixture departure clock", 16)
                        advance()
                        wait(lambda: (request(socket, "GET", "/api/vessels")["body"].get("74") or {}).get("departedTime") == departure,
                             "next public vessel departure did not reach the HTTP actor", 4)
                        replacement = worker.submit(enroll)
                        waiting = '''SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE wait_event_type='Lock'
                          AND query LIKE '%"capabilityDigest"%' AND query LIKE '%FOR UPDATE%')'''
                        wait(lambda: sql(waiting) == "t", "next enrollment did not wait for exact device custody", 2)
                        assert state() == ""
                    next_trip = replacement.result(timeout=4)
                assert next_trip and next_trip != trip
                assert sql(f'''SELECT state FROM "NotificationCurrentTrips" WHERE id='{next_trip}' ''') == "active"
                assert sql('SELECT "expiresAt" FROM "NotificationDeliveryIntents"') == deadline
                if scenario.endswith("-stop"):
                    stop_trip(port, listener / "ca.crt", capability, trip)
                set_pause(sql, False)
                expected = "not_submitted|0" if scenario.endswith("-stop") else "accepted|1"
                wait(lambda: state() == expected, "preceding arrival did not settle after next enrollment")
                assert len(lifecycle()) == int(not scenario.endswith("-stop"))
                print(f"Notification source fixture {scenario}: {expected}, {len(lifecycle())} physical FCM request(s)")
                return

            if scenario == "proof-priority":
                gauges = '''SELECT "inFlightCount" || '|' || "queuedCount"
                  FROM "NotificationRuntimeStatuses" WHERE channel='push' '''
                with ThreadPoolExecutor(max_workers=4) as workers:
                    burst = [workers.submit(burst_proof, 0)]
                    try:
                        assert burst_held.wait(4), "the first ordinary physical request did not start"
                        burst.extend(workers.submit(burst_proof, index) for index in range(1, 4))
                        wait(lambda: sql(gauges) == "1|3", "three ordinary requests did not enter the queue", 3)
                        with flow.lock:
                            flow.state, flow.sample = "near", (time.time() - 0.04, int(time.time()) + 5)
                        wait(lambda: state() == "claimed|0", "the ready phase could not queue while ordinary transport held", 3)
                        assert wire_order == ["fixture-burst-0"]
                    finally:
                        burst_released.set()
                    for submitted in burst:
                        submitted.result(timeout=6)
                assert wire_order[:2] == ["fixture-burst-0", phase], wire_order
                assert sorted(wire_order[2:]) == [f"fixture-burst-{index}" for index in range(1, 4)]
                assert state() == "accepted|1" and sql(gauges) == "0|0"
                print("Notification source fixture proof-priority: ready phase took the next turn ahead of three queued proofs")
                return

            if "rotate" in scenario:
                if scenario == "rotate-explicit":
                    stop_trip(port, listener / "ca.crt", capability, trip)
                    install_follow(sql, ready["installationId"], flow.scheduled)
                replacement, target, nonce = start_rotation()
                if scenario != "rotate-retry" and scenario != "rotate-claimed":
                    set_pause(sql, True)
                if scenario == "rotate-retry":
                    reject_phase.set()
                with ThreadPoolExecutor(max_workers=1) as worker:
                    held_proof = worker.submit(burst_proof, 0) if scenario == "rotate-claimed" else None
                    try:
                        if held_proof:
                            assert burst_held.wait(4), "ordinary holder did not start before the public phase"
                        flow.qualify("dock" if arrival else "near", 0.04)
                        expected = "claimed|0" if held_proof else "pending|1" if scenario == "rotate-retry" else "pending|0"
                        wait(lambda: state() == expected, "wire-confirmed rotation did not reach the requested phase ordering", 4)
                        snapshot = '''SELECT id || '|' || "expiresAt" || '|' || "retryAt" || '|' || "attemptCount"
                          || '|' || COALESCE("claimId"::text,'') FROM "NotificationDeliveryIntents"'''
                        previous = sql(snapshot)
                        confirmed = request(socket, "POST", fixture["CONFIRM"], 200,
                                            {"attemptId": replacement, "nonce": nonce}, capability)["body"]
                        assert confirmed["installationId"] == ready["installationId"]
                        assert confirmed["tokenRevision"] == ready["tokenRevision"] + 1
                        assert confirmed["bindingRevision"] == ready["bindingRevision"]
                        assert sql(snapshot) == previous
                        assert sql('SELECT "expectedTokenRevision" FROM "NotificationDeliveryIntents"') == str(confirmed["tokenRevision"])
                    finally:
                        burst_released.set()
                    if held_proof:
                        held_proof.result(timeout=6)
                set_pause(sql, False)
                expected_targets = [fixture["TARGETS"]["detector"], target] if scenario == "rotate-retry" else [target]
                wait(lambda: state() == f"accepted|{len(expected_targets)}", "verified rotation did not deliver the live exact phase")
                assert phase_targets == expected_targets
                if scenario == "rotate-pending":
                    # a later proved target leaves an accepted claim closed at its original revision
                    sql(f'''UPDATE "NotificationRegistrationChallenges" SET "createdAt"=now()-interval '3 minutes',
                      "consumedAt"=now()-interval '2 minutes',"expiresAt"=now()-interval '1 minute'
                      WHERE id='{replacement}' AND "consumedAt" IS NOT NULL''')
                    terminal_attempt = str(uuid.uuid4())
                    request(socket, "POST", fixture["START"], 202, {
                        "attemptId": terminal_attempt, "platform": "web", "target": fixture["TARGETS"]["detector"],
                        "expectedInstallationId": ready["installationId"], "expectedTokenRevision": confirmed["tokenRevision"]
                    }, capability)
                    terminal_nonce = next(row["envelope"]["data"]["nonce"] for row in request(socket, "GET", "/fixture/receipts")["receipts"]
                                          if row["envelope"]["data"].get("attemptId") == terminal_attempt)
                    terminal_ready = request(socket, "POST", fixture["CONFIRM"], 200,
                                             {"attemptId": terminal_attempt, "nonce": terminal_nonce}, capability)["body"]
                    assert terminal_ready["tokenRevision"] == confirmed["tokenRevision"] + 1
                    assert state() == "accepted|1" and phase_targets == expected_targets
                    assert sql('SELECT "expectedTokenRevision" FROM "NotificationDeliveryIntents"') == str(confirmed["tokenRevision"])
                print(f"Notification source fixture {scenario}: verified rotation retained one exact phase and original deadline")
                return

            if scenario == "enrollment-source":
                # let the http actor resolve the old crossing before committing the newer source
                with ThreadPoolExecutor(max_workers=1) as worker:
                    with sql_latch(feature, container, f'''SELECT id FROM "NotificationInstallations"
                        WHERE id='{ready["installationId"]}' FOR UPDATE'''):
                        pending = worker.submit(enroll, 409)
                        waiting = '''SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE wait_event_type='Lock'
                          AND query LIKE '%"capabilityDigest"%' AND query LIKE '%FOR UPDATE%')'''
                        wait(lambda: sql(waiting) == "t", "enrollment did not wait after actor resolution", 2)
                        advance()
                    assert pending.result(timeout=4) == "trip_unavailable"
                assert not lifecycle()
                print("Notification source fixture enrollment-source: stale HTTP enrollment refused with zero FCM requests")
                return
            if scenario == "proof-turn":
                gauges = '''SELECT "inFlightCount" || '|' || "queuedCount"
                  FROM "NotificationRuntimeStatuses" WHERE channel='push' '''
                with ThreadPoolExecutor(max_workers=1) as worker:
                    reject_setup.set()
                    setup = worker.submit(request, socket, "POST", fixture["START"], 202, {
                        "attemptId": str(uuid.uuid4()), "platform": "web", "target": fixture["TARGETS"]["other"]
                    }, secrets.token_urlsafe(32))
                    try:
                        assert retried_setup.wait(4), "secondary setup never received a retry response"
                        flow.qualify("near", 0.04)
                        # the notice expires before the old sender could exhaust its retry sleeps
                        with flow.lock:
                            flow.sample = (flow.sample[0], int(time.time()) + 30)
                        wait(lambda: lifecycle(), "proof backoff held the sailing sender", 4)
                        assert not setup.done(), "sailing did not advance alongside setup backoff"
                        wait(lambda: sql(gauges) == "1|0", "setup retries multiplied its single aggregate receipt")
                    finally:
                        reject_setup.clear()
                    setup.result(timeout=6)
                assert state() == "accepted|1" and len(lifecycle()) == 1
                assert sql(gauges) == "0|0"
                print("Notification source fixture proof-turn: accepted phase while another device retried setup")
                return

            if scenario in {"prepare-policy", "mixed"}:
                with sql_latch(feature, container, f"SELECT pg_advisory_xact_lock({POLICY_LATCH})"):
                    flow.qualify("near", 0.04)
                    if scenario == "mixed":
                        joined = '''SELECT EXISTS (SELECT 1 FROM "NotificationDeliveryOrigins" o
                           JOIN "NotificationDeliveryIntents" n ON n.id=o."intentId" WHERE n."tripId" IS NOT NULL)'''
                        wait(lambda: sql(joined) == "t", "independent follow did not join the automatic intent")
                        set_pause(sql, False)
                    blocked = '''SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE wait_event='advisory' AND query LIKE 'INSERT INTO "NotificationControls"%')'''
                    wait(lambda: sql(blocked) == "t", "last policy did not block under custody")
                    custody_held()
                    advance()
                    assert sql(blocked) == "t" and not lifecycle()
            elif scenario in {"prepare-tls", "pause-tls"}:
                armed.set()
                flow.qualify("near", 0.04)
                try:
                    assert held.wait(5), "physical TLS did not start after initial policy"
                    custody_held()
                    if scenario == "pause-tls":
                        set_pause(sql, True)
                    else:
                        advance()
                    assert not lifecycle()
                finally:
                    release.set()
                if scenario == "pause-tls":
                    wait(lambda: state() == "pending|0", "post-tls pause did not defer without an attempt")
                    assert not lifecycle()
                    set_pause(sql, False)
            else:
                flow.qualify("dock", 0.04)
                wait(lambda: state() == "pending|0", "qualified pause-held arrival intent was not queued")
                if scenario == "arrival-stop":
                    stop_trip(port, listener / "ca.crt", capability, trip)
                    assert sql('SELECT count(*) FROM "NotificationCurrentTrips"') == "0"
                else:
                    arrival_at = float(sql('SELECT extract(epoch FROM "sourceObservedAt") FROM "NotificationDuePhases"'))
                    original_expiry = sql('SELECT "expiresAt" FROM "NotificationDeliveryIntents"')
                    assert arrival_at < departure, "the next fixture departure must follow the qualified dock"
                    wait(lambda: time.time() > departure + 0.05, "next fixture departure clock", 16)
                    advance()
                    # enroll the same device in the actual newer public crossing before releasing the arrival
                    next_trip = wait(enroll, "next leg could not enroll while arrival waited", 4)
                    assert next_trip != trip
                    assert sql('SELECT "expiresAt" FROM "NotificationDeliveryIntents"') == original_expiry
                    assert sql(f'''SELECT state FROM "NotificationCurrentTrips" WHERE id='{trip}' ''') == "arrived"
                    if scenario == "arrival-next-stop":
                        stop_trip(port, listener / "ca.crt", capability, trip)
                        assert sql(f'''SELECT state FROM "NotificationCurrentTrips" WHERE id='{next_trip}' ''') == "active"
                set_pause(sql, False)

            permits = scenario in {"mixed", "arrival-next", "pause-tls"}
            expected = "accepted|1" if permits else "not_submitted|0"
            wait(lambda: state() == expected, f"{scenario} did not settle to {expected}")
            assert len(lifecycle()) == int(permits)
            if scenario == "arrival-next":
                assert sql(f'''SELECT state FROM "NotificationCurrentTrips" WHERE id='{trip}' ''') == "arrived"
            print(f"Notification source fixture {scenario}: {expected}, {len(lifecycle())} physical FCM request(s)")


def set_pause(sql, paused):
    """Commit the existing pause singleton in the marked fixture only."""
    sql(f'''UPDATE "NotificationControls" SET paused={'true' if paused else 'false'} WHERE key='global' ''')


def assert_provider_expiry(message, receipt_time, cutoff):
    """Require all three provider fields to describe the same absolute cutoff."""
    assert int(message["apns"]["headers"]["apns-expiration"]) == cutoff
    android_ttl = int(message["android"]["ttl"].removesuffix("s"))
    assert message["android"]["priority"] == "high"
    assert int(message["webpush"]["headers"]["TTL"]) == android_ttl
    assert cutoff - 2 <= receipt_time + android_ttl < cutoff + 1, (receipt_time, android_ttl, cutoff)


def stop_trip(port, ca, capability, trip):
    """Revoke the exact trip by its actual private HTTP operation."""
    conn = http.client.HTTPSConnection("127.0.0.1", port, context=ssl.create_default_context(cafile=str(ca)), timeout=5)
    try:
        conn.request("DELETE", "/api/notifications/current-trip", body=json.dumps({"tripId": trip}), headers={
            "Host": "ferry.fyi", "Content-Type": "application/json", "x-ferry-notification-capability": capability
        })
        response = conn.getresponse()
        assert response.status == 204, response.status
        response.read()
    finally:
        conn.close()


def install_follow(sql, installation, scheduled):
    """Seed one isolated exact route follower on the already-proven device."""
    sql(f'''
      INSERT INTO "UserSettings" (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
      SELECT 'auth0|fixture-mixed-source',jsonb_build_object('alertRules',jsonb_build_array(jsonb_build_object(
        'id','fixture-mixed-follow','date',to_char(wall,'YYYY-MM-DD'),'startTime',to_char(wall,'HH24:MI'),
        'endTime',to_char(wall,'HH24:MI'),'daysOfWeek',jsonb_build_array(extract(isodow FROM wall)),
        'terminalIds',jsonb_build_array('7'),'channels',jsonb_build_array('sailing-updates'),'routeKey','3:7'
      ))),'[]',now(),now() FROM (SELECT to_timestamp({scheduled}) AT TIME ZONE 'America/Los_Angeles' AS wall) clock;
      UPDATE "NotificationInstallations" SET subject='auth0|fixture-mixed-source' WHERE id='{installation}';
      ''')


def install_cancellation_consent(sql, installation):
    """Bind the verified fixture destination to recurring cancellation consent."""
    sql(f'''
      INSERT INTO "UserSettings" (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
      VALUES ('auth0|fixture-rejected-account',
        '{{"alertRules":[{{"id":"fixture-consent","daysOfWeek":[1,2,3,4,5,6,7],
          "startTime":"00:00","endTime":"24:00","terminalIds":["7"],
          "channels":["cancellations"],"routeKey":"3:7"}}]}}'::jsonb,'[]',now(),now());
      UPDATE "NotificationInstallations" SET subject='auth0|fixture-rejected-account' WHERE id='{installation}';
      ''')


def seed_terminal_phases(sql, trip):
    """Retain eligible old crossings with accepted, ambiguous and cold-admitted receipts."""
    sql(f'''
      WITH prior AS (
        INSERT INTO "NotificationCurrentTrips" ("installationId","crossingKey","serviceDate","scheduledDepartureAt",
            "vesselId","departureTerminalId","arrivalTerminalId","departedAt","lastUnderwaySourceAt",state,"expiresAt")
        SELECT "installationId",'fixture-terminal:' || disposition,"serviceDate","scheduledDepartureAt"-interval '1 hour',
           vessel,"departureTerminalId","arrivalTerminalId","departedAt"-interval '1 hour',
           statement_timestamp()-interval '1 minute','arrived',statement_timestamp()+interval '2 minutes'
        FROM "NotificationCurrentTrips", (VALUES ('accepted','9901'),('unknown','9902'),('cold','9903')) seed(disposition,vessel)
        WHERE id='{trip}' RETURNING *
      ), due AS (
        INSERT INTO "NotificationDuePhases" ("crossingKey",phase,"serviceDate","scheduledDepartureAt","vesselId",
          "departureTerminalId","arrivalTerminalId","departedAt","observedAt","sourceObservedAt","automaticEligible","expiresAt")
        SELECT "crossingKey",'arrived',"serviceDate","scheduledDepartureAt","vesselId",
          "departureTerminalId","arrivalTerminalId","departedAt",now()-interval '30 seconds',
          now()-interval '30 seconds',true,"expiresAt" FROM prior RETURNING *
      ) INSERT INTO "NotificationDeliveryIntents" ("installationId","crossingKey",phase,"tripId","expectedTokenRevision",
          state,"admittedAt","attemptCount","expiresAt")
      SELECT p."installationId",d."crossingKey",d.phase,p.id,1,
        CASE p."vesselId" WHEN '9901' THEN 'accepted' WHEN '9902' THEN 'unknown' ELSE 'admitted' END,
        now()-interval '12 seconds',1,d."expiresAt"
      FROM prior p JOIN due d ON d."crossingKey"=p."crossingKey";
      ''')


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--scenario", choices=CASES)
    options = parser.parse_args()
    # run one isolated case or the complete ordered regression suite
    for scenario in (options.scenario,) if options.scenario else CASES:
        check(options.binary.resolve(), scenario)
