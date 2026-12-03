"""Exercise the strict archive receiver against generated loopback TLS peers."""

import hashlib
import os
import socket
import ssl
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path

import cargo_archive_capture_inputs as inputs
import cargo_archive_https as archive_https
import cargo_archive_stage_capture as capture_stage

BODY = b"generated loopback archive"
REQUEST = inputs.ArchiveRequest(
    name="archive-alpha",
    version="1.2.3",
    filename="archive-alpha-1.2.3.crate",
    url="https://static.crates.io/crates/archive-alpha/archive-alpha-1.2.3.crate",
    sha256=hashlib.sha256(BODY).hexdigest(),
    body_bytes=len(BODY),
)
EXPECTED_REQUEST = (
    b"GET /crates/archive-alpha/archive-alpha-1.2.3.crate HTTP/1.1\r\n"
    b"Host: static.crates.io\r\n"
    b"Connection: close\r\n"
    b"Accept-Encoding: identity\r\n"
    b"User-Agent: Ferry-FYI-Archive-Review/1\r\n\r\n"
)
MANIFEST = (
    b'[package]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
    b"[features]\nproduction = []\n"
)
LOCK = f'''version = 4

[[package]]
name = "archive-alpha"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{REQUEST.sha256}"

[[package]]
name = "ferry-fixture"
version = "0.0.0"
'''.encode()


# bind the one generated archive to exact synthetic Cargo input bytes
def locked_scope():
    review = inputs.ReviewScope(
        requests=(REQUEST,),
        excluded=(),
        manifest_sha256=hashlib.sha256(MANIFEST).hexdigest(),
        lock_sha256=hashlib.sha256(LOCK).hexdigest(),
        review_sha256=hashlib.sha256(b"generated HTTPS stage fixture").hexdigest(),
    )
    return inputs.bind_lock(review, MANIFEST, LOCK)


# snapshot only operation-owned stage roots for cleanup evidence
def owned_stage_roots():
    return set(Path("/dev/shm").glob("ferry-archive-capture.*"))


# generate one disposable self-signed certificate with an explicit SAN
def generate_certificate(root, label, hostname):
    key = root / f"{label}.key"
    certificate = root / f"{label}.pem"
    config = root / "openssl.cnf"
    command = (
        "/usr/bin/openssl",
        "req",
        "-new",
        "-x509",
        "-nodes",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-keyout",
        str(key),
        "-out",
        str(certificate),
        "-days",
        "1",
        "-sha256",
        "-subj",
        f"/CN={hostname}",
        "-addext",
        f"subjectAltName=DNS:{hostname}",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,digitalSignature,keyCertSign",
        "-config",
        str(config),
    )
    subprocess.run(
        command,
        cwd=root,
        env={
            "HOME": str(root),
            "LC_ALL": "C",
            "OPENSSL_CONF": str(config),
            "PATH": "/usr/bin:/bin",
            "RANDFILE": "/dev/null",
        },
        stdin=subprocess.DEVNULL,
        capture_output=True,
        timeout=5,
        check=True,
    )
    return certificate, key


# build one complete HTTP/1.1 response from exact fixture fields
def wire_response(status, headers, body=b""):
    lines = [f"HTTP/1.1 {status}"]
    # preserve duplicate fields and caller-selected case on the wire
    for name, value in headers:
        lines.append(f"{name}: {value}")
    return ("\r\n".join(lines) + "\r\n\r\n").encode("ascii") + body


class LoopbackDialer:
    """Connect only to one already-listening ephemeral loopback endpoint."""

    # retain the exact endpoint and every supplied deadline budget
    def __init__(self, address):
        self.address = address
        self.calls = []

    # open one IPv4 loopback connection without hostname resolution
    def __call__(self, timeout):
        # reject an adapter that omits its positive global deadline budget
        if not isinstance(timeout, (int, float)) or timeout <= 0:
            raise AssertionError("dialer received a non-positive timeout")
        self.calls.append(timeout)
        connection = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        connection.settimeout(timeout)
        # close an incomplete connection rather than leaking a test descriptor
        try:
            connection.connect(("127.0.0.1", self.address[1]))
        except BaseException:
            connection.close()
            raise
        return connection


