"""Exercise the physical Wave2Go ticket owner through TLS and PostgreSQL."""

import contextlib
import http.server
import json
import runpy
import shutil
import ssl
import subprocess
import tempfile
import threading
from datetime import datetime
from pathlib import Path
from urllib.parse import parse_qs, urlsplit
from zoneinfo import ZoneInfo

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]
WAVE2GO_HOST = "wave2go.wsdot.com"
SUBJECT = "auth0|fixture-ticket-account"
SUCCESS_ID = "anonymous-redirect"
SAVED_ID = "saved-42"
CHALLENGE_ID = "provider-challenge"
MISSING_ID = "missing-ticket"
PATHS = tuple(
    f"/api/tickets/{ticket_id}"
    for ticket_id in (
        SAVED_ID,
        CHALLENGE_ID,
        MISSING_ID,
    )
)
ORACLE = r"""
const crypto = require("node:crypto");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");
(async () => {
  const paths = JSON.parse(process.argv[1]);
  const accessKeys = await jose.generateKeyPair("RS256", { modulusLength: 2048 });
  const proofKeys = await jose.generateKeyPair("ES256");
  const accessJwk = await jose.exportJWK(accessKeys.publicKey);
  const proofJwk = await jose.exportJWK(proofKeys.publicKey);
  accessJwk.alg = "RS256";
  accessJwk.kid = "fixture-ticket-key";
  accessJwk.use = "sig";
  const thumbprint = await jose.calculateJwkThumbprint(proofJwk, "sha256");
  const token = await new jose.SignJWT({
    client_id: "fixture-ticket-client", cnf: { jkt: thumbprint },
    jti: "fixture-ticket-token",
  })
    .setProtectedHeader({ alg: "RS256", kid: accessJwk.kid, typ: "JWT" })
    .setIssuer("https://fixture-auth0.invalid/")
    .setAudience("https://ferry.fyi/api")
    .setSubject("auth0|fixture-ticket-account")
    .setIssuedAt(1800000000).setNotBefore(1700000000).setExpirationTime(2000000000)
    .sign(accessKeys.privateKey);
  const tokenHash = jose.base64url.encode(
    crypto.createHash("sha256").update(token, "ascii").digest(),
  );
  const proofs = {};
  for (const path of paths) {
    proofs[path] = {};
    for (const method of ["GET", "HEAD"]) {
      for (const generation of [0, 1]) {
        proofs[path][`${method}${generation}`] = await new jose.SignJWT({
          ath: tokenHash, htm: method, htu: `https://ferry.fyi${path}`,
          iat: 1800000000, jti: crypto.randomUUID(),
        })
          .setProtectedHeader({ alg: "ES256", jwk: proofJwk, typ: "application/dpop+jwt" })
          .sign(proofKeys.privateKey);
      }
    }
  }
  process.stdout.write(JSON.stringify({ accessJwk, proofs, token }));
})().catch(() => {
  process.stderr.write("synthetic ticket auth generation failed\n");
  process.exitCode = 1;
});
"""


class FixtureServer(http.server.ThreadingHTTPServer):
    """Retire independent provider connections without delaying shutdown."""

    daemon_threads = True


def generate_fixture(node: str) -> dict[str, object]:
    """Generate one signed account token and route-bound DPoP proofs."""
    result = subprocess.run(
        [node, "-e", ORACLE, json.dumps(PATHS, separators=(",", ":"))],
        cwd=PROJECT,
        env={"LC_ALL": "C"},
        capture_output=True,
        text=True,
        check=True,
        timeout=8,
    )
    generated = json.loads(result.stdout)
    assert set(generated) == {"accessJwk", "proofs", "token"}
    return generated


def ticket_html(ticket_id: str) -> bytes:
    """Return nested, entity-bearing HTML that requires the real DOM projection."""
    return f"""<!doctype html>
<html><body><div id="unrelated"><span data-text="Status">Wrong</span></div>
<div id="TicketLookup"><section>
  <span data-text="Description">Vehicle &amp; <b>rider</b> pass</span>
  <span data-text="ExpirationDate">July 21, 2027</span>
  <span data-text="VisualId">{ticket_id}</span>
  <span data-text="ItemName">Vehicle <i>Fare</i></span>
  <span data-text="Plu">fixture-plu</span>
  <span data-text="Price">$12.50</span>
  <span data-text="Status">Active</span>
  <span data-text="TotalRemainingUses"><strong>3</strong></span>
</section></div></body></html>""".encode()


