"""Verify signed synchronous PDF ticket imports through actual native HTTP."""

import concurrent.futures
import contextlib
import http.client
import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
UPLOAD = "/api/tickets/import-pdf-v1"
LEGACY = "/api/tickets/parse-pdf"
OWNER = "auth0|fixture-pdf-owner"
NEIGHBOR = "auth0|fixture-pdf-neighbor"
# invented codes drawn by the synthetic fixture pages
TICKET = "111000222333444555"
LINK = "qr:" + urllib.parse.quote(
    "https://example.test/ticket?VisualID=990000111", safe="-_.!~*'()"
)
HELD = "333000444555666777"
ORACLE = r"""
const crypto = require("node:crypto");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");
// issue test-only signed identities bound to the fixed public upload target
(async () => {
  const signing = await jose.generateKeyPair("RS256", { modulusLength: 2048 });
  const proof = await jose.generateKeyPair("ES256");
  const accessJwk = await jose.exportJWK(signing.publicKey);
  const proofJwk = await jose.exportJWK(proof.publicKey);
  Object.assign(accessJwk, { alg: "RS256", kid: "fixture-pdf", use: "sig" });
  const jkt = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const users = [];
  // independent verified subjects use the same disposable issuer
  for (const subject of ["auth0|fixture-pdf-owner", "auth0|fixture-pdf-neighbor"]) {
    const token = await new jose.SignJWT({
      client_id: "fixture-pdf-client", cnf: {jkt}, jti: crypto.randomUUID(),
    }).setProtectedHeader({alg: "RS256", kid: accessJwk.kid, typ: "JWT"})
      .setIssuer("https://fixture-auth0.invalid/").setAudience("https://ferry.fyi/api")
      .setSubject(subject).setIssuedAt(1800000000).setNotBefore(1700000000)
      .setExpirationTime(2000000000).sign(signing.privateKey);
    const ath = jose.base64url.encode(crypto.createHash("sha256").update(token).digest());
    const proofs = [];
    // use independent proof IDs for the replay, format, budget and revocation checks
    for (let index = 0; index < 10; ++index) {
      proofs.push(await new jose.SignJWT({
        ath, htm: "POST", htu: "https://ferry.fyi/api/tickets/import-pdf-v1",
        iat: 1800000000, jti: crypto.randomUUID(),
      }).setProtectedHeader({alg: "ES256", jwk: proofJwk, typ: "application/dpop+jwt"})
        .sign(proof.privateKey));
    }
    users.push({ token, proofs });
  }
  process.stdout.write(JSON.stringify({ accessJwk, users }));
})().catch(() => {
  process.stderr.write("synthetic signed PDF upload fixture generation failed\n");
  process.exitCode = 1;
});
"""


def synthetic_pdf(python: Path, variant: str = "normal") -> bytes:
    """Generate only invented codes, a distinct race input or a page without codes."""
    return subprocess.check_output(
        [
            python,
            "-B",
            "-c",
            (
                "from test_render_pdf import BARCODE, synthetic_pdf; import sys; "
                "pages = {'normal': None, 'held': (((BARCODE, sys.argv[2]),),), "
                "'blank': ((),)}[sys.argv[1]]; "
                "sys.stdout.buffer.write(synthetic_pdf() if pages is None "
                "else synthetic_pdf(pages))"
            ),
            variant,
            HELD,
        ],
        cwd=PROJECT / "ticket-email-runtime",
        env={"LC_ALL": "C"},
        timeout=10,
    )


