"""Read ticket barcodes from bounded printable PDF page rasters."""

import ctypes
import io
import logging
import math
import sys
import time
import unicodedata
from contextlib import closing
from pathlib import Path

import pypdfium2 as pdfium
import zxingcpp
from pypdf import PdfReader
from pypdf.errors import PyPdfError
from pypdf.generic import DictionaryObject
from pypdfium2 import raw

# import the fixed sibling module even in the isolated interpreter
sys.path.insert(0, str(Path(__file__).resolve().parent))
from render_contract import (
    BARCODE,
    CODE,
    HEADER,
    MAGIC,
    MAX_BITMAP,
    MAX_CODE_BYTES,
    MAX_CODES,
    MAX_EDGE,
    MAX_PAGES,
    MAX_PDF,
    MAX_PIXELS,
    QR,
)

POINT_SCALE = 150 / 72
MAX_PAGE_POINTS = 14_400
MAX_ANNOTATIONS = 256
# standard security handler bit 3 permits printing at least at low quality
PRINT_PERMISSION = 1 << 2
# the same symbologies the wallet scanner accepts
FORMATS = {zxingcpp.BarcodeFormat.Code128: BARCODE, zxingcpp.BarcodeFormat.QRCode: QR}


class UnsupportedPdf(ValueError):
    """Reject a document or page outside the admitted rendering bounds."""


class ScreenedReader(PdfReader):
    """Inspect framing and trailer policy without reading page content."""

    # admit only standard protection that opens without any user password
    def _handle_encryption(self, password):
        encrypt = self.trailer.get("/Encrypt")
        encrypt = encrypt.get_object() if encrypt is not None else None
        # never try a supplied password or hand off to a nonstandard handler
        if (
            password is not None
            or not isinstance(encrypt, DictionaryObject)
            or encrypt.get("/Filter") != "/Standard"
        ):
            raise UnsupportedPdf()
        super()._handle_encryption(None)
        # a document needing a user password is not ours to open
        if self._encryption is None or not self._encryption.is_decrypted():
            raise UnsupportedPdf()


# strictly inspect the original file before handing it to the render engine
def preflight(data):
    # reject invalid framing or input size without invoking any parser
    if not data.startswith(b"%PDF-") or len(data) > MAX_PDF:
        raise UnsupportedPdf()
    try:
        with ScreenedReader(
            io.BytesIO(data),
            strict=True,
            root_object_recovery_limit=0,
            xref_stream_maximum_entries=50_000,
            xref_rebuild_maximum_entries=50_000,
        ) as reader:
            # reject an absent catalog
            if not reader.root_object:
                raise UnsupportedPdf()
            return reader.is_encrypted
    except (PyPdfError, ValueError, RecursionError) as error:
        raise UnsupportedPdf() from error


# fit the entire static page before allocating the pixel buffer
def dimensions(width, height):
    # reject zero nonfinite or excessive source geometry
    if not (0 < width <= MAX_PAGE_POINTS and 0 < height <= MAX_PAGE_POINTS):
        raise UnsupportedPdf()
    scale = min(
        POINT_SCALE,
        MAX_EDGE / max(width, height),
        math.sqrt(MAX_PIXELS / (width * height)),
    )
    pixels_w, pixels_h = (
        max(1, math.floor(width * scale)),
        max(1, math.floor(height * scale)),
    )
    # check the actual rounded dimensions and decoded scanline budget
    if (
        max(pixels_w, pixels_h) > MAX_EDGE
        or pixels_w * pixels_h > MAX_PIXELS
        or pixels_h * 3 * pixels_w > MAX_BITMAP
    ):
        raise UnsupportedPdf()
    return pixels_w, pixels_h


# reject unsupported form widgets without initializing forms or actions
def check_annotations(page):
    count = raw.FPDFPage_GetAnnotCount(page)
    # cap annotation inspection work and reject invalid enumeration
    if not 0 <= count <= MAX_ANNOTATIONS:
        raise UnsupportedPdf()
    # widgets and popups would not be drawn by the static annotation engine
    for index in range(count):
        annotation = raw.FPDFPage_GetAnnot(page, index)
        # do not silently skip invalid annotations
        if not annotation:
            raise UnsupportedPdf()
        try:
            # reject content the static renderer would omit
            if raw.FPDFAnnot_GetSubtype(annotation) in (
                raw.FPDF_ANNOT_WIDGET,
                raw.FPDF_ANNOT_POPUP,
            ):
                raise UnsupportedPdf()
        finally:
            raw.FPDFPage_CloseAnnot(annotation)


