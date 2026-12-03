"""One strict archive HTTPS response over an explicitly supplied socket dialer."""

import re
import socket
import ssl
import time
from collections.abc import Callable
from contextlib import contextmanager
from urllib.parse import quote

from audit_cargo_stage import package_key
from cargo_archive_capture_inputs import CDN, MAX_ARCHIVE_BYTES, ArchiveRequest
from cargo_archive_stage_capture import (
    CHUNK,
    MAX_HEADERS,
    Response,
    require,
    validate_response,
)

HOST = "static.crates.io"
STATUS = re.compile(rb"HTTP/1\.1 ([1-5][0-9]{2})(?: [ -~]*)?")
HEADER_END = b"\r\n\r\n"
MAX_TRUST_BYTES = 1024 * 1024


# construct private trust state without reading ambient CA configuration
def trusted_context(ca_pem):
    require(
        type(ca_pem) is str
        and 0 < len(ca_pem) <= MAX_TRUST_BYTES
        and ca_pem.isascii()
        and "\0" not in ca_pem,
        "invalid archive HTTPS PEM trust input",
    )
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.hostname_checks_common_name = False
    context.verify_flags |= ssl.VERIFY_X509_STRICT
    context.set_alpn_protocols(["http/1.1"])
    context.load_verify_locations(cadata=ca_pem)
    require(
        context.verify_mode == ssl.CERT_REQUIRED
        and context.check_hostname
        and not context.hostname_checks_common_name
        and context.verify_flags & ssl.VERIFY_X509_STRICT
        and not (context.options & ssl.OP_IGNORE_UNEXPECTED_EOF)
        and context.cert_store_stats()["x509_ca"] > 0,
        "archive TLS context requires hostname verification, TLS 1.2 or later and authenticated EOF",
    )
    return context


# reconstruct the single allowed origin-form GET from exact package components
def request_parts(entry):
    require(type(entry) is ArchiveRequest, "invalid archive HTTPS entry")
    name, version = package_key(entry.name, entry.version)
    filename = f"{name}-{version}.crate"
    suffix = f"/{name}/{quote(filename, safe='-_.')}"
    require(
        entry.filename == filename
        and entry.url == CDN + suffix
        and type(entry.body_bytes) is int
        and 0 < entry.body_bytes <= MAX_ARCHIVE_BYTES,
        "archive HTTPS filename, URL or length changed",
    )
    return (
        f"GET /crates{suffix} HTTP/1.1\r\n"
        f"Host: {HOST}\r\n"
        "Connection: close\r\n"
        "Accept-Encoding: identity\r\n"
        "User-Agent: Ferry-FYI-Archive-Review/1\r\n\r\n"
    ).encode("ascii")


# calculate a single total I/O deadline rather than reset it at each chunk
def remaining(deadline):
    budget = deadline - time.monotonic()
    # stop on a stalled response even when previous chunks arrived
    if budget <= 0:
        raise TimeoutError("archive HTTPS deadline elapsed")
    return budget


# bound the next TLS read using the shared deadline
def receive_bytes(tls, count, deadline):
    tls.settimeout(remaining(deadline))
    return tls.recv(count)


# read one bounded status/header block and retain any coalesced body prefix
def read_head(tls, deadline):
    raw = bytearray()
    end = -1
    # cap the header buffer before requesting another byte
    while end < 0:
        previous = len(raw)
        require(len(raw) < MAX_HEADERS, "archive HTTPS headers exceed bounds")
        fragment = receive_bytes(tls, MAX_HEADERS - len(raw), deadline)
        require(fragment, "archive HTTPS response ended before headers")
        raw.extend(fragment)
        end = raw.find(HEADER_END, max(0, previous - len(HEADER_END) + 1))
    head, buffered = bytes(raw[:end]), bytes(raw[end + len(HEADER_END) :])
    lines = head.split(b"\r\n")
    match = STATUS.fullmatch(lines[0])
    require(match is not None, "invalid archive HTTP/1.1 status")
    require(len(lines) <= 129, "archive HTTPS header count exceeds bounds")
    headers = []
    # preserve duplicates and reject line folding instead of normalizing it
    for line in lines[1:]:
        name, separator, value = line.partition(b":")
        require(
            separator and line[:1] not in (b" ", b"\t"),
            "invalid archive HTTPS header line",
        )
        headers.append((name.decode("ascii"), value.decode("ascii")))
    return int(match[1]), tuple(headers), buffered


# stream precisely the reviewed body and require authenticated connection closure
def body(tls, buffered, expected, deadline):
    require(len(buffered) <= expected, "excess archive HTTPS body")
    left = expected - len(buffered)
    # only expose buffered bytes after the caller has validated headers
    if buffered:
        yield buffered
    # read no more than the currently authorized remaining body
    while left:
        chunk = receive_bytes(tls, min(left, CHUNK), deadline)
        require(chunk, "truncated archive HTTPS body")
        left -= len(chunk)
        yield chunk
    require(not receive_bytes(tls, 1, deadline), "excess archive HTTPS body")


# build an adapter without choosing a socket route or operating credentials
def make_receiver(
    ca_pem: str,
    dial: Callable[[float], socket.socket],
    *,
    timeout_seconds=15.0,
):
    require(
        type(timeout_seconds) in (int, float) and 0 < timeout_seconds <= 30,
        "invalid archive HTTPS deadline policy",
    )
    require(callable(dial), "archive HTTPS needs an explicit dialer")
    context = trusted_context(ca_pem)

    # authenticate one connection; the injected dialer must honor its budget
    @contextmanager
    def receive(entry):
        wire = request_parts(entry)
        deadline = time.monotonic() + timeout_seconds
        with dial(remaining(deadline)) as raw:
            raw.settimeout(remaining(deadline))
            with context.wrap_socket(
                raw,
                server_hostname=HOST,
                suppress_ragged_eofs=False,
            ) as tls:
                require(
                    tls.selected_alpn_protocol() in (None, "http/1.1"),
                    "unsupported archive HTTPS application protocol",
                )
                tls.settimeout(remaining(deadline))
                tls.sendall(wire)
                status, headers, buffered = read_head(tls, deadline)
                consumed = False

                # distinguish an authenticated EOF from an abandoned body
                def chunks():
                    nonlocal consumed
                    yield from body(tls, buffered, entry.body_bytes, deadline)
                    consumed = True

                response = Response(
                    status,
                    entry.url,
                    0,
                    0,
                    headers,
                    chunks(),
                )
                validate_response(entry, response)
                yield response
                require(consumed, "archive HTTPS body was not completely consumed")

    return receive
