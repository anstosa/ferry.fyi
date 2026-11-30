"""Cover exact read-only admission of a reviewed Cargo archive stage."""

import gzip
import hashlib
import io
import json
import os
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import audit_cargo_stage as audit
import audit_cargo_targets as cargo_audit

ROOT_NAME = "ferry-fixture"
ROOT_VERSION = "0.0.0"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MANIFEST = b"""[package]
name = "ferry-fixture"
version = "0.0.0"
edition = "2024"
publish = false

[features]
production = []
"""


# hash exact evidence bytes like the independent caller
def digest(raw):
    return hashlib.sha256(raw).hexdigest()


# encode a deterministic ustar gzip package without touching a registry
def crate_bytes(name, version, *, license_text="MIT", rust_version=None):
    prefix = f"{name}-{version}"
    manifest_text = (
        f'[package]\nname = "{name}"\nversion = "{version}"\n'
        f'license = "{license_text}"\nedition = "2021"\n'
    )
    # retain an exact optional compiler-floor spelling in the packaged manifest
    if rust_version is not None:
        manifest_text += f'rust-version = "{rust_version}"\n'
    manifest = manifest_text.encode("ascii")
    entries = (
        (f"{prefix}/Cargo.toml", manifest),
        (f"{prefix}/LICENSE", b"fixture license\n"),
        (f"{prefix}/src/lib.rs", b"pub fn fixture() {}\n"),
    )
    tar_stream = io.BytesIO()
    # retain only ordinary files in the synthetic published package
    with tarfile.open(
        fileobj=tar_stream, mode="w", format=tarfile.USTAR_FORMAT
    ) as archive:
        # keep entry order and metadata deterministic
        for pathname, content in entries:
            member = tarfile.TarInfo(pathname)
            member.size = len(content)
            member.mode = 0o644
            member.mtime = 0
            member.uid = 0
            member.gid = 0
            member.uname = ""
            member.gname = ""
            archive.addfile(member, io.BytesIO(content))
    compressed = io.BytesIO()
    # emit one gzip member with no filename or wall-clock timestamp
    with gzip.GzipFile(fileobj=compressed, mode="wb", filename="", mtime=0) as stream:
        stream.write(tar_stream.getvalue())
    return compressed.getvalue()


# render the same identity digest retained by the prepared-source plan
def identity_digest(identities):
    encoded = json.dumps(sorted(identities)).encode("ascii")
    return digest(encoded)


# render one exact lock over the local root and supplied registry packages
def lock_bytes(objects, *, source=REGISTRY):
    rows = [
        (
            f'version = 4\n\n[[package]]\nname = "{ROOT_NAME}"\n'
            f'version = "{ROOT_VERSION}"\n'
        )
    ]
    # retain every synthetic registry identity once
    for (name, version), (checksum, _) in sorted(objects.items()):
        rows.append(
            f'\n[[package]]\nname = "{name}"\nversion = "{version}"\n'
            f'source = "{source}"\nchecksum = "{checksum}"\n'
        )
    return "".join(rows).encode("ascii")


# create the strict current-plan shape for a tiny prepared cohort
def plan_bytes(objects, prepared=None, prepared_only=(), *, boundary=False):
    identities = tuple(sorted(objects))
    selected = identities if prepared is None else tuple(sorted(prepared))
    prepared_set = set(selected)
    all_set = set(identities)
    only = tuple(sorted(prepared_only))
    not_prepared = tuple(sorted(all_set - prepared_set))
    compressed = {}
    # collect each group total without trusting a caller aggregate
    for label, members in (
        (f"prepared_{len(selected)}", selected),
        (f"prepared_only_{len(only)}", only),
        (f"not_prepared_{len(not_prepared)}", not_prepared),
    ):
        compressed[label] = sum(objects[identity][1] for identity in members)
    rows = []
    # preserve the plan's exact object tuple shape
    for name, version in identities:
        checksum, size = objects[name, version]
        rows.append([name, version, checksum, size])
    plan = {
        "schema": "ferry-p3-cargo-prepared-staging-plan-v1",
        "inputs_sha256": {},
        "prepared_sha256": identity_digest(prepared_set),
        "admission_authorized": boundary,
        "build_performed": boundary,
        "source_verified": boundary,
        "prepared": [list(identity) for identity in selected],
        "prepared_only": [list(identity) for identity in only],
        "not_prepared": [list(identity) for identity in not_prepared],
        "objects": rows,
        "group_compressed_bytes": compressed,
        "planner_sha256": "a" * 64,
    }
    return (
        json.dumps(plan, sort_keys=True, separators=(",", ":")).encode("ascii") + b"\n"
    )


