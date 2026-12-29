"""Exercise the actual Rust WSF scheduler and Firebase custody with synthetic destinations."""

import json
import runpy
import ssl
import subprocess
import tempfile
import threading
import time
from datetime import UTC, datetime, timedelta
from pathlib import Path
from urllib.parse import parse_qs
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parent


def cancelled_capacity(departure):
    """Report one cancelled Seattle sailing through the public capacity shape."""
    return [{"TerminalID": 7, "DepartingSpaces": [{
        "Departure": departure, "IsCancelled": True, "VesselID": 74,
        "SpaceForArrivalTerminals": [{
            "ArrivalTerminalIDs": [3], "DisplayDriveUpSpace": False,
            "DisplayReservableSpace": False, "MaxSpaceCount": 0
        }]
    }]}]


def utc_windows(now):
    """Choose short recurring windows containing UTC and excluding Pacific."""
    utc = datetime.fromtimestamp(now, UTC)
    local = utc.astimezone(ZoneInfo("America/Los_Angeles"))
    minute = utc.hour * 60 + utc.minute
    local_minute = local.hour * 60 + local.minute
    start, end = minute - 3, minute + 4
    ranges = [(max(0, start), min(1440, end))]
    # keep the same witness across midnight utc
    if start < 0:
        ranges.append((1440 + start, 1440))
    # split overnight coverage into legal recurring rules
    if end > 1440:
        ranges.append((0, end - 1440))
    assert any(first <= minute <= last for first, last in ranges)
    assert all(not first <= local_minute <= last for first, last in ranges)
    return [(f"{first // 60:02}:{first % 60:02}", f"{last // 60:02}:{last % 60:02}") for first, last in ranges]


def check(binary: Path) -> None:
    """Hold physical transport across real managed WSF refreshes and staging."""
    _check(binary, owner_loss=False)
    _check(binary, owner_loss=True)