class LoopbackTLSServer:
    """Serve one generated response over one genuine loopback TLS connection."""

    # bind before the client starts so readiness never depends on sleeps
    def __init__(self, certificate, key, fragments, *, clean_close=True):
        self.fragments = fragments
        self.clean_close = clean_close
        self.requests = []
        self.server_names = []
        self.accepts = 0
        self.failure = None
        self.handshake_failure = None
        self.shutdown_failure = None
        self.listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen(1)
        self.listener.settimeout(2)
        self.address = self.listener.getsockname()
        self.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.context.minimum_version = ssl.TLSVersion.TLSv1_2
        self.context.load_cert_chain(certificate, key)
        self.context.set_servername_callback(self._record_server_name)
        self.thread = threading.Thread(target=self._serve, daemon=True)

    # record the authenticated-name request without changing TLS selection
    def _record_server_name(self, _socket, server_name, _context):
        self.server_names.append(server_name)

    # start the sole listener worker after its socket is ready
    def __enter__(self):
        self.thread.start()
        return self

    # close the listener and prove the bounded worker always terminates
    def __exit__(self, _type, _value, _traceback):
        self.listener.close()
        self.thread.join(timeout=3)
        # fail rather than leave an unbounded background network fixture
        if self.thread.is_alive():
            raise AssertionError("loopback TLS server did not terminate")

    # accept and serve at most one request without retry or secondary routing
    def _serve(self):
        try:
            accepted, _address = self.listener.accept()
            self.accepts += 1
            accepted.settimeout(2)
            with accepted:
                # retain certificate-alert failures separately from harness faults
                try:
                    tls = self.context.wrap_socket(accepted, server_side=True)
                except ssl.SSLError as error:
                    self.handshake_failure = error
                    return
                with tls:
                    request = bytearray()
                    # read only one bounded header block from the authenticated peer
                    while b"\r\n\r\n" not in request:
                        fragment = tls.recv(4096)
                        # fail on a request that closes before its header terminator
                        if not fragment:
                            raise AssertionError("client closed before sending headers")
                        request.extend(fragment)
                        # prevent the fixture from accepting an unbounded request
                        if len(request) > 16 * 1024:
                            raise AssertionError("client request exceeded test bound")
                    self.requests.append(bytes(request))
                    # use separate SSL writes so extra-body cases cross a record boundary
                    for fragment in self.fragments:
                        tls.sendall(fragment)
                    # emit an authenticated close_notify for ordinary fixtures
                    if self.clean_close:
                        try:
                            tls.unwrap()
                        except (OSError, ssl.SSLError) as error:
                            self.shutdown_failure = error
                    else:
                        descriptor = tls.detach()
                        os.close(descriptor)
        except (AssertionError, OSError) as error:
            self.failure = error


