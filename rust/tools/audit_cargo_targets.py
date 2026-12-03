#!/usr/bin/env python3
"""Screen an independently captured Cargo production tree against its exact lock."""

import argparse
import hashlib
import json
import re
import sys
import tomllib
from io import BytesIO
from pathlib import Path, PurePosixPath

CARGO_RELEASE = "1.97.1"
PROFILE = "production"
TARGETS = ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
EDGE_SETS = ("normal", "normal,build")
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MAX_METADATA_INPUT = 1024 * 1024
MAX_TREE_INPUT = 4 * 1024 * 1024
SHA256 = re.compile(r"[0-9a-f]{64}")
NAME = r"[A-Za-z0-9_-]{1,64}"
VERSION = r"[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?(?:\+[A-Za-z0-9.-]+)?"
ROW = re.compile(rf"({NAME}) v({VERSION})( \(/[^\r\n|]*\))?\|([^\r\n|]*)")
FEATURE = re.compile(r"[A-Za-z0-9_+.-]+")
VERSION_PINS = {"jiff": "0.2.46"}
FLOORS = {
    "jiff-core": "0.1.8",
    "postgres-protocol": "0.6.12",
    "rustls": "0.23.46",
    "rustls-webpki": "0.103.16",
    "tokio-postgres": "0.7.18",
}
REQUIRED = {*VERSION_PINS, *FLOORS, "aws-lc-rs", "aws-lc-sys"}
NORMAL_FEATURES = {
    "jiff": {"alloc", "std", "tz-system", "tzdb-zoneinfo"},
    "jiff-core": {"alloc", "std"},
}
FORBIDDEN = {
    "actix-web",
    "aws-lc-fips-sys",
    "axum",
    "diesel",
    "jiff-static",
    "jiff-tzdb",
    "jiff-tzdb-platform",
    "native-tls",
    "openssl",
    "openssl-src",
    "openssl-sys",
    "postgres-native-tls",
    "postgres-openssl",
    "ring",
    "rocket",
    "sea-orm",
    "warp",
}
FORBIDDEN_FEATURES = {
    "aws-lc-rs": {"fips"},
    "aws-lc-sys": {"fips"},
    "aws-smithy-http-client": {"legacy-rustls-ring"},
    "aws-smithy-runtime": {"tls-rustls"},
    "jiff": {
        "default",
        "static",
        "static-tz",
        "tzdb-bundle-always",
        "tzdb-bundle-platform",
        "tzdb-concatenated",
    },
    "jiff-core": {"default"},
    "rustls": {"fips", "ring"},
    "rustls-webpki": {"ring"},
}


# keep diagnostics limited to known fields
def require(condition, message):
    # reject malformed or mismatched input
    if not condition:
        raise ValueError(message)


# reject shadowed receipt fields
def unique_object(pairs):
    obj = {}
    # keep exactly one value for each key
    for key, value in pairs:
        require(key not in obj, "duplicate receipt key")
        obj[key] = value
    return obj


# bind explicit root selection and retain normal and build scope separately
def tree_args(target, package, edges):
    return [
        "tree",
        "--manifest-path",
        "Cargo.toml",
        "--package",
        package,
        "--frozen",
        "--target",
        target,
        "--no-default-features",
        "--features",
        PROFILE,
        "--edges",
        edges,
        "--no-dedupe",
        "--prefix",
        "none",
        "--format",
        "{p}|{f}",
        "--charset",
        "ascii",
        "--color",
        "never",
    ]


# load canonical package identities independently of target activation
def locked_packages(manifest, lock):
    project = tomllib.loads(manifest.decode("utf-8"))
    packages = tomllib.loads(lock.decode("utf-8"))
    feature_table = project.get("features")
    require(
        isinstance(feature_table, dict)
        and isinstance(feature_table.get(PROFILE), list),
        "missing named production feature",
    )
    package = project.get("package")
    require(isinstance(package, dict), "missing root package")
    require(not ({"patch", "replace"} & project.keys()), "manifest source override")
    root = (package.get("name"), package.get("version"))
    require(all(isinstance(part, str) for part in root), "invalid root identity")
    require(
        set(packages) == {"version", "package"}
        and type(packages["version"]) is int
        and packages["version"] == 4,
        "expected Cargo.lock v4 without overrides",
    )
    records = packages.get("package")
    require(isinstance(records, list) and records, "missing locked packages")
    indexed = {}
    # keep the registry identity and checksum for each unique version
    for record in records:
        require(isinstance(record, dict), "invalid lock record")
        name, version = record.get("name"), record.get("version")
        require(
            isinstance(name, str)
            and re.fullmatch(NAME, name)
            and isinstance(version, str)
            and re.fullmatch(VERSION, version),
            "invalid locked package identity",
        )
        key = (name, version)
        require(key not in indexed, "ambiguous locked package identity")
        checksum = record.get("checksum")
        # permit a single local package and no other source overrides
        if key == root:
            require(
                "source" not in record and "checksum" not in record,
                "root package must be local",
            )
        else:
            require(
                record.get("source") == REGISTRY
                and isinstance(checksum, str)
                and SHA256.fullmatch(checksum),
                "unreviewed source or missing checksum",
            )
        indexed[key] = checksum
    require(root in indexed, "root package not in lock")
    return root, indexed


