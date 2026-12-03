#!/usr/bin/env python3
"""Verify an exact, already staged crates.io candidate without extracting it."""

import argparse
import hashlib
import json
import os
import re
import stat
import sys
from pathlib import Path

import audit_cargo_targets as audit
from cargo_capture_custody import canonical, fingerprint, identity
from crate_archive_inventory import compiler_floor, inspect_archive

SCHEMA = "ferry-p3-cargo-prepared-staging-plan-v1"
MAX_ARCHIVES = 1024
MAX_ARCHIVE_BYTES = 16 * 1024**2
MAX_COMPRESSED_BYTES = 128 * 1024**2
MAX_UNCOMPRESSED_BYTES = 512 * 1024**2
MAX_ARCHIVE_ROWS_BYTES = 4 * 1024**2
DECLARATION_SCHEMA = "ferry-p3-cargo-prepared-license-declarations-v1"
DECLARATION_PLAN = "cargo-prepared-staging-plan-v1.json"
LICENSE_CLASSES = (
    "listed_license_option",
    "manual_expression",
    "missing_declaration",
    "outside_listed_licenses",
)

require = audit.require


# normalize one reviewed package identity before it can become a filename
def package_key(name, version):
    require(
        isinstance(name, str)
        and re.fullmatch(audit.NAME, name)
        and isinstance(version, str)
        and len(version) <= 128
        and re.fullmatch(audit.VERSION, version),
        "invalid stage package identity",
    )
    return name, version


# decode one sorted group without silently discarding duplicate objects
def package_group(plan, field):
    rows = plan.get(field)
    require(type(rows) is list and len(rows) <= MAX_ARCHIVES, "invalid stage group")
    keys = []
    # validate the pair shape before accepting the identity
    for row in rows:
        require(type(row) is list and len(row) == 2, "invalid stage group row")
        keys.append(package_key(*row))
    require(keys == sorted(set(keys)), "unsorted or duplicate stage group")
    return tuple(keys)


# bind the exact partition, object sizes and registry checksums to the pinned plan
def plan_inputs(raw: bytes):
    require(
        isinstance(raw, bytes) and 0 < len(raw) <= audit.MAX_METADATA_INPUT,
        "invalid stage plan bytes",
    )
    try:
        plan = json.loads(raw.decode("utf-8"), object_pairs_hook=audit.unique_object)
    except RecursionError as error:
        raise ValueError("stage plan nesting limit exceeded") from error
    require(type(plan) is dict and plan.get("schema") == SCHEMA, "unknown stage plan")
    require(
        all(
            plan.get(key) is False
            for key in ("admission_authorized", "build_performed", "source_verified")
        ),
        "unexpected stage plan authority claims",
    )
    rows = plan.get("objects")
    require(
        type(rows) is list and 0 < len(rows) <= MAX_ARCHIVES, "invalid object count"
    )
    objects = {}
    # retain one size and checksum for every reviewed lock identity
    for row in rows:
        require(type(row) is list and len(row) == 4, "invalid stage object row")
        name, version, checksum, size = row
        key = package_key(name, version)
        require(key not in objects, "duplicate stage object")
        require(
            isinstance(checksum, str) and audit.SHA256.fullmatch(checksum),
            "invalid stage object checksum",
        )
        require(
            type(size) is int and 0 < size <= MAX_ARCHIVE_BYTES,
            "invalid stage object size",
        )
        objects[key] = checksum, size
    require(list(objects) == sorted(objects), "unsorted stage objects")
    prepared, only, outside = (
        package_group(plan, name)
        for name in ("prepared", "prepared_only", "not_prepared")
    )
    require(
        prepared
        and set(only) <= set(prepared)
        and set(outside).isdisjoint(prepared)
        and set(prepared) | set(outside) == set(objects),
        "stage groups do not partition lock objects",
    )
    require(
        hashlib.sha256(json.dumps(prepared).encode("ascii")).hexdigest()
        == plan.get("prepared_sha256"),
        "prepared identity digest mismatch",
    )
    expected_sizes = {
        f"{label}_{len(keys)}": sum(objects[key][1] for key in keys)
        for label, keys in (
            ("prepared", prepared),
            ("prepared_only", only),
            ("not_prepared", outside),
        )
    }
    sizes = plan.get("group_compressed_bytes")
    require(
        type(sizes) is dict
        and all(type(size) is int for size in sizes.values())
        and sizes == expected_sizes,
        "stage group byte totals mismatch",
    )
    require(
        expected_sizes[f"prepared_{len(prepared)}"] <= MAX_COMPRESSED_BYTES,
        "prepared compressed byte budget exceeded",
    )
    return objects, prepared


