#!/usr/bin/env python3
"""Bind a single-root Cargo manifest to an independently reviewed declaration inventory."""

import argparse
import hashlib
import json
import re
import sys
import tomllib
from pathlib import Path

MAX_INPUT = 1024 * 1024
NAME = re.compile(r"[A-Za-z0-9_-]{1,64}")
VERSION = re.compile(r"(?:0|[1-9][0-9]{0,9})(?:\.(?:0|[1-9][0-9]{0,9})){2}")
FEATURE = re.compile(r"[A-Za-z0-9_+.-]{1,128}")
SHA256 = re.compile(r"[a-f0-9]{64}")
KINDS = {
    "dependencies": "normal",
    "build-dependencies": "build",
    "dev-dependencies": "dev",
}
ROOT_KEYS = {
    "package",
    "workspace",
    "features",
    "target",
    "lib",
    "bin",
    "example",
    "test",
    "bench",
    "profile",
    "lints",
    *KINDS,
}
REGISTRY_KEYS = {"version", "package", "default-features", "features"}
INHERITED_KEYS = {"workspace", "optional", "features"}


# stop on any unsupported cargo shape instead of guessing its effect
def require(condition, message):
    # keep rejection details independent of untrusted input
    if not condition:
        raise ValueError(message)


# validate the exact name used by cargo and by the review inventory
def name(value):
    require(
        isinstance(value, str) and NAME.fullmatch(value), "invalid package or alias"
    )
    return value


# record only a stable exact version in this review lane
def version(value):
    require(
        isinstance(value, str) and VERSION.fullmatch(value), "invalid exact version"
    )
    return value


# retain a distinct deterministic feature set
def features(value):
    require(
        isinstance(value, list)
        and all(isinstance(item, str) and FEATURE.fullmatch(item) for item in value)
        and len(set(value)) == len(value),
        "invalid dependency features",
    )
    return sorted(value)


# keep declarations structured even when a table is empty
def table(value):
    require(isinstance(value, dict), "expected a Cargo table")
    return value


# classify a crates.io requirement without permitting any source selector
def registry_dependency(alias, value, kind, selector):
    allowed = REGISTRY_KEYS if kind == "workspace" else REGISTRY_KEYS | {"optional"}
    require(
        isinstance(value, dict) and value.keys() <= allowed,
        "unsupported registry declaration",
    )
    require(value.get("default-features") is False, "defaults must be disabled")
    requirement = value.get("version")
    require(
        isinstance(requirement, str) and requirement.startswith("="), "loose version"
    )
    optional = value.get("optional", False)
    require(type(optional) is bool, "invalid optional flag")
    return {
        "kind": kind,
        "selector": selector,
        "alias": name(alias),
        "package": name(value.get("package", alias)),
        "version": version(requirement[1:]),
        "features": features(value.get("features", [])),
        "optional": optional,
        "inherited": False,
    }


# apply only additive features over a reviewed default-off workspace entry
def declared_dependency(alias, value, kind, selector, catalog):
    # a normal registry requirement never acquires workspace privileges
    if not isinstance(value, dict) or "workspace" not in value:
        return registry_dependency(alias, value, kind, selector)
    require(
        value.get("workspace") is True
        and value.keys() <= INHERITED_KEYS
        and alias in catalog,
        "unsupported workspace inheritance",
    )
    optional = value.get("optional", False)
    require(type(optional) is bool, "invalid optional flag")
    base = catalog[alias]
    return {
        **base,
        "kind": kind,
        "selector": selector,
        "features": sorted(
            set(base["features"]) | set(features(value.get("features", [])))
        ),
        "optional": optional,
        "inherited": True,
    }


# inventory all declaration kinds regardless of target or feature activation
def collect_direct(section, selector, catalog):
    direct = []
    # visit normal, build and development requirements in fixed order
    for key, kind in KINDS.items():
        dependencies = table(section.get(key, {}))
        # retain aliases rather than merging separate declarations
        for alias, value in sorted(dependencies.items()):
            direct.append(declared_dependency(alias, value, kind, selector, catalog))
    return direct