@contextlib.contextmanager
def wave2go(folder: Path):
    """Serve a same-origin redirect chain and bounded ticket outcomes over TLS."""
    observed: list[dict[str, str | None]] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        """Implement only the Wave2Go resources selected by the typed provider."""

        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            """Keep sensitive ticket identifiers out of test diagnostics."""

        def do_GET(self) -> None:
            """Return the scripted landing, redirect, ticket, or refusal response."""
            observed.append(
                {
                    "path": self.path,
                    "host": self.headers.get("Host"),
                    "cookie": self.headers.get("Cookie"),
                    "referer": self.headers.get("Referer"),
                    "user_agent": self.headers.get("User-Agent"),
                }
            )
            parsed = urlsplit(self.path)
            # the initial landing proves path-relative redirect resolution
            if parsed.path == "/webstore/landingPage":
                assert parsed.query == "cg=21&c=76"
                assert self.headers.get("Cookie") is None
                assert self.headers.get("Referer") is None
                self.send_empty(302, "landingFinal?cg=21&c=76")
                return
            # the redirected landing is the only source of provider session cookies
            if parsed.path == "/webstore/landingFinal":
                assert parsed.query == "cg=21&c=76"
                assert self.headers.get("Cookie") is None
                self.send_html(
                    200,
                    b"<!doctype html><title>Wave2Go</title>",
                    cookies=(
                        "session=fixture-session; Path=/; HttpOnly",
                        "route=blue; Path=/",
                    ),
                )
                return
            query = parse_qs(parsed.query, keep_blank_values=True)
            ticket_id = query.get("VisualID", [""])[0]
            # every ticket request retains the session, fixed referer, and selected user agent
            if parsed.path.startswith("/webstore/account/"):
                assert (
                    self.headers.get("Cookie") == "session=fixture-session; route=blue"
                )
                assert self.headers.get("Referer") == (
                    "https://wave2go.wsdot.com/webstore/landingPage?cg=21&c=76"
                )
                assert self.headers.get("User-Agent") == (
                    "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)"
                )
            # successful initial requests prove absolute same-origin redirects
            if parsed.path == "/webstore/account/ticketLookup.aspx" and ticket_id in {
                SUCCESS_ID,
                SAVED_ID,
            }:
                self.send_empty(
                    302,
                    f"https://{WAVE2GO_HOST}/webstore/account/ticketResult.aspx?VisualID={ticket_id}",
                )
                return
            # the redirected result carries the complete document projection
            if parsed.path == "/webstore/account/ticketResult.aspx" and ticket_id in {
                SUCCESS_ID,
                SAVED_ID,
            }:
                self.send_html(200, ticket_html(ticket_id))
                return
            # challenges are terminal even when they resemble an upstream authorization response
            if ticket_id == CHALLENGE_ID:
                self.send_html(403, b"<!doctype html><title>Just a moment...</title>")
                return
            # an empty lookup container is a clean not-found result
            if ticket_id == MISSING_ID:
                self.send_html(
                    200, b'<!doctype html><div id="TicketLookup"><p>none</p></div>'
                )
                return
            self.send_html(404, b"<!doctype html><title>not found</title>")

        def send_empty(self, status: int, location: str) -> None:
            """Send one fully framed redirect without a response body."""
            self.send_response(status)
            self.send_header("Location", location)
            self.send_header("Content-Length", "0")
            self.send_header("Connection", "close")
            self.end_headers()

        def send_html(
            self,
            status: int,
            body: bytes,
            *,
            cookies: tuple[str, ...] = (),
        ) -> None:
            """Send one identity-coded bounded HTML representation."""
            try:
                self.send_response(status)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                # preserve repeated Set-Cookie fields for provider parsing
                for cookie in cookies:
                    self.send_header("Set-Cookie", cookie)
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                # the Rust deadline may retire its one fixture socket first
                return

    fixture = runpy.run_path(str(HERE / "pg_tls_smoke.py"))
    fixture["certificates"](folder, f"DNS:{WAVE2GO_HOST}")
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


def response_body(response: tuple[int, bytes, dict[str, str]]) -> dict[str, object]:
    """Return the ordinary API body from one fully buffered response."""
    return json.loads(response[1])["body"]


def success_body(response: tuple[int, bytes, dict[str, str]], ticket_id: str) -> None:
    """Assert the complete DOM-derived ticket and private response metadata."""
    assert response[0] == 200, response[:2]
    body = response_body(response)
    expected_expiration = (
        datetime(2027, 7, 21, tzinfo=ZoneInfo("America/Los_Angeles")).timestamp() * 1000
    )
    assert body["description"] == "Vehicle & rider pass"
    assert body["expirationDate"] == expected_expiration
    assert body["id"] == ticket_id
    assert body["name"] == "Vehicle Fare"
    assert body["plu"] == "fixture-plu"
    assert body["price"] == "$12.50"
    assert body["status"] == "Active"
    assert body["usesRemaining"] == 3
    assert isinstance(body["sourceUpdatedAt"], (int, float))
    assert response[2]["cache-control"] == "no-store"
    assert response[2]["cdn-cache-control"] == "no-store"
    assert response[2]["surrogate-control"] == "no-store"