# enumerate without allocating on an unexpected number of directory entries
def exact_members(directory, expected):
    remaining = set(expected)
    with os.scandir(directory) as entries:
        # reject unexpected objects without opening them
        for entry in entries:
            require(entry.name in remaining, "unexpected item in archive stage")
            remaining.remove(entry.name)
    require(not remaining, "prepared archive missing from stage")


# read bytes from one admitted regular file below the held stage directory
def read_archive(directory, filename, expected_size, expected_sha):
    prior = os.stat(filename, dir_fd=directory, follow_symlinks=False)
    require(
        stat.S_ISREG(prior.st_mode)
        and prior.st_nlink == 1
        and prior.st_size == expected_size,
        f"{filename}: archive type, link count or size mismatch",
    )
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC
    with os.fdopen(os.open(filename, flags, dir_fd=directory), "rb") as stream:
        start = os.fstat(stream.fileno())
        require(identity(start) == identity(prior), f"{filename}: changed on open")
        data = stream.read(expected_size + 1)
        require(
            len(data) == expected_size
            and identity(start) == identity(os.fstat(stream.fileno()))
            and hashlib.sha256(data).hexdigest() == expected_sha,
            f"{filename}: archive checksum or readback mismatch",
        )
    return data, identity(start)


# verify the archive set through one directory descriptor
def verify_archives(stage, objects, prepared):
    canonical(stage)
    expected = {
        f"{name}-{version}.crate": (name, version) for name, version in prepared
    }
    require(len(expected) == len(prepared), "ambiguous stage filenames")
    before = stage.lstat()
    require(stat.S_ISDIR(before.st_mode), "expected a plain archive directory")
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
    directory = os.open(stage, flags)
    try:
        require(
            identity(before) == identity(os.fstat(directory)),
            "archive directory changed on open",
        )
        exact_members(directory, expected)
        rows = []
        snapshots = {}
        totals = {"compressed_bytes": 0, "uncompressed_bytes": 0, "file_bytes": 0}
        rows_bytes = 0
        # inspect each exact compressed object in stable package order
        for filename, key in expected.items():
            checksum, size = objects[key]
            data, snapshots[filename] = read_archive(
                directory, filename, size, checksum
            )
            try:
                details = inspect_archive(data, *key)
            except ValueError as error:
                raise ValueError(f"{filename}: {error}") from error
            totals["compressed_bytes"] += size
            totals["uncompressed_bytes"] += details["uncompressed_bytes"]
            totals["file_bytes"] += details["file_bytes"]
            require(
                totals["uncompressed_bytes"] <= MAX_UNCOMPRESSED_BYTES,
                "stage decoded byte budget exceeded",
            )
            row = {
                **details,
                "name": key[0],
                "version": key[1],
                "archive_sha256": checksum,
                "compressed_bytes": size,
            }
            rows_bytes += len(json.dumps(row, separators=(",", ":"))) + 1
            require(
                rows_bytes <= MAX_ARCHIVE_ROWS_BYTES,
                "stage archive receipt byte budget exceeded",
            )
            rows.append(row)
        exact_members(directory, expected)
        # reject replacement or observed in-place mutation of an already checked archive
        for filename, initial in snapshots.items():
            current = os.stat(filename, dir_fd=directory, follow_symlinks=False)
            require(identity(current) == initial, f"{filename}: archive changed")
        canonical(stage)
        require(
            identity(before)
            == identity(os.fstat(directory))
            == identity(stage.lstat()),
            "archive directory changed during verification",
        )
    finally:
        os.close(directory)
    return rows, totals


