"""Test bounded in-memory inspection of crates.io source archives."""

import gzip
import hashlib
import io
import tarfile
import unittest
from unittest import mock

import crate_archive_inventory as inventory

NAME = "ferry-fixture"
VERSION = "1.2.3"
ROOT = f"{NAME}-{VERSION}"
MANIFEST = b"""[package]
name = "ferry-fixture"
version = "1.2.3"
license = "MIT OR Apache-2.0"
license-file = "LICENSE-MIT"
"""


# build one ordinary ustar package entirely in memory
def archive(entries, *, name=NAME, version=VERSION, format=tarfile.USTAR_FORMAT):
    root = f"{name}-{version}"
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w", format=format) as bundle:
        # add each declared directory or regular file without filesystem access
        for path, value in entries:
            info = tarfile.TarInfo(f"{root}/{path}" if path else root)
            # directories carry no source body
            if value is None:
                info.type = tarfile.DIRTYPE
                info.size = 0
                bundle.addfile(info)
            else:
                info.size = len(value)
                bundle.addfile(info, io.BytesIO(value))
    return gzip.compress(stream.getvalue(), mtime=0)


# rewrite one tar header and restore its checksum
def mutate_header(data, *, offset=0, typeflag=None, name=None):
    raw = bytearray(gzip.decompress(data))
    header = raw[offset : offset + inventory.BLOCK]
    # replace the member type when requested
    if typeflag is not None:
        header[156:157] = typeflag
    # replace the short member name when requested
    if name is not None:
        encoded = name.encode("utf-8")
        header[0:100] = encoded + bytes(100 - len(encoded))
    header[148:156] = b"        "
    checksum = sum(header)
    header[148:156] = f"{checksum:06o}\0 ".encode("ascii")
    raw[offset : offset + inventory.BLOCK] = header
    return gzip.compress(raw, mtime=0)


