"""Expose a bounded PDF ticket-code service to the private web task."""

import ctypes
import io
import os
import re
import signal
import subprocess
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

# import the fixed sibling contract in isolated mode
sys.path.insert(0, str(Path(__file__).resolve().parent))
from render_contract import (
    CODE,
    CONTENT_TYPE,
    HEADER,
    MAGIC,
    MAX_CODE_BYTES,
    MAX_CODES,
    MAX_PAGES,
    MAX_PDF,
    MAX_TIMEOUT_MS,
    PATH,
)

BODY_TIMEOUT = 3
RENDER_TIMEOUT = 9
REPLY_TIMEOUT = 3
CHUNK = 64 * 1024
LAUNCHER = "/app/confine"


# create only anonymous scratch descriptors
def scratch():
    return os.fdopen(os.memfd_create("ticket-pdf", os.MFD_CLOEXEC), "w+b")


# run a single decode child with private descriptors and a monotonic deadline
def run_child(incoming, output, max_pages, max_codes, deadline):
    milliseconds = int((deadline - time.monotonic()) * 1000)
    # reserve time for process start and avoid expired work
    if milliseconds < 1:
        return 503
    try:
        result = subprocess.run(
            [LAUNCHER, str(max_pages), str(max_codes), str(milliseconds)],
            stdin=incoming,
            stdout=output,
            stderr=subprocess.DEVNULL,
            check=False,
            timeout=milliseconds / 1000,
            close_fds=True,
            cwd="/",
            env={},
        )
    except (subprocess.TimeoutExpired, OSError):
        return 503
    # distinguish unsupported inputs from incomplete isolated work
    if result.returncode == 2:
        return 422
    low = len(MAGIC) + HEADER.size
    high = low + max_codes * (CODE.size + MAX_CODE_BYTES)
    # only forward completed bounded child output
    if result.returncode != 0 or not low <= output.tell() <= high:
        return 503
    output.seek(0)
    # reject an invalid worker protocol before sending any bytes
    if output.read(len(MAGIC)) != MAGIC:
        return 503
    output.seek(0)
    return 200


# reschedule receive timeouts against the absolute request deadline
class DeadlineReader(io.RawIOBase):
    # bind the socket without ownership of its lifetime
    def __init__(self, connection, deadline):
        super().__init__()
        self.connection = connection
        self.deadline = deadline

    # expose only the read side to the buffered HTTP header parser
    def readable(self):
        return True

    # bound each header or body refill by one deadline
    def readinto(self, target):
        remaining = self.deadline - time.monotonic()
        # an idle-peer timeout alone would allow indefinite header drip
        if remaining <= 0:
            raise TimeoutError()
        self.connection.settimeout(remaining)
        return self.connection.recv_into(target)


