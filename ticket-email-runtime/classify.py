"""Classify trusted-ingress Wave2Go MIME without ever interpreting PDF bytes."""

import base64
import hashlib
import json
import re
import resource
import sys
from email import policy
from email.parser import BytesParser
from html.parser import HTMLParser

from authresults import AuthResultsError, ascii_domain, parse

MAX_RAW = 20 * 1024 * 1024
MAX_HEADER = 256 * 1024
MAX_BODY = 256 * 1024
MAX_PARTS = 80
MAX_PDFS = 10
MAX_MIME_DEPTH = 12
MAX_FORWARDS = 3
INTAKE = "tickets@ferry.fyi"
PROVIDER = "wave2go@wsdot.wa.gov"
LOCAL = re.compile(
    r"[a-zA-Z0-9!#$%&'*+/=?^_`{|}~-]+(?:\.[a-zA-Z0-9!#$%&'*+/=?^_`{|}~-]+)*"
)
ORDER = re.compile(
    r"\b(?:your\s+)?confirmation\s+number\s+is\s+(\d{8}-\d{6,12})\b", re.IGNORECASE
)
START = re.compile(
    r"Online Ticket Store|Thank you for your order\b|Wave2Go Confirmation Email",
    re.IGNORECASE,
)
TICKET_NOTICE = re.compile(
    r"YOUR TICKETS ARE ATTACHED TO THIS EMAIL IN A PDF FILE", re.IGNORECASE
)
BILLING = re.compile(
    r"(?im)^\s*Billing Address:\s*\n(.*?)(?=^\s*=+\s*$|^\s*IMPORTANT INFORMATION ABOUT YOUR TICKETS:)",
    re.DOTALL,
)


class Unsupported(ValueError):
    """A permanent rejection containing no input data."""


# accept only plain interoperable addr-specs
def mailbox(value):
    local, sep, domain = value.rpartition("@")
    domain = ascii_domain(domain)
    # reject SMTPUTF8 and ambiguous or oversized addresses
    if (
        not sep
        or not LOCAL.fullmatch(local)
        or not domain
        or "." not in domain
        or any(len(label) > 63 for label in domain.split("."))
        or len(local) > 64
        or len(value) > 254
    ):
        raise Unsupported()
    return local + "@" + domain


# extract the unambiguous outer RFC5322 author
def author_of(message):
    values = message.get_all("From", [])
    # reject duplicated headers and separate sender claims
    if len(values) != 1 or message.get_all("Sender") or values[0].defects:
        raise Unsupported()
    header = values[0]
    # reject address groups and multiple authors
    if len(header.addresses) != 1 or any(
        group.display_name is not None for group in header.groups
    ):
        raise Unsupported()
    return mailbox(header.addresses[0].addr_spec)


# verify the first Cloudflare-added authentication result only
def authenticated(message, author):
    first = next(
        (
            value
            for name, value in message.raw_items()
            if name.lower() == "authentication-results"
        ),
        None,
    )
    # reject absent provider evidence
    if first is None:
        raise Unsupported()
    try:
        result = parse(first, strict_syntax=True)
        dmarc = result.results_for("dmarc")
        # require one registered aligned pass
        if (
            result.authserv_id != "mx.cloudflare.net"
            or len(dmarc) != 1
            or not dmarc[0].registered
            or dmarc[0].result != "pass"
        ):
            raise Unsupported()
        claimed = dmarc[0].get_unique("header", "from")
    except AuthResultsError as error:
        raise Unsupported() from error
    domain = author.rsplit("@", 1)[-1]
    # require an explicit matching author domain
    if (
        claimed is None
        or not claimed.registered
        or ascii_domain(claimed.value) != domain
    ):
        raise Unsupported()
    return {
        "version": 1,
        "authserv_id": result.authserv_id,
        "aligned_from_domain": domain,
        "dmarc": "pass",
    }