# project the exact single-root manifest without launching cargo
def inspect(manifest):
    require(
        isinstance(manifest, bytes) and 0 < len(manifest) <= MAX_INPUT,
        "manifest bytes outside bounds",
    )
    document = tomllib.loads(manifest.decode("utf-8"))
    require(document.keys() <= ROOT_KEYS, "unsupported Cargo manifest section")
    package = table(document.get("package"))
    require("workspace" not in package, "external workspace is not supported")
    root = {
        "name": name(package.get("name")),
        "version": version(package.get("version")),
    }
    workspace = table(document.get("workspace"))
    require(
        workspace.keys() <= {"resolver", "dependencies", "metadata"}
        and workspace.get("resolver") == "3",
        "expected one explicit resolver-3 workspace without member declarations",
    )
    # the workspace catalog is not a set of direct dependencies
    catalog = {
        alias: registry_dependency(alias, value, "workspace", None)
        for alias, value in sorted(table(workspace.get("dependencies", {})).items())
    }
    direct = collect_direct(document, None, catalog)
    # preserve each literal target condition without interpreting its activation
    for selector, section in sorted(table(document.get("target", {})).items()):
        require(
            0 < len(selector) <= 256 and all(" " <= char <= "~" for char in selector),
            "invalid Cargo target selector",
        )
        require(
            table(section).keys() <= KINDS.keys(), "unexpected Cargo target section"
        )
        direct.extend(collect_direct(section, selector, catalog))
    return {
        "schema": 1,
        "manifest_sha256": hashlib.sha256(manifest).hexdigest(),
        "root": root,
        "catalog": list(catalog.values()),
        "direct": direct,
        "admission_authorized": False,
    }


# encode review bytes identically for creation and verification
def encode(inventory):
    raw = (json.dumps(inventory, sort_keys=True, separators=(",", ":")) + "\n").encode(
        "ascii"
    )
    require(len(raw) <= MAX_INPUT, "declaration inventory exceeds limit")
    return raw


# generate a proposed inventory that does not itself confer review
def render(manifest):
    return encode(inspect(manifest))


# require an externally supplied review digest before comparing exact bytes
def verify(manifest, reviewed, *, reviewed_sha256):
    require(
        isinstance(reviewed, bytes)
        and 0 < len(reviewed) <= MAX_INPUT
        and isinstance(reviewed_sha256, str)
        and SHA256.fullmatch(reviewed_sha256)
        and hashlib.sha256(reviewed).hexdigest() == reviewed_sha256,
        "review inventory digest mismatch",
    )
    inventory = inspect(manifest)
    require(encode(inventory) == reviewed, "manifest declarations do not match review")
    return inventory


# read at most one overflow byte without accepting a truncated review
def load(path):
    with path.open("rb") as stream:
        return stream.read(MAX_INPUT + 1)


# expose a read-only inventory and a separate independent-review check
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    inventory = modes.add_parser("inventory")
    inventory.add_argument("manifest", type=Path)
    compare = modes.add_parser("verify")
    compare.add_argument("manifest", type=Path)
    compare.add_argument("reviewed", type=Path)
    compare.add_argument("--reviewed-sha256", required=True)
    args = parser.parse_args()
    try:
        manifest = load(args.manifest)
        # inventory alone never verifies reviewed bytes
        if args.mode == "inventory":
            raw = render(manifest)
        else:
            raw = encode(
                verify(
                    manifest, load(args.reviewed), reviewed_sha256=args.reviewed_sha256
                )
            )
    except (OSError, TypeError, ValueError, RecursionError):
        print(
            "Invalid, unsupported, or mismatched Cargo declaration evidence",
            file=sys.stderr,
        )
        return 2
    sys.stdout.buffer.write(raw)
    return 0


# do not inspect files when imported by offline fixtures
if __name__ == "__main__":
    sys.exit(main())