# bind the independent declaration receipt to the exact prepared cohort before reading archives
def declaration_inputs(raw, plan_bytes, plan_sha256, objects, prepared):
    try:
        receipt = json.loads(raw.decode("utf-8"), object_pairs_hook=audit.unique_object)
        plan = json.loads(plan_bytes.decode("utf-8"))
    except (RecursionError, ValueError) as error:
        raise ValueError("invalid prepared declaration receipt") from error
    require(
        type(receipt) is dict and receipt.get("schema") == DECLARATION_SCHEMA,
        "unknown prepared declaration receipt",
    )
    require(
        all(
            receipt.get(key) is False
            for key in (
                "source_license_verified",
                "admission_authorized",
                "archive_payload_acquired",
                "build_performed",
            )
        ),
        "prepared declaration authority claims are out of scope",
    )
    observation = receipt.get("observation")
    require(type(observation) is dict, "missing prepared declaration observation")
    pins = observation.get("inputs_sha256")
    require(
        type(pins) is dict and pins.get(DECLARATION_PLAN) == plan_sha256,
        "prepared declaration plan pin drift",
    )
    only = set(package_group(plan, "prepared_only"))
    expected = set(prepared)
    rows = receipt.get("records")
    require(
        type(rows) is list and len(rows) == len(expected),
        "prepared declaration cohort count mismatch",
    )
    declarations = {}
    # require every prepared version exactly once and preserve its own policy status
    for record in rows:
        require(
            type(record) is list and len(record) == 4,
            "malformed prepared declaration row",
        )
        name, version, checksum, row = record
        key = package_key(name, version)
        require(
            key in expected and key not in declarations and type(row) is dict,
            "prepared declaration cohort identity mismatch",
        )
        require(
            type(row.get("archive_bytes")) is int
            and (checksum, row["archive_bytes"]) == objects[key]
            and row.get("cohort")
            == ("prepared_only" if key in only else "fixture_displayed"),
            "prepared declaration checksum, size or role mismatch",
        )
        require(
            "license" in row
            and (
                row["license"] is None
                or type(row["license"]) is str
                and len(row["license"]) <= 384
                and all(32 <= ord(char) <= 126 for char in row["license"])
            )
            and row.get("license_class") in LICENSE_CLASSES
            and (row["license"] in (None, ""))
            == (row["license_class"] == "missing_declaration"),
            "invalid prepared license declaration",
        )
        require(
            "rust_version" in row
            and "sparse_rust_version" in row
            and row.get("yanked") is False
            and compiler_floor(row["rust_version"])
            == compiler_floor(row["sparse_rust_version"]),
            "prepared compiler declarations disagree or the version is yanked",
        )
        declarations[key] = row
    return declarations


# reject discrepancies without exposing whole manifest contents or losing declaration holds
def compare_declarations(archives, expected, declaration_sha256):
    holds = []
    seen = set()
    # compare canonical packaged metadata, not the unnormalized Cargo.toml.orig
    for archive in archives:
        key = archive["name"], archive["version"]
        require(
            key in expected and key not in seen,
            "verified archive declaration identity mismatch",
        )
        seen.add(key)
        row = expected[key]
        manifest = archive["manifest"]
        require(
            manifest["license"] == row["license"],
            f"{key[0]} {key[1]}: packaged license declaration mismatch",
        )
        require(
            compiler_floor(manifest.get("rust_version"))
            == compiler_floor(row["rust_version"]),
            f"{key[0]} {key[1]}: packaged rust-version declaration mismatch",
        )
        # preserve every known unresolved status rather than turning agreement into clearance
        if row["license_class"] != "listed_license_option":
            holds.append([*key, row["license_class"]])
    require(seen == expected.keys(), "incomplete archive declaration comparison")
    return {
        "receipt_sha256": declaration_sha256,
        "matching_archives": len(archives),
        "license_declaration_holds": holds,
    }


