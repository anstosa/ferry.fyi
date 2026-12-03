#!/usr/bin/env python3
"""Inspect one checksum-bound crates.io source archive without extracting it."""

import hashlib
import re
import tomllib
import zlib

MAX_ARCHIVE = 16 * 1024 * 1024
MAX_TAR = 64 * 1024 * 1024
MAX_ENTRIES = 32_768
MAX_PATH = 1_024
MAX_DEPTH = 64
MAX_MANIFEST = 1024 * 1024
BLOCK = 512
NAME = re.compile(r"[A-Za-z0-9_-]{1,64}")
VERSION = re.compile(r"[A-Za-z0-9+._-]{1,128}")
RUST_VERSION = re.compile(r"[0-9]+(?:\.[0-9]+){0,2}")
MAX_RUST_VERSION = 32
NOTICE_STEMS = ("COPYING", "COPYRIGHT", "LICENCE", "LICENSE", "NOTICE")


# stop at one stable public rejection boundary
def require(condition, message):
    # avoid reflecting untrusted archive text in diagnostics
    if not condition:
        raise ValueError(message)


# normalize one optional bare compiler floor from packaged metadata
def compiler_floor(raw):
    # preserve an absent optional field without inventing a default
    if raw is None:
        return None
    require(
        type(raw) is str
        and 0 < len(raw) <= MAX_RUST_VERSION
        and RUST_VERSION.fullmatch(raw),
        "invalid Cargo rust-version",
    )
    components = tuple(int(component, 10) for component in raw.split("."))
    return components + (0,) * (3 - len(components))


# decompress exactly one gzip member within the source-envelope limit
def decompress_archive(data):
    require(
        isinstance(data, bytes) and 0 < len(data) <= MAX_ARCHIVE,
        "archive bytes outside bounds",
    )
    decoder = zlib.decompressobj(zlib.MAX_WBITS | 16)
    try:
        raw = decoder.decompress(data, MAX_TAR + 1)
        # reject output bombs before asking zlib for more bytes
        require(
            len(raw) <= MAX_TAR and not decoder.unconsumed_tail,
            "tar bytes outside bounds",
        )
    except zlib.error as error:
        raise ValueError("invalid gzip archive") from error
    require(len(raw) <= MAX_TAR, "tar bytes outside bounds")
    require(
        decoder.eof and not decoder.unused_data,
        "archive must contain one complete gzip member",
    )
    return raw


# parse one traditional tar numeric field without base-256 extensions
def octal(field, label):
    value = field.rstrip(b"\0 ").lstrip(b" ")
    require(value and all(48 <= byte <= 55 for byte in value), f"invalid tar {label}")
    return int(value, 8)


# decode one fixed-width tar text field without hidden suffix bytes
def text(field, label):
    end = field.find(b"\0")
    # require all bytes after the first terminator to be padding
    if end != -1:
        require(not field[end:].strip(b"\0"), f"invalid tar {label}")
        field = field[:end]
    try:
        value = field.decode("utf-8")
    except UnicodeDecodeError as error:
        raise ValueError(f"invalid tar {label}") from error
    require(value != "", f"empty tar {label}")
    return value


# validate and normalize one decoded package-relative member path
def validate_member_path(path, root, kind):
    # normalize only the conventional directory suffix
    if kind == "directory" and path.endswith("/"):
        path = path[:-1]
    require(0 < len(path.encode("utf-8")) <= MAX_PATH, "tar path outside bounds")
    parts = path.split("/")
    require(
        path[0] != "/"
        and "\\" not in path
        and all(32 <= ord(character) != 127 for character in path)
        and all(part not in ("", ".", "..") for part in parts),
        "unsafe tar path",
    )
    require(parts[0] == root, "tar member outside package root")
    require(len(parts) <= MAX_DEPTH, "tar path depth outside bounds")
    require(kind == "directory" or len(parts) > 1, "package root must be a directory")
    return path


# decode one conventional GNU or POSIX package-relative member path
def member_path(header, root, kind, flavor):
    name = text(header[0:100], "name")
    prefix_field = header[345:500]
    prefix = ""
    # only POSIX ustar assigns this region to a path prefix
    if flavor == "ustar" and prefix_field.strip(b"\0"):
        prefix = text(prefix_field, "prefix")
    path = f"{prefix}/{name}" if prefix else name
    return validate_member_path(path, root, kind)


