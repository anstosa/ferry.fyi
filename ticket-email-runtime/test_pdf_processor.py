"""Exercise the file hook with original unprotected synthetic PDFs only."""

import io
import unittest
from unittest.mock import Mock, patch
from xml.dom.minidom import parseString
from xml.parsers.expat import ExpatError

import pdf_processor
from extract import MAX_PDF, UnsupportedPdf, extract
from pypdf import PageObject, PdfReader, PdfWriter
from pypdf.generic import EncodedStreamObject, NameObject, NullObject
from test_ticket_email import CODES, pdf

DOCUMENT_ID_PATH = ".//@{http://ns.adobe.com/xap/1.0/mm/}DocumentID"


class ProcessorTest(unittest.TestCase):
    # register a callable once and preserve decorator syntax
    def test_registration(self):
        with patch.object(pdf_processor, "_processor", None):
            processor = Mock(side_effect=lambda source: source)
            self.assertIs(pdf_processor.register_processor(processor), processor)
            with io.BytesIO(b"synthetic") as source:
                self.assertIs(pdf_processor.process_file(source), source)
                processor.assert_called_once_with(source)
            with self.assertRaises(RuntimeError):
                pdf_processor.register_processor(processor)

    # reject invalid registrations without installing them
    def test_invalid_registration(self):
        with patch.object(pdf_processor, "_processor", None):
            with self.assertRaises(RuntimeError):
                pdf_processor.register_processor(None)
            self.assertIsNone(pdf_processor._processor)

    # keep documents without xmp and unregistered files unchanged
    def test_identity(self):
        with io.BytesIO(pdf(CODES)) as source:
            self.assertIs(pdf_processor.preprocess_pdf(source), source)
            with patch.object(pdf_processor, "_processor", None):
                self.assertIs(pdf_processor.process_file(source), source)
        self.assertEqual(len(extract(pdf(CODES))["tickets"]), 2)


# generate only synthetic document metadata for file processor tests
def pdf_with_xmp(packet, encoding=None):
    writer = PdfWriter(clone_from=io.BytesIO(pdf(CODES)))
    writer.add_metadata({"/Title": "Synthetic receipt"})
    writer.xmp_metadata = packet
    # exercise flate encoding without changing the source text layer
    if encoding == "flate":
        writer.root_object[NameObject("/Metadata")] = writer._add_object(
            writer.root_object["/Metadata"].flate_encode()
        )
    # exercise a readable encoding that cannot be updated in place
    if encoding == "asciihex":
        stream = EncodedStreamObject()
        stream._data = packet.hex().encode() + b">"
        stream[NameObject("/Filter")] = NameObject("/ASCIIHexDecode")
        writer.root_object[NameObject("/Metadata")] = writer._add_object(stream)
        writer.compress_identical_objects(
            remove_duplicates=False, remove_unreferenced=True
        )
    output = io.BytesIO()
    writer.write(output)
    return output.getvalue()