def _check(binary: Path, *, owner_loss: bool) -> None:
    """Exercise one end-to-end notification owner through its closing path."""
    admin = runpy.run_path(str(HERE / "admin_http_smoke.py"))
    fixture = runpy.run_path(str(HERE / "openai_camera_pipeline_smoke.py"))
    features = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    wsf = runpy.run_path(str(HERE / "wsf_provider_smoke.py"))
    certificates = runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"]
    api_prefix = "/ferries/api/"
    now = int(time.time())
    scheduled = now - 90
    departed = scheduled + 8
    eta = now + 150
    service_date = (
        datetime.fromtimestamp(scheduled, tz=ZoneInfo("America/Los_Angeles"))
        - timedelta(hours=3)
    ).date()
    windows = utc_windows(now)
    days = [1, 2, 3, 4, 5, 6, 7]
    cancellation_title = "Seattle/Bainbridge has cancellations"
    removal_title = "Fixture rule removal"
    remove_at_tls = threading.Event()
    rule_removed = threading.Event()

    def bulletin_rules(terminal_id):
        """Scope each UTC window to one terminal direction."""
        return [{"channels": ["service-alerts"], "daysOfWeek": days, "startTime": start,
                 "endTime": end, "id": f"fixture-utc-{index}", "routeKey": "3:7", "terminalIds": [terminal_id]}
                for index, (start, end) in enumerate(windows)]

    cancellation_rule = {"channels": ["cancellations"], "daysOfWeek": days, "startTime": "00:00",
                         "endTime": "24:00", "id": "fixture-cancel", "routeKey": "3:7", "terminalIds": ["7"]}
    settings = json.dumps({"alertRules": [*bulletin_rules("7"), cancellation_rule]})
    cancellation_settings = json.dumps({"alertRules": [cancellation_rule]})
    removal_settings = json.dumps({"alertRules": bulletin_rules("3")})
    messages: list[dict[str, object]] = []
    url_probes: list[dict[str, object]] = []
    reactivated: list[tuple[str, str]] = []
    oauth_calls = 0
    verbose_calls = 0
    short_calls = 0
    underway_source = 0.0
    releases = {
        name: threading.Event()
        for name in ("release", "release-pause", "release-owner", "cancel")
    }

    def wsf_date(seconds: float) -> str:
        """Frame a public WSF provider timestamp."""
        return f"/Date({int(seconds * 1000)}-0800)/"

    def terminal(terminal_id: int, titles: list[str]) -> dict:
        """Emit the exact typed verbose-terminal document."""
        names = {7: "Seattle", 3: "Bainbridge Island"}
        return {
            "TerminalID": terminal_id,
            "TerminalAbbrev": "SEA" if terminal_id == 7 else "BI",
            "TerminalName": names[terminal_id],
            "Elevator": False,
            "FoodService": False,
            "OverheadPassengerLoading": False,
            "Restroom": False,
            "WaitingRoom": False,
            "WaitTimes": [],
            "Bulletins": [
                {
                    "BulletinTitle": title,
                    "BulletinText": f"<p>{title} synthetic notice</p>",
                    "BulletinLastUpdated": wsf_date(
                        now - 1800 if title == "Fixture startup first" else now
                    ),
                }
                for title in titles
            ],
        }

    class Providers(fixture["Fixture"]):
        """Serve only fixed public WSF and synthetic Firebase HTTP requests."""

        def do_GET(self) -> None:
            """Replay ordered generations and the current crossing through WSF HTTPS."""
            nonlocal verbose_calls, short_calls, underway_source
            assert self.headers["Host"] == "www.wsdot.wa.gov"
            path = self.path.partition("?")[0]
            if path == "/ferries/vesselwatch/Cameras.ashx":
                self.json({"FeedContentList": []})
                return
            name = path.removeprefix(api_prefix)
            if name.endswith("/cacheflushdate"):
                self.json(wsf_date(now))
                return
            if name == "vessels/rest/vesselverbose":
                self.json(json.loads(wsf["verbose_vessel"]("Chimacum")))
                return
            if name == "terminals/rest/terminalverbose":
                verbose_calls += 1
                # replay exactly the same WSF body after settlement and capacity failure
                titles = {
                    1: ["Fixture startup first", "Fixture startup second"],
                    2: ["Fixture settlement"],
                    3: ["Fixture settlement"],
                    4: ["Fixture forced first"],
                    5: ["Fixture forced second"],
                    6: ["Fixture deferred"],
                    7: ["Fixture deferred"],
                    8: ["Fixture deferred"],
                    9: [],
                    10: ["Fixture paused tail"],
                    11: ["Fixture owner tail"],
                }
                removal = [removal_title] if verbose_calls == 9 else []
                self.json([terminal(7, titles[verbose_calls]), terminal(3, removal)])
                return
            if name.startswith("schedule/rest/terminalsandmates/"):
                self.json(
                    [
                        {"DepartingTerminalID": 7, "ArrivingTerminalID": 3},
                        {"DepartingTerminalID": 3, "ArrivingTerminalID": 7},
                    ]
                )
                return
            if name.startswith("schedule/rest/routedetails/"):
                self.json(
                    [
                        {
                            "RouteID": 5,
                            "RouteAbbrev": "SEA-BI",
                            "Description": "Seattle / Bainbridge Island",
                            "CrossingTime": 35,
                        }
                    ]
                )
                return
            if name == "schedule/rest/validdaterange":
                self.json(
                    {
                        "DateFrom": wsf_date(now - 2 * 86400),
                        "DateThru": wsf_date(now + 3 * 86400),
                    }
                )
                return
            if name.startswith("schedule/rest/schedule/"):
                self.json(
                    {
                        "TerminalCombos": [
                            {
                                "Times": (
                                    [
                                        {
                                            "DepartingTime": wsf_date(scheduled),
                                            "ArrivingTime": wsf_date(eta),
                                            "LoadingRule": 3,
                                            "VesselID": 74,
                                            "VesselName": "Chimacum",
                                            "VesselPositionNum": None,
                                        }
                                    ]
                                    if name.endswith("/7/3")
                                    else []
                                ),
                            }
                        ],
                    }
                )
                return
            if name == "terminals/rest/terminalsailingspace":
                self.json(cancelled_capacity(wsf_date(scheduled)) if releases["cancel"].is_set() else [])
                return
            assert name == "vessels/rest/vessellocations", name
            short_calls += 1
            if short_calls == 2:
                underway_source = time.time() - 0.01
            at_dock = short_calls >= 4
            source_time = (
                underway_source if short_calls in {2, 3} else time.time() - 0.01
            )
            self.json(
                [
                    {
                        "VesselID": 74,
                        "DepartingTerminalID": 7,
                        "ArrivingTerminalID": 3,
                        "AtDock": at_dock,
                        "InService": True,
                        "Latitude": 47.621 if at_dock else 47.611,
                        "Longitude": -122.511 if at_dock else -122.423,
                        "Heading": 270,
                        "Speed": 0 if at_dock else 15,
                        "Eta": wsf_date(eta),
                        "LeftDock": wsf_date(departed),
                        "ScheduledDeparture": wsf_date(scheduled),
                        "TimeStamp": wsf_date(source_time),
                    }
                ]
            )

        def do_POST(self) -> None:
            """Retain only synthetic message receipts and hold the first provider call."""
            nonlocal oauth_calls
            host = self.headers["Host"]
            if host == "oauth2.googleapis.com":
                assert self.path == "/token"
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
            message = json.loads(self.payload())["message"]
            # witness only the two eligible reactivated attempts after the scheduler drain
            if message["token"] in {"fixture-r3-follow", "fixture-r3-trip"}:
                assert "userId" not in message["data"]
                reactivated.append((message["token"], message["data"]["phase"]))
                self.json({"name": "fixture/messages/reactivated"})
                return
            assert message["token"] in {"fixture-device-a", "fixture-device-b", "fixture-device-c", "fixture-device-d"}
            assert "userId" not in message["data"]
            # keep dedicated payload probes out of cadence receipt counts
            if message["data"].get("title") in {"Fixture without URL", "Fixture relative URL"}:
                url_probes.append(message)
                self.json({"name": "fixture/messages/url-probe"})
                return
            messages.append(message)
            index = len(messages)
            kind = {
                "Fixture paused tail": "pause",
                "Fixture owner tail": "owner",
                cancellation_title: "cancellation",
                removal_title: "rule-removal"
            }.get(message["data"].get("title"), "ordinary")
            # restore bulletin consent before the scheduler observes complete cancellation fanout
            if kind == "cancellation" and message["token"] == "fixture-device-b":
                update_primary_rules(settings)
            features["sql"](
                container,
                f"""INSERT INTO "WsfPushFixtureReceipts" (kind) VALUES ('{kind}')""",
            )
            if index == 1:
                assert releases["release"].wait(15), "held transport was never released"
                body = b'{"error":{"code":503,"status":"UNAVAILABLE"}}'
                self.send_response(503)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            if kind == "rule-removal" and message["token"] == "fixture-device-c":
                # the same recipient page has already selected the second device
                remove_at_tls.set()
            if kind in {"pause", "owner"} and message["token"] == "fixture-device-a":
                assert releases[f"release-{kind}"].wait(15), (
                    f"held {kind} transport was never released"
                )
            self.json({"name": f"fixture/messages/{index}"})

    with (
        features["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-wsf-notifications-"
        ) as temporary,
    ):
        def update_primary_rules(metadata):
            """Change consent only in the marked scheduler fixture."""
            features["sql"](container, f'''UPDATE "UserSettings" SET "appMetadata"='{metadata}'::jsonb
                WHERE subject='auth0|wsf-fixture' ''')

        folder = Path(temporary)
        service_account = admin["firebase_service_account"](folder)
        certificates(
            folder,
            "DNS:oauth2.googleapis.com,DNS:fcm.googleapis.com,DNS:www.wsdot.wa.gov",
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(folder / "server.crt", folder / "server.key")

        def update_consent_during_handshake(_socket, hostname, _context):
            """Remove the queued device's rule after custody but before FCM sees its body."""
            # the next firebase socket belongs to the second selected device
            if hostname == "fcm.googleapis.com" and remove_at_tls.is_set():
                remove_at_tls.clear()
                features["sql"](container, '''UPDATE "UserSettings" SET "appMetadata"='{}'
                    WHERE subject='auth0|wsf-rule-removal-fixture' ''')
                rule_removed.set()
            return None

        context.set_servername_callback(update_consent_during_handshake)
        features["sql"](
            container,
            f"""
            CREATE TABLE "WsfPushFixtureReceipts" (id serial PRIMARY KEY, kind text NOT NULL);
            CREATE SEQUENCE "WsfPushFixturePhaseFailures";
            CREATE FUNCTION "wsfPushFixtureFailFirstPhase"() RETURNS trigger
            LANGUAGE plpgsql AS $$
            BEGIN
              IF NEW.phase = 'prepare-disembark'
                 AND nextval('"WsfPushFixturePhaseFailures"') = 1 THEN
                RAISE EXCEPTION 'fixture phase commit rejected';
              END IF;
              RETURN NEW;
            END;
            $$;
            CREATE TRIGGER "wsfPushFixtureFirstPhase"
              BEFORE INSERT ON "NotificationDuePhases" FOR EACH ROW
              EXECUTE FUNCTION "wsfPushFixtureFailFirstPhase"();
            INSERT INTO "UserSettings" ("subject","appMetadata","createdAt","updatedAt")
            VALUES (
              'auth0|wsf-fixture',
              '{settings}'::jsonb,
              NOW(), NOW()
            ), (
              'auth0|wsf-rule-removal-fixture', '{removal_settings}'::jsonb,
              NOW(), NOW()
            );
            INSERT INTO "NotificationInstallations"
              (id, "capabilityDigest", platform, "providerProject", "targetKind", target,
               subject, "lastSeenAt", "expiresAt")
            VALUES
              ('00000000-0000-4000-a000-000000000001', repeat('a',64),
               'android', 'ferry-fixture', 'fcm-token', 'fixture-device-a',
               'auth0|wsf-fixture', now(), now() + interval '1 hour'),
              ('00000000-0000-4000-a000-000000000002', repeat('b',64),
               'ios', 'ferry-fixture', 'fcm-token', 'fixture-device-b',
               'auth0|wsf-fixture', now(), now() + interval '1 hour'),
              ('00000000-0000-4000-a000-000000000003', repeat('c',64),
               'android', 'ferry-fixture', 'fcm-token', 'fixture-device-c',
               'auth0|wsf-rule-removal-fixture', now(), now() + interval '1 hour'),
              ('00000000-0000-4000-a000-000000000004', repeat('d',64),
               'ios', 'ferry-fixture', 'fcm-token', 'fixture-device-d',
               'auth0|wsf-rule-removal-fixture', now(), now() + interval '1 hour');
            INSERT INTO "NotificationCurrentTrips"
              ("installationId", "crossingKey", "serviceDate", "scheduledDepartureAt",
               "vesselId", "departureTerminalId", "arrivalTerminalId", "departedAt",
               "lastUnderwaySourceAt", "expiresAt")
            VALUES
              ('00000000-0000-4000-a000-000000000001',
               '{service_date}:7:3:{scheduled}', '{service_date}', to_timestamp({scheduled}),
               '74', '7', '3', to_timestamp({departed}), to_timestamp({now - 40}),
               to_timestamp({departed}) + interval '4 hours');
            """,
        )
        with fixture["server"](Providers, context) as endpoint:
            address = f"127.0.0.1:{endpoint}"
            with subprocess.Popen(
                [binary, "--verify-disposable-wsf-notifications"],
                env={
                    "BASE_URL": "https://ferry.fyi",
                    "FERRY_LOCAL_DATABASE_URL": dsn,
                    "FERRY_LOCAL_FIREBASE_FIXTURE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_FIREBASE_FIXTURE_ENDPOINT": address,
                    "FERRY_LOCAL_WSF_FIXTURE_CA": str(folder / "ca.crt"),
                    "FERRY_LOCAL_WSF_FIXTURE_ENDPOINT": address,
                    "FERRY_LOCAL_WSF_FIXTURE_OWNER_LOSS": str(owner_loss).lower(),
                    "FIREBASE_PROJECT_ID": "ferry-fixture",
                    "FIREBASE_SERVICE_ACCOUNT": service_account,
                    "LC_ALL": "C",
                },
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            ) as process:

                def observe() -> None:
                    """Release physical transport only after the Rust process proves staging."""
                    for line in process.stdout:
                        signal = line.strip().removeprefix("notification-fixture ")
                        if signal == "release-all":
                            for release in releases.values():
                                release.set()
                        elif signal == "cancel":
                            # prove the cancellation category with only its own consent active
                            update_primary_rules(cancellation_settings)
                            releases[signal].set()
                        elif signal in releases:
                            releases[signal].set()

                reader = threading.Thread(target=observe)
                reader.start()
                try:
                    result = process.wait(timeout=24)
                finally:
                    for release in releases.values():
                        release.set()
                    if process.poll() is None:
                        process.kill()
                    reader.join(timeout=4)
                if result:
                    raise RuntimeError(
                        "WSF scheduler fixture failed before expected provider receipts: "
                        f"verbose={verbose_calls}, short={short_calls}, oauth={oauth_calls}, "
                        f"titles={[message['data']['title'] for message in messages]!r}, "
                        f"stderr={process.stderr.read()!r}"
                    )
    assert oauth_calls == 1
    assert verbose_calls == 11
    assert rule_removed.is_set()
    assert messages[0]["data"]["date"] == str(now - 1800)
    bulletin_receipts = [
        (message["data"]["title"], message["token"])
        for message in messages
        if "phase" not in message["data"] and message["data"]["title"] != cancellation_title
    ]
    expected = [
        (title, device)
        for title in (
            "Fixture startup first",
            "Fixture startup second",
            "Fixture settlement",
            "Fixture forced first",
            "Fixture forced second",
            "Fixture deferred",
        )
        for device in ("fixture-device-a", "fixture-device-b")
    ]
    expected += [
        (removal_title, "fixture-device-c"),
        ("Fixture paused tail", "fixture-device-a"),
        ("Fixture owner tail", "fixture-device-a"),
    ]
    assert bulletin_receipts == [expected[0], *expected], bulletin_receipts
    cancellation = [message for message in messages if message["data"].get("title") == cancellation_title]
    assert [message["token"] for message in cancellation] == ["fixture-device-a", "fixture-device-b"]
    sailing = datetime.fromtimestamp(scheduled, ZoneInfo("America/Los_Angeles")).strftime("%-I:%M %p")
    # require consent to reach the exact displayed route and departure
    for message in cancellation:
        body = f"WSF cancelled the {sailing} sailing."
        url = "https://ferry.fyi/seattle/bainbridge/alerts"
        assert message["data"]["terminalId"] == "7"
        assert message["data"]["body"] == body
        assert message["data"]["url"] == url
        assert message["notification"] == {"body": body, "title": cancellation_title}
        assert message["android"]["priority"] == "high"
        assert message["webpush"]["fcm_options"]["link"] == url
    bulletin = messages[0]
    assert bulletin["notification"] == {key: bulletin["data"][key] for key in ("body", "title")}
    assert bulletin["webpush"]["fcm_options"]["link"] == "https://ferry.fyi/seattle/alerts"
    assert bulletin["android"]["priority"] == "high"
    assert int(bulletin["android"]["ttl"].removesuffix("s")) == int(bulletin["webpush"]["headers"]["TTL"]) > 0
    assert now < int(bulletin["apns"]["headers"]["apns-expiration"]) <= now + 330
    assert [(message["data"]["title"], message["token"]) for message in url_probes] == [
        (title, target)
        for title in ("Fixture without URL", "Fixture relative URL")
        for target in ("fixture-device-a", "fixture-device-b")
    ]
    # both envelopes must stay visible with a bounded delivery window
    for message in url_probes:
        title = message["data"]["title"]
        assert message["notification"] == {"body": "Fixture account notice.", "title": title}
        assert message["android"]["priority"] == "high"
        assert 0 < int(message["android"]["ttl"].removesuffix("s")) == int(message["webpush"]["headers"]["TTL"]) <= 60
        assert now < int(message["apns"]["headers"]["apns-expiration"]) <= now + 90
        # only the accepted root-relative path gains a push link
        if title == "Fixture without URL":
            assert "url" not in message["data"] and "fcm_options" not in message["webpush"]
        else:
            assert message["data"]["url"] == "/seattle/alerts"
            assert message["webpush"]["fcm_options"]["link"] == "https://ferry.fyi/seattle/alerts"
    lifecycle = [
        (message["data"]["phase"], message["token"])
        for message in messages
        if "phase" in message["data"]
    ]
    assert lifecycle == [("arrived", "fixture-device-a")], lifecycle
    assert reactivated == [("fixture-r3-follow", "arrived"), ("fixture-r3-trip", "arrived")], reactivated
    stop = "physical owner loss" if owner_loss else "graceful drain before lock release"
    print(
        "WSF notifications: normal and forced handoff, identical-flush recovery, "
        "full batch deferral, complete account fanout, phase replay and staging during held "
        f"transport, timed bulletin scope, removed consent, physical cancellation, pause suppression, "
        f"{stop}, and exact pretransport reactivation passed"
    )


if __name__ == "__main__":
    raise SystemExit("call check(binary) from the runtime verification harness")