# decode one canonical GNU LongLink path and bind its truncated header name
def long_member_path(payload, header, root, kind, flavor):
    require(flavor == "gnu", "GNU long path must precede a GNU member")
    require(101 < len(payload) <= MAX_PATH + 1, "GNU long path outside bounds")
    require(
        payload[-1:] == b"\0" and b"\0" not in payload[:-1], "invalid GNU long path"
    )
    encoded = payload[:-1]
    require(
        header[0:100] == encoded[:100].ljust(100, b"\0"),
        "GNU long path header mismatch",
    )
    try:
        path = encoded.decode("utf-8")
    except UnicodeDecodeError as error:
        raise ValueError("invalid GNU long path") from error
    return validate_member_path(path, root, kind)


# require each file/directory path to have an unambiguous node type
def admit_path(path, kind, seen, implicit):
    require(path not in seen, "duplicate tar path")
    materializes = path in implicit
    require(kind != "file" or not materializes, "tar path type collision")
    parts = path.split("/")
    parents = ["/".join(parts[:index]) for index in range(1, len(parts))]
    # no file may act as a parent directory
    for parent in parents:
        require(seen.get(parent) != "file", "tar path type collision")
    missing = [
        parent for parent in parents if parent not in seen and parent not in implicit
    ]
    added = len(missing) + (0 if materializes else 1)
    require(len(seen) + len(implicit) + added <= MAX_ENTRIES, "too many tar entries")
    # remember parents introduced only by a child member
    implicit.update(missing)
    # an explicit directory may materialize one earlier implicit parent
    if kind == "directory":
        implicit.discard(path)
    seen[path] = kind


# validate one member's padded span and return its next header offset
def member_end(raw, offset, size):
    padded = (size + BLOCK - 1) // BLOCK * BLOCK
    require(padded <= len(raw) - offset, "truncated tar member padding")
    require(
        not raw[offset + size : offset + padded].strip(b"\0"),
        "nonzero tar member padding",
    )
    return offset + padded


# parse traditional GNU/ustar headers and retain only bounded regular files
def read_tar(raw, root):
    require(len(raw) >= BLOCK * 3 and len(raw) % BLOCK == 0, "invalid tar size")
    offset = 0
    zero_blocks = 0
    seen = {}
    implicit = set()
    files = {}
    directories = 0
    pending_long = None
    # consume headers until the mandatory pair of zero records
    while offset < len(raw):
        header = raw[offset : offset + BLOCK]
        offset += BLOCK
        # count only adjacent empty records at the archive end
        if header == bytes(BLOCK):
            zero_blocks += 1
            # two empty records terminate the logical archive
            if zero_blocks == 2:
                break
            continue
        require(zero_blocks == 0, "nonzero tar data after end marker")
        stored = octal(header[148:156], "checksum")
        unsigned = sum(header[:148]) + 8 * 32 + sum(header[156:])
        signed = (
            sum(byte if byte < 128 else byte - 256 for byte in header[:148]) + 8 * 32
        )
        signed += sum(byte if byte < 128 else byte - 256 for byte in header[156:])
        require(stored in (unsigned, signed), "tar checksum mismatch")
        magic = (header[257:263], header[263:265])
        require(
            magic in ((b"ustar\0", b"00"), (b"ustar ", b" \0")),
            "unsupported tar format",
        )
        flavor = "ustar" if magic[0] == b"ustar\0" else "gnu"
        typeflag = header[156:157]
        require(typeflag in (b"\0", b"0", b"5", b"L"), "unsupported tar member type")
        kind = "directory" if typeflag == b"5" else "file"
        size = octal(header[124:136], "size")
        require(kind == "file" or size == 0, "directory has file content")
        require(
            size <= MAX_TAR and size <= len(raw) - offset, "tar member exceeds archive"
        )
        # a canonical GNU extension carries only the next logical path
        if typeflag == b"L":
            require(
                flavor == "gnu" and pending_long is None,
                "invalid GNU long path sequence",
            )
            require(
                text(header[0:100], "name") == "././@LongLink",
                "invalid GNU long path header",
            )
            require(101 < size <= MAX_PATH + 1, "GNU long path outside bounds")
            pending_long = raw[offset : offset + size]
            offset = member_end(raw, offset, size)
            continue
        # bind an immediately preceding long record or use the conventional fields
        if pending_long is not None:
            path = long_member_path(pending_long, header, root, kind, flavor)
            pending_long = None
        else:
            path = member_path(header, root, kind, flavor)
        admit_path(path, kind, seen, implicit)
        # retain exact regular-file bytes for manifest and notice evidence
        if kind == "file":
            files[path] = raw[offset : offset + size]
        else:
            directories += 1
        offset = member_end(raw, offset, size)
    require(zero_blocks == 2, "tar end marker missing")
    require(pending_long is None, "GNU long path lacks a member")
    require(not raw[offset:].strip(b"\0"), "nonzero tar trailing padding")
    return files, directories


