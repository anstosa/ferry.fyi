"""Synthetic-only verification of barcode decoding and the renderer policy."""

import io
import time
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

import zxingcpp
from pypdf import PdfWriter
from pypdf.constants import UserAccessPermissions
from pypdf.generic import ArrayObject, DecodedStreamObject, DictionaryObject, NameObject

import render_pdf
from render_contract import BARCODE, CODE, HEADER, MAGIC, QR

# invented values that do not belong to any issued ticket
TICKET = "111000222333444555"
LINK = "https://example.test/ticket?VisualID=990000111"
PAGES = (((BARCODE, TICKET),), ((QR, LINK),))
SYMBOLOGY = {BARCODE: zxingcpp.BarcodeFormat.Code128, QR: zxingcpp.BarcodeFormat.QRCode}


# draw each synthetic symbol as filled vector modules
def symbol_operators(kind, text, top):
    modules = memoryview(
        zxingcpp.create_barcode(text, SYMBOLOGY[kind]).to_image(
            scale=1, add_quiet_zones=False
        )
    )
    rows, columns = modules.shape
    size, height = (1, 40) if kind == BARCODE else (3, 3)
    operators = []
    # a linear symbol needs only its first module row
    for row in range(1 if kind == BARCODE else rows):
        for column in range(columns):
            if modules[row, column] == 0:
                operators.append(
                    f"{16 + column * size} {top - (row + 1) * height} {size} {height} re f"
                )
    return operators, (height if kind == BARCODE else rows * size) + 24


# construct pages of invented codes without customer content or target metadata
def synthetic_pdf(pages=PAGES, *, dimensions=(240, 160), forms=False, protection=None):
    writer = PdfWriter()
    width, height = dimensions
    # draw every requested symbol from the top of its page
    for symbols in pages:
        page = writer.add_blank_page(width, height)
        operators = ["q 0 0 0 rg"]
        top = height - 16
        for kind, text in symbols:
            drawn, used = symbol_operators(kind, text, top)
            operators.extend(drawn)
            top -= used
        operators.append("Q")
        stream = DecodedStreamObject()
        stream.set_data(" ".join(operators).encode())
        page.replace_contents(stream)
    # make a static synthetic form marker without active content
    if forms:
        writer.root_object[NameObject("/AcroForm")] = DictionaryObject(
            {NameObject("/Fields"): ArrayObject()}
        )
    # apply synthetic standard security handler restrictions
    if protection is not None:
        writer.encrypt(algorithm="RC4-128", **protection)
    with io.BytesIO() as output:
        writer.write(output)
        return output.getvalue()


# decode trusted synthetic test output to inspect exact codes and order
def decoded(payload):
    assert payload.startswith(MAGIC)
    pages, count, partial = HEADER.unpack_from(payload, len(MAGIC))
    cursor = len(MAGIC) + HEADER.size
    codes = []
    # consume every declared code and reject extra response bytes
    for _ in range(count):
        kind, length = CODE.unpack_from(payload, cursor)
        cursor += CODE.size
        codes.append((kind, payload[cursor : cursor + length].decode()))
        cursor += length
    assert cursor == len(payload)
    return pages, codes, bool(partial)


