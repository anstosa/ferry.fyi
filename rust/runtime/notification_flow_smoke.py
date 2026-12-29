"""Drive actual signed-out enrollment and push phases through a private loopback fixture."""

import argparse
import base64
import contextlib
from datetime import datetime, timedelta
import http.client
import http.server
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import select
import signal
import socket
import socketserver
import ssl
import subprocess
import tempfile
import threading
import time
from urllib.parse import parse_qs
import uuid
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parent
API = "/api/notifications"
START = API + "/registration-challenges"
CONFIRM = START + "/confirm"
INSTALLATION = API + "/installation"
TRIP = API + "/current-trip"
CAPABILITY = "x-ferry-notification-capability"
TARGETS = {"detector": "fixture-flow-detector", "other": "fixture-flow-other"}
ROUTES = {
    "/api/vessels": {"GET"},
    "/api/terminals": {"GET"},
    START: {"POST"},
    CONFIRM: {"POST"},
    INSTALLATION: {"GET"},
    TRIP: {"PUT"},
}
LIMIT = 8192


class Flow:
    """Own only the ephemeral fixture identities, receipts and source progression."""

    def __init__(self, terminals, qualification=False):
        """Start one underway crossing with an ETA outside the notification window."""
        self.lock = threading.Lock()
        self.state = "underway"
        self.scheduled = int(time.time()) - (480 if qualification else 94)
        self.departed = self.scheduled + 7
        self.sample = None
        self.samples = 0
        self.service_date = (
            datetime.fromtimestamp(self.scheduled, ZoneInfo("America/Los_Angeles"))
            - timedelta(hours=3)
        ).date()
        self.terminals = terminals
        self.destination = terminals["3"]["location"]
        origin = terminals["7"]["location"]
        self.midway = {key: (origin[key] + self.destination[key]) / 2 for key in ("latitude", "longitude")}
        self.receipts = []
        self.attempt_profiles = {}
        self.confirmed = {}
        self.confirmed_ids = {}
        self.enrolled = False
        self.violation = False

    def qualify(self, state, age):
        """Replay a controlled source timestamp through consecutive physical refreshes."""
        with self.lock:
            self.state = state
            self.sample = (time.time() - age, int(time.time()) + 100)
            self.samples = 0

    def settled_samples(self):
        """Require multiple serial WSF fetches after a controlled input."""
        with self.lock:
            return self.samples >= 3

    def remember(self, message):
        """Convert the fixed provider receipt to the browser SDK input shape."""
        profile = next((key for key, value in TARGETS.items() if value == message.get("token")), None)
        data = message.get("data", {})
        with self.lock:
            if profile is None or "userId" in data or len(self.receipts) >= 12:
                self.violation = True
                return None
            kind = data.get("type")
            phase = data.get("phase")
            if kind == "notification-registration-proof":
                self.attempt_profiles[data["attemptId"]] = profile
            elif kind != "sailing-lifecycle" or profile != "detector" or not self.enrolled or (
                (self.state, phase) not in {("near", "prepare-disembark"), ("dock", "arrived")}
            ):
                self.violation = True
                return None
            sequence = len(self.receipts) + 1
            envelope = {
                "from": "100000000000",
                "fcmMessageId": f"fixture-flow-{sequence}",
                "notification": message["notification"],
                "data": data,
            }
            options = message.get("webpush", {}).get("fcm_options")
            if options:
                envelope["fcmOptions"] = options
            self.receipts.append({"sequence": sequence, "profile": profile, "envelope": envelope})
            return sequence

    def observe_api(self, path, capability, request, body):
        """Accept only the actual Rust proof and trip response as authority to advance."""
        result = json.loads(body)["body"]
        with self.lock:
            if path == CONFIRM and result.get("status") == "ready" and result.get("accountBound") is False:
                profile = self.attempt_profiles.get(request.get("attemptId"))
                if profile:
                    self.confirmed[profile] = capability
                    self.confirmed_ids[profile] = result["installationId"]
            if path == TRIP and result.get("status") == "active":
                expected = {
                    "vesselId": "74", "departureTerminalId": "7",
                    "arrivalTerminalId": "3", "departedAt": self.departed,
                    "expectedInstallationId": self.confirmed_ids.get("detector")
                }
                if self.confirmed.get("detector") == capability and request == expected:
                    self.enrolled = True
                else:
                    self.violation = True

    def advance(self, state):
        """Change only public WSF status once the previous fixture milestone settles."""
        with self.lock:
            phase_receipts = [
                receipt["envelope"]["data"].get("phase") for receipt in self.receipts
                if receipt["envelope"]["data"].get("type") == "sailing-lifecycle"
            ]
            if (
                state == "near" and self.state == "underway" and self.enrolled
                and set(self.confirmed) == set(TARGETS) and not phase_receipts
            ) or (
                state == "dock" and self.state == "near" and phase_receipts == ["prepare-disembark"]
            ):
                self.state = state
                return True
            return False

    def finish(self):
        """Require one approved setup per profile and exactly the detector's two phases."""
        with self.lock:
            assert not self.violation and self.enrolled
            assert set(self.confirmed) == set(TARGETS)
            assert self.confirmed["detector"] != self.confirmed["other"]
            assert [(row["profile"], row["envelope"]["data"].get("phase")) for row in self.receipts
                    if row["envelope"]["data"].get("type") == "sailing-lifecycle"] == [
                        ("detector", "prepare-disembark"), ("detector", "arrived")
                    ]
            assert sum(row["envelope"]["data"].get("type") == "notification-registration-proof"
                       for row in self.receipts) == 2


