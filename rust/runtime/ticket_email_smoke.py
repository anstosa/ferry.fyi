"""Verify native ticket email durability against the scoped disposable database."""

import runpy
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
# invented codes drawn by the synthetic receipt attachments
TICKET = "111000222333444555"
HELD = "222000333444555666"
MIGRATION = r"""
const { Sequelize } = require("sequelize");
const target = new URL(process.env.FERRY_FIXTURE_DSN);
// require the dedicated fixture endpoint
if (target.protocol !== 'postgresql:' || target.hostname !== '127.0.0.1' ||
    target.pathname !== '/fixture' || !target.port) {
  throw new Error('refusing non-fixture migration target');
}
const database = new Sequelize(target.href, { dialect: 'postgres', logging: false });
(async () => {
  try {
    await database.query(`
      CREATE TABLE "UserSettings" (
        subject text PRIMARY KEY, "appMetadata" jsonb NOT NULL, "favoriteRouteIds" jsonb NOT NULL,
        "createdAt" timestamptz NOT NULL, "updatedAt" timestamptz NOT NULL
      );
      CREATE TABLE "UserTickets" (subject text NOT NULL, "ticketId" text NOT NULL);
    `);
    await require('./server/migrations/20261220000100-create-ticket-wallet-commands.js')
      .up(database.getQueryInterface(), Sequelize);
    await require('./server/migrations/20261220000200-create-ticket-email.js')
      .up(database.getQueryInterface(), Sequelize);
    await require('./server/migrations/20261220000300-order-ticket-email-erasure-locks.js')
      .up(database.getQueryInterface(), Sequelize);
    await require('./server/migrations/20261223000100-create-ticket-pdf-images.js')
      .up(database.getQueryInterface(), Sequelize);
    await require('./server/migrations/20261231000100-add-ticket-email-notice-provenance.js')
      .up(database.getQueryInterface(), Sequelize);
    await require('./server/migrations/20260724000600-create-admin-operation-statuses.js')
      .up(database.getQueryInterface(), Sequelize);
  } finally {
    await database.close();
  }
})().catch(() => {
  process.stderr.write('fixture ticket email migrations failed\n');
  process.exitCode = 1;
});
"""


def migrate(dsn: str) -> None:
    """Apply only the owning migration to the disposable fixture."""
    node = shutil.which("node")
    # require the local checked-in migration runner
    if node is None:
        raise RuntimeError("Node is required for ticket email migration parity")
    subprocess.run(
        [node, "-e", MIGRATION],
        cwd=PROJECT,
        env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
        check=True,
        timeout=15,
    )


def check(binary: Path) -> None:
    """Prove durable custody, concurrent erasure and retention scheduling."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    with fixture["database"](image_tag="postgres:16-bookworm", prepare=migrate) as (
        _,
        dsn,
    ):
        subprocess.run(
            [binary, "--verify-disposable-ticket-email"],
            env={"LC_ALL": "C", "FERRY_LOCAL_DATABASE_URL": dsn},
            check=True,
            timeout=20,
        )
    print(
        "native ticket email custody: erasure, expiry rollback and prioritized continuation passed"
    )


def synthetic_mail(
    python: Path,
    forwarded: bool,
    *,
    held_render: bool = False,
    outcome: str = "partial",
    order: str = "",
) -> bytes:
    """Build an original synthetic direct receipt or attached customer forward."""
    runtime = PROJECT / "ticket-email-runtime"
    # keep text-only ticket codes beside the barcode to catch a legacy extraction fallback
    script = r"""
from email import policy
from email.message import EmailMessage
import sys
import test_ticket_email as ticket
from test_render_pdf import BARCODE, QR, synthetic_pdf
# use a distinct order and document for the scheduler-owned attempt
held = sys.argv[2] == 'held'
outcome = sys.argv[5]
if held:
    ticket.ORDER = "20261221-88888888"
code = sys.argv[4] if held else sys.argv[3]
# cover distinct forwards with readable, partially readable and unreadable attachments
text_only = ticket.pdf(ticket.CODES)
if outcome == 'complete':
    ticket.ORDER = "20261221-77777777"
    attachments = [synthetic_pdf((((BARCODE, code),),))]
elif outcome == 'unsupported':
    ticket.ORDER = "20261221-66666666"
    attachments = [text_only]
else:
    # the barcode decodes first so a held attempt holds the importable reply
    barcode = synthetic_pdf((((BARCODE, code),), ((QR, "https://example.test/receipt"),)))
    attachments = [barcode, text_only]
# vary receipt identity without changing the shared decoded ticket code
if sys.argv[6]:
    ticket.ORDER = sys.argv[6]