# screen known release floors without approving a version
def allowed_version(version, floor):
    # do not treat prerelease or alternate release series as reviewed
    if re.fullmatch(r"[0-9]{1,10}\.[0-9]{1,10}\.[0-9]{1,10}", version) is None:
        return False
    resolved, allowed = (
        tuple(map(int, value.split("."))) for value in (version, floor)
    )
    return resolved[:2] == allowed[:2] and resolved[2] >= allowed[2]


# use tree rows for active packages and their enabled features
def screen_tree(raw, root, indexed, edges, cwd):
    require(raw.endswith(b"\n"), "missing or incomplete Cargo tree")
    active = {}
    feature_rows = set()
    findings = set()
    # decode one complete line at a time rather than retaining all repeated rows
    for position, wire in enumerate(BytesIO(raw)):
        line = wire[:-1].decode("utf-8")
        # Cargo may label the build edge section separately
        if edges == "normal,build" and position and line == "[build-dependencies]":
            continue
        match = ROW.fullmatch(line)
        require(match is not None, "invalid Cargo tree row")
        name, version, local_path, enabled = match.groups()
        key = (name, version)
        require(key in indexed, "active package not in lock")
        is_root = key == root
        require(
            (position == 0) == is_root
            and local_path == (f" ({cwd})" if is_root else None),
            "unexpected Cargo tree root or local package",
        )
        features = enabled.split(",") if enabled else []
        require(
            all(FEATURE.fullmatch(feature) for feature in features)
            and len(features) == len(set(features)),
            "invalid Cargo tree feature list",
        )
        # verify the exact production selection was active on the local root
        if is_root:
            require(
                PROFILE in features and "default" not in features,
                "wrong production feature selection",
            )
        active.setdefault(name, set()).add(version)
        # keep each feature context rather than merging a package's occurrences
        feature_set = frozenset(features)
        feature_rows.add((name, version, feature_set))
        # inspect only active packages, not optional entries elsewhere in the lock
        if name in FORBIDDEN:
            findings.add(f"forbidden-package:{name}")
        pin = VERSION_PINS.get(name)
        floor = FLOORS.get(name)
        # keep the exact direct candidate and enforce known compatible floors
        if (pin is not None and version != pin) or (
            floor is not None and not allowed_version(version, floor)
        ):
            findings.add(f"version:{name}")
        if name == "rustls" and "aws_lc_rs" not in features:
            findings.add("required-feature:rustls/aws_lc_rs")
        # build-only contexts may be narrower but cannot satisfy runtime needs
        if edges == "normal":
            for feature in NORMAL_FEATURES.get(name, set()) - feature_set:
                findings.add(f"required-feature:{name}/{feature}")
        # reject only exact feature names
        for feature in feature_set & FORBIDDEN_FEATURES.get(name, set()):
            findings.add(f"forbidden-feature:{name}/{feature}")
    # require one version of each guarded crate on this target
    for name in REQUIRED:
        versions = active.get(name, set())
        if not versions:
            findings.add(f"missing:{name}")
        elif len(versions) > 1:
            findings.add(f"duplicate:{name}")
    return findings, feature_rows


