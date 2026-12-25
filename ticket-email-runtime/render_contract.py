"""Bounds shared by the isolated decoder and its private HTTP parent."""

from struct import Struct

PATH = "/decode-v1"
CONTENT_TYPE = "application/vnd.ferry.ticket-codes.v1"
MAGIC = b"FFYTKT1\n"
# page count, code count and a truncation flag
HEADER = Struct(">IIB")
# code kind and utf-8 length
CODE = Struct(">BH")
BARCODE = 1
QR = 2
MAX_PDF = 20 * 1024 * 1024
MAX_PAGES = 12
MAX_CODES = 50
MAX_CODE_BYTES = 2048
MAX_OUTPUT = len(MAGIC) + HEADER.size + MAX_CODES * (CODE.size + MAX_CODE_BYTES)
MAX_EDGE = 2200
MAX_PIXELS = 4_000_000
MAX_BITMAP = 12 * 1024 * 1024
MAX_TIMEOUT_MS = 15_000