receipt = ticket.mail(attachments=attachments)
if sys.argv[1] == 'forwarded':
    envelope = EmailMessage(policy=policy.SMTP)
    envelope['From'] = 'Scheduler@example.test' if held else ticket.FORWARDER
    envelope['To'] = 'tickets@ferry.fyi'
    envelope['Authentication-Results'] = 'mx.cloudflare.net; dmarc=pass header.from=example.test'
    envelope.set_content('Synthetic forwarding note')
    envelope.add_attachment(receipt)
    receipt = envelope
receipt.preamble = 'synthetic-padding\n' * 25000
sys.stdout.buffer.write(receipt.as_bytes())
"""
    body = subprocess.check_output(
        [
            python,
            "-B",
            "-c",
            script,
            "forwarded" if forwarded else "direct",
            "held" if held_render else "ordinary",
            TICKET,
            HELD,
            outcome,
            order,
        ],
        cwd=runtime,
        env={"LC_ALL": "C"},
        timeout=10,
    )
    assert 400_000 < len(body) < 560_000
    return body


def post_mail(port, context, body, token, author, *, send_body):
    """Submit only synthetic mail or an unauthorized request head over loopback."""
    import http.client

    connection = http.client.HTTPSConnection(
        "127.0.0.1", port, context=context, timeout=22 if send_body else 4
    )
    try:
        connection.putrequest("POST", "/api/integrations/ticket-email", skip_host=True)
        connection.putheader("Host", "ferry.fyi")
        connection.putheader("Content-Type", "message/rfc822")
        connection.putheader("Content-Length", str(len(body)))
        connection.putheader("X-Ferry-Ticket-Email-Secret", token)
        connection.putheader("X-Ferry-Ticket-Email-Version", "1")
        connection.putheader("X-Ferry-Ticket-Email-To", "tickets@ferry.fyi")
        connection.putheader("X-Ferry-Ticket-Email-From", author)
        connection.endheaders(body if send_body else None)
        response = connection.getresponse()
        response.read()
        assert response.getheader("Cache-Control") == "no-store"
        return response.status
    finally:
        connection.close()


def check_forward_capacity(port, context, forwarded, direct, secret, sql, container):
    """Keep direct intake available when rawless notices fill the forward queue."""
    sql(
        container,
        """
        INSERT INTO ticket_email_mailboxes(key,address) VALUES ('probe-capacity','Capacity@example.test');
        INSERT INTO ticket_email_inbox(sequence,mailbox,generation,semantic,import_state,pending_slots)
          SELECT nextval('ticket_email_acceptance'),'probe-capacity',1,
            'probe-'||n||':forward','unsupported',0 FROM generate_series(1,500) n;
        INSERT INTO ticket_email_deliveries(sequence)
          SELECT sequence FROM ticket_email_inbox WHERE mailbox='probe-capacity';
    """,
    )
    assert (
        post_mail(
            port, context, forwarded, secret, "Forwarder@example.test", send_body=True
        )
        == 503
    )
    assert (
        post_mail(port, context, direct, secret, "Wave2Go@wsdot.wa.gov", send_body=True)
        == 202
    )
    assert (
        sql(
            container,
            """SELECT count(*) FROM ticket_email_deliveries d JOIN ticket_email_inbox i USING(sequence)
        WHERE i.mailbox='probe-capacity' AND i.raw IS NULL AND d.state='pending'""",
        )
        == "500"
    )
    sql(
        container,
        """
        UPDATE ticket_email_deliveries d SET state='delivered' FROM ticket_email_inbox i
          WHERE d.sequence=i.sequence AND i.mailbox='probe-capacity';
    """,
    )
    assert (
        post_mail(
            port, context, forwarded, secret, "Forwarder@example.test", send_body=True
        )
        == 202
    )
    # remove only the synthetic cohort after exercising retry and continued raw custody
    sql(
        container,
        """
        DELETE FROM ticket_email_deliveries d USING ticket_email_inbox i
          WHERE d.sequence=i.sequence AND i.mailbox='probe-capacity';
        DELETE FROM ticket_email_inbox WHERE mailbox='probe-capacity';
        DELETE FROM ticket_email_mailboxes WHERE key='probe-capacity';
    """,
    )


def held_render_scheduler(binary, parser_port, environment, sql, container):
    """Prove later verified claims and cancellation with a real confined decoder reply."""
    import http.client
    import http.server
    import select
    import threading
    import time

    held = threading.Event()
    disconnected = threading.Event()
    calls = []
    owner_lock = """
        FROM pg_locks l JOIN pg_stat_activity a ON a.pid=l.pid
        WHERE l.locktype='advisory' AND l.granted AND l.objsubid=2
          AND l.classid=1179015497::oid AND l.objid=3::oid AND a.datname=current_database()
    """

    class HeldReply(http.server.BaseHTTPRequestHandler):
        """Forward the original synthetic PDF and hold the actual validated code response."""

        # keep all document and provider fixture details out of diagnostics
        def log_message(self, *_):
            pass

        # keep the native caller in flight after the real renderer has returned
        def do_POST(self):
            calls.append(self.path)
            assert self.path == "/decode-v1"
            assert len(calls) == 1
            self.connection.settimeout(4)
            body = self.rfile.read(int(self.headers["Content-Length"]))
            headers = {
                name: self.headers[name]
                for name in (
                    "Content-Type",
                    "X-Ferry-Ticket-Pdf-Max-Pages",
                    "X-Ferry-Ticket-Pdf-Max-Codes",
                    "X-Ferry-Ticket-Pdf-Timeout-Ms",
                )
            }
            renderer = http.client.HTTPConnection("127.0.0.1", parser_port, timeout=5)
            try:
                renderer.request("POST", "/decode-v1", body, headers)
                reply = renderer.getresponse()
                assert reply.status == 200
                assert (
                    reply.getheader("Content-Type")
                    == "application/vnd.ferry.ticket-codes.v1"
                )
                payload = reply.read(128 * 1024)
                assert payload.startswith(b"FFYTKT1\n") and HELD.encode() in payload
            finally:
                renderer.close()
            held.set()
            # the owner loss must close this connection before a reply or read timeout
            readable, _, _ = select.select([self.connection], [], [], 13)
            assert readable
            assert self.connection.recv(1) == b""
            disconnected.set()

    # make the third receipt due without allowing the first claim to observe work
    sql(
        container,
        """
        UPDATE ticket_email_mailboxes SET claim_after=clock_timestamp()+interval '1 hour';
        UPDATE ticket_email_inbox SET next_at=clock_timestamp()
        WHERE mailbox=(SELECT key FROM ticket_email_mailboxes WHERE address='Scheduler@example.test');
        INSERT INTO ticket_email_events(id,recorded_at)
          VALUES ('scheduler-first-maintenance-pass',clock_timestamp()-interval '31 days');
        """,
    )
    with http.server.HTTPServer(("127.0.0.1", 0), HeldReply) as proxy:
        thread = threading.Thread(target=proxy.serve_forever, daemon=True)
        thread.start()
        gate_environment = {
            **environment,
            "TICKET_EMAIL_RECEIVE_ENABLED": "0",
            "TICKET_EMAIL_PROCESS_ENABLED": "1",
            "TICKET_EMAIL_SCHEDULER_ACK": "1",
            "TICKET_EMAIL_CLAIMS_PER_MINUTE": "30",
            "TICKET_EMAIL_PDF_URL": f"http://127.0.0.1:{proxy.server_port}/decode-v1",
        }
        with subprocess.Popen(
            [binary, "--verify-disposable-ticket-email-scheduler"],
            env=gate_environment,
        ) as scheduler:
            try:
                assert held.wait(8), "real decoder did not reach the response barrier"
                start = time.monotonic()
                deadline = start + 2
                # require evidence that the first maintenance pulse ran before waking a claim
                while (
                    sql(
                        container,
                        "SELECT count(*) FROM ticket_email_events WHERE id='scheduler-first-maintenance-pass'",
                    )
                    != "0"
                ):
                    assert time.monotonic() < deadline, (
                        "initial retention pulse did not run"
                    )
                    time.sleep(0.025)
                # check the same lock namespace is held by exactly one physical session
                assert sql(container, "SELECT count(*) " + owner_lock) == "1"
                assert (
                    sql(container, "SELECT pg_try_advisory_lock(1179015497,3)") == "f"
                )
                sql(
                    container,
                    """UPDATE ticket_email_mailboxes SET claim_after=clock_timestamp()
                       WHERE address='Customer@example.test'""",
                )
                deadline = start + 9
                # a subsequent maintenance pulse must import while the decode request is still open
                while (
                    sql(
                        container,
                        """SELECT "appMetadata"->'tickets'->>0 FROM "UserSettings"
                           WHERE subject='auth0|fixture-direct-customer'""",
                    )
                    != TICKET
                ):
                    assert time.monotonic() < deadline, (
                        "held decoding stalled later verified claim"
                    )
                    assert not disconnected.is_set(), (
                        "decode closed before the maintenance witness"
                    )
                    time.sleep(0.04)
                assert not disconnected.is_set()
                assert calls == ["/decode-v1"]
                assert (
                    sql(container, "SELECT pg_terminate_backend(l.pid) " + owner_lock)
                    == "t"
                )
                assert disconnected.wait(3), (
                    "owner loss did not cancel private transport"
                )
                assert time.monotonic() - start < 12, (
                    "decoder deadline masked missing cancellation"
                )
                assert scheduler.wait(timeout=5) == 0
            finally:
                # retire only this private fixture process and proxy
                if scheduler.poll() is None:
                    scheduler.kill()
                    scheduler.wait(timeout=4)
                proxy.shutdown()
                thread.join(timeout=2)
    # a cancelled attempt keeps custody and lease without publishing any code
    assert (
        sql(
            container,
            """
            SELECT import_state,attempts,pdf_image_hold,raw IS NOT NULL
            FROM ticket_email_inbox WHERE mailbox=(
                SELECT key FROM ticket_email_mailboxes WHERE address='Scheduler@example.test')
            """,
        )
        == "processing|1|t|t"
    )
    assert (
        sql(container, f"SELECT count(*) FROM ticket_email_pending WHERE code='{HELD}'")
        == "0"
    )
    # cancellation leaves no terminal import notice
    assert (
        sql(
            container,
            """SELECT count(*) FROM ticket_email_deliveries d JOIN ticket_email_inbox i USING(sequence)
           WHERE i.import_state='processing'""",
        )
        == "0"
    )
    assert sql(container, "SELECT count(*) FROM ticket_email_pending") == "1"
    assert sql(container, "SELECT count(*) " + owner_lock) == "0"
    print(
        "native mail scheduler fixture: independent claim, owner loss and held decode cancellation passed"
    )


def deliver_notices(binary, environment, folder, sql, container, direct):
    """Submit real queued originals and rawless notices only to a loopback provider."""
    import base64
    import email.policy
    import http.server
    import json
    import ssl
    import threading
    import urllib.parse
    from email.parser import BytesParser

    tls_folder = folder / "mail-provider"
    tls_folder.mkdir()
    runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
        tls_folder, "DNS:api.forwardemail.net"
    )
    submitted = []
    polled = []
    records = {}

    class Delivery(http.server.BaseHTTPRequestHandler):
        """Persist synthetic provider effects and simulate ambiguous acceptance."""

        def log_message(self, *_):
            """Keep fixture authorization and payloads out of diagnostics."""

        def reply_json(self, reply):
            """Respond only to the approved alias transport."""
            assert self.headers["Host"] == "api.forwardemail.net"
            credential = base64.b64encode(
                b"tickets@ferry.fyi:synthetic alias password"
            ).decode()
            assert self.headers["Authorization"] == f"Basic {credential}"
            data = json.dumps(reply).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            """Distinguish a direct original from fixed text forwarded notices."""
            assert self.path == "/v1/emails"
            payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            assert set(payload) == {"raw"}
            message = BytesParser(policy=email.policy.SMTP).parsebytes(
                payload["raw"].encode()
            )
            message_id = message["Message-ID"].strip("<>")
            subject = str(message["Subject"])
            address = str(message["To"])
            submitted.append(subject)
            assert str(message["From"]) == "tickets@ferry.fyi"
            # originals retain exact source fidelity independent of progress on notices
            if subject == "Your Wave2Go receipt":
                (attachment,) = list(message.iter_attachments())
                assert address == "Customer@example.test"
                assert attachment.get_payload(decode=True) == direct
            else:
                assert address == "Forwarder@example.test"
                assert message["Auto-Submitted"] == "auto-replied"
                assert message.get_content_type() == "text/plain"
                assert not list(message.iter_attachments())
                assert TICKET not in message.get_content()
                assert "Customer@example.test" not in message.get_content()
                assert "https://ferry.fyi/tickets" in message.get_content()
            record = {
                "id": f"fixture-mail-{len(submitted)}",
                "messageId": message_id,
                "status": "queued",
                "envelope": {"from": "tickets@ferry.fyi", "to": [address]},
                "accepted": [],
            }
            assert all(value["messageId"] != message_id for value in records.values())
            lookup = record["id"] if message.is_multipart() else message_id
            records[lookup] = record
            # missing acknowledgement fields exercise the deterministic lookup path
            self.reply_json(record if message.is_multipart() else {})

        def do_GET(self):
            """Confirm delivery only through the exact provider or attempt identifier."""
            assert self.path.startswith("/v1/emails/")
            lookup = urllib.parse.unquote(self.path.removeprefix("/v1/emails/"))
            polled.append(lookup)
            record = records[lookup]
            self.reply_json(
                {**record, "status": "sent", "accepted": record["envelope"]["to"]}
            )

    with http.server.HTTPServer(("127.0.0.1", 0), Delivery) as provider:
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(tls_folder / "server.crt", tls_folder / "server.key")
        provider.socket = tls.wrap_socket(provider.socket, server_side=True)
        thread = threading.Thread(target=provider.serve_forever, daemon=True)
        thread.start()
        try:
            subprocess.run(
                [binary, "--verify-disposable-ticket-email-delivery"],
                env={
                    **environment,
                    "FERRY_LOCAL_TICKET_EMAIL_DELIVERY_ENDPOINT": f"127.0.0.1:{provider.server_port}",
                    "FERRY_LOCAL_TICKET_EMAIL_DELIVERY_CA": str(tls_folder / "ca.crt"),
                },
                check=True,
                timeout=24,
            )
        finally:
            provider.shutdown()
            thread.join(timeout=2)
    assert submitted == [
        "Your Wave2Go receipt",
        "Some Wave2Go tickets could not be read",
        "Could not import your Wave2Go tickets",
        "Check your Ferry FYI account to import your tickets",
        "Check your Ferry FYI account to import your tickets",
    ], submitted
    assert polled == list(records)
    assert (
        sql(
            container,
            "SELECT count(*) FROM ticket_email_deliveries WHERE state='delivered'",
        )
        == "5"
    )


def claim_and_erase(binary, identity_env, folder, sql, container, parser_port, direct):
    """Trace verified identity claims of decoded receipt codes and erasure."""
    import http.server
    import json
    import ssl
    import threading
    import urllib.parse

    issuer_folder = folder / "issuer"
    issuer_folder.mkdir()
    runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
        issuer_folder, "DNS:fixture-auth0.invalid"
    )
    forwarded_subject = "auth0|fixture-ticket-owner"
    second_subject = "auth0|second-fixture-login"
    customer_subject = "auth0|fixture-direct-customer"
    pending_address = "Forwarder@example.test"
    customer_address = "Customer@example.test"
    verified = [False]
    ambiguous = [False]
    lookup = ["normal"]

    # keep each provider record scoped to its exact mailbox
    def profile(subject):
        """Return only fixture identity fields consumed by the native claim."""
        address = customer_address if subject == customer_subject else pending_address
        return {
            "user_id": subject,
            "email": address,
            "email_verified": subject == customer_subject or verified[0],
            "identities": [],
        }

    class Identity(http.server.BaseHTTPRequestHandler):
        """Provide only scoped fixture management calls."""

        def log_message(self, *_):
            """Keep fixture credentials out of diagnostics."""

        def send_json(self, value):
            """Return structured fixture bytes without logging identity."""
            data = json.dumps(value).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            """Issue the fixture-only synthetic management token."""
            assert self.path == "/oauth/token"
            self.rfile.read(int(self.headers["Content-Length"]))
            self.send_json(
                {"access_token": "fixture-management-token", "expires_in": 300}
            )

        def do_GET(self):
            """Project exact by-email and fresh per-subject lookups."""
            assert self.headers["Authorization"] == "Bearer fixture-management-token"
            target = urllib.parse.urlsplit(self.path)
            # distinguish the outer forwarding mailbox from the known direct customer
            if target.path == "/api/v2/users-by-email":
                # a temporary identity failure does not establish an account mismatch
                if lookup[0] == "unavailable":
                    self.send_error(503)
                    return
                address = urllib.parse.parse_qs(target.query)["email"][0]
                assert address in (pending_address, customer_address)
                subject = (
                    forwarded_subject
                    if address == pending_address
                    else customer_subject
                )
                records = [profile(subject)]
                # model ambiguous, malformed and authoritative empty provider results
                if lookup[0] == "capped":
                    records.extend(
                        profile(f"auth0|fixture-over-cap-{index}") for index in range(8)
                    )
                    records[-1]["email_verified"] = True
                elif lookup[0] == "malformed-candidate":
                    records[0].pop("email")
                elif lookup[0] == "empty":
                    records = []
                # a second verified login for the same mailbox receives the same tickets
                if address == pending_address and ambiguous[0]:
                    records.append(profile(second_subject))
                self.send_json(records)
                return
            subject = urllib.parse.unquote(target.path.removeprefix("/api/v2/users/"))
            assert subject in (forwarded_subject, second_subject, customer_subject)
            value = profile(subject)
            # require explicit boolean verification from the exact fresh profile
            if lookup[0] == "missing-verification":
                value.pop("email_verified")
            elif lookup[0] == "invalid-verification":
                value["email_verified"] = "true"
            self.send_json(value)

    with http.server.HTTPServer(("127.0.0.1", 0), Identity) as issuer:
        tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        tls.load_cert_chain(issuer_folder / "server.crt", issuer_folder / "server.key")
        issuer.socket = tls.wrap_socket(issuer.socket, server_side=True)
        thread = threading.Thread(target=issuer.serve_forever, daemon=True)
        thread.start()
        try:
            environment = {
                **identity_env,
                "FERRY_LOCAL_TICKET_EMAIL_AUTH0_ENDPOINT": f"127.0.0.1:{issuer.server_port}",
                "FERRY_LOCAL_TICKET_EMAIL_AUTH0_CA": str(issuer_folder / "ca.crt"),
            }

            def reconcile(action, *, expected=0):
                """Run only the marked native authentication fixture."""
                result = subprocess.run(
                    [binary, f"--verify-disposable-ticket-email-{action}"],
                    env=environment,
                    check=False,
                    timeout=24,
                )
                assert result.returncode == expected

            def claim(address, *, expected=0):
                """Make only the selected mailbox due for one native tick."""
                assert address in (pending_address, customer_address)
                sql(
                    container,
                    f"""UPDATE ticket_email_mailboxes SET claim_after =
                        CASE WHEN address='{address}' THEN clock_timestamp()
                             ELSE clock_timestamp()+interval '1 hour' END""",
                )
                reconcile("claim", expected=expected)

            def owned(subject):
                """Read only one synthetic fixture wallet."""
                return sql(
                    container,
                    f"""SELECT "appMetadata"->>'tickets'||'|'||("appMetadata"->>'emailImportedTickets')
                        FROM "UserSettings" WHERE subject='{subject}'""",
                )

            forwarded_pending = f"""SELECT count(*) FROM ticket_email_pending p
                JOIN ticket_email_mailboxes m ON m.key=p.mailbox
                WHERE m.address='{pending_address}'"""
            assert sql(container, "SELECT count(*) FROM ticket_email_pending") == "2"
            complete_notice = """SELECT d.state||'|'||(i.raw IS NOT NULL)::text FROM ticket_email_deliveries d
                JOIN ticket_email_inbox i USING(sequence) WHERE i.import_state='complete'
                  AND i.semantic LIKE '%:forward' ORDER BY i.sequence"""
            # each incomplete result must leave the frozen code claimable without replying
            for inconclusive in (
                "unavailable",
                "capped",
                "malformed-candidate",
                "missing-verification",
                "invalid-verification",
            ):
                lookup[0] = inconclusive
                claim(pending_address, expected=1)
                assert sql(container, complete_notice) == ""
                assert sql(container, forwarded_pending) == "1"
            lookup[0] = "normal"
            claim(pending_address)
            assert sql(container, 'SELECT count(*) FROM "UserSettings"') == "0"
            # an exact but unverified account queues one recovery notice
            assert sql(container, complete_notice) == "pending|false"
            claim(pending_address)
            assert sql(container, complete_notice) == "pending|false"
            # finish the second complete forward after the first notice is queued
            sql(
                container,
                """UPDATE ticket_email_inbox SET next_at=clock_timestamp()
                WHERE import_state='queued' AND mailbox=(SELECT key FROM ticket_email_mailboxes
                    WHERE address='Forwarder@example.test')""",
            )
            reconcile("process")
            lookup[0] = "empty"
            claim(pending_address)
            assert sql(container, complete_notice) == "pending|false\npending|false"
            assert sql(container, forwarded_pending) == "1"
            lookup[0] = "normal"
            deliver_notices(binary, identity_env, folder, sql, container, direct)
            held_render_scheduler(binary, parser_port, environment, sql, container)
            imported = f'["{TICKET}"]|["{TICKET}"]'
            assert owned(customer_subject) == imported
            assert sql(container, forwarded_pending) == "1"

            # verification claims the retained codes even after the raw mail is released
            verified[0] = True
            ambiguous[0] = True
            claim(pending_address)
            # every verified login receives the decoded barcode, never the text-only codes
            assert owned(forwarded_subject) == imported
            assert owned(second_subject) == imported
            assert sql(container, "SELECT count(*) FROM ticket_email_pending") == "0"
            # a repeated sweep does not duplicate either wallet
            claim(pending_address)
            assert owned(forwarded_subject) == imported
            assert owned(second_subject) == imported
            ambiguous[0] = False

            # erase separately pending rows with the mailbox
            sql(
                container,
                """INSERT INTO ticket_email_pending(mailbox,generation,code,source)
                   SELECT mailbox,generation,'2222222222222222222222',sequence
                   FROM ticket_email_inbox WHERE import_state='complete' AND mailbox=(SELECT key FROM ticket_email_mailboxes
                     WHERE address='Forwarder@example.test') ORDER BY sequence LIMIT 1""",
            )
            reconcile("erase")
            assert sql(container, "SELECT count(*) FROM ticket_email_pending") == "0"
            assert (
                sql(
                    container,
                    """SELECT count(*) FROM ticket_email_deliveries d JOIN ticket_email_inbox i USING(sequence)
                   WHERE i.semantic LIKE '%:forward' AND d.state='erased'""",
                )
                == "4"
            )
            assert (
                sql(
                    container,
                    "SELECT suppressed::text FROM ticket_email_mailboxes ORDER BY suppressed",
                )
                == "false\nfalse\ntrue"
            )
            assert owned(customer_subject) == imported
        finally:
            issuer.shutdown()
            thread.join(timeout=2)


def check_parser_transport(
    binary: Path, python: Path, parser_port: int, *, complete_first: bool = False
) -> None:
    """Decode actual synthetic receipts through native TLS, PDF HTTP and PostgreSQL."""
    import http.client
    import shlex
    import ssl
    import tempfile

    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    runtime = PROJECT / "ticket-email-runtime"
    forwarded = synthetic_mail(python, forwarded=True)
    direct = synthetic_mail(python, forwarded=False)
    deferred = synthetic_mail(python, forwarded=True, held_render=True)
    complete = synthetic_mail(python, forwarded=True, outcome="complete")
    second_complete = synthetic_mail(
        python, forwarded=True, outcome="complete", order="20261221-55555555"
    )
    first, second = (complete, forwarded) if complete_first else (forwarded, complete)
    unsupported = synthetic_mail(python, forwarded=True, outcome="unsupported")
    with (
        fixture["database"](image_tag="postgres:16-bookworm", prepare=migrate) as (
            container,
            dsn,
        ),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-mail-http-"
        ) as scratch,
    ):
        folder = Path(scratch)
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](folder)
        classifier = folder / "classifier"
        # invoke only the fixed local classifier with scrubbed child environment
        classifier.write_text(
            "#!/bin/sh\nexec "
            + shlex.quote(str(python))
            + " -I -B "
            + shlex.quote(str(runtime / "classify.py"))
            + ' "$@"\n'
        )
        classifier.chmod(0o700)
        secret = "disposable-ticket-receive-k3y-" * 2
        environment = {
            "FERRY_LOCAL_PRODUCTION_HTTP": "1",
            "FERRY_LOCAL_HTTPS_CERT": str(folder / "server.crt"),
            "FERRY_LOCAL_HTTPS_KEY": str(folder / "server.key"),
            "FERRY_LOCAL_ENABLE_TICKET_EMAIL_FIXTURE": "1",
            "TICKET_EMAIL_RECEIVE_ENABLED": "1",
            "TICKET_EMAIL_REPLAY_SECRET": "disposable-ticket-replay-k3y-" * 2,
            "TICKET_EMAIL_INGRESS_SECRET": secret,
            "TICKET_EMAIL_CLASSIFIER": str(classifier),
            "TICKET_EMAIL_PDF_URL": f"http://127.0.0.1:{parser_port}/decode-v1",
        }
        context = ssl.create_default_context(cafile=str(folder / "ca.crt"))
        with fixture["application"](
            binary, dsn, False, tls_options=environment
        ) as port:
            # configured email intake alone never enables the public PDF route
            connection = http.client.HTTPSConnection(
                "127.0.0.1", port, context=context, timeout=4
            )
            try:
                connection.request(
                    "POST",
                    "/api/tickets/import-pdf-v1",
                    headers={
                        "Host": "ferry.fyi",
                        "Content-Type": "application/pdf",
                        "Content-Length": "4096",
                    },
                )
                response = connection.getresponse()
                response.read()
                assert response.status == 503
            finally:
                connection.close()
            assert (
                post_mail(
                    port,
                    context,
                    forwarded,
                    "invalid-fixture-secret",
                    "Forwarder@example.test",
                    send_body=False,
                )
                == 401
            )
            check_forward_capacity(
                port, context, first, direct, secret, fixture["sql"], container
            )
            # repeated deliveries acknowledge existing raw custody rather than adding codes
            for body, author in [
                (first, "Forwarder@example.test"),
                (second, "Forwarder@example.test"),
                (unsupported, "Forwarder@example.test"),
                (direct, "Wave2Go@wsdot.wa.gov"),
            ]:
                # known replays acknowledge their existing reservation and outbox intent
                for _ in range(2):
                    assert (
                        post_mail(port, context, body, secret, author, send_body=True)
                        == 202
                    )
            assert (
                post_mail(
                    port,
                    context,
                    second_complete,
                    secret,
                    "Forwarder@example.test",
                    send_body=True,
                )
                == 202
            )
            fixture["sql"](
                container,
                """UPDATE ticket_email_inbox SET next_at=clock_timestamp()+interval '1 hour'
                   WHERE sequence=(SELECT max(sequence) FROM ticket_email_inbox)""",
            )
            # hold this receipt for the actual scheduler rather than the one-shot fixture
            assert (
                post_mail(
                    port,
                    context,
                    deferred,
                    secret,
                    "Scheduler@example.test",
                    send_body=True,
                )
                == 202
            )
            fixture["sql"](
                container,
                """UPDATE ticket_email_inbox SET next_at=clock_timestamp()+interval '1 hour'
                   WHERE mailbox=(SELECT key FROM ticket_email_mailboxes WHERE address='Scheduler@example.test')""",
            )

        sql = fixture["sql"]
        assert (
            sql(
                container,
                "SELECT count(*) FROM ticket_email_inbox WHERE pdf_image_hold",
            )
            == "6"
        )
        # each accepted receipt reserves its worst-case decoded codes
        assert (
            sql(
                container,
                "SELECT string_agg(pending_slots::text,',') FROM ticket_email_inbox",
            )
            == "50,50,50,50,50,50"
        )
        native_environment = {
            "LC_ALL": "C",
            "FERRY_LOCAL_DATABASE_URL": dsn,
            **environment,
        }
        # the disposable native entry point processes one already admitted fixture receipt
        for _ in range(4):
            subprocess.run(
                [binary, "--verify-disposable-ticket-email-process"],
                env=native_environment,
                check=True,
                timeout=25,
            )
        assert (
            sql(
                container,
                "SELECT count(*) FROM ticket_email_inbox WHERE import_state='partial' AND NOT pdf_image_hold",
            )
            == "2"
        )
        # create notices only for settled forwards with an actual decoding issue
        assert (
            sql(
                container,
                """SELECT split_part(i.semantic,':',2)||'|'||i.import_state||'|'||d.state
                      ||'|'||(i.raw IS NOT NULL)::text
               FROM ticket_email_deliveries d JOIN ticket_email_inbox i USING(sequence)
               ORDER BY 1""",
            )
            == "direct|partial|pending|true\nforward|partial|pending|false\nforward|unsupported|pending|false"
        )
        # the first forward owns the code and both forwards release their reservations
        owner_state = "complete" if complete_first else "partial"
        assert (
            sql(
                container,
                """SELECT m.address||'|'||p.code||'|'||i.import_state||'|'||i.pending_slots
                   FROM ticket_email_pending p JOIN ticket_email_mailboxes m ON m.key=p.mailbox
                   JOIN ticket_email_inbox i ON i.sequence=p.source ORDER BY m.address""",
            )
            == f"Customer@example.test|{TICKET}|partial|0\nForwarder@example.test|{TICKET}|{owner_state}|0"
        )
        # the complete forward references the actual source in either decode order
        assert sql(
            container,
            """SELECT i.sequence=p.source FROM ticket_email_inbox i JOIN ticket_email_pending p
            ON p.mailbox=i.mailbox AND p.generation=i.generation AND p.source=ANY(i.notice_pending_sources)
            WHERE i.import_state='complete'""",
        ) == ("t" if complete_first else "f")
        assert sql(container, "SELECT count(*) FROM ticket_pdf_documents") == "0"
        claim_and_erase(
            binary, native_environment, folder, sql, container, parser_port, direct
        )
    print(
        "native PDF email fixture: real decoding, outer-sender pending claim, wallet import and erasure passed"
    )


def main() -> None:
    """Run just the ticket email native fixtures with the pinned runtime build."""
    import argparse
    import tempfile

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--python", type=Path)
    parser.add_argument("--parser-port", type=int)
    args = parser.parse_args()
    # the extended fixture requires both a vetted local interpreter and a loopback parser port
    if (args.python is None) != (args.parser_port is None) or (
        args.parser_port is not None and not 1 <= args.parser_port <= 65_535
    ):
        parser.error("use --python and --parser-port together")

    def verify(binary: Path) -> None:
        """Keep the default database check independent of parser packaging."""
        check(binary)
        # run the real parser transport only when an explicit local fixture was supplied
        if args.python is not None:
            python = args.python.absolute()
            # prove both shared-code ownership orders through the real decoder
            check_parser_transport(binary, python, args.parser_port)
            check_parser_transport(
                binary, python, args.parser_port, complete_first=True
            )
            runpy.run_path(str(HERE / "ticket_pdf_upload_smoke.py"))["check"](
                binary, python, args.parser_port
            )

    # use an already built native binary when preserving matching release evidence
    if args.binary is not None:
        verify(args.binary.absolute())
        return
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ticket-email-smoke-"
    ) as folder:
        launch = runpy.run_path(str(HERE / "launch.py"))
        verify(launch["build"](Path(folder)))


if __name__ == "__main__":
    main()
