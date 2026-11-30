"""Cover exact Cargo declaration review before a dependency capture."""

import hashlib
import json
import unittest
from pathlib import Path

import audit_cargo_declarations as audit

BASE = b"""[package]
name = "ferry-fixture"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]
resolver = "3"

[features]
default = []

[workspace.dependencies]
reqwest = { version = "=0.13.5", default-features = false, features = ["json"] }
serde = { version = "=1.0.229", default-features = false, features = ["std"] }
"""


# create one canonical direct-declaration row for comparisons
def row(
    kind,
    alias,
    package,
    version,
    features,
    *,
    selector=None,
    optional=False,
    inherited=True,
):
    return {
        "kind": kind,
        "selector": selector,
        "alias": alias,
        "package": package,
        "version": version,
        "features": features,
        "optional": optional,
        "inherited": inherited,
    }


# hash reviewed bytes exactly as the independent caller must
def digest(raw):
    return hashlib.sha256(raw).hexdigest()


# turn one reviewed manifest into its bound canonical artifact
def reviewed(manifest):
    rendered = audit.render(manifest)
    return rendered, digest(rendered)


class CargoDeclarationAuditTest(unittest.TestCase):
    # expose one predictable ValueError boundary for malformed public inputs
    def test_public_functions_reject_invalid_input_types_and_bounds(self):
        manifests = (None, "not-bytes", b"", b"x" * (audit.MAX_INPUT + 1), b"\xff")
        # reject each malformed manifest through the documented public exception
        for manifest in manifests:
            with (
                self.subTest(manifest_type=type(manifest).__name__),
                self.assertRaises(ValueError),
            ):
                audit.inspect(manifest)
        with self.assertRaises(ValueError):
            audit.verify(BASE, None, reviewed_sha256="a" * 64)

    # distinguish an inactive workspace catalog from a package dependency
    def test_workspace_catalog_is_not_an_active_direct_dependency(self):
        result = audit.inspect(BASE)
        self.assertEqual(
            result,
            {
                "schema": 1,
                "manifest_sha256": digest(BASE),
                "root": {"name": "ferry-fixture", "version": "0.0.0"},
                "catalog": [
                    row(
                        "workspace",
                        "reqwest",
                        "reqwest",
                        "0.13.5",
                        ["json"],
                        inherited=False,
                    ),
                    row(
                        "workspace",
                        "serde",
                        "serde",
                        "1.0.229",
                        ["std"],
                        inherited=False,
                    ),
                ],
                "direct": [],
                "admission_authorized": False,
            },
        )

    # report an inherited dependency only after the root declares it
    def test_inherited_root_dependency_activates_the_catalog_entry(self):
        manifest = BASE + b"\n[dependencies]\nreqwest = { workspace = true }\n"
        result = audit.inspect(manifest)
        self.assertEqual(
            result["direct"],
            [row("normal", "reqwest", "reqwest", "0.13.5", ["json"])],
        )
        self.assertFalse(result["admission_authorized"])

    # preserve alias identity and union local features into inherited declarations
    def test_alias_target_build_and_dev_declarations_keep_distinct_contexts(self):
        manifest = b"""[package]
name = "ferry-fixture"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]
resolver = "3"

[workspace.dependencies]
wire-json = { package = "serde_json", version = "=1.0.154", default-features = false, features = ["std"] }
serde = { version = "=1.0.229", default-features = false, features = ["std"] }

[dependencies]
wire-json = { workspace = true, optional = true, features = ["raw_value", "std"] }

[target.'cfg(unix)'.build-dependencies]
wire-json = { workspace = true, features = ["preserve_order"] }

[target.aarch64-unknown-linux-gnu.dev-dependencies]
serde = { workspace = true, features = ["derive"] }
"""
        result = audit.inspect(manifest)
        self.assertEqual(
            result["direct"],
            [
                row(
                    "normal",
                    "wire-json",
                    "serde_json",
                    "1.0.154",
                    ["raw_value", "std"],
                    optional=True,
                ),
                row(
                    "dev",
                    "serde",
                    "serde",
                    "1.0.229",
                    ["derive", "std"],
                    selector="aarch64-unknown-linux-gnu",
                ),
                row(
                    "build",
                    "wire-json",
                    "serde_json",
                    "1.0.154",
                    ["preserve_order", "std"],
                    selector="cfg(unix)",
                ),
            ],
        )

    # retain optional direct declarations rather than mistaking them for inactive catalog rows
    def test_literal_optional_dependency_is_direct_and_not_inherited(self):
        manifest = BASE + (
            b'\n[dependencies]\nbase64 = { version = "=0.23.1", '
            b'default-features = false, features = ["std"], optional = true }\n'
        )
        result = audit.inspect(manifest)
        self.assertEqual(
            result["direct"],
            [
                row(
                    "normal",
                    "base64",
                    "base64",
                    "0.23.1",
                    ["std"],
                    optional=True,
                    inherited=False,
                )
            ],
        )

    # verify the actual workspace remains a catalog with no active direct dependency
    def test_actual_current_manifest_has_no_direct_declarations(self):
        manifest = (Path(__file__).resolve().parents[1] / "Cargo.toml").read_bytes()
        result = audit.inspect(manifest)
        self.assertEqual(
            result["root"], {"name": "ferry-foundation", "version": "0.0.0"}
        )
        self.assertEqual(len(result["catalog"]), 25)
        self.assertEqual(result["direct"], [])
        self.assertEqual(result["manifest_sha256"], digest(manifest))

    # reject shorthand, implicit defaults, ranges, prereleases and alternate sources
    def test_rejects_unbounded_or_source_overridden_dependency_shapes(self):
        invalid = {
            "shorthand": b'foo = "1.2.3"\n',
            "missing-default": b'foo = { version = "=1.2.3", features = [] }\n',
            "default-on": b'foo = { version = "=1.2.3", default-features = true, features = [] }\n',
            "range": b'foo = { version = "^1.2.3", default-features = false, features = [] }\n',
            "prerelease": b'foo = { version = "=1.2.3-rc.1", default-features = false, features = [] }\n',
            "path": b'foo = { version = "=1.2.3", path = "../foo", default-features = false, features = [] }\n',
            "git": b'foo = { version = "=1.2.3", git = "https://example.invalid/foo", default-features = false, features = [] }\n',
            "registry": b'foo = { version = "=1.2.3", registry = "private", default-features = false, features = [] }\n',
        }
        # reject each unsafe declaration independently
        for label, declaration in invalid.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                audit.inspect(BASE + b"\n[dependencies]\n" + declaration)

    # accept only the supported inheritance fields and an existing workspace alias
    def test_rejects_invalid_workspace_inheritance(self):
        invalid = {
            "missing-catalog": b"missing = { workspace = true }\n",
            "workspace-false": b"reqwest = { workspace = false }\n",
            "local-default": b"reqwest = { workspace = true, default-features = false }\n",
            "local-version": b'reqwest = { workspace = true, version = "=0.13.5" }\n',
            "local-package": b'reqwest = { workspace = true, package = "other" }\n',
        }
        # reject every inheritance ambiguity independently
        for label, declaration in invalid.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                audit.inspect(BASE + b"\n[dependencies]\n" + declaration)

    # reject additional workspace members, overrides and unreviewed top-level layout
    def test_rejects_workspace_and_manifest_layout_expansion(self):
        invalid = {
            "member": BASE.replace(
                b'resolver = "3"', b'resolver = "3"\nmembers = ["child"]'
            ),
            "patch": BASE + b'\n[patch.crates-io]\nserde = { path = "vendor/serde" }\n',
            "replace": BASE
            + b'\n[replace]\n"serde:1.0.229" = { path = "vendor/serde" }\n',
            "foreign": BASE + b"\n[foreign]\nignored = true\n",
            "unknown-kind": BASE
            + b"\n[target.x86_64-unknown-linux-gnu.workspace.dependencies]\nserde = { workspace = true }\n",
        }
        # reject every scope expansion rather than silently skipping it
        for label, manifest in invalid.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                audit.inspect(manifest)

    # bind review to exact bytes as well as dependency semantics
    def test_verify_rejects_changed_features_selector_kind_and_comments(self):
        manifest = (
            BASE
            + b'\n[dependencies]\nreqwest = { workspace = true, features = ["rustls"] }\n'
        )
        receipt, receipt_sha = reviewed(manifest)
        changed = {
            "features": manifest.replace(b'["rustls"]', b"[]"),
            "selector": manifest.replace(
                b"[dependencies]", b"[target.'cfg(unix)'.dependencies]"
            ),
            "kind": manifest.replace(b"[dependencies]", b"[build-dependencies]"),
            "bytes-only": manifest + b"# exact bytes still matter\n",
        }
        # reject changes against the earlier independently hashed review
        for label, candidate in changed.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                audit.verify(candidate, receipt, reviewed_sha256=receipt_sha)

    # reject malformed reviewed bytes and hashes of the wrong object
    def test_verify_requires_exact_canonical_reviewed_bytes_and_digest(self):
        receipt, receipt_sha = reviewed(BASE)
        invalid = {
            "manifest-digest": digest(BASE),
            "upper-case": receipt_sha.upper(),
            "short": receipt_sha[:-1],
            "non-hex": "z" * 64,
        }
        # require the exact artifact digest rather than a plausible-looking substitute
        for label, supplied in invalid.items():
            with self.subTest(label=label), self.assertRaises(ValueError):
                audit.verify(BASE, receipt, reviewed_sha256=supplied)
        changed = receipt.replace(b'"schema":1', b'"schema":2')
        with self.assertRaises(ValueError):
            audit.verify(BASE, changed, reviewed_sha256=digest(changed))
        noncanonical = json.dumps(json.loads(receipt), indent=2).encode() + b"\n"
        with self.assertRaises(ValueError):
            audit.verify(BASE, noncanonical, reviewed_sha256=digest(noncanonical))

    # return a non-authorizing result only for an exact reviewed manifest
    def test_verify_exact_review_never_grants_admission(self):
        receipt, receipt_sha = reviewed(BASE)
        self.assertTrue(receipt.endswith(b"\n"))
        self.assertEqual(
            receipt,
            json.dumps(
                audit.inspect(BASE), sort_keys=True, separators=(",", ":")
            ).encode("ascii")
            + b"\n",
        )
        result = audit.verify(BASE, receipt, reviewed_sha256=receipt_sha)
        self.assertEqual(result, audit.inspect(BASE))
        self.assertFalse(result["admission_authorized"])


if __name__ == "__main__":
    unittest.main()