# enumerate stable file state without following aliases
def tree_state(root):
    result = []
    # bind all input names, types and regular-file bytes
    for path in sorted(root.rglob("*")):
        relative = path.relative_to(root).as_posix()
        metadata = path.lstat()
        if path.is_symlink():
            result.append((relative, "symlink", os.readlink(path)))
        elif path.is_file():
            result.append((relative, "file", digest(path.read_bytes())))
        elif path.is_dir():
            result.append((relative, "dir", metadata.st_mode & 0o7777))
        else:
            result.append((relative, "other", metadata.st_mode))
    return result


# install one complete synthetic capture under the caller's ram filesystem
def fixture(root, archives, prepared=None, prepared_only=()):
    plan = root / "plan.json"
    manifest = root / "Cargo.toml"
    lock = root / "Cargo.lock"
    stage = root / "stage"
    stage.mkdir()
    objects = {}
    # bind every lock object before selecting the prepared subset
    for (name, version), body in sorted(archives.items()):
        objects[name, version] = (digest(body), len(body))
    selected = tuple(sorted(objects)) if prepared is None else tuple(sorted(prepared))
    # place only the explicitly prepared flat archive names
    for name, version in selected:
        body = archives[name, version]
        (stage / f"{name}-{version}.crate").write_bytes(body)
    plan.write_bytes(plan_bytes(objects, selected, prepared_only))
    manifest.write_bytes(MANIFEST)
    lock.write_bytes(lock_bytes(objects))
    return plan, manifest, lock, stage, objects


# render the reviewed declarations shape without fetching registry metadata
def declaration_document(plan_sha256, objects, records, prepared_only=()):
    only = set(prepared_only)
    rows = []
    # bind every synthetic declaration to its reviewed archive tuple and role
    for name, version in sorted(records):
        checksum, size = objects[name, version]
        metadata = records[name, version]
        rows.append(
            [
                name,
                version,
                checksum,
                {
                    "archive_bytes": size,
                    "cohort": (
                        "prepared_only"
                        if (name, version) in only
                        else "fixture_displayed"
                    ),
                    "license": metadata["license"],
                    "license_class": metadata["license_class"],
                    "origin": "prior_exact",
                    "rust_version": metadata["rust_version"],
                    "size_field_present": True,
                    "sparse_rust_version": metadata["sparse_rust_version"],
                    "yanked": False,
                },
            ]
        )
    cohorts = {}
    # retain the same redundant cohort summaries as the pinned source receipt
    for cohort in ("fixture_displayed", "prepared_only"):
        matching = [row for row in rows if row[3]["cohort"] == cohort]
        classes = {}
        # count each unresolved license classification in its declared cohort
        for row in matching:
            license_class = row[3]["license_class"]
            classes[license_class] = classes.get(license_class, 0) + 1
        cohorts[cohort] = {
            "license_classes": dict(sorted(classes.items())),
            "missing_size_field": 0,
            "records": len(matching),
        }
    return {
        "admission_authorized": False,
        "api_requests": 1,
        "api_wire_bytes": 1,
        "archive_payload_acquired": False,
        "build_performed": False,
        "cohorts": cohorts,
        "excluded_lock_only": len(objects) - len(records),
        "listed_license_ids": ["Apache-2.0", "ISC", "MIT"],
        "observation": {
            "atomic_registry_snapshot": False,
            "endpoint": "https://crates.io/api/v1/crates/",
            "inputs_sha256": {
                "cargo-prepared-staging-plan-v1.json": plan_sha256,
            },
        },
        "records": rows,
        "reused": 0,
        "schema": "ferry-p3-cargo-prepared-license-declarations-v1",
        "source_license_verified": False,
    }