# validate one package-relative path used by Cargo metadata
def relative_path(value, label):
    require(
        isinstance(value, str) and 0 < len(value.encode("utf-8")) <= MAX_PATH,
        f"invalid {label}",
    )
    parts = value.split("/")
    require(
        value[0] != "/"
        and "\\" not in value
        and all(32 <= ord(character) != 127 for character in value)
        and all(part not in ("", ".", "..") for part in parts),
        f"invalid {label}",
    )
    return value


# identify explicit human-readable notice candidates without claiming completeness
def is_notice(path):
    basename = path.rsplit("/", 1)[-1].upper()
    # accept common suffix spellings such as LICENSE-MIT and NOTICE.txt
    return any(
        basename == stem or basename.startswith(f"{stem}{separator}")
        for stem in NOTICE_STEMS
        for separator in ("-", "_", ".")
    )


# inspect exact source bytes and return a deterministic bounded inventory
def inspect_archive(data: bytes, name: str, version: str) -> dict:
    require(isinstance(name, str) and NAME.fullmatch(name), "invalid package name")
    require(
        isinstance(version, str) and VERSION.fullmatch(version),
        "invalid package version",
    )
    raw = decompress_archive(data)
    root = f"{name}-{version}"
    files, directories = read_tar(raw, root)
    manifest_path = f"{root}/Cargo.toml"
    manifest = files.get(manifest_path)
    require(
        manifest is not None and 0 < len(manifest) <= MAX_MANIFEST,
        "missing or oversized Cargo manifest",
    )
    try:
        document = tomllib.loads(manifest.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise ValueError("invalid Cargo manifest") from error
    package = document.get("package")
    require(isinstance(package, dict), "missing Cargo package table")
    require(
        package.get("name") == name and package.get("version") == version,
        "Cargo package identity mismatch",
    )
    rust_version = package.get("rust-version")
    compiler_floor(rust_version)
    license_expression = package.get("license")
    require(
        license_expression is None or isinstance(license_expression, str),
        "invalid Cargo license expression",
    )
    license_file = package.get("license-file")
    require(
        license_file is None or isinstance(license_file, str),
        "invalid Cargo license file",
    )
    license_sha256 = None
    # bind the exact declared license file when present
    if license_file is not None:
        license_file = relative_path(license_file, "Cargo license file")
        license_bytes = files.get(f"{root}/{license_file}")
        require(license_bytes is not None, "declared Cargo license file is absent")
        license_sha256 = hashlib.sha256(license_bytes).hexdigest()
    notices = []
    # hash every explicitly named candidate in deterministic path order
    for path, content in sorted(files.items()):
        relative = path[len(root) + 1 :]
        # exclude ordinary sources and the manifest from the notice projection
        if is_notice(relative):
            notices.append(
                {
                    "path": relative,
                    "bytes": len(content),
                    "sha256": hashlib.sha256(content).hexdigest(),
                }
            )
    manifest_inventory = {
        "sha256": hashlib.sha256(manifest).hexdigest(),
        "license": license_expression,
        "license_file": license_file,
        "license_file_sha256": license_sha256,
    }
    # project only a declared compiler floor and retain its exact spelling
    if rust_version is not None:
        manifest_inventory["rust_version"] = rust_version
    return {
        "uncompressed_bytes": len(raw),
        "file_bytes": sum(len(content) for content in files.values()),
        "files": len(files),
        "directories": directories,
        "manifest": manifest_inventory,
        "notices": notices,
    }