def wsf_date(seconds):
    """Encode the provider's millisecond date shape."""
    return f"/Date({int(seconds * 1000)}-0800)/"


def terminal(terminal_id, terminals):
    """Keep public terminal topology ready without generating bulletin notifications."""
    source = terminals[str(terminal_id)]
    location = source["location"]
    return {
        "TerminalID": terminal_id, "TerminalAbbrev": source["abbreviation"],
        "TerminalName": source["name"], "Latitude": location["latitude"],
        "Longitude": location["longitude"],
        "Elevator": False, "FoodService": False, "OverheadPassengerLoading": False,
        "Restroom": False, "WaitingRoom": False, "WaitTimes": [], "Bulletins": [],
    }


def providers(flow, folder, admin, transport, verbose_vessel):
    """Bind each simulated provider to only its fixed HTTP resource."""

    class Providers(transport["Fixture"]):
        def do_GET(self):
            """Expose stable scheduled identity and controlled public vessel status."""
            if self.headers.get("Host") != "www.wsdot.wa.gov":
                self.send_error(404)
                return
            path = self.path.partition("?")[0]
            name = path.removeprefix("/ferries/api/")
            scheduled_eta = flow.scheduled + 1200
            if path == "/ferries/vesselwatch/Cameras.ashx":
                return self.json({"FeedContentList": []})
            if name.endswith("/cacheflushdate"):
                return self.json(wsf_date(flow.scheduled))
            if name == "vessels/rest/vesselverbose":
                return self.json(verbose_vessel)
            if name == "terminals/rest/terminalverbose":
                return self.json([terminal(7, flow.terminals), terminal(3, flow.terminals)])
            if name.startswith("schedule/rest/terminalsandmates/"):
                return self.json([
                    {"DepartingTerminalID": 7, "ArrivingTerminalID": 3},
                    {"DepartingTerminalID": 3, "ArrivingTerminalID": 7},
                ])
            if name.startswith("schedule/rest/routedetails/"):
                return self.json([{
                    "RouteID": 5, "RouteAbbrev": "SEA-BI",
                    "Description": "Seattle / Bainbridge Island", "CrossingTime": 35,
                }])
            if name == "schedule/rest/validdaterange":
                return self.json({
                    "DateFrom": wsf_date(flow.scheduled - 2 * 86400),
                    "DateThru": wsf_date(flow.scheduled + 3 * 86400),
                })
            if name.startswith("schedule/rest/schedule/"):
                directed_slot = name.endswith(f"/{flow.service_date}/7/3")
                return self.json({"TerminalCombos": [{"Times": [{
                    "DepartingTime": wsf_date(flow.scheduled),
                    "ArrivingTime": wsf_date(scheduled_eta), "LoadingRule": 3,
                    "VesselID": 74, "VesselName": "Chimacum", "VesselPositionNum": None,
                }] if directed_slot else []}]})
            if name == "terminals/rest/terminalsailingspace":
                return self.json([])
            if name != "vessels/rest/vessellocations":
                self.send_error(404)
                return
            with flow.lock:
                state = flow.state
                sample = flow.sample
                flow.samples += 1
            at_dock = state in {"dock", "stale-dock"}
            source_time, eta = sample or (time.time() - 0.015, time.time() + 100)
            position = flow.destination if at_dock else flow.midway
            return self.json([{
                "VesselID": 74, "DepartingTerminalID": 7, "ArrivingTerminalID": 3,
                "AtDock": at_dock, "InService": True,
                "Latitude": position["latitude"],
                "Longitude": position["longitude"],
                "Heading": 270, "Speed": 0 if at_dock else 15,
                "Eta": wsf_date(scheduled_eta if state == "underway" else eta),
                "LeftDock": wsf_date(flow.departed),
                "ScheduledDeparture": wsf_date(flow.scheduled),
                "TimeStamp": wsf_date(source_time),
            }])

        def do_POST(self):
            """Capture Firebase receipts only for the two synthetic destinations."""
            host = self.headers.get("Host")
            try:
                size = int(self.headers.get("Content-Length", "0"))
                if not 0 < size <= 16384:
                    return self.send_error(400)
                payload = self.payload()
                if host == "oauth2.googleapis.com" and self.path == "/token":
                    fields = parse_qs(payload.decode(), strict_parsing=True)
                    assert fields["grant_type"] == ["urn:ietf:params:oauth:grant-type:jwt-bearer"]
                    assert admin["valid_firebase_assertion"](fields["assertion"][0], folder)
                    return self.json({"access_token": "fixture-flow-oauth", "expires_in": 3600})
                if host == "fcm.googleapis.com" and self.path == "/v1/projects/ferry-fixture/messages:send":
                    assert self.headers.get("Authorization") == "Bearer fixture-flow-oauth"
                    sequence = flow.remember(json.loads(payload)["message"])
                    if sequence is not None:
                        return self.json({"name": f"projects/ferry-fixture/messages/flow-{sequence}"})
            except (AssertionError, KeyError, TypeError, ValueError):
                with flow.lock:
                    flow.violation = True
            return self.send_error(400)

    return Providers