def check(binary: Path) -> None:
    """Prove redirects, DOM projection, optional auth, persistence, HEAD, and refusals."""
    node = shutil.which("node")
    # signed optional-auth behavior requires the checked-in Node jose implementation
    if node is None:
        raise RuntimeError("Node is required for the signed ticket fixture")
    feature = runpy.run_path(str(HERE / "feature_smoke.py"))
    schema = runpy.run_path(str(HERE / "schema_smoke.py"))
    account = runpy.run_path(str(HERE / "account_http_smoke.py"))
    auth = runpy.run_path(str(HERE / "feature_auth_http_smoke.py"))
    generated = generate_fixture(node)
    with (
        feature["database"](
            image_tag="postgres:16-bookworm", prepare=schema["migrate"]
        ) as (container, dsn),
        tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ticket-http-"
        ) as scratch,
    ):
        root = Path(scratch)
        issuer_folder = root / "issuer"
        provider_folder = root / "provider"
        application_folder = root / "application"
        issuer_folder.mkdir()
        provider_folder.mkdir()
        application_folder.mkdir()
        runpy.run_path(str(HERE / "pg_tls_smoke.py"))["certificates"](
            application_folder
        )
        sql = feature["sql"]
        with (
            auth["issuer"](generated, issuer_folder) as (issuer_port, _issuer_observed),
            wave2go(provider_folder) as (provider_port, observed),
        ):
            environment = {
                "FERRY_LOCAL_ENABLE_WAVE2GO_FIXTURE": "1",
                "FERRY_LOCAL_WAVE2GO_FIXTURE_CA": str(provider_folder / "ca.crt"),
                "FERRY_LOCAL_WAVE2GO_FIXTURE_ENDPOINT": f"127.0.0.1:{provider_port}",
            }
            with account["application"](
                binary,
                dsn,
                issuer_port,
                issuer_folder,
                application_folder,
                environment,
            ) as port:
                ca = application_folder / "ca.crt"
                token = generated["token"]
                proofs = generated["proofs"]

                anonymous = account["request"](
                    port, ca, "GET", f"/api/tickets/{SUCCESS_ID}"
                )
                assert anonymous[0] == 200, (anonymous[:2], observed)
                success_body(anonymous, SUCCESS_ID)
                first_provider_count = len(observed)
                assert first_provider_count == 4, observed

                head = account["request"](
                    port, ca, "HEAD", f"/api/tickets/{SUCCESS_ID}"
                )
                assert head[0] == 200 and not head[1]
                assert int(head[2]["content-length"]) == len(anonymous[1])
                assert len(observed) == first_provider_count

                saved_path = f"/api/tickets/{SAVED_ID}"
                saved = account["request"](
                    port,
                    ca,
                    "GET",
                    saved_path,
                    token=token,
                    proof=proofs[saved_path]["GET0"],
                )
                success_body(saved, SAVED_ID)
                assert (
                    sql(
                        container,
                        """SELECT "subject" || '|' || "ticketId" || '|' ||
                               ("ticketData"->>'id')
                          FROM "UserTickets";""",
                    )
                    == f"{SUBJECT}|{SAVED_ID}|{SAVED_ID}"
                )

                provider_before_auth_refusal = len(observed)
                wrong_proof = account["request"](
                    port,
                    ca,
                    "GET",
                    saved_path,
                    token=token,
                    proof=proofs[saved_path]["HEAD0"],
                )
                # source optional auth collapses verifier refusal to anonymous lookup
                success_body(wrong_proof, SAVED_ID)
                assert len(observed) == provider_before_auth_refusal

                challenge_path = f"/api/tickets/{CHALLENGE_ID}"
                challenge = account["request"](
                    port,
                    ca,
                    "GET",
                    challenge_path,
                    token=token,
                    proof=proofs[challenge_path]["GET0"],
                )
                assert challenge[0] == 503
                assert response_body(challenge)["error"] == "ticket_lookup_unavailable"
                assert response_body(challenge)["status"] == 403
                assert challenge[2]["x-robots-tag"] == "noindex, noarchive"

                missing_path = f"/api/tickets/{MISSING_ID}"
                missing = account["request"](
                    port,
                    ca,
                    "GET",
                    missing_path,
                    token=token,
                    proof=proofs[missing_path]["GET0"],
                )
                assert missing[0] == 404
                assert response_body(missing) == {"error": "ticket_not_found"}
                assert (
                    sql(
                        container,
                        f"""SELECT count(*) FROM "UserTickets"
                         WHERE "subject" <> '{SUBJECT}';""",
                    )
                    == "0"
                )

            persisted_provider_count = len(observed)
            # a new process must serve the fresh account row without any provider effect
            with account["application"](
                binary,
                dsn,
                issuer_port,
                issuer_folder,
                application_folder,
                environment,
            ) as port:
                replay = account["request"](
                    port,
                    application_folder / "ca.crt",
                    "GET",
                    f"/api/tickets/{SAVED_ID}",
                    token=generated["token"],
                    proof=generated["proofs"][f"/api/tickets/{SAVED_ID}"]["GET1"],
                )
                success_body(replay, SAVED_ID)
                assert len(observed) == persisted_provider_count

        assert all(item["host"] == WAVE2GO_HOST for item in observed)
        assert sql(container, 'SELECT count(*) FROM "TicketLookupControls";') == "1"
        print(
            "Wave2Go ticket HTTP smoke: fixed TLS redirects, html5ever DOM projection, "
            "optional DPoP auth, HEAD, challenge refusal, and account PostgreSQL replay passed"
        )


if __name__ == "__main__":
    raise SystemExit("import ticket_http_smoke.py and call check(binary)")