@contextlib.contextmanager
def renderer_barrier(parser_port: int):
    """Forward the actual renderer response and optionally hold it at a test latch."""
    reached = threading.Event()
    resume = threading.Event()
    held = threading.Event()
    requests = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Proxy only the reviewed renderer operation to the supplied loopback fixture."""

        def log_message(self, *_):
            """Never log test document transport details."""

        def do_POST(self):
            """Relay known native protocol fields without changing response bytes."""
            assert self.path == "/decode-v1"
            requests.append(1)
            size = int(self.headers["Content-Length"])
            assert 1 <= size <= 20 * 1024 * 1024
            content = self.rfile.read(size)
            assert len(content) == size
            headers = {
                key: self.headers[key]
                for key in (
                    "Content-Type",
                    "X-Ferry-Ticket-Pdf-Max-Pages",
                    "X-Ferry-Ticket-Pdf-Max-Codes",
                    "X-Ferry-Ticket-Pdf-Timeout-Ms",
                )
            }
            connection = http.client.HTTPConnection(
                "127.0.0.1", parser_port, timeout=10
            )
            try:
                connection.request("POST", "/decode-v1", body=content, headers=headers)
                response = connection.getresponse()
                payload = response.read(128 * 1024)
                # pause between decoding and the wallet write to inject the privacy fence
                if held.is_set():
                    reached.set()
                    assert resume.wait(timeout=7), (
                        "renderer fixture latch did not release"
                    )
                self.send_response(response.status)
                self.send_header("Content-Type", response.getheader("Content-Type"))
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            finally:
                connection.close()

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server.server_port, held, reached, resume, requests
        finally:
            resume.set()
            server.shutdown()
            thread.join(timeout=2)


def upload(
    port,
    context,
    target=UPLOAD,
    *,
    credential=None,
    content=None,
    length=None,
    media="application/pdf",
    origin="https://ferry.fyi",
):
    """Post an authenticated raw PDF or an intentionally unfulfilled body declaration."""
    headers = {"Host": "ferry.fyi", "Origin": origin, "Content-Type": media}
    # only signed fixture requests carry credentials
    if credential is not None:
        headers["Authorization"] = "DPoP " + credential["token"]
        headers["DPoP"] = credential["proofs"].pop()
    # a synthetic declared length allows proof of rejection before body collection
    if length is not None:
        headers["Content-Length"] = str(length)
    connection = http.client.HTTPSConnection(
        "127.0.0.1", port, context=context, timeout=4 if content is None else 42
    )
    try:
        connection.request("POST", target, body=content, headers=headers)
        response = connection.getresponse()
        assert response.getheader("Cache-Control") == "no-store"
        return response.status, json.loads(response.read()), dict(response.getheaders())
    finally:
        connection.close()


def wallet(sql, container, subject):
    """Read only a synthetic fixture wallet."""
    return json.loads(
        sql(
            container,
            f"""SELECT coalesce("appMetadata"->'tickets','[]'::jsonb)
                FROM "UserSettings" WHERE subject='{subject}'""",
        )
        or "null"
    )


def check(binary: Path, python: Path, parser_port: int) -> None:
    """Prove early rejection, synchronous wallet additions and a revocation race."""
    node = shutil.which("node")
    # the checked-in test issuer uses only the local Node dependency
    if node is None:
        raise RuntimeError("Node is required for the signed PDF fixture")
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    mail = runpy.run_path(str(HERE / "ticket_email_smoke.py"))
    revocation = runpy.run_path(str(HERE / "revocation_smoke.py"))
    tls = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
    generated = json.loads(
        subprocess.check_output(
            [node, "-e", ORACLE], cwd=PROJECT, env={"LC_ALL": "C"}, timeout=8
        )
    )
    owner, neighbor = generated["users"]
    document = synthetic_pdf(python)

    def migrate(dsn):
        """Apply only the feature, revocation and wallet schemas on the marked fixture."""
        fixture["migrate_fixture"](dsn)
        mail["migrate"](dsn)
        subprocess.run(
            [node, "-e", revocation["MIGRATION"]],
            cwd=PROJECT,
            env={"LC_ALL": "C", "FERRY_FIXTURE_DSN": dsn},
            check=True,
            timeout=10,
        )

    with (
        fixture["database"](image_tag="postgres:16-bookworm", prepare=migrate) as (
            container,
            dsn,
        ),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-pdf-upload-"
        ) as scratch,
        renderer_barrier(parser_port) as (worker, held, reached, resume, requests),
    ):
        app = Path(scratch) / "app"
        app.mkdir()
        issuer_folder = Path(scratch) / "issuer"
        issuer_folder.mkdir()
        tls["certificates"](app)
        context = ssl.create_default_context(cafile=str(app / "ca.crt"))
        sql = fixture["sql"]
        with auth["issuer"](generated, issuer_folder) as (issuer_port, _):
            flags = {
                "FERRY_LOCAL_PRODUCTION_HTTP": "1",
                "FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE": "1",
                "FERRY_LOCAL_AUTH0_FIXTURE_ENDPOINT": f"127.0.0.1:{issuer_port}",
                "FERRY_LOCAL_AUTH0_FIXTURE_CA": str(issuer_folder / "ca.crt"),
                "FERRY_LOCAL_HTTPS_CERT": str(app / "server.crt"),
                "FERRY_LOCAL_HTTPS_KEY": str(app / "server.key"),
                "TICKET_PDF_UPLOAD_ENABLED": "1",
                "TICKET_PDF_UPLOAD_URL": f"http://127.0.0.1:{worker}/decode-v1",
            }
            with fixture["application"](binary, dsn, True, tls_options=flags) as port:
                assert upload(port, context, LEGACY, length=4096)[0] == 410
                denied = upload(port, context, length=4096)
                assert denied[0] == 401
                assert any(key.lower() == "www-authenticate" for key in denied[2])
                assert (
                    upload(port, context, origin="https://outside.example.test")[0]
                    == 403
                )
                assert (
                    upload(port, context, credential=owner, media="image/png")[0] == 415
                )
                assert (
                    upload(
                        port, context, credential=owner, length=20 * 1024 * 1024 + 1
                    )[0]
                    == 413
                )
                assert (
                    upload(port, context, credential=owner, content=b"invalid")[0]
                    == 422
                )
                assert requests == []

                expected = {
                    "pageCount": 2,
                    "tickets": [TICKET, LINK],
                    "partial": False,
                }
                first_status, first, _ = upload(
                    port, context, credential=owner, content=document
                )
                assert first_status == 200
                assert first["body"] == {**expected, "added": 2}
                assert wallet(sql, container, OWNER) == [TICKET, LINK]

                # the same document again reports nothing new
                replay_status, replay, _ = upload(
                    port, context, credential=owner, content=document
                )
                assert replay_status == 200 and replay["body"] == {
                    **expected,
                    "added": 0,
                }
                # an explicit upload restores a ticket the owner had removed
                sql(
                    container,
                    f"""SELECT ferry_mutate_ticket_wallet('{OWNER}','manual:fixture-remove',
                        'remove',ARRAY['{TICKET}'],NULL)""",
                )
                assert wallet(sql, container, OWNER) == [LINK]
                restore_status, restored, _ = upload(
                    port, context, credential=owner, content=document
                )
                assert restore_status == 200
                assert restored["body"] == {**expected, "added": 1}
                assert wallet(sql, container, OWNER) == [LINK, TICKET]
                neighbor_status, separate, _ = upload(
                    port, context, credential=neighbor, content=document
                )
                assert neighbor_status == 200
                assert separate["body"] == {**expected, "added": 2}
                assert wallet(sql, container, NEIGHBOR) == [TICKET, LINK]
                # a page without codes completes without touching any wallet
                blank_status, blank, _ = upload(
                    port,
                    context,
                    credential=neighbor,
                    content=synthetic_pdf(python, "blank"),
                )
                assert blank_status == 200
                assert blank["body"] == {
                    "pageCount": 1,
                    "tickets": [],
                    "added": 0,
                    "partial": False,
                }
                assert wallet(sql, container, NEIGHBOR) == [TICKET, LINK]
                # imports never keep the document or its pages
                assert (
                    sql(container, "SELECT count(*) FROM ticket_pdf_documents") == "0"
                )

                # hold a different PDF after actual decoding, then delete and revoke its owner
                held.set()
                with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                    response = pool.submit(
                        upload,
                        port,
                        context,
                        credential=owner,
                        content=synthetic_pdf(python, "held"),
                    )
                    try:
                        assert reached.wait(timeout=6), (
                            "signed upload did not reach the decode barrier"
                        )
                        digest = revocation["digest"](OWNER)
                        sql(
                            container,
                            f"""
                            BEGIN;
                            INSERT INTO "AdminSessionRevocations"
                              ("subjectHash","revokedAfter","expiresAt","createdAt","updatedAt")
                            VALUES ('{digest}',to_timestamp(1800000000),to_timestamp(2000000000),now(),now());
                            DELETE FROM "UserSettings" WHERE subject='{OWNER}';
                            COMMIT;
                            """,
                        )
                    finally:
                        resume.set()
                    assert response.result(timeout=8)[0] in (401, 403, 503)
                # the revoked owner's wallet is not recreated by the late import
                assert sql(container, 'SELECT subject FROM "UserSettings"') == NEIGHBOR
                assert HELD not in json.dumps(wallet(sql, container, NEIGHBOR))
                rendered_attempts = len(requests)
                assert upload(port, context, credential=owner, length=4096)[0] == 401
                assert len(requests) == rendered_attempts
    print(
        "native PDF upload fixture: signed ownership, synchronous wallet import, counts and revocation passed"
    )