@contextlib.contextmanager
def application(binary, dsn, provider_port, provider, listener, service_account, sql):
    """Launch the fixture opt-in with a clean, fixed local credential environment."""
    address = f"127.0.0.1:{provider_port}"
    ca = str(provider / "ca.crt")
    environment = {
        "LC_ALL": "C",
        "FERRY_LOCAL_AUTH0_FIXTURE_CA": ca,
        "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": address,
        "FERRY_LOCAL_DATABASE_URL": dsn,
        "FERRY_LOCAL_ENABLE_ADMIN_FIXTURE": "1",
        "FERRY_LOCAL_ENABLE_FEATURES": "1",
        "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
        "FERRY_LOCAL_ENABLE_WSF_SEED": "1",
        "FERRY_LOCAL_FIREBASE_FIXTURE_CA": ca,
        "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT": address,
        "FERRY_LOCAL_HTTPS_CERT": str(listener / "server.crt"),
        "FERRY_LOCAL_HTTPS_KEY": str(listener / "server.key"),
        "FERRY_LOCAL_PRODUCTION_HTTP": "1",
        "FIREBASE_PROJECT_ID": "ferry-fixture",
        "FIREBASE_SERVICE_ACCOUNT": service_account,
        "BASE_URL": "https://ferry.fyi",
    }
    command = [binary, "--serve-disposable-notification-flow"]
    refusal(command, {"LC_ALL": "C"}, "requires marked local tls")
    refusal([*command, "127.0.0.1:0"], environment, "unexpected notification flow fixture operand")
    refusal(command, {**environment, "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT": "192.0.2.1:9443"},
            "invalid disposable provider configuration")
    # check the fixture marker independently of the loopback address and database name
    sql("COMMENT ON DATABASE fixture IS NULL")
    try:
        refusal(command, environment, "expected the disposable fixture database marker")
    finally:
        sql("COMMENT ON DATABASE fixture IS 'ferry-runtime-disposable-v1'")
    with subprocess.Popen(
        command, env=environment,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
    ) as process:
        try:
            if not select.select([process.stdout], [], [], 12)[0]:
                raise RuntimeError("disposable Rust listener did not start")
            line = process.stdout.readline().strip()
            if not re.fullmatch(r"listening 127\.0\.0\.1:\d+", line):
                raise RuntimeError("disposable Rust listener refused startup")
            yield int(line.rsplit(":", 1)[1])
            process.send_signal(signal.SIGTERM)
            assert process.wait(timeout=25) == 0, "disposable Rust drain failed"
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)


