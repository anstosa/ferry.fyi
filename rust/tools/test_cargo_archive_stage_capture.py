"""Cover the bounded offline Cargo archive staging boundary."""

import hashlib
import os
import stat
import unittest
from contextlib import contextmanager
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import cargo_archive_capture_inputs as inputs
import cargo_archive_stage_capture as capture_stage

MANIFEST = (
    b'[package]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
    b"[features]\nproduction = []\n"
)
BODY_ALPHA = b"generated archive alpha"
BODY_BETA = b"generated archive beta"


# keep fixture fingerprints explicit
def digest(raw):
    return hashlib.sha256(raw).hexdigest()


# snapshot only operation-owned capture roots for cleanup assertions
def owned_scratch():
    return set(Path("/dev/shm").glob("ferry-archive-capture.*"))


LOCK = f'''version = 4

[[package]]
name = "archive-alpha"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{digest(BODY_ALPHA)}"

[[package]]
name = "archive-beta"
version = "4.5.6"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{digest(BODY_BETA)}"

[[package]]
name = "ferry-fixture"
version = "0.0.0"
'''.encode()

REQUESTS = (
    inputs.ArchiveRequest(
        name="archive-alpha",
        version="1.2.3",
        filename="archive-alpha-1.2.3.crate",
        url=("https://static.crates.io/crates/archive-alpha/archive-alpha-1.2.3.crate"),
        sha256=digest(BODY_ALPHA),
        body_bytes=len(BODY_ALPHA),
    ),
    inputs.ArchiveRequest(
        name="archive-beta",
        version="4.5.6",
        filename="archive-beta-4.5.6.crate",
        url=("https://static.crates.io/crates/archive-beta/archive-beta-4.5.6.crate"),
        sha256=digest(BODY_BETA),
        body_bytes=len(BODY_BETA),
    ),
)
BODY_BY_FILENAME = {
    REQUESTS[0].filename: BODY_ALPHA,
    REQUESTS[1].filename: BODY_BETA,
}


# bind the synthetic review to exact generated manifest and lock bytes
def locked_scope(lock=LOCK):
    review = inputs.ReviewScope(
        requests=REQUESTS,
        excluded=(),
        manifest_sha256=digest(MANIFEST),
        lock_sha256=digest(LOCK),
        review_sha256=digest(b"generated review fixture"),
    )
    return inputs.bind_lock(review, MANIFEST, lock)


# create the sole accepted response envelope
def accepted_response(request, *, chunks=None, media_type="application/gzip"):
    body = BODY_BY_FILENAME[request.filename]
    # preserve caller-selected streaming faults and chunk boundaries
    if chunks is None:
        chunks = (body[:3], body[3:])
    return capture_stage.Response(
        status=200,
        url=request.url,
        redirects=0,
        tls_verify=0,
        headers=(
            ("Content-Length", str(request.body_bytes)),
            ("Content-Type", media_type),
        ),
        chunks=chunks,
    )


class BodyProbe:
    """Record any forbidden attempt to consume a rejected response body."""

    # retain every iteration attempt before failing closed
    def __init__(self):
        self.iterations = 0

    # reject body access so metadata ordering remains observable
    def __iter__(self):
        self.iterations += 1
        raise AssertionError("rejected response body was consumed")


class RecordingReceiver:
    """Provide inert responses while recording request lifetime and order."""

    # retain selected overrides and initialize concurrency evidence
    def __init__(self, responses=None):
        self.responses = responses or {}
        self.calls = []
        self.active = 0
        self.maximum_active = 0
        self.exits = 0

    # model one transport response lifetime without any network access
    @contextmanager
    def __call__(self, request):
        self.calls.append(request)
        self.active += 1
        self.maximum_active = max(self.maximum_active, self.active)
        response = self.responses.get(request.filename, accepted_response(request))
        # always close the selected response after the capture releases it
        try:
            yield response
        finally:
            self.active -= 1
            self.exits += 1


class SuppressingReceiver:
    """Model a broken adapter that suppresses capture validation failure."""

    # retain invocations so capture progress and retry behavior stay observable
    def __init__(self, response):
        self.response = response
        self.calls = []

    # deliberately suppress one exception thrown through the response context
    @contextmanager
    def __call__(self, request):
        self.calls.append(request)
        # reproduce the adapter defect guarded by the capture boundary
        try:
            yield self.response
        except ValueError:
            pass


# fail after one bounded prefix to model a transport read exception
def interrupted_chunks(body):
    yield body[:4]
    raise OSError("fixture stream interrupted")