# bind both edge views on both targets to the same named selection and lock
def screen(manifest, lock, receipt, trees, *, cargo_sha256):
    require(
        set(trees) == {(target, edges) for target in TARGETS for edges in EDGE_SETS},
        "expected both edge views for both Linux targets",
    )
    require(
        all(len(raw) <= MAX_METADATA_INPUT for raw in (manifest, lock, receipt)),
        "metadata input exceeds limit",
    )
    require(
        all(len(raw) <= MAX_TREE_INPUT for raw in trees.values()),
        "tree input exceeds limit",
    )
    evidence = json.loads(receipt, object_pairs_hook=unique_object)
    require(isinstance(evidence, dict), "invalid Cargo receipt")
    cargo_version = evidence.get("cargo_version")
    require(
        type(evidence.get("schema")) is int
        and evidence["schema"] == 1
        and isinstance(cargo_version, str)
        and cargo_version.split()[:2] == ["cargo", CARGO_RELEASE],
        "wrong Cargo receipt schema or release",
    )
    require(
        isinstance(cargo_sha256, str)
        and SHA256.fullmatch(cargo_sha256)
        and evidence.get("cargo_sha256") == cargo_sha256,
        "unexpected Cargo executable identity",
    )
    cwd = evidence.get("cwd")
    require(
        isinstance(cwd, str)
        and cwd.startswith("/")
        and ".." not in PurePosixPath(cwd).parts
        and str(PurePosixPath(cwd)) == cwd
        and all(char.isprintable() for char in cwd),
        "invalid capture directory",
    )
    require(
        evidence.get("manifest_sha256") == hashlib.sha256(manifest).hexdigest()
        and evidence.get("lock_sha256") == hashlib.sha256(lock).hexdigest(),
        "Cargo receipt does not match manifest and lock",
    )
    records = evidence.get("targets")
    require(
        isinstance(records, dict) and set(records) == set(TARGETS),
        "wrong target receipt set",
    )
    root, indexed = locked_packages(manifest, lock)
    results = {}
    # independently check each target's output and collection configuration
    for target in TARGETS:
        views = records[target]
        require(
            isinstance(views, dict) and set(views) == set(EDGE_SETS),
            "wrong target receipt edge views",
        )
        # require a complete normal closure and inspect all build edges too
        checked = []
        for edges in EDGE_SETS:
            record = views[edges]
            raw = trees[target, edges]
            require(
                isinstance(record, dict)
                and record.get("argv") == tree_args(target, root[0], edges)
                and type(record.get("status")) is int
                and record["status"] == 0
                and record.get("stdout_sha256") == hashlib.sha256(raw).hexdigest(),
                "target receipt does not match expected command and output",
            )
            checked.append(screen_tree(raw, root, indexed, edges, cwd))
        (normal_findings, normal), (all_findings, combined) = checked
        normal_packages = {(name, version) for name, version, _ in normal}
        combined_packages = {(name, version) for name, version, _ in combined}
        require(
            normal_packages <= combined_packages,
            "normal and full dependency identities disagree",
        )
        # a build-only row cannot substitute for an absent normal feature context
        require(normal <= combined, "normal and full dependency feature rows disagree")
        results[target] = {
            "findings": sorted(
                all_findings
                | {f"normal:{finding}" for finding in normal_findings - all_findings}
            ),
            "normal_packages": len(normal_packages),
            "active_packages": len(combined_packages),
        }
    return {"admission_authorized": False, "targets": results}


# read the overflow byte so a truncated prefix cannot pass as complete evidence
def load(path, limit):
    with path.open("rb") as stream:
        return stream.read(limit + 1)


# keep the CLI read-only and never invoke tools or access the registry
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--cargo-sha256", required=True, help="independently reviewed Cargo digest"
    )
    tree_fields = ("x86_64_normal", "x86_64_full", "arm64_normal", "arm64_full")
    # keep path inputs in the same order as the target matrix
    for field in ("manifest", "lock", "receipt", *tree_fields):
        parser.add_argument(field, type=Path)
    args = parser.parse_args()
    try:
        result = screen(
            load(args.manifest, MAX_METADATA_INPUT),
            load(args.lock, MAX_METADATA_INPUT),
            load(args.receipt, MAX_METADATA_INPUT),
            dict(
                zip(
                    ((target, edges) for target in TARGETS for edges in EDGE_SETS),
                    (
                        load(getattr(args, field), MAX_TREE_INPUT)
                        for field in tree_fields
                    ),
                    strict=True,
                )
            ),
            cargo_sha256=args.cargo_sha256,
        )
    except (OSError, TypeError, ValueError, RecursionError):
        print("Invalid or mismatched Cargo target evidence", file=sys.stderr)
        return 2
    print(json.dumps(result, sort_keys=True))
    return int(any(item["findings"] for item in result["targets"].values()))


# run only when called as the audit command
if __name__ == "__main__":
    sys.exit(main())