def refusal(command, environment, reason):
    """Require fail-closed startup before any listener announcement."""
    result = subprocess.run(command, env=environment, capture_output=True, text=True, timeout=8)
    assert result.returncode and "listening " not in result.stdout and reason in result.stderr, (
        "notification flow startup guard did not stop the expected fixture variant"
    )


class PrivateUnixServer(socketserver.ThreadingUnixStreamServer):
    """Keep the relay local to the owner-only fixture directory."""

    daemon_threads = True

    def handle_error(self, _request, _address):
        """Refuse a broken relay without dumping request data."""



@contextlib.contextmanager
def relay(folder, port, ca, flow):
    """Allow only the test's anonymous APIs and fixed control actions across namespaces."""
    assert folder.stat().st_mode & 0o777 == 0o700
    tls = ssl.create_default_context(cafile=str(ca))
    path = folder / "flow.sock"

    class Relay(http.server.BaseHTTPRequestHandler):
        def setup(self):
            """Bound how long a local peer may hold a request runner."""
            self.request.settimeout(12)
            super().setup()

        def log_message(self, *_args):
            """Keep capabilities and delivered proof material out of logs."""

        def reply(self, status, data=b"", content_type="application/json"):
            """Return one response with no upstream origin or credentials forwarded."""
            self.send_response(status)
            self.send_header("Content-Length", str(len(data)))
            if data:
                self.send_header("Content-Type", content_type)
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)

        def read_request(self):
            """Require the ordinary bounded identity-encoded fixture representation."""
            if self.headers.get("Transfer-Encoding") or self.headers.get("Content-Encoding"):
                raise ValueError("unsupported relay framing")
            length = self.headers.get_all("Content-Length", [])
            if len(length) > 1:
                raise ValueError("ambiguous relay length")
            size = int(length[0]) if length else 0
            if not 0 <= size <= LIMIT:
                raise ValueError("fixture body exceeds limit")
            if size and self.headers.get("Content-Type", "").partition(";")[0] != "application/json":
                raise ValueError("unsupported fixture body")
            body = self.rfile.read(size)
            if len(body) != size:
                raise ValueError("incomplete fixture body")
            return body

        def dispatch(self):
            """Route the trusted local control protocol or the exact Rust public API."""
            try:
                body = self.read_request()
                if self.command == "GET" and not body and self.path == "/fixture/scenario":
                    return self.reply(200, json.dumps({
                        **flow.midway, "targets": TARGETS
                    }).encode())
                if self.command == "GET" and not body and self.path == "/fixture/receipts":
                    with flow.lock:
                        return self.reply(200, json.dumps({"receipts": flow.receipts}).encode())
                if self.command == "PUT" and self.path == "/fixture/advance":
                    value = json.loads(body)
                    if not isinstance(value, dict) or set(value) != {"state"}:
                        return self.reply(400)
                    return self.reply(204 if flow.advance(value["state"]) else 409)
                if self.command not in ROUTES.get(self.path, ()):
                    return self.reply(404)
                if self.command == "GET" and body:
                    return self.reply(400)
                headers = {"Host": "ferry.fyi"}
                values = self.headers.get_all(CAPABILITY, [])
                if len(values) > 1 or (values and not re.fullmatch(r"[A-Za-z0-9_-]{1,128}", values[0])):
                    return self.reply(400)
                capability = values[0] if values else None
                if capability is not None:
                    headers[CAPABILITY] = capability
                if body:
                    headers["Content-Type"] = "application/json"
                # the Unix bridge supplies only the fixture authority and no browser-origin credentials
                connection = http.client.HTTPSConnection("127.0.0.1", port, context=tls, timeout=10)
                try:
                    connection.request(self.command, self.path, body=body or None, headers=headers)
                    upstream = connection.getresponse()
                    # terminal publications include nested public route and camera metadata
                    response_limit = 1024 * 1024 if self.path == "/api/terminals" else 512 * 1024
                    response = upstream.read(response_limit + 1)
                    if len(response) > response_limit:
                        return self.reply(502)
                    if upstream.status == 200 and self.command != "GET" and self.path in {CONFIRM, TRIP}:
                        flow.observe_api(self.path, capability, json.loads(body), response)
                    return self.reply(upstream.status, response, upstream.getheader("Content-Type") or "application/json")
                finally:
                    connection.close()
            except (ValueError, TypeError, KeyError):
                return self.reply(400)
            except (OSError, http.client.HTTPException):
                return self.reply(502)

        do_GET = dispatch
        do_POST = dispatch
        do_PUT = dispatch

    with PrivateUnixServer(str(path), Relay) as server:
        os.chmod(path, 0o600)
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield path
        finally:
            server.shutdown()
            worker.join(timeout=3)
            assert not worker.is_alive()