# serve at most one bounded request at a time without content logging
class RenderHandler(BaseHTTPRequestHandler):
    # give even the request line and headers the three-second budget
    def setup(self):
        super().setup()
        self.started = time.monotonic()
        self.rfile.close()
        self.input = DeadlineReader(self.connection, self.started + BODY_TIMEOUT)
        self.rfile = io.BufferedReader(self.input)

    # never log request content or user-supplied paths
    def log_message(self, *_):
        pass

    # discard framework strings derived from requests
    def send_error(self, code, message=None, explain=None):
        self.reply(code)

    # send fixed response headers or stream one already complete decode
    def reply(self, status, output=None, deadline=None):
        end = min(deadline or float("inf"), time.monotonic() + REPLY_TIMEOUT)
        # stop if the peer already consumed the full request budget
        if end <= time.monotonic():
            return
        self.connection.settimeout(end - time.monotonic())
        length = os.fstat(output.fileno()).st_size if output is not None else 0
        self.send_response(status)
        # tag only validated binary worker responses
        if output is not None:
            self.send_header("Content-Type", CONTENT_TYPE)
        self.send_header("Content-Length", str(length))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        self.end_headers()
        # write memory scratch only after successful child completion
        if output is not None:
            while data := output.read(CHUNK):
                remaining = end - time.monotonic()
                # do not extend the reply budget for throttled consumers
                if remaining <= 0:
                    return
                self.connection.settimeout(remaining)
                self.wfile.write(data)

    # expose only the local container health probe
    def do_GET(self):
        self.reply(200 if self.path == "/healthz" else 404)

    # accept fixed-length pdfs on the versioned decode endpoint only
    def do_POST(self):
        # reject the retired parse and image paths without reading their bodies
        if self.path != PATH:
            self.reply(410 if self.path in ("/parse", "/render-v1") else 404)
            return
        arguments = (
            ("Content-Length", 8),
            ("X-Ferry-Ticket-Pdf-Max-Pages", 2),
            ("X-Ferry-Ticket-Pdf-Max-Codes", 2),
            ("X-Ferry-Ticket-Pdf-Timeout-Ms", 5),
        )
        values = []
        # verify one exact bounded integer for each framing and budget header
        for name, digits in arguments:
            field = self.headers.get_all(name, [])
            # do not accept absent duplicate signed or whitespace-padded bounds
            if len(field) != 1 or not re.fullmatch(rf"[0-9]{{1,{digits}}}", field[0]):
                self.reply(400)
                return
            values.append(int(field[0]))
        # forbid alternate decoding and body framing
        if (
            self.headers.get_all("Content-Type") != ["application/pdf"]
            or self.headers.get_all("Transfer-Encoding")
            or self.headers.get_all("Content-Encoding")
        ):
            self.reply(400)
            return
        remaining, max_pages, max_codes, timeout_ms = values
        # reject limits the child contract cannot honor
        if not (
            1 <= remaining <= MAX_PDF
            and 1 <= max_pages <= MAX_PAGES
            and 1 <= max_codes <= MAX_CODES
            and 1 <= timeout_ms <= MAX_TIMEOUT_MS
        ):
            self.reply(422)
            return
        deadline = self.started + timeout_ms / 1000
        self.input.deadline = min(self.input.deadline, deadline - REPLY_TIMEOUT)
        with scratch() as incoming, scratch() as output:
            try:
                # stop body streaming at the fixed receive deadline
                while remaining:
                    # check the deadline even when bytes are buffered
                    if time.monotonic() >= self.input.deadline:
                        self.reply(503, deadline=deadline)
                        return
                    data = self.rfile.read1(min(remaining, CHUNK))
                    # refuse a short body before starting pdf work
                    if not data:
                        self.reply(400, deadline=deadline)
                        return
                    incoming.write(data)
                    remaining -= len(data)
            except TimeoutError:
                self.reply(503, deadline=deadline)
                return
            incoming.seek(0)
            child_deadline = min(
                deadline - REPLY_TIMEOUT, time.monotonic() + RENDER_TIMEOUT
            )
            status = run_child(incoming, output, max_pages, max_codes, child_deadline)
            self.reply(status, output if status == 200 else None, deadline=deadline)


# keep socket and child diagnostics private
class RenderServer(HTTPServer):
    # suppress failures without rendering request bytes into logs
    def handle_error(self, *_):
        pass


# secure the parent before exposing the private socket
def main():
    libc = ctypes.CDLL(None, use_errno=True)
    # prevent a same-user child from reopening the parent's socket via procfs
    if libc.prctl(4, 0, 0, 0, 0) != 0:
        return 1
    stopping = False

    # stop admitting new work after the current bounded request
    def stop(_signal, _frame):
        nonlocal stopping
        stopping = True

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    with RenderServer(("0.0.0.0", 8080), RenderHandler) as server:
        server.timeout = 0.5
        # allow shutdown to settle even when there are no requests
        while not stopping:
            server.handle_request()
    return 0


# expose only the dedicated private decode service
if __name__ == "__main__":
    raise SystemExit(main())