class XmpProcessorTest(unittest.TestCase):
    # select arbitrary elements and attributes through the configured path
    def test_configurable_xml_path(self):
        packet = b"""<root xmlns:m="urn:synthetic:metadata" flag="root-flag">
 <m:group><m:item keep="yes" m:flag="remove-flag">remove-item</m:item></m:group>
 <m:item m:flag="keep-flag">keep-item</m:item>
</root>"""
        # cover scoped namespaced elements attributes and unqualified root attributes
        for path, absent, retained in (
            (
                "./{urn:synthetic:metadata}group/{urn:synthetic:metadata}item",
                b"remove-item",
                b"keep-item",
            ),
            (
                "./{urn:synthetic:metadata}group//@{urn:synthetic:metadata}flag",
                b"remove-flag",
                b"keep-flag",
            ),
            ("./@flag", b"root-flag", b"remove-flag"),
        ):
            with (
                self.subTest(path=path),
                patch.object(pdf_processor, "XML_REMOVE_PATH", path),
                io.BytesIO(pdf_with_xmp(packet)) as source,
                pdf_processor.preprocess_pdf(source) as output,
            ):
                output.seek(0)
                reader = PdfReader(output)
                metadata = reader.root_object["/Metadata"].get_data()
                self.assertNotIn(absent, metadata)
                self.assertIn(retained, metadata)

    # allow removal of the root without leaving invalid xml behind
    def test_remove_xml_root(self):
        with (
            patch.object(pdf_processor, "XML_REMOVE_PATH", "."),
            io.BytesIO(pdf_with_xmp(b"<root><child/></root>")) as source,
            pdf_processor.preprocess_pdf(source) as output,
        ):
            output.seek(0)
            raw = output.read()
        self.assertNotIn("/Metadata", PdfReader(io.BytesIO(raw)).root_object)
        self.assertEqual(len(extract(raw)["tickets"]), 2)

    # preserve namespace prefixes comments and processing instructions in retained xml
    def test_generic_removal_preserves_dom(self):
        packet = b"""<root xmlns:m="urn:synthetic:metadata">
 <!--keep-comment--><?keep instruction?><m:drop/><m:keep label="m:value"/>
</root>"""
        with parseString(packet) as document:
            self.assertTrue(
                pdf_processor.remove_xml_path(
                    document, ".//{urn:synthetic:metadata}drop"
                )
            )
            retained = document.toxml()
        self.assertIn("<!--keep-comment-->", retained)
        self.assertIn("<?keep instruction?>", retained)
        self.assertIn('<m:keep label="m:value"/>', retained)

    # descendant attribute matching includes the xml root and deduplicates overlaps
    def test_descendant_attribute_path(self):
        with parseString(b'<root flag="one"><child flag="two"/></root>') as document:
            self.assertTrue(pdf_processor.remove_xml_path(document, ".//@flag"))
            self.assertNotIn("flag=", document.toxml())
            self.assertFalse(pdf_processor.remove_xml_path(document, ".//@flag"))

    # distinguish terminal attributes from similar text inside namespaces or predicates
    def test_attribute_separator_in_xml_path(self):
        packet = b"""<root xmlns:m="http://example.test/@metadata">
 <m:child m:flag="remove-attribute"/><child flag="x/@y"/>
</root>"""
        for path in (
            "./{http://example.test/@metadata}child",
            "./child[@flag='x/@y']",
            ".//@{http://example.test/@metadata}flag",
        ):
            with self.subTest(path=path), parseString(packet) as document:
                self.assertTrue(pdf_processor.remove_xml_path(document, path))

    # accept valid unicode attribute names without narrowing xml name rules
    def test_unicode_attribute_path(self):
        with parseString('<root flag\u0301="value"/>') as document:
            self.assertTrue(pdf_processor.remove_xml_path(document, "./@flag\u0301"))
            self.assertNotIn("flag", document.toxml())

    # inferred dtd defaults are not explicit attributes in the preserved dom
    def test_defaulted_attribute_is_not_removed(self):
        packet = b"""<!DOCTYPE root [<!ATTLIST root m:DocumentID CDATA "synthetic-default">]>
<root xmlns:m="http://ns.adobe.com/xap/1.0/mm/"/>"""
        with parseString(packet) as document:
            self.assertFalse(pdf_processor.remove_xml_path(document, DOCUMENT_ID_PATH))

    # namespace declarations are not xpath attributes and must remain bound
    def test_namespace_declaration_is_preserved(self):
        with parseString('<root xmlns:m="urn:synthetic"><m:child/></root>') as document:
            self.assertFalse(
                pdf_processor.remove_xml_path(
                    document, "./@{http://www.w3.org/2000/xmlns/}m"
                )
            )
            with parseString(document.toxml()) as retained:
                self.assertEqual(retained.documentElement.tagName, "root")

    # reject unusable path configuration instead of guessing a target
    def test_invalid_xml_path(self):
        for path in ("", "//child", ".//@", ".//@p:flag"):
            with (
                self.subTest(path=path),
                parseString(b"<root/>") as document,
                self.assertRaises(ValueError),
            ):
                pdf_processor.remove_xml_path(document, path)

    # remove only namespace-matched attributes and retain unrelated metadata
    def test_remove_document_id_attribute(self):
        packet = b"""<?xml version="1.0"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
 xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
 xmlns:alias="http://ns.adobe.com/xap/1.0/mm/"
 xmlns:other="urn:synthetic:other">
 <rdf:Description rdf:about="" xmpMM:DocumentID="uuid:synthetic-one"
  xmpMM:InstanceID="uuid:keep-instance" other:DocumentID="keep-other">
  <other:Label>Synthetic label</other:Label>
  <xmpMM:DocumentID>keep-element-form</xmpMM:DocumentID>
 </rdf:Description>
 <rdf:Description rdf:about="" alias:DocumentID="uuid:synthetic-two"/>
</rdf:RDF></x:xmpmeta>"""
        # cover plain flate and alternate-filter xmp streams
        for encoding in (None, "flate", "asciihex"):
            with self.subTest(encoding=encoding):
                raw = pdf_with_xmp(packet, encoding)
                with (
                    patch.object(pdf_processor, "XML_REMOVE_PATH", DOCUMENT_ID_PATH),
                    io.BytesIO(raw) as source,
                    pdf_processor.preprocess_pdf(source) as output,
                ):
                    self.assertIsNot(output, source)
                    output.seek(0)
                    transformed = output.read()
                reader = PdfReader(io.BytesIO(transformed))
                metadata = reader.root_object["/Metadata"].get_data()
                self.assertNotIn(b"uuid:synthetic-one", transformed)
                self.assertNotIn(b"uuid:synthetic-two", transformed)
                self.assertNotIn(b"uuid:synthetic-one", metadata)
                self.assertNotIn(b"uuid:synthetic-two", metadata)
                self.assertIn(b"uuid:keep-instance", metadata)
                self.assertIn(b"keep-other", metadata)
                self.assertIn(b"Synthetic label", metadata)
                self.assertIn(b"keep-element-form", metadata)
                self.assertEqual(reader.metadata.title, "Synthetic receipt")
                result = extract(transformed)
                self.assertEqual([item["code"] for item in result["tickets"]], CODES)
                self.assertEqual(result["pages"], 2)

    # leave absent attributes byte-for-byte unchanged without serializing pages
    def test_missing_attribute_is_identity(self):
        packet = b"""<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
 xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/">
 <rdf:Description rdf:about="" xmpMM:InstanceID="keep-instance"/>
</rdf:RDF></x:xmpmeta>"""
        raw = pdf_with_xmp(packet)
        with io.BytesIO(raw) as source:
            output = pdf_processor.preprocess_pdf(source)
            self.assertIs(output, source)
            output.seek(0)
            self.assertEqual(output.read(), raw)

    # treat an explicit null metadata entry as an absent packet
    def test_null_metadata(self):
        writer = PdfWriter(clone_from=io.BytesIO(pdf(CODES)))
        writer.root_object[NameObject("/Metadata")] = NullObject()
        with io.BytesIO() as source:
            writer.write(source)
            source.seek(0)
            self.assertIs(pdf_processor.preprocess_pdf(source), source)

    # malformed xmp must fail rather than silently claiming removal succeeded
    def test_malformed_metadata(self):
        with (
            io.BytesIO(pdf_with_xmp(b"<broken>")) as source,
            self.assertRaises(ExpatError),
        ):
            pdf_processor.preprocess_pdf(source)