# encode one declaration receipt in the exact canonical evidence style
def declaration_bytes(document):
    return (
        json.dumps(document, sort_keys=True, separators=(",", ":")).encode("ascii")
        + b"\n"
    )


# verify with independent hashes for the current fixture bytes
def verify(plan, manifest, lock, stage):
    return audit.verify_stage(
        plan,
        manifest,
        lock,
        stage,
        plan_sha256=digest(plan.read_bytes()),
        manifest_sha256=digest(manifest.read_bytes()),
        lock_sha256=digest(lock.read_bytes()),
    )


# verify one stage while independently pinning its declaration receipt
def verify_declared(plan, manifest, lock, stage, declarations):
    return audit.verify_stage(
        plan,
        manifest,
        lock,
        stage,
        plan_sha256=digest(plan.read_bytes()),
        manifest_sha256=digest(manifest.read_bytes()),
        lock_sha256=digest(lock.read_bytes()),
        declarations=declarations,
        declarations_sha256=digest(declarations.read_bytes()),
    )


class CargoStageAuditTest(unittest.TestCase):
    # expose one predictable rejection for malformed public plan bytes
    def test_plan_inputs_rejects_invalid_types_encoding_and_bounds(self):
        invalid = (
            None,
            "not bytes",
            b"",
            b"x" * (cargo_audit.MAX_METADATA_INPUT + 1),
            b"\xff",
            b'{"schema":"first","schema":"second"}',
        )
        # reject every malformed plan through the documented public exception
        for raw in invalid:
            with (
                self.subTest(input_type=type(raw).__name__),
                self.assertRaises(ValueError),
            ):
                audit.plan_inputs(raw)

    # parse the exact prepared identities and checksum-size table
    def test_plan_inputs_returns_only_reviewed_archive_inputs(self):
        archives = {
            ("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3"),
            ("zeta", "2.0.0"): crate_bytes("zeta", "2.0.0"),
        }
        objects = {}
        # bind every compressed object to its exact bytes
        for identity, body in archives.items():
            objects[identity] = (digest(body), len(body))
        raw = plan_bytes(objects)

        actual_objects, prepared = audit.plan_inputs(raw)

        self.assertEqual(actual_objects, objects)
        self.assertEqual(prepared, (("alpha", "1.2.3"), ("zeta", "2.0.0")))

    # verify exact archives while leaving every caller-owned path unchanged
    def test_verify_stage_reports_bounded_totals_without_authorizing_admission(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            archives = {
                ("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3"),
                ("omega", "3.0.0"): crate_bytes("omega", "3.0.0"),
                ("zeta", "2.0.0"): crate_bytes("zeta", "2.0.0"),
            }
            prepared = (("alpha", "1.2.3"), ("zeta", "2.0.0"))
            paths = fixture(
                root,
                archives,
                prepared,
                prepared_only=(("zeta", "2.0.0"),),
            )
            plan, manifest, lock, stage, objects = paths
            before = tree_state(root)

            result = verify(plan, manifest, lock, stage)

            self.assertEqual(tree_state(root), before)
            self.assertTrue(result["archive_checksums_verified"])
            self.assertFalse(result["production_admission_authorized"])
            self.assertEqual(
                [(row["name"], row["version"]) for row in result["archives"]],
                list(prepared),
            )
            self.assertEqual(
                result["compressed_bytes"],
                sum(objects[identity][1] for identity in prepared),
            )
            self.assertGreater(result["uncompressed_bytes"], result["compressed_bytes"])
            self.assertGreater(result["file_bytes"], 0)

    # reject incomplete or drifting declaration inputs before any archive is opened
    def test_verify_stage_rejects_declaration_input_drift_before_archive_reads(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            archives = {
                ("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3", rust_version="1.80"),
                ("beta", "2.0.0"): crate_bytes("beta", "2.0.0"),
            }
            prepared_only = (("beta", "2.0.0"),)
            plan, manifest, lock, stage, objects = fixture(
                root, archives, prepared_only=prepared_only
            )
            declaration_path = root / "declarations.json"
            records = {
                ("alpha", "1.2.3"): {
                    "license": "MIT",
                    "license_class": "listed_license_option",
                    "rust_version": "1.80",
                    "sparse_rust_version": "1.80.0",
                },
                ("beta", "2.0.0"): {
                    "license": "MIT",
                    "license_class": "listed_license_option",
                    "rust_version": None,
                    "sparse_rust_version": None,
                },
            }
            plan_sha256 = digest(plan.read_bytes())
            valid = declaration_document(plan_sha256, objects, records, prepared_only)
            declaration_path.write_bytes(declaration_bytes(valid))
            hashes = {
                "plan_sha256": plan_sha256,
                "manifest_sha256": digest(manifest.read_bytes()),
                "lock_sha256": digest(lock.read_bytes()),
            }
            incomplete = {
                "path only": {**hashes, "declarations": declaration_path},
                "hash only": {
                    **hashes,
                    "declarations_sha256": digest(declaration_path.read_bytes()),
                },
            }
            # enforce the optional declaration path and digest as one atomic pair
            with mock.patch.object(audit, "verify_archives") as verify_archives:
                for label, arguments in incomplete.items():
                    with (
                        self.subTest(label=label),
                        self.assertRaisesRegex(ValueError, "path and independent hash"),
                    ):
                        audit.verify_stage(plan, manifest, lock, stage, **arguments)
                verify_archives.assert_not_called()

            malformed = {}
            # isolate each receipt-to-plan invariant in a complete receipt shape
            for label in (
                "schema",
                "plan pin",
                "missing prepared",
                "duplicate prepared",
                "checksum",
                "compressed size",
                "role",
                "compiler floor",
                "source authority",
                "admission authority",
                "archive authority",
                "build authority",
            ):
                malformed[label] = json.loads(json.dumps(valid))
            malformed["schema"]["schema"] = "other"
            malformed["plan pin"]["observation"]["inputs_sha256"][
                "cargo-prepared-staging-plan-v1.json"
            ] = "0" * 64
            malformed["missing prepared"]["records"].pop()
            malformed["duplicate prepared"]["records"][1] = malformed[
                "duplicate prepared"
            ]["records"][0]
            malformed["checksum"]["records"][0][2] = "0" * 64
            malformed["compressed size"]["records"][0][3]["archive_bytes"] += 1
            malformed["role"]["records"][1][3]["cohort"] = "fixture_displayed"
            malformed["compiler floor"]["records"][0][3]["sparse_rust_version"] = "1.81"
            malformed["source authority"]["source_license_verified"] = True
            malformed["admission authority"]["admission_authorized"] = True
            malformed["archive authority"]["archive_payload_acquired"] = True
            malformed["build authority"]["build_performed"] = True

            # prove every invalid receipt is rejected before stage archive inspection
            with mock.patch.object(audit, "verify_archives") as verify_archives:
                for label, document in malformed.items():
                    declaration_path.write_bytes(declaration_bytes(document))
                    with self.subTest(label=label), self.assertRaises(ValueError):
                        verify_declared(plan, manifest, lock, stage, declaration_path)
                verify_archives.assert_not_called()

    # join numerically equivalent floors while preserving policy holds and byte facts
    def test_verify_stage_joins_declarations_without_changing_default_observations(
        self,
    ):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            archives = {
                ("alpha", "1.2.3"): crate_bytes(
                    "alpha",
                    "1.2.3",
                    license_text="MIT OR Apache-2.0",
                    rust_version="1.80",
                ),
                ("beta", "2.0.0"): crate_bytes("beta", "2.0.0"),
                ("lock_only", "3.0.0"): crate_bytes("lock_only", "3.0.0"),
            }
            prepared = (("alpha", "1.2.3"), ("beta", "2.0.0"))
            prepared_only = (("beta", "2.0.0"),)
            plan, manifest, lock, stage, objects = fixture(
                root, archives, prepared, prepared_only
            )
            records = {
                ("alpha", "1.2.3"): {
                    "license": "MIT OR Apache-2.0",
                    "license_class": "manual_expression",
                    "rust_version": "1.80",
                    "sparse_rust_version": "1.80.0",
                },
                ("beta", "2.0.0"): {
                    "license": "MIT",
                    "license_class": "listed_license_option",
                    "rust_version": None,
                    "sparse_rust_version": None,
                },
            }
            declaration_path = root / "declarations.json"
            declaration_path.write_bytes(
                declaration_bytes(
                    declaration_document(
                        digest(plan.read_bytes()), objects, records, prepared_only
                    )
                )
            )

            default = verify(plan, manifest, lock, stage)
            declared = verify_declared(plan, manifest, lock, stage, declaration_path)

            self.assertNotIn("declared_metadata", default)
            self.assertNotIn("rust_version", default["archives"][0]["manifest"])
            self.assertNotIn("rust_version", default["archives"][1]["manifest"])
            self.assertEqual(
                declared["archives"][0]["manifest"]["rust_version"], "1.80"
            )
            self.assertNotIn("rust_version", declared["archives"][1]["manifest"])
            compatible = json.loads(json.dumps(declared))
            declared_metadata = compatible.pop("declared_metadata")
            self.assertEqual(
                compatible["archives"][0]["manifest"].pop("rust_version"), "1.80"
            )
            self.assertEqual(compatible, default)
            self.assertEqual(
                declared_metadata,
                {
                    "receipt_sha256": digest(declaration_path.read_bytes()),
                    "matching_archives": 2,
                    "license_declaration_holds": [
                        ["alpha", "1.2.3", "manual_expression"]
                    ],
                },
            )

    # reject declaration receipt rewrites observed after the archive stage read
    def test_verify_stage_rechecks_declarations_after_archive_verification(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            plan, manifest, lock, stage, objects = fixture(
                root, {("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3")}
            )
            records = {
                ("alpha", "1.2.3"): {
                    "license": "MIT",
                    "license_class": "listed_license_option",
                    "rust_version": None,
                    "sparse_rust_version": None,
                }
            }
            declaration_path = root / "declarations.json"
            declaration_path.write_bytes(
                declaration_bytes(
                    declaration_document(digest(plan.read_bytes()), objects, records)
                )
            )
            original = declaration_path.read_bytes()
            verify_archives = audit.verify_archives

            # mutate only after a complete real archive verification has returned
            def rewrite_declaration(*arguments):
                result = verify_archives(*arguments)
                declaration_path.write_bytes(original + b" ")
                return result

            with (
                mock.patch.object(
                    audit, "verify_archives", side_effect=rewrite_declaration
                ) as wrapped,
                self.assertRaisesRegex(
                    ValueError, "capture input fingerprint changed or did not match"
                ),
            ):
                verify_declared(plan, manifest, lock, stage, declaration_path)
            wrapped.assert_called_once()

    # reject packaged raw metadata drift only after the exact stage has verified
    def test_verify_stage_rejects_manifest_declaration_drift_after_archive_checks(self):
        cases = (
            {
                "label": "license",
                "archive_license": "MIT",
                "archive_rust": None,
                "declared_license": "Apache-2.0",
                "declared_rust": None,
                "error": r"alpha 1\.2\.3: packaged license declaration mismatch",
            },
            {
                "label": "numeric rust floor",
                "archive_license": "MIT",
                "archive_rust": "1.80",
                "declared_license": "MIT",
                "declared_rust": "1.81",
                "error": r"alpha 1\.2\.3: packaged rust-version declaration mismatch",
            },
            {
                "label": "absent rust floor",
                "archive_license": "MIT",
                "archive_rust": None,
                "declared_license": "MIT",
                "declared_rust": "1.80",
                "error": r"alpha 1\.2\.3: packaged rust-version declaration mismatch",
            },
        )
        # rebuild each package so every mismatch is independently checksum-bound
        for case in cases:
            with (
                self.subTest(label=case["label"]),
                tempfile.TemporaryDirectory(dir="/dev/shm") as folder,
            ):
                root = Path(folder)
                body = crate_bytes(
                    "alpha",
                    "1.2.3",
                    license_text=case["archive_license"],
                    rust_version=case["archive_rust"],
                )
                plan, manifest, lock, stage, objects = fixture(
                    root, {("alpha", "1.2.3"): body}
                )
                records = {
                    ("alpha", "1.2.3"): {
                        "license": case["declared_license"],
                        "license_class": "listed_license_option",
                        "rust_version": case["declared_rust"],
                        "sparse_rust_version": case["declared_rust"],
                    }
                }
                declaration_path = root / "declarations.json"
                declaration_path.write_bytes(
                    declaration_bytes(
                        declaration_document(
                            digest(plan.read_bytes()), objects, records
                        )
                    )
                )
                with (
                    mock.patch.object(
                        audit, "verify_archives", wraps=audit.verify_archives
                    ) as verify_archives,
                    self.assertRaisesRegex(ValueError, case["error"]),
                ):
                    verify_declared(plan, manifest, lock, stage, declaration_path)
                verify_archives.assert_called_once()

    # reject an altered evidence file before accepting its decoded meaning
    def test_verify_stage_binds_all_three_independent_input_digests(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            plan, manifest, lock, stage, _ = fixture(
                root, {("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3")}
            )
            hashes = {
                "plan_sha256": digest(plan.read_bytes()),
                "manifest_sha256": digest(manifest.read_bytes()),
                "lock_sha256": digest(lock.read_bytes()),
            }
            # corrupt each independently supplied fingerprint
            for field in tuple(hashes):
                altered = dict(hashes)
                altered[field] = "0" * 64
                with self.subTest(field=field), self.assertRaises(ValueError):
                    audit.verify_stage(plan, manifest, lock, stage, **altered)

    # reject staged-plan metadata that claims prior admission or inconsistent totals
    def test_plan_inputs_rejects_boundary_and_aggregate_drift(self):
        body = crate_bytes("alpha", "1.2.3")
        objects = {("alpha", "1.2.3"): (digest(body), len(body))}
        valid = json.loads(plan_bytes(objects))
        malformed = {
            "authorized": {**valid, "admission_authorized": True},
            "built": {**valid, "build_performed": True},
            "verified": {**valid, "source_verified": True},
            "schema": {**valid, "schema": "other"},
            "identity digest": {**valid, "prepared_sha256": "0" * 64},
            "compressed total": {
                **valid,
                "group_compressed_bytes": {
                    **valid["group_compressed_bytes"],
                    "prepared_1": len(body) + 1,
                },
            },
        }
        # isolate each plan invariant under canonical JSON bytes
        for label, value in malformed.items():
            raw = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
            with self.subTest(label=label), self.assertRaises(ValueError):
                audit.plan_inputs(raw)

    # reject lock identity and registry-source drift despite matching lock fingerprints
    def test_verify_stage_rejects_lock_and_registry_source_drift(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            plan, manifest, lock, stage, objects = fixture(
                root, {("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3")}
            )
            variants = {
                "source": lock_bytes(
                    objects, source="registry+https://example.invalid/index"
                ),
                "missing package": (
                    f'version = 4\n\n[[package]]\nname = "{ROOT_NAME}"\n'
                    f'version = "{ROOT_VERSION}"\n'
                ).encode(),
                "checksum": lock_bytes(
                    {("alpha", "1.2.3"): ("0" * 64, objects["alpha", "1.2.3"][1])}
                ),
            }
            # rebind the independent digest so structural checks must reject each lock
            for label, content in variants.items():
                lock.write_bytes(content)
                with self.subTest(label=label), self.assertRaises(ValueError):
                    verify(plan, manifest, lock, stage)

    # reject absent and unreviewed extra files from the exact flat stage
    def test_verify_stage_rejects_missing_and_extra_archives(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            plan, manifest, lock, stage, _ = fixture(
                root, {("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3")}
            )
            archive = stage / "alpha-1.2.3.crate"
            archive.unlink()
            with self.assertRaises(ValueError):
                verify(plan, manifest, lock, stage)
            archive.write_bytes(crate_bytes("alpha", "1.2.3"))
            (stage / "extra-1.0.0.crate").write_bytes(b"not reviewed")
            with self.assertRaises(ValueError):
                verify(plan, manifest, lock, stage)

    # reject wrong bytes and filesystem aliases rather than normalizing them
    def test_verify_stage_rejects_archive_byte_drift_and_aliases(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            plan, manifest, lock, stage, _ = fixture(
                root, {("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3")}
            )
            archive = stage / "alpha-1.2.3.crate"
            original = archive.read_bytes()
            archive.write_bytes(original + b"x")
            with self.assertRaises(ValueError):
                verify(plan, manifest, lock, stage)
            archive.write_bytes(original)
            target = root / "held.crate"
            archive.rename(target)
            archive.symlink_to(target)
            with self.assertRaises(ValueError):
                verify(plan, manifest, lock, stage)

    # reject malformed archive structure even when its checksum is reviewed
    def test_verify_stage_rejects_malformed_archive_with_matching_hash(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            root = Path(folder)
            malformed = gzip.compress(b"not a tar archive", mtime=0)
            plan, manifest, lock, stage, _ = fixture(
                root, {("alpha", "1.2.3"): malformed}
            )

            with self.assertRaises(ValueError):
                verify(plan, manifest, lock, stage)

    # reject in-place drift after an accepted digest read
    def test_verify_stage_rechecks_an_already_read_archive(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            plan, manifest, lock, stage, _ = fixture(
                Path(folder), {("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3")}
            )
            inspect = audit.inspect_archive

            # preserve size and mtime so the final identity needs to see other drift
            def replace_after_read(data, name, version):
                result = inspect(data, name, version)
                archive = stage / "alpha-1.2.3.crate"
                prior = archive.stat()
                archive.write_bytes(data[:-1] + bytes([data[-1] ^ 1]))
                os.utime(archive, ns=(prior.st_atime_ns, prior.st_mtime_ns))
                return result

            with (
                mock.patch.object(
                    audit, "inspect_archive", side_effect=replace_after_read
                ),
                self.assertRaisesRegex(ValueError, "archive changed"),
            ):
                verify(plan, manifest, lock, stage)

    # fail closed when assembled archive details exceed aggregate ceilings
    def test_verify_stage_does_not_emit_partial_receipts_at_limits(self):
        with tempfile.TemporaryDirectory(dir="/dev/shm") as folder:
            plan, manifest, lock, stage, _ = fixture(
                Path(folder), {("alpha", "1.2.3"): crate_bytes("alpha", "1.2.3")}
            )
            # exercise independently the decoded contents and published details budgets
            for limit, reason in (
                ("MAX_UNCOMPRESSED_BYTES", "decoded byte budget"),
                ("MAX_ARCHIVE_ROWS_BYTES", "receipt byte budget"),
            ):
                with (
                    mock.patch.object(audit, limit, 1),
                    self.assertRaisesRegex(ValueError, reason),
                ):
                    verify(plan, manifest, lock, stage)


if __name__ == "__main__":
    unittest.main()