# tie staged bytes to all identities in a separately pinned candidate lock
def verify_stage(
    plan: Path,
    manifest: Path,
    lock: Path,
    stage: Path,
    *,
    plan_sha256: str,
    manifest_sha256: str,
    lock_sha256: str,
    declarations: Path | None = None,
    declarations_sha256: str | None = None,
) -> dict:
    require(
        (declarations is None) == (declarations_sha256 is None),
        "prepared declarations require a path and independent hash",
    )
    plan_bytes = fingerprint(plan, audit.MAX_METADATA_INPUT, plan_sha256, keep=True)
    manifest_bytes = fingerprint(
        manifest, audit.MAX_METADATA_INPUT, manifest_sha256, keep=True
    )
    lock_bytes = fingerprint(lock, audit.MAX_METADATA_INPUT, lock_sha256, keep=True)
    objects, prepared = plan_inputs(plan_bytes)
    root, locked = audit.locked_packages(manifest_bytes, lock_bytes)
    del locked[root]
    require(
        locked == {key: value[0] for key, value in objects.items()},
        "stage plan does not match the exact locked cohort and registry checksums",
    )
    inputs = [(plan, plan_sha256), (manifest, manifest_sha256), (lock, lock_sha256)]
    expected = None
    # validate the complete declaration input before opening any candidate archive
    if declarations is not None:
        raw = fingerprint(
            declarations, audit.MAX_METADATA_INPUT, declarations_sha256, keep=True
        )
        expected = declaration_inputs(raw, plan_bytes, plan_sha256, objects, prepared)
        inputs.append((declarations, declarations_sha256))
    rows, totals = verify_archives(stage, objects, prepared)
    matched = {}
    # an explicitly requested join either matches the whole verified stage or returns no receipt
    if expected is not None:
        matched["declared_metadata"] = compare_declarations(
            rows, expected, declarations_sha256
        )
    else:
        # preserve exact v1 inventory receipts when no declaration join was requested
        for archive in rows:
            archive["manifest"].pop("rust_version", None)
    # ensure the published input pins still match at the end of the observation
    for path, digest in inputs:
        fingerprint(path, audit.MAX_METADATA_INPUT, digest)
    return {
        "schema": "ferry-p3-cargo-stage-verification-v1",
        "archive_checksums_verified": True,
        "production_admission_authorized": False,
        "license_review_complete": False,
        "build_performed": False,
        "plan_sha256": plan_sha256,
        "manifest_sha256": manifest_sha256,
        "lock_sha256": lock_sha256,
        "locked_objects": len(objects),
        "archives": rows,
        **totals,
        **matched,
    }


# emit only a complete byte inventory or a nonzero rejection
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", type=Path, required=True)
    # accept paths only with separately expected digests
    for key in ("plan", "manifest", "lock"):
        parser.add_argument(f"--{key}", type=Path, required=True)
        parser.add_argument(f"--{key}-sha256", required=True)
    parser.add_argument("--declarations", type=Path)
    parser.add_argument("--declarations-sha256")
    args = parser.parse_args()
    try:
        receipt = verify_stage(**vars(args))
    except (OSError, ValueError) as error:
        print(f"stage verification rejected: {error}", file=sys.stderr)
        return 2
    print(json.dumps(receipt, sort_keys=True, separators=(",", ":")))
    return 0


# support direct read-only inspection by the operator
if __name__ == "__main__":
    raise SystemExit(main())