class UnixConnection(http.client.HTTPConnection):
    """Use the same relay as the browser verifier without reaching the host TCP ports."""

    def __init__(self, socket_path):
        """Retain one owner-only socket path and bounded read deadline."""
        super().__init__("fixture", timeout=12)
        self.socket_path = socket_path

    def connect(self):
        """Open no IP transport from the fixture client."""
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(self.timeout)
        self.sock.connect(str(self.socket_path))


def request(socket_path, method, target, expected=200, payload=None, capability=None):
    """Assert only wire status publicly and keep the raw response in memory."""
    body = json.dumps(payload).encode() if payload is not None else None
    headers = {"Content-Type": "application/json"} if body else {}
    if capability:
        headers[CAPABILITY] = capability
    conn = UnixConnection(socket_path)
    try:
        conn.request(method, target, body=body, headers=headers)
        response = conn.getresponse()
        data = response.read()
        assert response.status == expected, f"{method} {target} status {response.status}, expected {expected}"
        return json.loads(data) if data else None
    finally:
        conn.close()


def wait_for(action, message, seconds=12):
    """Poll a bounded witness without exposing its payload."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        observed = action()
        if observed:
            return observed
        time.sleep(0.05)
    raise RuntimeError(message)


def sanity(socket_path, qualification=None):
    """Prove real proof registration, positive enrollment and both phases over the relay."""
    request(socket_path, "GET", "/fixture/scenario")
    request(socket_path, "GET", "/api/user", 404)
    request(socket_path, "PUT", "/fixture/advance", 409, {"state": "near"})

    def live_vessel():
        """Read the actual HTTP actor's current vessel publication."""
        envelope = request(socket_path, "GET", "/api/vessels")
        vessel = envelope["body"].get("74")
        if vessel and vessel.get("departedTime") and vessel.get("isAtDock") is False:
            return vessel
        return None

    vessel = wait_for(live_vessel, "HTTP actor never published the underway crossing")
    terminals = request(socket_path, "GET", "/api/terminals")["body"]
    assert all(terminals[key]["location"]["latitude"] > 0 for key in ("3", "7"))
    capabilities = {}
    generations = {}
    for profile, target in TARGETS.items():
        capability = base64.urlsafe_b64encode(secrets.token_bytes(32)).decode().rstrip("=")
        capabilities[profile] = capability
        attempt = str(uuid.uuid4())
        pending = request(socket_path, "POST", START, 202, {
            "attemptId": attempt, "platform": "web", "target": target,
        }, capability)
        assert pending["body"]["status"] == "pending"
        captured = request(socket_path, "GET", "/fixture/receipts")["receipts"]
        receipt = next(row for row in captured if row["profile"] == profile)
        proof = receipt["envelope"]["data"]
        assert proof["attemptId"] == attempt
        ready = request(socket_path, "POST", CONFIRM, payload={
            "attemptId": attempt, "nonce": proof["nonce"],
        }, capability=capability)["body"]
        assert ready["status"] == "ready" and ready["accountBound"] is False
        generations[profile] = ready["installationId"]
        assert request(socket_path, "GET", INSTALLATION, capability=capability)["body"] == ready

    hint = {
        "vesselId": vessel["id"],
        "departureTerminalId": str(vessel["departingTerminalId"]),
        "arrivalTerminalId": str(vessel["arrivingTerminalId"]),
        "departedAt": int(vessel["departedTime"]),
        "expectedInstallationId": generations["detector"]
    }
    # use the real fresh crossing to reject a generation other than the detecting device
    assert request(socket_path, "PUT", TRIP, 409,
                   payload={**hint, "expectedInstallationId": generations["other"]},
                   capability=capabilities["detector"])["body"] == {"error": "conflict"}
    enrolled = request(socket_path, "PUT", TRIP, payload=hint, capability=capabilities["detector"])
    assert enrolled["body"]["status"] == "active"
    def saw_phase(phase):
        """Assert on provider receipts without introducing a rider location sample."""
        return any(
            item["profile"] == "detector" and item["envelope"]["data"].get("phase") == phase
            for item in request(socket_path, "GET", "/fixture/receipts")["receipts"]
        )

    if qualification:
        # exercise both migrated phases against the same real projector and sender
        verify_qualification(socket_path, *qualification, saw_phase)
    else:
        # exercise ordinary phase progression without fixture sql faults
        request(socket_path, "PUT", "/fixture/advance", 204, {"state": "near"})
        wait_for(lambda: saw_phase("prepare-disembark"), "prepare-disembark never reached fixture FCM")
        request(socket_path, "PUT", "/fixture/advance", 204, {"state": "dock"})
        wait_for(lambda: saw_phase("arrived"), "arrival never reached fixture FCM")
    # allow several identical provider observations to test per-device deduplication
    time.sleep(0.9)