# retain only receipt text and the documented billing field
class ReceiptHtml(HTMLParser):
    # initialize bounded text buffers
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.text = []
        self.billing = []
        self.hidden = 0
        self.in_billing = False
        self.billing_seen = False

    # record visible separators and the sole billing element
    def handle_starttag(self, tag, attrs):
        # never treat styles or scripts as receipt content
        if tag in {"script", "style"}:
            self.hidden += 1
        # require one known billing span
        if (
            not self.hidden
            and tag == "span"
            and dict(attrs).get("id") == "LabelBillingInfo"
        ):
            # reject duplicate billing sources
            if self.billing_seen:
                raise Unsupported()
            self.billing_seen = self.in_billing = True
        # keep visible words and billing lines separate
        if not self.hidden:
            self.separator(tag)

    # close the billing field after recording its text
    def handle_endtag(self, tag):
        # restore visible parsing after a hidden section
        if tag in {"script", "style"} and self.hidden:
            self.hidden -= 1
        # close the vendor span
        if tag == "span" and self.in_billing:
            self.in_billing = False
        # separate visible blocks
        if not self.hidden:
            self.separator(tag)

    # preserve meaningful line boundaries
    def separator(self, tag):
        # bound separators to the relevant visible layout
        if tag in {"br", "div", "p", "table", "tr", "td", "hr"}:
            self.text.append("\n")
            # preserve the vendor's billing lines
            if self.in_billing:
                self.billing.append("\n")

    # capture visible text only
    def handle_data(self, data):
        # ignore hidden markup content
        if not self.hidden:
            self.text.append(data)
            # route only from the named billing span
            if self.in_billing:
                self.billing.append(data)


# identify mailboxes from whole billing lines
def billing_addresses(block):
    addresses = set()
    # refuse malformed or ambiguous routing within vendor fields
    for line in block.splitlines():
        line = line.strip()
        # only an address field may supply routing
        if "@" in line:
            addresses.add(mailbox(line))
    return addresses


# normalize one recognized receipt alternative
def receipt(part):
    raw = decoded(part, MAX_BODY)
    try:
        body = raw.decode(part.get_content_charset() or "ascii")
    except (UnicodeError, LookupError) as error:
        raise Unsupported() from error
    html = part.get_content_type() == "text/html"
    parser = None
    # restrict HTML processing to text extraction
    if html:
        parser = ReceiptHtml()
        parser.feed(body)
        parser.close()
        body = "".join(parser.text)
    else:
        # strip ordinary quote prefixes from manual forwards
        body = re.sub(r"(?m)^[ \t]*(?:>[ \t]?)+", "", body)
    start = START.search(body)
    # ignore ordinary customer notes or forwarding banners
    if not start:
        return None
    body = body[start.start() :]
    normalized = " ".join(body.split())
    # require recognized receipt markers rather than filename only
    if not TICKET_NOTICE.search(normalized) or "wave2go" not in normalized.lower():
        return None
    orders = set(ORDER.findall(normalized))
    # require one confirmation identifier per representation
    if len(orders) != 1:
        raise Unsupported()
    # restrict routing to the known vendor location
    blocks = (
        ["".join(parser.billing)]
        if parser
        else [block.group(1) for block in BILLING.finditer(body)]
    )
    addresses = set()
    # collect conflicts across equally valid receipt blocks
    for block in blocks:
        addresses.update(billing_addresses(block))
    return next(iter(orders)), addresses, normalized


# decode strictly without dereferencing attachment content
def decoded(part, limit):
    transfer = part.get_all("Content-Transfer-Encoding", [])
    # reject duplicate transfer encoding declarations
    if len(transfer) > 1:
        raise Unsupported()
    raw = part.get_payload(decode=True)
    # reject malformed or oversized encoded payloads
    if part.defects or not isinstance(raw, bytes) or len(raw) > limit:
        raise Unsupported()
    return raw


