"""Register trusted file preprocessing inside the confined PDF child."""

import io
import re
from collections.abc import Callable
from typing import BinaryIO
from xml.dom.minidom import parseString
from xml.etree import ElementTree

from pypdf import PdfReader, PdfWriter
from pypdf.generic import NullObject

Processor = Callable[[BinaryIO], BinaryIO]
_processor: Processor | None = None
# set a root-relative elementpath with optional terminal attribute selection
XML_REMOVE_PATH = ".//@{http://ns.adobe.com/xap/1.0/mm/}reservation"


# register one processor when this module loads
def register_processor(processor: Processor) -> Processor:
    global _processor
    # reject accidental replacement or invalid registration
    if _processor is not None or not callable(processor):
        raise RuntimeError("register exactly one PDF processor")
    _processor = processor
    return processor


# pass the file through when no processor is registered
def process_file(source: BinaryIO) -> BinaryIO:
    return source if _processor is None else _processor(source)


# select generically with elementpath while preserving the original xml dom
def remove_xml_path(document, path):
    # require explicit root-relative paths rather than guessing xpath semantics
    if path != "." and not path.startswith("./"):
        raise ValueError("use a root-relative XML path")
    # recognize only a complete terminal attribute outside namespace braces or predicates
    selection = re.fullmatch(
        r"""(.*)/@((?:\{[^{}]+\})?[^/\s:@{}\[\]'"*=]+)""", path, flags=re.DOTALL
    )
    parent_path, attribute = selection.groups() if selection else (path, None)
    root = ElementTree.fromstring(document.toxml())
    # map selection-only elements back to the dom without rewriting namespace prefixes
    nodes = dict(zip(root.iter(), document.getElementsByTagName("*"), strict=True))
    # expand descendant attribute axes to include each selected parent itself
    try:
        # descendant attribute selectors include their context elements
        if attribute is not None and parent_path.endswith("/"):
            selected = [
                element
                for parent in root.findall(parent_path[:-1])
                for element in parent.iter()
            ]
        else:
            selected = root.findall(parent_path)
    except (SyntaxError, KeyError) as error:
        raise ValueError(
            "use an ElementPath with an optional named terminal attribute"
        ) from error
    changed = False
    # snapshots and deduplication make overlapping matches safe to remove
    for element in dict.fromkeys(selected):
        node = nodes[element]
        # attributes use expanded names independently of the source xml prefix
        if attribute is not None:
            namespace, name = None, attribute
            # split only the closing brace because namespace uris contain slashes
            if attribute.startswith("{"):
                namespace, name = attribute[1:].split("}", 1)
            # exclude namespace declarations and inferred dtd defaults from the attribute axis
            if attribute not in element.attrib or not node.hasAttributeNS(
                namespace, name
            ):
                continue
            node.removeAttributeNS(namespace, name)
        else:
            node.parentNode.removeChild(node)
        changed = True
    return changed


# remove configured xml matches before ticket extraction
@register_processor
def preprocess_pdf(source: BinaryIO) -> BinaryIO:
    with PdfReader(
        source,
        strict=True,
        root_object_recovery_limit=0,
        xref_stream_maximum_entries=50_000,
        xref_rebuild_maximum_entries=50_000,
    ) as reader:
        metadata = reader.root_object.get("/Metadata")
        # preserve documents without an xmp packet exactly
        if metadata is None:
            return source
        metadata = metadata.get_object()
        # explicit null metadata also means no packet is present
        if isinstance(metadata, NullObject):
            return source
        with parseString(metadata.get_data()) as document:
            # avoid rewriting a document when the configured path has no matches
            if not remove_xml_path(document, XML_REMOVE_PATH):
                return source
            packet = (
                document.toxml(encoding="utf-8")
                if document.documentElement is not None
                else None
            )
        with PdfWriter(clone_from=reader, keep_initial_header=True) as writer:
            original_metadata = writer.root_object["/Metadata"]
            writer.xmp_metadata = None
            # removing the root removes the xmp stream instead of writing invalid xml
            if packet is not None:
                writer.xmp_metadata = packet
                rewritten_metadata = writer.root_object["/Metadata"]
                # preserve stream attributes without retaining obsolete encoding details
                for key, value in original_metadata.items():
                    # serialization regenerates lengths for the new decoded packet
                    if key not in ("/Filter", "/DecodeParms", "/Length", "/DL"):
                        rewritten_metadata[key] = value
            # omit the orphaned original packet rather than leaking its old attribute
            writer.compress_identical_objects(
                remove_duplicates=False, remove_unreferenced=True
            )
            output = io.BytesIO()
            writer.write(output)
        output.seek(0)
        return output