def verify_qualification(socket_path, flow, sql, saw_phase):
    """Prove stale sources cannot claim either due key and a qualified sample can retry."""
    # only this freshly migrated world is exposed to the opt-in fault
    assert sql(r'''SELECT shobj_description(oid, 'pg_database')
        FROM pg_database WHERE datname = current_database()''') == "ferry-runtime-disposable-v1"
    sql(r'''
      CREATE SEQUENCE fixture_qualified_insert_failures;
      CREATE FUNCTION fixture_fault_qualified_insert() RETURNS trigger LANGUAGE plpgsql AS $$
      BEGIN
        IF NEW.phase = TG_ARGV[0] THEN
          PERFORM nextval('fixture_qualified_insert_failures');
          RAISE EXCEPTION 'disposable qualified phase precommit fault';
        END IF;
        RETURN NEW;
      END $$;
    ''')
    for phase, stale_state, fresh_state in (
        ("prepare-disembark", "stale-near", "near"), ("arrived", "stale-dock", "dock")
    ):
        def counts():
            """Count only this fixed phase's rows in the empty-follower fixture."""
            return sql(f'''
              SELECT (SELECT count(*) FROM "NotificationDuePhases" WHERE phase='{phase}'),
                     (SELECT count(*) FROM "NotificationDeliveryIntents" WHERE phase='{phase}');
            ''')

        def phase_row():
            """Read immutable expiry and both independently eligible origins."""
            return sql(f'''
              SELECT "explicitEligible", "automaticEligible", "observedAt", "expiresAt",
                     EXTRACT(epoch FROM "observedAt")::numeric(20,3),
                     "expiresAt" = CASE WHEN phase='arrived' THEN "observedAt" + interval '5 min'
                         ELSE least("observedAt" + interval '5 min', "estimatedArrivalAt" + interval '30 sec') END
              FROM "NotificationDuePhases" WHERE phase='{phase}';
            ''').split("|")

        flow.qualify(stale_state, 210)
        wait_for(flow.settled_samples, "stale status did not traverse the short owner")
        assert counts() == "0|0" and not saw_phase(phase), f"stale source occupied {phase}"
        # the stale dock has consumed the generic dock transition seen by legacy notifications
        if phase == "arrived":
            vessel = request(socket_path, "GET", "/api/vessels")["body"]["74"]
            assert vessel["isAtDock"] is True and vessel.get("dockedTime") is None
        sql(f'''
          ALTER SEQUENCE fixture_qualified_insert_failures RESTART WITH 1;
          CREATE TRIGGER fixture_fault_qualified_phase BEFORE INSERT ON "NotificationDuePhases"
            FOR EACH ROW EXECUTE FUNCTION fixture_fault_qualified_insert('{phase}');
        ''')
        flow.qualify(fresh_state, 0.05)
        try:
            wait_for(lambda: sql("SELECT is_called FROM fixture_qualified_insert_failures") == "t",
                     "qualified projector did not reach the fixture SQL fault")
            assert counts() == "0|0" and not saw_phase(phase), f"failed phase escaped for {phase}"
            release_at = float(sql("SELECT EXTRACT(epoch FROM clock_timestamp())"))
        finally:
            sql('DROP TRIGGER fixture_fault_qualified_phase ON "NotificationDuePhases"')
        # retry the identical source sample after the failed write
        wait_for(lambda: saw_phase(phase), f"qualified replay never reached FCM for {phase}")
        first = phase_row()
        assert first[:2] == ["t", "t"] and first[5] == "t" and float(first[4]) < release_at
        assert counts() == "1|1", f"qualified {phase} did not materialize exactly one intent"
        time.sleep(0.8)
        assert counts() == "1|1" and phase_row() == first, f"qualified {phase} replay changed deadline"
    print("Notification qualification: stale prepare/dock, precommit rollback, first expiry and per-phase custody passed")


