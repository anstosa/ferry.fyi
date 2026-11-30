"""Reconcile verified Cargo stage and cache receipts before capture."""

import hashlib

import audit_cargo_targets as audit
from crate_archive_inventory import compiler_floor

MAX_OBJECTS = 1024
require = audit.require


# retain one complete native sparse selection against the independent lock cohort
def sparse_selection(receipt, locked):
    require(
        type(receipt) is dict
        and receipt.get("schema") == "ferry-p3-cargo-sparse-cache-verification-v1"
        and receipt.get("index_checksums_verified") is True
        and receipt.get("production_admission_authorized") is False
        and type(receipt.get("locked_objects")) is int
        and receipt["locked_objects"] == len(locked),
        "unverified or out-of-scope native sparse receipt",
    )
    files = receipt.get("files")
    require(
        type(files) is list and 0 < len(files) <= len(locked),
        "invalid native sparse receipt files",
    )
    selected = {}
    names = set()
    # each package owns one history and can select distinct locked versions from it
    for file in files:
        require(
            type(file) is dict and type(file.get("name")) is str,
            "invalid native sparse package file",
        )
        name = file["name"]
        versions = file.get("locked_versions")
        require(
            name not in names
            and type(versions) is list
            and 0 < len(versions) <= len(locked) - len(selected),
            "invalid native sparse package selection",
        )
        names.add(name)
        # no alternate version or digest may stand in for a locked publication
        for row in versions:
            require(
                type(row) is dict and type(row.get("version")) is str,
                "invalid native sparse version row",
            )
            key = name, row["version"]
            require(
                key in locked
                and key not in selected
                and row.get("archive_sha256") == locked[key],
                "native sparse selection differs from the exact lock",
            )
            require(
                "rust_version" in row
                and type(row.get("yanked")) is bool
                and type(row.get("index_row_sha256")) is str
                and audit.SHA256.fullmatch(row["index_row_sha256"]),
                "invalid native sparse selected-row evidence",
            )
            selected[key] = compiler_floor(row["rust_version"]), row["yanked"]
    require(selected.keys() == locked.keys(), "incomplete native sparse selection")
    return selected


# require an opt-in declaration-checked stage, not the legacy byte inventory alone
def declared_archives(receipt, locked):
    require(
        type(receipt) is dict
        and receipt.get("schema") == "ferry-p3-cargo-stage-verification-v1"
        and receipt.get("archive_checksums_verified") is True
        and receipt.get("production_admission_authorized") is False
        and receipt.get("license_review_complete") is False
        and receipt.get("build_performed") is False
        and type(receipt.get("locked_objects")) is int
        and receipt["locked_objects"] == len(locked),
        "unverified or out-of-scope prepared stage receipt",
    )
    archives = receipt.get("archives")
    joined = receipt.get("declared_metadata")
    require(
        type(archives) is list
        and 0 < len(archives) <= len(locked)
        and type(joined) is dict
        and type(joined.get("matching_archives")) is int
        and joined["matching_archives"] == len(archives)
        and type(joined.get("receipt_sha256")) is str
        and audit.SHA256.fullmatch(joined["receipt_sha256"]),
        "prepared stage lacks a complete declaration join",
    )
    prepared = {}
    # verify exact archive identity and retain optional packaged compiler floors
    for row in archives:
        require(
            type(row) is dict
            and type(row.get("name")) is str
            and type(row.get("version")) is str
            and type(row.get("manifest")) is dict,
            "invalid prepared stage archive row",
        )
        key = row["name"], row["version"]
        require(
            key in locked
            and key not in prepared
            and row.get("archive_sha256") == locked[key],
            "prepared archive selection differs from the exact lock",
        )
        prepared[key] = compiler_floor(row["manifest"].get("rust_version"))
    return prepared


# join only in-memory results of the verified readers before any Cargo invocation
def reconcile(stage_receipt, sparse_receipt, *, manifest: bytes, lock: bytes):
    require(
        type(manifest) is bytes
        and 0 < len(manifest) <= audit.MAX_METADATA_INPUT
        and type(lock) is bytes
        and 0 < len(lock) <= audit.MAX_METADATA_INPUT,
        "invalid source join manifest or lock bytes",
    )
    # bind the entire exact lock to the verified stage even if only unused rows differ
    require(
        type(stage_receipt) is dict
        and stage_receipt.get("manifest_sha256") == hashlib.sha256(manifest).hexdigest()
        and stage_receipt.get("lock_sha256") == hashlib.sha256(lock).hexdigest(),
        "prepared stage manifest or lock digest mismatch",
    )
    root, lock_objects = audit.locked_packages(manifest, lock)
    del lock_objects[root]
    require(
        0 < len(lock_objects) <= MAX_OBJECTS
        and all(len(version) <= 128 for _, version in lock_objects),
        "invalid source join lock cohort",
    )
    prepared = declared_archives(stage_receipt, lock_objects)
    selected = sparse_selection(sparse_receipt, lock_objects)
    # keep compatibility claims scoped to prepared archives, not unused lock entries
    for (name, version), expected in prepared.items():
        actual, yanked = selected[name, version]
        require(not yanked, f"{name} {version}: native sparse selection is yanked")
        require(
            actual == expected,
            f"{name} {version}: native sparse rust-version disagrees with packaged declaration",
        )
    return {
        "matching_prepared": len(prepared),
        "production_admission_authorized": False,
    }