class RenderTest(unittest.TestCase):
    # decode qualified input locally without any attachment
    def render(self, data, pages=12, codes=50):
        with io.BytesIO() as result:
            render_pdf.render(data, result, pages, codes, time.monotonic() + 5)
            return decoded(result.getvalue())

    # every page is scanned and codes keep page order
    def test_synthetic_two_page_decode(self):
        self.assertEqual(
            self.render(synthetic_pdf()), (2, [(BARCODE, TICKET), (QR, LINK)], False)
        )

    # repeated codes collapse and blank pages are still complete
    def test_duplicate_and_blank_pages(self):
        data = synthetic_pdf((((BARCODE, TICKET),), (), ((BARCODE, TICKET),)))
        self.assertEqual(self.render(data), (3, [(BARCODE, TICKET)], False))
        self.assertEqual(self.render(synthetic_pdf(((),))), (1, [], False))

    # the code budget truncates in page order and reports the shortfall
    def test_code_limit_is_partial(self):
        self.assertEqual(
            self.render(synthetic_pdf(), codes=1), (2, [(BARCODE, TICKET)], True)
        )
        with self.assertRaises(render_pdf.UnsupportedPdf):
            self.render(synthetic_pdf(), codes=51)

    # only valid storable text in the wallet symbologies survives
    def test_ticket_code_filter(self):
        code128 = zxingcpp.BarcodeFormat.Code128

        def barcode(text, *, valid=True, format=code128):
            return SimpleNamespace(text=text, valid=valid, format=format)

        self.assertEqual(
            render_pdf.ticket_code(barcode(f" {TICKET} ")), (BARCODE, TICKET)
        )
        for rejected in (
            barcode(TICKET, valid=False),
            barcode(TICKET, format=zxingcpp.BarcodeFormat.EAN13),
            barcode("   "),
            barcode("1234\n5678"),
            barcode("1234\u00855678"),
            barcode("9" * 2049),
        ):
            with self.subTest(text=rejected.text[:12]):
                self.assertIsNone(render_pdf.ticket_code(rejected))

    # refuse invalid and policy-disallowed input before loading the renderer
    def test_preflight_before_renderer(self):
        valid = synthetic_pdf()
        protected_marker = valid.replace(b"/Size ", b"/Encrypt null\n/Size ", 1)
        with patch.object(render_pdf.pdfium, "PdfDocument") as loader:
            # a malformed encryption marker cannot reach the standard handler
            for data in (
                protected_marker,
                b"%PDF-not-structurally-valid",
                b"not a pdf",
            ):
                with self.subTest(), self.assertRaises(render_pdf.UnsupportedPdf):
                    self.render(data)
            loader.assert_not_called()

    # owner-only protection that permits printing decodes like a low quality print
    def test_printable_protected_render(self):
        # match common ticket restrictions that deny every right except printing
        print_only = UserAccessPermissions.all() & ~(
            UserAccessPermissions.MODIFY
            | UserAccessPermissions.EXTRACT
            | UserAccessPermissions.ADD_OR_MODIFY
            | UserAccessPermissions.FILL_FORM_FIELDS
            | UserAccessPermissions.EXTRACT_TEXT_AND_GRAPHICS
            | UserAccessPermissions.ASSEMBLE_DOC
            | UserAccessPermissions.PRINT_TO_REPRESENTATION
        )
        self.assertEqual(print_only, 0xFFFFF0C4)
        for permissions in (
            print_only,
            print_only | UserAccessPermissions.PRINT_TO_REPRESENTATION,
        ):
            data = synthetic_pdf(
                protection={
                    "user_password": "",
                    "owner_password": "synthetic-owner",
                    "permissions_flag": permissions,
                }
            )
            with self.subTest(permissions=permissions):
                self.assertEqual(self.render(data)[1], [(BARCODE, TICKET), (QR, LINK)])

    # protection that forbids printing or needs a user password stays fail closed
    def test_unprintable_or_locked_protection(self):
        no_print = {
            "user_password": "",
            "owner_password": "synthetic-owner",
            "permissions_flag": UserAccessPermissions.all()
            & ~UserAccessPermissions.PRINT,
        }
        locked = {
            "user_password": "synthetic-user",
            "owner_password": "synthetic-owner",
        }
        with self.assertRaises(render_pdf.UnsupportedPdf):
            self.render(synthetic_pdf(protection=no_print))
        with (
            patch.object(render_pdf.pdfium, "PdfDocument") as loader,
            self.assertRaises(render_pdf.UnsupportedPdf),
        ):
            self.render(synthetic_pdf(protection=locked))
        loader.assert_not_called()

    # unsupported form pages cannot silently disappear from the scan
    def test_unsupported_forms(self):
        with self.assertRaises(render_pdf.UnsupportedPdf):
            self.render(synthetic_pdf(forms=True))

    # the page ceiling rejects a whole document
    def test_page_limit(self):
        with self.assertRaises(render_pdf.UnsupportedPdf):
            self.render(synthetic_pdf(), pages=1)

    # test downscaling before the bitmap is allocated
    def test_bound_geometry(self):
        width, height = render_pdf.dimensions(14400, 14400)
        self.assertEqual((width, height), (2000, 2000))
        # reject invalid coordinates before invoking the library
        for width in (0, -1, float("inf"), float("nan"), 100_000):
            with (
                self.subTest(width=width),
                self.assertRaises(render_pdf.UnsupportedPdf),
            ):
                render_pdf.dimensions(width, 72)

    # always release progressive state when a page does not complete
    def test_progressive_failure_closes(self):
        api = render_pdf.raw
        with (
            patch.object(
                api,
                "FPDF_RenderPageBitmap_Start",
                return_value=api.FPDF_RENDER_TOBECONTINUED,
            ),
            patch.object(
                api, "FPDF_RenderPage_Continue", return_value=api.FPDF_RENDER_FAILED
            ),
            patch.object(api, "FPDF_RenderPage_Close") as release,
            self.assertRaises(render_pdf.UnsupportedPdf),
        ):
            render_pdf.draw_page(Mock(), "page", 10, 10, time.monotonic() + 5)
        release.assert_called_once_with("page")

    # do not continue a progressive render after its deadline
    def test_progressive_timeout_closes(self):
        api = render_pdf.raw
        with (
            patch.object(
                api,
                "FPDF_RenderPageBitmap_Start",
                return_value=api.FPDF_RENDER_TOBECONTINUED,
            ),
            patch.object(api, "FPDF_RenderPage_Continue") as followup,
            patch.object(api, "FPDF_RenderPage_Close") as release,
            self.assertRaises(TimeoutError),
        ):
            render_pdf.draw_page(Mock(), "page", 10, 10, time.monotonic() - 1)
        release.assert_called_once_with("page")
        followup.assert_not_called()