def browser(socket_path):
    """Run the checked-in browser launcher with only local fixture configuration."""
    root = HERE.parent.parent
    launcher = root / "tests/e2e/push-notifications/run.sh"
    allowed = {"PATH", "HOME", "LANG", "LC_ALL", "PLAYWRIGHT_BROWSERS_PATH", "XDG_CACHE_HOME"}
    environment = {key: value for key, value in os.environ.items() if key in allowed}
    environment["FERRY_NOTIFICATION_FLOW_SOCKET"] = str(socket_path)
    with subprocess.Popen(
        ["sh", str(launcher), "--live-flow"],
        cwd=root,
        env=environment,
        start_new_session=True
    ) as process:
        try:
            if process.wait(timeout=150):
                raise RuntimeError("isolated browser notification check failed")
        finally:
            # bound the entire private browser process tree on failed assertions or timeout
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()


def check(binary, serve=False, browser_command=False, qualification=False):
    """Run marked PostgreSQL, fixed TLS and an owner-only socket with deterministic cleanup."""
    def fixtures(name):
        """Reuse the existing disposable database and pinned provider helpers."""
        return runpy.run_path(str(HERE / name))

    feature = fixtures("feature_smoke.py")
    schema = fixtures("schema_smoke.py")
    admin = fixtures("admin_http_smoke.py")
    transport = fixtures("openai_camera_pipeline_smoke.py")
    wsf = fixtures("wsf_provider_smoke.py")
    certificates = fixtures("pg_tls_smoke.py")["certificates"]
    with (
        tempfile.TemporaryDirectory(prefix="ferry-notification-flow-", dir="/dev/shm") as temp,
        feature["database"](image_tag="postgres:16-bookworm", prepare=schema["migrate"]) as (container, dsn),
    ):
        root = Path(temp)
        provider = root / "provider"
        listener = root / "listener"
        provider.mkdir(mode=0o700)
        listener.mkdir(mode=0o700)
        service_account = admin["firebase_service_account"](provider)
        certificates(provider, "DNS:www.wsdot.wa.gov,DNS:oauth2.googleapis.com,DNS:fcm.googleapis.com,DNS:fixture-auth0.invalid")
        certificates(listener)
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(provider / "server.crt", provider / "server.key")
        tls.set_alpn_protocols(["http/1.1"])
        catalog = HERE.parent.parent / "shared/data/wsf-core.json"
        flow = Flow(json.loads(catalog.read_text())["terminals"], qualification)
        handler = providers(flow, provider, admin, transport, json.loads(wsf["verbose_vessel"]("Chimacum")))
        def sql(statement):
            """Address only the already-owned disposable PostgreSQL container."""
            return feature["sql"](container, statement)

        with (
            transport["server"](handler, tls) as provider_port,
            application(binary, dsn, provider_port, provider, listener, service_account, sql) as port,
            relay(root, port, listener / "ca.crt", flow) as socket_path,
        ):
            if serve:
                # externally launched browser suites signal completion after their cold-receipt assertions
                stopped = threading.Event()
                old_term = signal.signal(signal.SIGTERM, lambda *_args: stopped.set())
                old_int = signal.signal(signal.SIGINT, lambda *_args: stopped.set())
                try:
                    print(f"notification-flow-socket={socket_path}", flush=True)
                    assert stopped.wait(240), "browser fixture did not finish"
                finally:
                    signal.signal(signal.SIGTERM, old_term)
                    signal.signal(signal.SIGINT, old_int)
            elif browser_command:
                # require the private browser suite and final database custody checks to succeed
                browser(socket_path)
            else:
                # provide an independent HTTP and provider check without a browser dependency
                sanity(socket_path, (flow, sql) if qualification else None)
            flow.finish()
            rows = sql(r"""
              SELECT (SELECT count(*) FROM "UserSettings"),
                count(*) FILTER (WHERE i.subject IS NULL),
                count(t.id) FILTER (WHERE i.target='fixture-flow-detector' AND t.state='arrived'),
                count(t.id) FILTER (WHERE i.target='fixture-flow-other')
              FROM "NotificationInstallations" i
              LEFT JOIN "NotificationCurrentTrips" t ON t."installationId"=i.id;
            """)
            assert rows == "0|2|1|0", "unexpected signed-out fixture custody"
    print("Notification flow: real HTTP proof, shared WSF actor enrollment, and detector-only prepare/arrival passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--serve", action="store_true")
    mode.add_argument("--browser-command", action="store_true")
    mode.add_argument("--qualification", action="store_true")
    options = parser.parse_args()
    check(options.binary.resolve(), serve=options.serve,
          browser_command=options.browser_command, qualification=options.qualification)