# bound MIME traversal across the entire message
def scan(message):
    groups = [([], [])]
    parts = 0

    # keep attached messages separate from outer source authority
    def visit(part, depth, forwards, group):
        nonlocal parts
        parts += 1
        # fail closed on malformed structures and excessive nesting
        if (
            parts > MAX_PARTS
            or depth > MAX_MIME_DEPTH
            or forwards > MAX_FORWARDS
            or part.defects
        ):
            raise Unsupported()
        kind = part.get_content_type()
        # reject conflicting MIME declarations
        if (
            len(part.get_all("Content-Type", [])) > 1
            or len(part.get_all("Content-Disposition", [])) > 1
        ):
            raise Unsupported()
        # traverse supported multipart wrappers and forwarded EMLs only
        if part.is_multipart():
            # never reinterpret delivery reports as customer forwards
            if kind not in {
                "message/rfc822",
                "multipart/alternative",
                "multipart/mixed",
                "multipart/related",
            }:
                raise Unsupported()
            nested = kind == "message/rfc822"
            children = part.get_payload()
            # message/rfc822 wraps exactly one nested message
            if nested and len(children) != 1:
                raise Unsupported()
            # isolate each attached receipt from its siblings
            if nested:
                group = ([], [])
                groups.append(group)
            # preserve package order for material computation
            for child in children:
                visit(child, depth + 1, forwards + nested, group)
            return
        # ignore text attachments as customer-routing evidence
        if (
            kind in {"text/plain", "text/html"}
            and part.get_content_disposition() != "attachment"
        ):
            result = receipt(part)
            # retain only recognized vendor receipt alternatives
            if result is not None:
                group[0].append(result)
        # allow opaque attachments with a pdf label but do not interpret them
        if kind == "application/pdf" or (
            kind == "application/octet-stream"
            and (part.get_filename() or "").lower().endswith(".pdf")
        ):
            # enforce a bounded count across all message levels
            if sum(len(g[1]) for g in groups) >= MAX_PDFS:
                raise Unsupported()
            group[1].append(decoded(part, MAX_RAW))

    visit(message, 0, 0, groups[0])
    return groups


# classify only after the caller authenticates the receiving worker
def classify(raw, metadata_only=False):
    # enforce both message and top-level header limits before parsing
    if not raw or len(raw) > MAX_RAW or not re.search(rb"\r?\n\r?\n", raw[:MAX_HEADER]):
        raise Unsupported()
    message = BytesParser(policy=policy.default).parsebytes(raw)
    author = author_of(message)
    auth = authenticated(message, author)
    direct = author.lower() == PROVIDER
    groups = scan(message)
    valid = [
        (source, alt, pdfs) for source, (alt, pdfs) in enumerate(groups) if alt and pdfs
    ]
    # refuse mixed or unrelated receipt payloads
    if len(valid) != 1:
        raise Unsupported()
    level, alternatives, pdfs = valid[0]
    orders = {item[0] for item in alternatives}
    customers = set().union(*(item[1] for item in alternatives))
    # a direct order must be the original top-level receipt
    if len(orders) != 1 or (
        direct
        and (
            level != 0
            or len(customers) != 1
            or any(item[1] != customers for item in alternatives)
        )
    ):
        raise Unsupported()
    order = next(iter(orders))
    destination = next(iter(customers)) if direct else author
    # suppress shared-inbox and vendor loops
    if destination.lower() in {INTAKE, PROVIDER} or sum(map(len, pdfs)) > MAX_RAW:
        raise Unsupported()
    # exclude transport headers from semantic receipt identity
    frozen = [
        order,
        sorted({item[2] for item in alternatives}),
        sorted(hashlib.sha256(pdf).hexdigest() for pdf in pdfs),
    ]
    semantic = hashlib.sha256(
        json.dumps(frozen, ensure_ascii=True, separators=(",", ":")).encode()
    ).hexdigest()
    return {
        "kind": "direct" if direct else "forwarded",
        "author": author,
        "mailbox": destination,
        "order": order,
        "semantic": semantic,
        "auth": auth,
        "pdfs": []
        if metadata_only
        else [base64.b64encode(pdf).decode("ascii") for pdf in pdfs],
    }


# confine classifier memory and exit without printing private exception data
def main():
    resource.setrlimit(resource.RLIMIT_AS, (256 * 1024 * 1024,) * 2)
    resource.setrlimit(resource.RLIMIT_CPU, (5, 5))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    try:
        options = sys.argv[1:]
        # refuse unsupported executable arguments
        if options not in [[], ["--metadata-only"]]:
            return 1
        result = classify(sys.stdin.buffer.read(MAX_RAW + 1), bool(options))
        print(json.dumps(result, ensure_ascii=True, separators=(",", ":")))
    except (Unsupported, RecursionError):
        return 2
    # hide private parser details at the process boundary
    except Exception:  # noqa: BLE001
        return 1
    return 0


# keep the importable test surface separate from the CLI
if __name__ == "__main__":
    sys.exit(main())
