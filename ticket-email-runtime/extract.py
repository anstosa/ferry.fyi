"""Extract only known Wave2Go text-layer ticket fields in a confined child."""

import io
import json
import logging
import re
import sys
from contextlib import closing
from datetime import datetime
from pathlib import Path

from pypdf import PdfReader
from pypdf.errors import PyPdfError

# load only the trusted sibling hook even under isolated python mode
sys.path.insert(0, str(Path(__file__).resolve().parent))
import pdf_processor

MAX_PDF = 20 * 1024 * 1024
MAX_PAGE_TEXT = 64 * 1024
MAX_PAGES = 100
MATCH = re.compile(
    r"^Valid through (?P<date>\d{1,2}/\d{1,2}/\d{2})[ \t]+\d{1,2}:\d{2}[ \t]+[AP]M\s*\n"
    r"Date Sold:[^\n]+\n[ \t]*\d{5,12}[ \t]*\n[ \t]*(?P<code>\d{22})[ \t]*\n"
    r"Order Number[ \t]*\n(?P<description>[^\r\n]{1,120})\r?\n"
    r"You have just purchased your ferry ticket on line\b",
    re.MULTILINE,
)
logging.getLogger("pypdf").disabled = True


class UnsupportedPdf(ValueError):
    """The document is not a supported Wave2Go ticket PDF."""


# reject protected PDFs before the library tries a default password
class ExtractionReader(PdfReader):
    # pypdf 7.4.2 calls this on finding an encryption dictionary
    def _handle_encryption(self, _password):
        raise UnsupportedPdf()


# parse a single known ticket record per page
def ticket_of(text):
    # accept only one complete recognized record
    if not text or len(text) > MAX_PAGE_TEXT:
        return None
    records = list(MATCH.finditer(text))
    # do not infer from stray barcode-shaped numbers
    if len(records) != 1:
        return None
    record = records[0]
    # reject malformed validity dates and control characters in labels
    try:
        expires = datetime.strptime(record["date"], "%m/%d/%y").date().isoformat()  # noqa: DTZ007
    except ValueError:
        return None
    description = record["description"].strip()
    # keep label text safe for downstream display
    if not description or not description.isprintable():
        return None
    return {"code": record["code"], "description": description, "expiresOn": expires}


# validate document framing and protection without extracting pages
def reader_of(raw):
    # enforce the same byte budget before and after processing
    if not raw.startswith(b"%PDF-") or len(raw) > MAX_PDF:
        raise UnsupportedPdf()
    try:
        reader = ExtractionReader(
            io.BytesIO(raw),
            strict=True,
            root_object_recovery_limit=0,
            xref_stream_maximum_entries=50_000,
            xref_rebuild_maximum_entries=50_000,
        )
        # do not decrypt or interpret active content
        if reader.is_encrypted:
            raise UnsupportedPdf()
        # resolve the catalog without recovery before custom processing
        if not reader.root_object:
            raise UnsupportedPdf()
        return reader
    except (PyPdfError, ValueError, RecursionError) as error:
        raise UnsupportedPdf() from error


# process one validated file before any page or text extraction
def preprocess(raw):
    reader_of(raw).close()
    with (
        io.BytesIO(raw) as source,
        closing(pdf_processor.process_file(source)) as processed,
    ):
        # require an open seekable binary file from trusted processor code
        if not processed.readable() or not processed.seekable():
            raise RuntimeError("PDF processor must return a seekable binary file")
        processed.seek(0)
        return processed.read(MAX_PDF + 1)


# return only page-derived ticket fields from the processed file
def extract(raw, max_pages=MAX_PAGES):
    # reject invalid budgets before invoking custom code
    if not 1 <= max_pages <= MAX_PAGES:
        raise UnsupportedPdf()
    processed = preprocess(raw)
    try:
        reader = reader_of(processed)
    except UnsupportedPdf as error:
        raise RuntimeError("PDF processor returned an invalid document") from error
    try:
        count = len(reader.pages)
        # reject oversize page sets instead of hiding lost material
        if not 1 <= count <= max_pages:
            raise UnsupportedPdf()
        results = {}
        partial = False
        # continue extracting independent usable pages
        for page in reader.pages:
            try:
                ticket = ticket_of(page.extract_text())
            except (PyPdfError, ValueError, RecursionError):
                ticket = None
            # mark illegible pages and preserve distinct recognized codes
            if ticket is None:
                partial = True
            else:
                results.setdefault(ticket["code"], ticket)
    except (PyPdfError, ValueError, RecursionError) as error:
        raise UnsupportedPdf() from error
    # an image-only or unrelated document is unsupported
    if not results:
        raise UnsupportedPdf()
    return {"tickets": list(results.values()), "pages": count, "partial": partial}


# keep private error details outside the child protocol
def main():
    logging.disable(logging.CRITICAL)
    try:
        max_pages = int(sys.argv[1])
        result = extract(sys.stdin.buffer.read(MAX_PDF + 1), max_pages)
        print(json.dumps(result, ensure_ascii=True, separators=(",", ":")))
    except UnsupportedPdf:
        return 2
    # hide private parser details at the process boundary
    except Exception:  # noqa: BLE001
        return 1
    return 0


# keep extraction importable for local tests
if __name__ == "__main__":
    sys.exit(main())