class CargoArchiveHTTPSTest(unittest.TestCase):
    # generate both trusted-name and wrong-name identities in disposable RAM
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory(
            prefix="ferry-https-test.", dir="/dev/shm"
        )
        cls.addClassCleanup(cls.temporary.cleanup)
        cls.root = Path(cls.temporary.name)
        config = cls.root / "openssl.cnf"
        config.write_text("[req]\ndistinguished_name = dn\n[dn]\n", encoding="ascii")
        cls.good_certificate, cls.good_key = generate_certificate(
            cls.root, "good", "static.crates.io"
        )
        cls.wrong_certificate, cls.wrong_key = generate_certificate(
            cls.root, "wrong", "wrong.invalid"
        )
        cls.good_pem = cls.good_certificate.read_text(encoding="ascii")
        cls.wrong_pem = cls.wrong_certificate.read_text(encoding="ascii")

    # consume one response completely while its TLS lifetime remains active
    def consume(self, receiver):
        with receiver(REQUEST) as response:
            return response, b"".join(response.chunks)

    # accept one exact response and prove request, SNI, routing and clean shutdown
    def test_valid_response_uses_exact_request_and_clean_tls_shutdown(self):
        head = wire_response(
            "200 OK",
            (
                ("Content-Length", str(len(BODY))),
                ("Content-Type", "application/gzip"),
            ),
        )
        server = LoopbackTLSServer(self.good_certificate, self.good_key, (head + BODY,))
        dialer = LoopbackDialer(server.address)
        receiver = archive_https.make_receiver(self.good_pem, dialer, timeout_seconds=1)
        with server:
            response, payload = self.consume(receiver)
        self.assertEqual(payload, BODY)
        self.assertEqual(response.status, 200)
        self.assertEqual(response.url, REQUEST.url)
        self.assertEqual(response.redirects, 0)
        self.assertEqual(response.tls_verify, 0)
        self.assertEqual(server.requests, [EXPECTED_REQUEST])
        self.assertEqual(server.server_names, ["static.crates.io"])
        self.assertEqual(server.accepts, 1)
        self.assertEqual(len(dialer.calls), 1)
        self.assertGreater(dialer.calls[0], 0)
        self.assertLessEqual(dialer.calls[0], 1)
        self.assertIsNone(server.failure)
        self.assertIsNone(server.handshake_failure)
        # allow either a reciprocal alert or ordinary close after the server's alert
        self.assertIsInstance(server.shutdown_failure, (type(None), ssl.SSLEOFError))

    # fail the response context when a caller abandons the authenticated body
    def test_unconsumed_body_is_rejected_without_redial(self):
        response = wire_response(
            "200 OK",
            (
                ("Content-Length", str(len(BODY))),
                ("Content-Type", "application/gzip"),
            ),
            BODY,
        )
        server = LoopbackTLSServer(self.good_certificate, self.good_key, (response,))
        dialer = LoopbackDialer(server.address)
        receiver = archive_https.make_receiver(self.good_pem, dialer, timeout_seconds=1)
        with (
            server,
            self.assertRaisesRegex(ValueError, "not completely consumed"),
            receiver(REQUEST),
        ):
            pass
        self.assertEqual(server.requests, [EXPECTED_REQUEST])
        self.assertEqual(server.server_names, ["static.crates.io"])
        self.assertEqual(server.accepts, 1)
        self.assertEqual(len(dialer.calls), 1)
        self.assertIsNone(server.failure)

    # carry one genuine TLS response through stage readback and ephemeral cleanup
    def test_loopback_tls_response_integrates_with_stage_custody(self):
        response = wire_response(
            "200 OK",
            (
                ("Content-Length", str(len(BODY))),
                ("Content-Type", "application/gzip"),
            ),
            BODY,
        )
        server = LoopbackTLSServer(self.good_certificate, self.good_key, (response,))
        dialer = LoopbackDialer(server.address)
        receiver = archive_https.make_receiver(self.good_pem, dialer, timeout_seconds=1)
        before = owned_stage_roots()
        staged_path = None
        owned_path = None
        with server, capture_stage.capture(locked_scope(), receiver) as staged:
            staged_path = staged.path
            owned_path = staged.path.parent
            self.assertTrue(staged.readback_verified)
            self.assertEqual(staged.files, 1)
            self.assertEqual(staged.body_bytes, len(BODY))
            self.assertEqual((staged.path / REQUEST.filename).read_bytes(), BODY)
        self.assertIsNotNone(staged_path)
        self.assertIsNotNone(owned_path)
        self.assertFalse(staged_path.exists())
        self.assertFalse(owned_path.exists())
        self.assertEqual(owned_stage_roots(), before)
        self.assertEqual(server.requests, [EXPECTED_REQUEST])
        self.assertEqual(server.server_names, ["static.crates.io"])
        self.assertEqual(server.accepts, 1)
        self.assertEqual(len(dialer.calls), 1)
        self.assertIsNone(server.failure)

    # reject both an unknown signer and a trusted certificate for the wrong SAN
    def test_certificate_failures_send_no_http_request_and_never_redial(self):
        response = wire_response(
            "200 OK",
            (
                ("Content-Length", str(len(BODY))),
                ("Content-Type", "application/gzip"),
            ),
            BODY,
        )
        cases = (
            (
                "untrusted",
                self.good_certificate,
                self.good_key,
                self.wrong_pem,
            ),
            (
                "hostname",
                self.wrong_certificate,
                self.wrong_key,
                self.wrong_pem,
            ),
        )
        # prove each independent TLS authentication failure has identical routing
        for label, certificate, key, ca_pem in cases:
            with self.subTest(label=label):
                server = LoopbackTLSServer(certificate, key, (response,))
                dialer = LoopbackDialer(server.address)
                receiver = archive_https.make_receiver(
                    ca_pem, dialer, timeout_seconds=1
                )
                with server, self.assertRaises(ssl.SSLCertVerificationError):
                    self.consume(receiver)
                self.assertEqual(server.requests, [])
                self.assertEqual(server.server_names, ["static.crates.io"])
                self.assertEqual(server.accepts, 1)
                self.assertEqual(len(dialer.calls), 1)
                self.assertIsInstance(server.handshake_failure, ssl.SSLError)
                self.assertIsNone(server.failure)

    # refuse redirects and ambiguous duplicate lengths before exposing a body
    def test_redirect_and_duplicate_length_are_rejected_without_redial(self):
        cases = (
            (
                "redirect",
                wire_response(
                    "302 Found",
                    (
                        ("Content-Length", str(len(BODY))),
                        ("Content-Type", "application/gzip"),
                        ("Location", REQUEST.url),
                    ),
                    BODY,
                ),
                "unexpected final response",
            ),
            (
                "duplicate-length",
                wire_response(
                    "200 OK",
                    (
                        ("Content-Length", str(len(BODY))),
                        ("content-length", str(len(BODY))),
                        ("Content-Type", "application/gzip"),
                    ),
                    BODY,
                ),
                "ambiguous or unsupported",
            ),
            (
                "oversized-header",
                b"HTTP/1.1 200 OK\r\nX-Fill: " + b"a" * capture_stage.MAX_HEADERS,
                "headers exceed bounds",
            ),
            (
                "too-many-fields",
                wire_response("200 OK", (("X-Field", "one"),) * 129, BODY),
                "header count exceeds bounds",
            ),
            (
                "non-identity-encoding",
                wire_response(
                    "200 OK",
                    (
                        ("Content-Length", str(len(BODY))),
                        ("Content-Type", "application/gzip"),
                        ("Content-Encoding", "gzip"),
                    ),
                    BODY,
                ),
                "unsupported archive response framing",
            ),
        )
        # keep each framing rejection on a fresh single-use TLS connection
        for label, wire, message in cases:
            with self.subTest(label=label):
                server = LoopbackTLSServer(
                    self.good_certificate, self.good_key, (wire,)
                )
                dialer = LoopbackDialer(server.address)
                receiver = archive_https.make_receiver(
                    self.good_pem, dialer, timeout_seconds=1
                )
                with server, self.assertRaisesRegex(ValueError, message):
                    self.consume(receiver)
                self.assertEqual(server.requests, [EXPECTED_REQUEST])
                self.assertEqual(server.server_names, ["static.crates.io"])
                self.assertEqual(server.accepts, 1)
                self.assertEqual(len(dialer.calls), 1)
                self.assertIsNone(server.failure)

    # reject clean truncation, excess TLS data and unauthenticated TCP truncation
    def test_body_termination_failures_never_redial(self):
        head = wire_response(
            "200 OK",
            (
                ("Content-Length", str(len(BODY))),
                ("Content-Type", "application/gzip"),
            ),
        )
        cases = (
            ("short", (head + BODY[:-1],), True, (ValueError,), "truncated"),
            ("extra", (head + BODY, b"x"), True, (ValueError,), "excess"),
            (
                "ragged",
                (head + BODY,),
                False,
                (OSError, ssl.SSLError),
                None,
            ),
        )
        # isolate each close condition so transport evidence cannot be reused
        for label, fragments, clean_close, errors, message in cases:
            with self.subTest(label=label):
                server = LoopbackTLSServer(
                    self.good_certificate,
                    self.good_key,
                    fragments,
                    clean_close=clean_close,
                )
                dialer = LoopbackDialer(server.address)
                receiver = archive_https.make_receiver(
                    self.good_pem, dialer, timeout_seconds=1
                )
                with server:
                    # retain exact messages for semantic length failures only
                    if message is None:
                        with self.assertRaises(errors):
                            self.consume(receiver)
                    else:
                        with self.assertRaisesRegex(errors, message):
                            self.consume(receiver)
                self.assertEqual(server.requests, [EXPECTED_REQUEST])
                self.assertEqual(server.server_names, ["static.crates.io"])
                self.assertEqual(server.accepts, 1)
                self.assertEqual(len(dialer.calls), 1)
                self.assertIsNone(server.failure)

    # prove a stalled body cannot extend the total deadline after valid headers
    def test_stalled_body_expires_after_headers_without_redial(self):
        release = threading.Event()
        head = wire_response(
            "200 OK",
            (
                ("Content-Length", str(len(BODY))),
                ("Content-Type", "application/gzip"),
            ),
        )

        # the loopback peer sends no body until the client closes after timeout
        def stalled():
            yield head
            self.assertTrue(release.wait(3), "client failed to release fixture")

        server = LoopbackTLSServer(self.good_certificate, self.good_key, stalled())
        dialer = LoopbackDialer(server.address)
        receiver = archive_https.make_receiver(self.good_pem, dialer, timeout_seconds=1)
        entered = False
        with server:
            try:
                with self.assertRaises(TimeoutError), receiver(REQUEST) as response:
                    entered = True
                    b"".join(response.chunks)
            finally:
                release.set()
        self.assertTrue(entered, "timeout happened before response headers validated")
        self.assertEqual(server.requests, [EXPECTED_REQUEST])
        self.assertEqual(server.accepts, 1)
        self.assertEqual(len(dialer.calls), 1)
        self.assertIsNone(server.failure)

    # reject malformed trust and deadline policy before a dial is possible
    def test_invalid_trust_or_deadline_is_rejected_before_dial(self):
        calls = []

        # expose any accidental attempt to use rejected trust or policy
        def forbidden_dial(timeout):
            calls.append(timeout)
            raise AssertionError("invalid receiver policy reached dialer")

        cases = (
            ("bad-pem", "not a certificate", 1, (ValueError, ssl.SSLError)),
            ("empty-pem", "", 1, (ValueError, ssl.SSLError)),
            ("zero-timeout", self.good_pem, 0, (ValueError,)),
            ("large-timeout", self.good_pem, 31, (ValueError,)),
            ("boolean-timeout", self.good_pem, True, (ValueError,)),
        )
        # exercise each constructor failure independently
        for label, ca_pem, timeout, errors in cases:
            with (
                self.subTest(label=label),
                self.assertRaises(errors),
            ):
                archive_https.make_receiver(
                    ca_pem, forbidden_dial, timeout_seconds=timeout
                )
        self.assertEqual(calls, [])


# run only when invoked as this exact test module
if __name__ == "__main__":
    unittest.main()