# require explicit native completion rather than a populated bitmap
def draw_page(bitmap, page, width, height, deadline):
    # never pause beyond the external wall clock
    def deadline_reached(_pause):
        return int(time.monotonic() >= deadline)

    pause = raw.IFSDK_PAUSE(version=1)
    callback = type(pause.NeedToPauseNow)(deadline_reached)
    pause.NeedToPauseNow = callback
    try:
        status = raw.FPDF_RenderPageBitmap_Start(
            bitmap, page, 0, 0, width, height, 0, raw.FPDF_ANNOT, ctypes.byref(pause)
        )
        # advance only while native progress is explicitly resumable
        while status == raw.FPDF_RENDER_TOBECONTINUED:
            # leave incomplete progressive work as a temporary child failure
            if time.monotonic() >= deadline:
                raise TimeoutError()
            status = raw.FPDF_RenderPage_Continue(page, ctypes.byref(pause))
        # reject a native failure before any png encoding
        if status != raw.FPDF_RENDER_DONE:
            raise UnsupportedPdf()
    finally:
        raw.FPDF_RenderPage_Close(page)


# keep only bounded printable code text the wallet can store
def ticket_code(barcode):
    kind = FORMATS.get(barcode.format)
    text = barcode.text.strip()
    # drop checksum failures, other symbologies and unstorable text
    if (
        kind is None
        or not barcode.valid
        or not text
        or len(text.encode()) > MAX_CODE_BYTES
        or any(unicodedata.category(character) == "Cc" for character in text)
    ):
        return None
    return kind, text


# render one page and decode it without keeping its bitmap past the scan
def page_codes(page, deadline):
    check_annotations(page)
    width, height = dimensions(*page.get_size())
    with closing(
        pdfium.PdfBitmap.new_native(width, height, raw.FPDFBitmap_BGR)
    ) as bitmap:
        # a native allocation failure is temporary
        if not bitmap.raw:
            raise MemoryError()
        bitmap.fill_rect((255, 255, 255, 255), 0, 0, width, height)
        draw_page(bitmap, page, width, height, deadline)
        view = zxingcpp.ImageView(
            memoryview(bitmap.buffer).cast("B"),
            width,
            height,
            zxingcpp.ImageFormat.BGR,
            bitmap.stride,
        )
        barcodes = zxingcpp.read_barcodes(
            view, formats=tuple(FORMATS), text_mode=zxingcpp.TextMode.Plain
        )
        return [code for code in map(ticket_code, barcodes) if code]


# write a complete ordered response only to private scratch
def render(data, output, max_pages, max_codes, deadline):
    # verify the caller cannot expand the bounded decode contract
    if not 1 <= max_pages <= MAX_PAGES or not 1 <= max_codes <= MAX_CODES:
        raise UnsupportedPdf()
    protected = preflight(data)
    try:
        # load without a password so only an empty user password can open it
        with closing(pdfium.PdfDocument(data)) as document:
            # corroborate preflight protection and require print permission
            # because a bounded raster preview is a low quality print
            if (
                (raw.FPDF_GetSecurityHandlerRevision(document) != -1) != protected
                or not raw.FPDF_GetDocUserPermissions(document) & PRINT_PERMISSION
                or raw.FPDF_GetFormType(document) != raw.FORMTYPE_NONE
            ):
                raise UnsupportedPdf()
            count = len(document)
            # do not silently truncate the set of pages
            if not 1 <= count <= max_pages:
                raise UnsupportedPdf()
            codes = {}
            # release one rendered page before opening the next
            for index in range(count):
                # prevent a successor page after the monotonic deadline
                if time.monotonic() >= deadline:
                    raise TimeoutError()
                with closing(document[index]) as page:
                    # keep the first occurrence of each code in page order
                    for code in page_codes(page, deadline):
                        codes.setdefault(code, None)
    except pdfium.PdfiumError as error:
        raise UnsupportedPdf() from error
    kept = list(codes)[:max_codes]
    output.write(MAGIC)
    output.write(HEADER.pack(count, len(kept), len(codes) > len(kept)))
    # publish only after every page decoded
    for kind, text in kept:
        encoded = text.encode()
        output.write(CODE.pack(kind, len(encoded)))
        output.write(encoded)


# keep decoder and application details outside the process protocol
def main():
    logging.disable(logging.CRITICAL)
    try:
        pages, max_codes, timeout_ms = map(int, sys.argv[1:])
        deadline = time.monotonic() + timeout_ms / 1000
        render(
            sys.stdin.buffer.read(MAX_PDF + 1),
            sys.stdout.buffer,
            pages,
            max_codes,
            deadline,
        )
        sys.stdout.buffer.flush()
    except UnsupportedPdf:
        return 2
    except Exception:  # noqa: BLE001
        return 1
    return 0


# only run the isolated child protocol as the fixed entry point
if __name__ == "__main__":
    raise SystemExit(main())