class ProcessorPipelineTest(unittest.TestCase):
    # use the returned file and invoke the hook before text extraction
    def test_replacement_and_cleanup(self):
        output = io.BytesIO(pdf(CODES[1:]))
        output.seek(0, io.SEEK_END)
        inputs = []
        with patch.object(PageObject, "extract_text", autospec=True) as text:
            # observe ordering without extracting the incoming document
            def processor(source):
                text.assert_not_called()
                self.assertEqual(source.tell(), 0)
                self.assertEqual(source.read(), original)
                inputs.append(source)
                return output

            original = pdf(CODES[:1])
            text.return_value = "not a ticket"
            with (
                patch.object(pdf_processor, "_processor", processor),
                self.assertRaises(UnsupportedPdf),
            ):
                extract(original)
            text.assert_called_once()
        self.assertTrue(output.closed)
        self.assertTrue(inputs[0].closed)
        replacement = io.BytesIO(pdf(CODES[1:]))
        with patch.object(pdf_processor, "_processor", return_value=replacement):
            result = extract(pdf(CODES[:1]))
        self.assertEqual([item["code"] for item in result["tickets"]], CODES[1:])
        self.assertTrue(replacement.closed)

    # close the input and stop extraction when custom processing fails
    def test_failure_is_not_silently_bypassed(self):
        inputs = []

        # simulate a processor failure after receiving its input
        def processor(source):
            inputs.append(source)
            raise RuntimeError("synthetic processor failure")

        with (
            patch.object(pdf_processor, "_processor", processor),
            patch.object(PageObject, "extract_text") as text,
        ):
            with self.assertRaises(RuntimeError):
                extract(pdf(CODES))
            text.assert_not_called()
        self.assertTrue(inputs[0].closed)

    # reject framing and protection before handing a document to custom code
    def test_input_guards_precede_processor(self):
        original = pdf(CODES)
        protected_marker = original.replace(b"/Size ", b"/Encrypt null\n/Size ", 1)
        damaged_catalog = original.replace(b"/Root ", b"/UnusedRoot ", 1)
        with patch.object(pdf_processor, "_processor") as processor:
            # keep input checks independent of any processor output
            for raw in (
                b"not PDF",
                protected_marker,
                damaged_catalog,
                b"%PDF-" + b"x" * MAX_PDF,
            ):
                with self.subTest(), self.assertRaises(UnsupportedPdf):
                    extract(raw)
            with self.assertRaises(UnsupportedPdf):
                extract(original, max_pages=0)
            processor.assert_not_called()

    # enforce format protection size and page budgets again after processing
    def test_output_guards(self):
        original = pdf(CODES[:1])
        protected_marker = original.replace(b"/Size ", b"/Encrypt null\n/Size ", 1)
        # output never inherits trust from the validated input
        for raw in (b"not PDF", protected_marker, b"%PDF-" + b"x" * MAX_PDF):
            with self.subTest(), io.BytesIO(raw) as output:
                with (
                    patch.object(pdf_processor, "_processor", return_value=output),
                    self.assertRaises(RuntimeError),
                ):
                    extract(original, max_pages=1)
                self.assertTrue(output.closed)
        with (
            patch.object(
                pdf_processor, "_processor", return_value=io.BytesIO(pdf(CODES))
            ),
            self.assertRaises(UnsupportedPdf),
        ):
            extract(original, max_pages=1)


# run hook regression tests directly
if __name__ == "__main__":
    unittest.main()