class CrateArchiveInventoryTest(unittest.TestCase):
    # normalize bounded bare versions while rejecting ambiguous spellings
    def test_normalizes_optional_compiler_floor(self):
        self.assertIsNone(inventory.compiler_floor(None))
        cases = {
            "1": (1, 0, 0),
            "01.097": (1, 97, 0),
            "1.2.003": (1, 2, 3),
        }
        # normalize each accepted component count to three integers
        for raw, expected in cases.items():
            with self.subTest(raw=raw):
                self.assertEqual(inventory.compiler_floor(raw), expected)
        invalid = (
            True,
            197,
            "",
            ">=1.97",
            "1.2.3.4",
            "1.2-beta",
            "１.２",
            "1" * 33,
        )
        # reject types and spellings that are not bounded bare ASCII versions
        for raw in invalid:
            with (
                self.subTest(raw=raw),
                self.assertRaisesRegex(ValueError, "^invalid Cargo rust-version$"),
            ):
                inventory.compiler_floor(raw)

    # preserve the exact packaged compiler-floor spelling in the projection
    def test_projects_exact_packaged_rust_version(self):
        manifest = MANIFEST + b'rust-version = "01.097.0"\n'
        result = inventory.inspect_archive(
            archive([("Cargo.toml", manifest), ("LICENSE-MIT", b"license")]),
            NAME,
            VERSION,
        )
        self.assertEqual(result["manifest"]["rust_version"], "01.097.0")
        self.assertEqual(
            result["manifest"]["sha256"], hashlib.sha256(manifest).hexdigest()
        )

    # omit an undeclared compiler floor to keep prior receipts unchanged
    def test_omits_absent_packaged_rust_version(self):
        result = inventory.inspect_archive(
            archive([("Cargo.toml", MANIFEST), ("LICENSE-MIT", b"license")]),
            NAME,
            VERSION,
        )
        self.assertNotIn("rust_version", result["manifest"])

    # reject malformed strings and TOML booleans at the manifest boundary
    def test_rejects_invalid_packaged_rust_version(self):
        declarations = (b'rust-version = ">=1.97"\n', b"rust-version = true\n")
        # generate one otherwise valid package for each invalid declaration
        for declaration in declarations:
            manifest = MANIFEST + declaration
            with (
                self.subTest(declaration=declaration),
                self.assertRaisesRegex(ValueError, "^invalid Cargo rust-version$"),
            ):
                inventory.inspect_archive(
                    archive([("Cargo.toml", manifest), ("LICENSE-MIT", b"license")]),
                    NAME,
                    VERSION,
                )

    # report exact package, size, manifest, declared license and notice evidence
    def test_inspects_one_normal_ustar_package(self):
        license_bytes = b"permission text\n"
        notice_bytes = b"third-party notice\n"
        data = archive(
            [
                ("", None),
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", b"pub fn ferry() {}\n"),
                ("src", None),
                ("LICENSE-MIT", license_bytes),
                ("vendor/NOTICE.txt", notice_bytes),
            ]
        )
        result = inventory.inspect_archive(data, NAME, VERSION)
        self.assertEqual(result["uncompressed_bytes"], len(gzip.decompress(data)))
        self.assertEqual(result["files"], 4)
        self.assertEqual(result["directories"], 2)
        self.assertEqual(
            result["file_bytes"],
            len(MANIFEST) + len(license_bytes) + len(notice_bytes) + 18,
        )
        self.assertEqual(
            result["manifest"],
            {
                "sha256": hashlib.sha256(MANIFEST).hexdigest(),
                "license": "MIT OR Apache-2.0",
                "license_file": "LICENSE-MIT",
                "license_file_sha256": hashlib.sha256(license_bytes).hexdigest(),
            },
        )
        self.assertEqual(
            result["notices"],
            [
                {
                    "path": "LICENSE-MIT",
                    "bytes": len(license_bytes),
                    "sha256": hashlib.sha256(license_bytes).hexdigest(),
                },
                {
                    "path": "vendor/NOTICE.txt",
                    "bytes": len(notice_bytes),
                    "sha256": hashlib.sha256(notice_bytes).hexdigest(),
                },
            ],
        )

    # treat old GNU headers separately from POSIX prefix fields
    def test_accepts_traditional_gnu_regular_members(self):
        data = archive(
            [("Cargo.toml", MANIFEST), ("LICENSE-MIT", b"license")],
            format=tarfile.GNU_FORMAT,
        )
        result = inventory.inspect_archive(data, NAME, VERSION)
        self.assertEqual(result["files"], 2)
        self.assertEqual(result["directories"], 0)

    # accept one canonical GNU long path bound to its immediate member
    def test_accepts_gnu_long_name_extension(self):
        long_name = f"{'x' * 101}/NOTICE"
        data = archive(
            [
                ("Cargo.toml", MANIFEST),
                ("LICENSE-MIT", b"license"),
                (long_name, b"notice"),
            ],
            format=tarfile.GNU_FORMAT,
        )
        result = inventory.inspect_archive(data, NAME, VERSION)
        self.assertEqual(result["files"], 3)
        self.assertEqual(result["notices"][-1]["path"], long_name)

    # reject a long record whose payload or following conventional header disagrees
    def test_rejects_noncanonical_gnu_long_name_extension(self):
        long_name = f"{'x' * 101}/NOTICE"
        data = archive(
            [
                ("Cargo.toml", MANIFEST),
                ("LICENSE-MIT", b"license"),
                (long_name, b"notice"),
            ],
            format=tarfile.GNU_FORMAT,
        )
        raw = bytearray(gzip.decompress(data))
        long_offset = raw.find(b"././@LongLink")
        self.assertEqual(long_offset % inventory.BLOCK, 0)
        long_size = inventory.octal(raw[long_offset + 124 : long_offset + 136], "size")
        member_offset = long_offset + inventory.BLOCK
        member_offset += (
            (long_size + inventory.BLOCK - 1) // inventory.BLOCK * inventory.BLOCK
        )
        wrong_header = mutate_header(data, offset=member_offset, name=f"{ROOT}/wrong")
        raw[long_offset + inventory.BLOCK + long_size - 1] = ord("x")
        wrong_payload = gzip.compress(raw, mtime=0)
        # both malformed spellings remain nonadmitting
        for value in (wrong_header, wrong_payload):
            with (
                self.subTest(digest=hashlib.sha256(value).hexdigest()),
                self.assertRaises(ValueError),
            ):
                inventory.inspect_archive(value, NAME, VERSION)

    # reject PAX path extensions as a separately unsupported archive shape
    def test_rejects_pax_long_name_extension(self):
        long_name = f"{'x' * 101}/NOTICE"
        data = archive(
            [
                ("Cargo.toml", MANIFEST),
                ("LICENSE-MIT", b"license"),
                (long_name, b"notice"),
            ],
            format=tarfile.PAX_FORMAT,
        )
        with self.assertRaises(ValueError):
            inventory.inspect_archive(data, NAME, VERSION)

    # retain null metadata when a package declares no license fields
    def test_accepts_absent_license_fields(self):
        manifest = b'[package]\nname = "ferry-fixture"\nversion = "1.2.3"\n'
        result = inventory.inspect_archive(
            archive([("Cargo.toml", manifest)]), NAME, VERSION
        )
        self.assertEqual(
            result["manifest"],
            {
                "sha256": hashlib.sha256(manifest).hexdigest(),
                "license": None,
                "license_file": None,
                "license_file_sha256": None,
            },
        )

    # reject malformed callers and compressed-envelope violations uniformly
    def test_rejects_invalid_public_inputs_and_gzip_boundaries(self):
        valid = archive([("Cargo.toml", MANIFEST), ("LICENSE-MIT", b"license")])
        cases = [
            (None, NAME, VERSION),
            (b"", NAME, VERSION),
            (b"not gzip", NAME, VERSION),
            (valid[:-1], NAME, VERSION),
            (valid + valid, NAME, VERSION),
            (valid, "bad/name", VERSION),
            (valid, NAME, "bad/version"),
        ]
        # every malformed public shape stops at ValueError
        for data, name, version in cases:
            with (
                self.subTest(data_type=type(data).__name__, name=name, version=version),
                self.assertRaises(ValueError),
            ):
                inventory.inspect_archive(data, name, version)
        with (
            mock.patch.object(inventory, "MAX_ARCHIVE", len(valid) - 1),
            self.assertRaisesRegex(ValueError, "archive bytes outside bounds"),
        ):
            inventory.inspect_archive(valid, NAME, VERSION)
        with (
            mock.patch.object(inventory, "MAX_TAR", 1024),
            self.assertRaisesRegex(ValueError, "tar bytes outside bounds"),
        ):
            inventory.inspect_archive(valid, NAME, VERSION)

    # reject unsupported member types, unsafe names, duplicates and type collisions
    def test_rejects_unsafe_or_ambiguous_member_graphs(self):
        base = archive([("Cargo.toml", MANIFEST), ("LICENSE-MIT", b"license")])
        unsafe = mutate_header(base, name=f"{ROOT}/../Cargo.toml")
        ambiguous = mutate_header(base, name=f"{ROOT}/bad\\name")
        root_file = mutate_header(base, name=ROOT)
        special = mutate_header(base, typeflag=b"2")
        duplicate = archive(
            [
                ("Cargo.toml", MANIFEST),
                ("Cargo.toml", MANIFEST),
                ("LICENSE-MIT", b"license"),
            ]
        )
        collision = archive(
            [
                ("src", b"file"),
                ("src/lib.rs", b"nested"),
                ("Cargo.toml", MANIFEST),
                ("LICENSE-MIT", b"license"),
            ]
        )
        # reject each ambiguity before parsing package metadata
        for data in (unsafe, ambiguous, root_file, special, duplicate, collision):
            with (
                self.subTest(digest=hashlib.sha256(data).hexdigest()),
                self.assertRaises(ValueError),
            ):
                inventory.inspect_archive(data, NAME, VERSION)

    # reject header corruption, missing end records and nonzero padding
    def test_rejects_corrupt_tar_framing(self):
        valid = archive([("Cargo.toml", MANIFEST), ("LICENSE-MIT", b"license")])
        raw = bytearray(gzip.decompress(valid))
        corrupt = raw.copy()
        corrupt[0] ^= 1
        content_end = len(raw.rstrip(b"\0"))
        padded_end = (
            (content_end + inventory.BLOCK - 1) // inventory.BLOCK * inventory.BLOCK
        )
        missing_end = raw[: padded_end + inventory.BLOCK]
        trailing = raw.copy()
        trailing[-1] = 1
        # preserve gzip framing while varying only tar framing
        for value in (corrupt, missing_end, trailing):
            data = gzip.compress(value, mtime=0)
            with self.subTest(size=len(value)), self.assertRaises(ValueError):
                inventory.inspect_archive(data, NAME, VERSION)

    # require one exact top-level Cargo identity and declared license file
    def test_rejects_invalid_manifest_identity_and_license_file(self):
        cases = [
            [("src/lib.rs", b"")],
            [("Cargo.toml", b"not toml")],
            [
                ("Cargo.toml", MANIFEST.replace(b"1.2.3", b"1.2.4")),
                ("LICENSE-MIT", b"license"),
            ],
            [("Cargo.toml", MANIFEST)],
            [
                ("Cargo.toml", MANIFEST.replace(b'"LICENSE-MIT"', b'"../LICENSE"')),
                ("LICENSE-MIT", b"license"),
            ],
        ]
        # keep all identity and license failures nonadmitting
        for entries in cases:
            with self.subTest(entries=len(entries)), self.assertRaises(ValueError):
                inventory.inspect_archive(archive(entries), NAME, VERSION)

    # enforce member-count, path and manifest bounds before publication
    def test_enforces_entry_path_and_manifest_limits(self):
        valid = archive([("Cargo.toml", MANIFEST), ("LICENSE-MIT", b"license")])
        with (
            mock.patch.object(inventory, "MAX_ENTRIES", 1),
            self.assertRaisesRegex(ValueError, "too many tar entries"),
        ):
            inventory.inspect_archive(valid, NAME, VERSION)
        with (
            mock.patch.object(inventory, "MAX_PATH", 10),
            self.assertRaisesRegex(ValueError, "tar path outside bounds"),
        ):
            inventory.inspect_archive(valid, NAME, VERSION)
        with (
            mock.patch.object(inventory, "MAX_MANIFEST", len(MANIFEST) - 1),
            self.assertRaisesRegex(ValueError, "missing or oversized Cargo manifest"),
        ):
            inventory.inspect_archive(valid, NAME, VERSION)


# run the focused suite when invoked as a standalone verifier
if __name__ == "__main__":
    unittest.main()
