"""Original synthetic fixtures for the separately bounded parsers."""

import io
import re
import unittest
from email import policy
from email.message import EmailMessage
from unittest.mock import patch

from classify import Unsupported, classify
from extract import UnsupportedPdf, extract
from pypdf import PdfReader, PdfWriter
from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject

AUTHOR = "Wave2Go@wsdot.wa.gov"
CUSTOMER = "Customer@example.test"
FORWARDER = "Forwarder@example.test"
AUTH = "mx.cloudflare.net; dmarc=pass header.from=wsdot.wa.gov"
ORDER = "20261221-99999999"
CODES = ["9" * 22, "8" * 22]


# generate one original text-layer page per supplied synthetic code
def pdf(codes):
    writer = PdfWriter()
    # create a standard local font without external resources
    font = DictionaryObject(
        {
            NameObject("/Type"): NameObject("/Font"),
            NameObject("/Subtype"): NameObject("/Type1"),
            NameObject("/BaseFont"): NameObject("/Helvetica"),
        }
    )
    # link one independent visible ticket on each requested page
    for code in codes:
        page = writer.add_blank_page(612, 792)
        page[NameObject("/Resources")] = DictionaryObject(
            {NameObject("/Font"): DictionaryObject({NameObject("/F1"): font})}
        )
        rows = [
            "Synthetic ticket",
            "Valid through 03/25/27 11:59 PM",
            "Date Sold: 12/21/26 2:00",
            "99999999",
            code,
            "Order Number",
            "Synthetic walk-on",
            "You have just purchased your ferry ticket on line",
        ]
        data = "\n".join(f"({row}) Tj T*" for row in rows)
        stream = DecodedStreamObject()
        stream.set_data(f"BT /F1 12 Tf 14 TL 40 740 Td {data} ET".encode())
        page.replace_contents(stream)
    out = io.BytesIO()
    writer.write(out)
    return out.getvalue()


# generate a synthetic Wave2Go-style plain and html receipt
def mail(
    *, who=AUTHOR, billing=CUSTOMER, html_billing=None, auth=AUTH, attachments=None
):
    msg = EmailMessage(policy=policy.SMTP)
    msg["From"] = who
    msg["To"] = "tickets@ferry.fyi"
    msg["Subject"] = "Synthetic Wave2Go receipt"
    # add the receiving provider result for synthetic-only testing
    if auth is not None:
        msg["Authentication-Results"] = auth
    marker = "YOUR TICKETS ARE ATTACHED TO THIS EMAIL IN A PDF FILE"
    common = f"Thank you for your order. Your confirmation number is {ORDER}.\n{marker}\nWave2Go\n"
    msg.set_content(
        f"Online Ticket Store\n{common}Billing Address:\nSynthetic Buyer\n{billing}\n====\n"
    )
    # exercise independent extraction from the vendor html billing span
    if html_billing is not None:
        msg.add_alternative(
            f"<p>{common}</p><span id='LabelBillingInfo'>Synthetic Buyer<br>{html_billing}</span>",
            subtype="html",
        )
    # keep every attachment synthetic and extraction-permitted
    for index, item in enumerate(
        attachments if attachments is not None else [pdf(CODES)]
    ):
        msg.add_attachment(
            item,
            maintype="application",
            subtype="pdf",
            filename=f"synthetic-{index}.pdf",
        )
    return msg