class CargoArchiveStageCaptureTest(unittest.TestCase):
    # accept only the reviewed archive media types
    def test_valid_envelopes_allow_reviewed_archive_media_types(self):
        request = REQUESTS[0]
        # validate both exact media values independently
        for media_type in (
            "application/gzip",
            "application/x-gzip",
            "application/octet-stream",
        ):
            with self.subTest(media_type=media_type):
                response = accepted_response(request, media_type=media_type)
                self.assertIsNone(capture_stage.validate_response(request, response))
        identity = capture_stage.Response(
            status=200,
            url=request.url,
            redirects=0,
            tls_verify=0,
            headers=(
                ("Content-Length", str(request.body_bytes)),
                ("Content-Type", "application/gzip"),
                ("Content-Encoding", "identity"),
            ),
            chunks=(BODY_ALPHA,),
        )
        self.assertIsNone(capture_stage.validate_response(request, identity))

    # reject response metadata before any body iterator is opened
    def test_rejected_envelopes_never_consume_the_body(self):
        request = REQUESTS[0]
        cases = (
            ("status", {"status": 206}),
            ("url", {"url": f"{request.url}?alias=1"}),
            ("redirect", {"redirects": 1}),
            ("tls", {"tls_verify": 1}),
            (
                "length",
                {
                    "headers": (
                        ("Content-Length", str(request.body_bytes + 1)),
                        ("Content-Type", "application/gzip"),
                    )
                },
            ),
            (
                "length-alias",
                {
                    "headers": (
                        ("Content-Length", str(request.body_bytes)),
                        ("content-length", str(request.body_bytes)),
                        ("Content-Type", "application/gzip"),
                    )
                },
            ),
            (
                "media",
                {
                    "headers": (
                        ("Content-Length", str(request.body_bytes)),
                        ("Content-Type", "text/html"),
                    )
                },
            ),
            (
                "range",
                {
                    "headers": (
                        ("Content-Length", str(request.body_bytes)),
                        ("Content-Type", "application/gzip"),
                        ("Content-Range", f"bytes 0-{request.body_bytes - 1}/*"),
                    )
                },
            ),
            (
                "transfer",
                {
                    "headers": (
                        ("Content-Length", str(request.body_bytes)),
                        ("Content-Type", "application/gzip"),
                        ("Transfer-Encoding", "chunked"),
                    )
                },
            ),
            (
                "encoding",
                {
                    "headers": (
                        ("Content-Length", str(request.body_bytes)),
                        ("Content-Type", "application/gzip"),
                        ("Content-Encoding", "gzip"),
                    )
                },
            ),
            (
                "location",
                {
                    "headers": (
                        ("Content-Length", str(request.body_bytes)),
                        ("Content-Type", "application/gzip"),
                        ("Location", request.url),
                    )
                },
            ),
        )
        # independently prove every rejected envelope leaves chunks untouched
        for label, changes in cases:
            with self.subTest(label=label):
                probe = BodyProbe()
                values = {
                    "status": 200,
                    "url": request.url,
                    "redirects": 0,
                    "tls_verify": 0,
                    "headers": (
                        ("Content-Length", str(request.body_bytes)),
                        ("Content-Type", "application/gzip"),
                    ),
                    "chunks": probe,
                }
                values.update(changes)
                response = capture_stage.Response(**values)
                with self.assertRaises(ValueError):
                    capture_stage.validate_response(request, response)
                self.assertEqual(probe.iterations, 0)

    # stage each exact body serially and retain it only for the context lifetime
    def test_capture_is_serial_readback_verified_read_only_and_ephemeral(self):
        receiver = RecordingReceiver()
        scope = locked_scope()
        staged_path = None
        owned_path = None
        with capture_stage.capture(scope, receiver) as staged:
            staged_path = staged.path
            owned_path = staged.path.parent
            self.assertEqual(owned_path.parent, Path("/dev/shm"))
            self.assertEqual(stat.S_IMODE(owned_path.stat().st_mode), 0o700)
            self.assertEqual(owned_path.stat().st_uid, os.geteuid())
            self.assertTrue(staged.readback_verified)
            self.assertEqual(stat.S_IMODE(staged.path.stat().st_mode), 0o500)
            self.assertEqual(staged.path.stat().st_uid, os.geteuid())
            self.assertFalse(staged.immutable_mount_verified)
            self.assertEqual(receiver.active, 0)
            # verify both reviewed filenames, exact bytes, and read-only modes
            for request in REQUESTS:
                archive = staged.path / request.filename
                self.assertEqual(
                    archive.read_bytes(), BODY_BY_FILENAME[request.filename]
                )
                self.assertEqual(stat.S_IMODE(archive.stat().st_mode), 0o400)

        self.assertIsNotNone(staged_path)
        self.assertIsNotNone(owned_path)
        self.assertFalse(staged_path.exists())
        self.assertFalse(owned_path.exists())
        self.assertEqual(receiver.calls, list(REQUESTS))
        self.assertEqual(receiver.exits, len(REQUESTS))
        self.assertEqual(receiver.maximum_active, 1)

    # reject a shortage of file or directory inodes before calling the receiver
    def test_capture_rejects_insufficient_inodes_before_receive(self):
        receiver = RecordingReceiver()
        before = owned_scratch()
        stats = os.statvfs(capture_stage.RAM)
        scarce = SimpleNamespace(
            f_frsize=stats.f_frsize,
            f_bavail=stats.f_bavail,
            f_favail=len(REQUESTS) + 1,
        )
        with (
            patch.object(capture_stage.os, "statvfs", return_value=scarce),
            self.assertRaisesRegex(
                ValueError, "insufficient disposable scratch inodes"
            ),
            capture_stage.capture(locked_scope(), receiver),
        ):
            self.fail("inode shortage published a stage")
        self.assertEqual(receiver.calls, [])
        self.assertEqual(owned_scratch(), before)

    # reject incomplete, excessive, altered, or interrupted bodies without retry
    def test_body_failures_stop_before_later_requests_without_retry(self):
        first = REQUESTS[0]
        body = BODY_BY_FILENAME[first.filename]
        cases = (
            ("short", (body[:-1],)),
            ("long", (body, b"x")),
            ("checksum", (b"X" + body[1:],)),
            ("exception", interrupted_chunks(body)),
        )
        # isolate each body failure and preserve one receiver entry per attempt
        for label, chunks in cases:
            with self.subTest(label=label):
                before = owned_scratch()
                response = accepted_response(first, chunks=chunks)
                receiver = RecordingReceiver({first.filename: response})
                with (
                    self.assertRaises((ValueError, OSError)),
                    capture_stage.capture(locked_scope(), receiver),
                ):
                    self.fail("invalid archive stage was published")
                self.assertEqual(receiver.calls, [first])
                self.assertEqual(receiver.exits, 1)
                self.assertEqual(receiver.maximum_active, 1)
                self.assertEqual(receiver.active, 0)
                self.assertEqual(owned_scratch(), before)

    # stop an invalid envelope before body access and before a later request
    def test_capture_rejects_headers_before_body_or_later_receive(self):
        first = REQUESTS[0]
        probe = BodyProbe()
        response = capture_stage.Response(
            status=200,
            url=first.url,
            redirects=0,
            tls_verify=0,
            headers=(("Content-Length", str(first.body_bytes + 1)),),
            chunks=probe,
        )
        receiver = RecordingReceiver({first.filename: response})
        before = owned_scratch()
        with (
            self.assertRaises(ValueError),
            capture_stage.capture(locked_scope(), receiver),
        ):
            self.fail("invalid archive stage was published")
        self.assertEqual(probe.iterations, 0)
        self.assertEqual(receiver.calls, [first])
        self.assertEqual(receiver.exits, 1)
        self.assertEqual(owned_scratch(), before)

    # fail closed when a defective adapter suppresses body validation failure
    def test_suppressed_capture_failure_cannot_advance_or_publish(self):
        first = REQUESTS[0]
        response = accepted_response(first, chunks=(b"short",))
        receiver = SuppressingReceiver(response)
        before = owned_scratch()
        with (
            self.assertRaisesRegex(ValueError, "suppressed"),
            capture_stage.capture(locked_scope(), receiver),
        ):
            self.fail("suppressed failure published an archive stage")
        self.assertEqual(receiver.calls, [first])
        self.assertEqual(owned_scratch(), before)

    # reject exact-lock drift before any receiver can be invoked
    def test_lock_drift_rejects_before_receive(self):
        receiver = RecordingReceiver()
        with self.assertRaisesRegex(ValueError, "lock"):
            scope = locked_scope(LOCK + b"# drift\n")
            with capture_stage.capture(scope, receiver):
                self.fail("drifted lock reached capture")
        self.assertEqual(receiver.calls, [])

    # a manually constructed wrapper is not proof of lock custody
    def test_constructor_cannot_bypass_lock_verification(self):
        receiver = RecordingReceiver()
        scope = locked_scope()
        forged = inputs.LockedScope(
            scope.review, scope.manifest, scope.lock + b"# drift\n"
        )
        before = owned_scratch()
        with (
            self.assertRaisesRegex(ValueError, "lock changed"),
            capture_stage.capture(forged, receiver),
        ):
            self.fail("manually constructed wrapper bypassed lock verification")
        self.assertEqual(receiver.calls, [])
        self.assertEqual(owned_scratch(), before)


# run only when invoked as this test module
if __name__ == "__main__":
    unittest.main()