class IntakeTest(unittest.TestCase):
    # test both sender ownership branches and the reduced pre-ack response
    def test_direct_and_forwarded(self):
        raw = mail(
            html_billing=CUSTOMER, attachments=[pdf(CODES), pdf(CODES[:1])]
        ).as_bytes()
        parsed = classify(raw)
        self.assertEqual(
            (parsed["kind"], parsed["author"], parsed["mailbox"]),
            ("direct", AUTHOR, CUSTOMER),
        )
        self.assertEqual(len(parsed["pdfs"]), 2)
        self.assertEqual(
            parsed["auth"],
            {
                "version": 1,
                "authserv_id": "mx.cloudflare.net",
                "aligned_from_domain": "wsdot.wa.gov",
                "dmarc": "pass",
            },
        )
        meta = classify(raw, metadata_only=True)
        self.assertEqual(meta["pdfs"], [])
        self.assertEqual(meta["semantic"], parsed["semantic"])
        forwarded = mail(
            who=FORWARDER, auth="mx.cloudflare.net; dmarc=pass header.from=example.test"
        )
        self.assertEqual(classify(forwarded.as_bytes())["mailbox"], FORWARDER)

    # verify stable delivery identity despite fresh transport headers
    def test_semantic_identity(self):
        raw = mail().as_bytes()
        decorated = (
            b"Received: by synthetic.example.test\r\nMessage-ID: <a@example.test>\r\n"
            + raw
        )
        self.assertEqual(classify(raw)["semantic"], classify(decorated)["semantic"])
        other = mail(attachments=[pdf(CODES[:1])]).as_bytes()
        self.assertNotEqual(classify(raw)["semantic"], classify(other)["semantic"])

    # reject independent conflicts and do not attach a receipt to the shared inbox
    def test_conflicting_customer(self):
        for msg in [
            mail(html_billing="Other@example.test"),
            mail(billing="tickets@ferry.fyi"),
            mail(billing="No billing mailbox"),
            mail(html_billing="No billing mailbox"),
        ]:
            with self.subTest(), self.assertRaises(Unsupported):
                classify(msg.as_bytes())

    # use only the first receiving authentication result and exact author alignment
    def test_authentication_fail_closed(self):
        good = mail().as_bytes()
        for first in [
            b"foreign.example; dmarc=pass header.from=wsdot.wa.gov",
            b"mx.cloudflare.net; dmarc=fail header.from=wsdot.wa.gov",
            b"mx.cloudflare.net; dmarc=pass header.from=example.test",
            b"mx.cloudflare.net; dmarc=pass",
            b"mx.cloudflare.net; dmarc=pass header.from=wsdot.wa.gov header.from=example.test",
            b"mx.cloudflare.net; spf=pass; dkim=pass",
            b"mx.cloudflare.net; dmarc=pass (unterminated",
        ]:
            with self.subTest(first=first), self.assertRaises(Unsupported):
                classify(b"Authentication-Results: " + first + b"\r\n" + good)
        with self.assertRaises(Unsupported):
            classify(mail(auth=None).as_bytes())
        self.assertEqual(
            classify(
                good.replace(
                    b"dmarc=pass header.from", b"dmarc=pass\r\n\theader.from", 1
                )
            )["kind"],
            "direct",
        )

    # keep attached mail separate from the authenticated outer author
    def test_attached_forward(self):
        original = mail()
        outer = EmailMessage(policy=policy.SMTP)
        outer["From"] = FORWARDER
        outer["Authentication-Results"] = (
            "mx.cloudflare.net; dmarc=pass header.from=example.test"
        )
        outer.set_content("Please import the attached receipt.")
        outer.add_attachment(original)
        self.assertEqual(classify(outer.as_bytes())["mailbox"], FORWARDER)
        outer.add_attachment(mail())
        with self.assertRaises(Unsupported):
            classify(outer.as_bytes())

    # fail closed before accepting malformed framing and excessive attachments
    def test_mime_bounds(self):
        raw = mail().as_bytes()
        for candidate in [
            b"From: other@example.test\r\n" + raw,
            b"Sender: other@example.test\r\n" + raw,
            re.sub(
                rb"Content-Type: application/pdf\r\n",
                b"Content-Type: application/pdf\r\nContent-Type: application/pdf\r\n",
                raw,
            ),
            mail(attachments=[pdf(CODES[:1])] * 11).as_bytes(),
            b"X-Oversized: " + b"a" * (256 * 1024) + b"\r\n" + raw,
        ]:
            with self.subTest(), self.assertRaises(Unsupported):
                classify(candidate)


class ExtractionTest(unittest.TestCase):
    # verify two pages yield two distinct codes
    def test_multiple_and_partial(self):
        result = extract(pdf(CODES + ["not a ticket"]))
        self.assertTrue(result["partial"])
        self.assertEqual(result["pages"], 3)
        self.assertEqual([t["code"] for t in result["tickets"]], CODES)
        self.assertEqual(result["tickets"][0]["expiresOn"], "2027-03-25")
        self.assertEqual(result["tickets"][0]["description"], "Synthetic walk-on")

    # check that unusable or over-limit documents give no ticket result
    def test_unsupported_and_limits(self):
        for argument in [b"not PDF", pdf(["not a ticket"])]:
            with self.assertRaises(UnsupportedPdf):
                extract(argument)
        with self.assertRaises(UnsupportedPdf):
            extract(pdf(CODES), max_pages=1)

    # use a metadata-only marker to prove pypdf never attempts a password
    def test_reject_protection_before_password_handling(self):
        raw = pdf(CODES).replace(b"/Size ", b"/Encrypt null\n/Size ", 1)
        with patch.object(
            PdfReader,
            "_handle_encryption",
            side_effect=AssertionError("attempted password handling"),
        ) as password:
            with self.assertRaises(UnsupportedPdf):
                extract(raw)
            password.assert_not_called()


# run the approved fixture suite directly
if __name__ == "__main__":
    unittest.main()
