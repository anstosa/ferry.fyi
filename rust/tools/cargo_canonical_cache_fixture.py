#!/usr/bin/env python3
"""Exercise pinned Cargo against a verified native sparse/cache fixture."""

import hashlib
import json
import os
import resource
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

CARGO_SHA256 = "fa1e0db00084edf1f63014e3205f69df717b1da8553f0c7ff5979c7d6eab5fcf"
RUSTC_SHA256 = "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23"
NAMESPACE = "index.crates.io-1949cf8c6b5b557f"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
DEPENDENCY = ("stage-fixture", "0.4.2")
ROOT = ("fixture-root", "0.1.0")
MAX_OUTPUT = 4 * 1024 * 1024
MAX_STDERR = 64 * 1024
EXPECTED_FINDINGS = [
    "missing:aws-lc-rs",
    "missing:aws-lc-sys",
    "missing:jiff",
    "missing:jiff-core",
    "missing:postgres-protocol",
    "missing:rustls",
    "missing:rustls-webpki",
    "missing:tokio-postgres",
]
CONFIG = b'{"dl":"https://static.crates.io/crates","api":"https://crates.io"}\n'
ROOT_MANIFEST = b"""[package]
name = "fixture-root"
version = "0.1.0"
edition = "2024"
resolver = "3"

[lib]
path = "inert.rs"

[features]
production = []

[dependencies]
stage-fixture = { version = "=0.4.2", default-features = false }
"""
PACKAGE_MANIFEST = b"""[package]
name = "stage-fixture"
version = "0.4.2"
edition = "2024"
description = "Ferry canonical cache fixture"
license = "MIT"
"""


# hash one exact fixture input or output


def digest(data):
    return hashlib.sha256(data).hexdigest()


# hash one installed tool without retaining it


def file_digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


# run one child with fixed inputs and bounded original streams


def run_bounded(
    argv, cwd, environment, stdout_limit=MAX_OUTPUT, stderr_limit=MAX_STDERR
):
    assert 0 < stdout_limit <= MAX_OUTPUT and 0 <= stderr_limit <= MAX_STDERR
    with (
        tempfile.TemporaryFile(dir=environment["TMPDIR"]) as stdout_file,
        tempfile.TemporaryFile(dir=environment["TMPDIR"]) as stderr_file,
    ):
        prior_file = resource.getrlimit(resource.RLIMIT_FSIZE)
        prior_core = resource.getrlimit(resource.RLIMIT_CORE)
        try:
            # apply one ceiling large enough for either separately read stream
            resource.setrlimit(
                resource.RLIMIT_FSIZE,
                (max(stdout_limit, stderr_limit), prior_file[1]),
            )
            resource.setrlimit(resource.RLIMIT_CORE, (0, prior_core[1]))
            process = subprocess.Popen(
                argv,
                cwd=cwd,
                env=environment,
                stdin=subprocess.DEVNULL,
                stdout=stdout_file,
                stderr=stderr_file,
                close_fds=True,
                restore_signals=True,
                start_new_session=True,
            )
        finally:
            # restore fixture limits before observing the owned process
            resource.setrlimit(resource.RLIMIT_CORE, prior_core)
            resource.setrlimit(resource.RLIMIT_FSIZE, prior_file)
        with process:
            try:
                status = process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                # terminate only this fixture's owned command group
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
                raise
        stdout_file.seek(0)
        stderr_file.seek(0)
        stdout = stdout_file.read(stdout_limit + 1)
        stderr = stderr_file.read(stderr_limit + 1)
    assert len(stdout) <= stdout_limit and len(stderr) <= stderr_limit
    return status, stdout, stderr


# spell the one canonical native sparse index record


def sparse_record(checksum, rust_version=None):
    row = {
        "name": DEPENDENCY[0],
        "vers": DEPENDENCY[1],
        "deps": [],
        "cksum": checksum,
        "features": {},
        "yanked": False,
        "links": None,
    }
    # vary only the negative fixture's native compiler declaration
    if rust_version is not None:
        row["rust_version"] = rust_version
    encoded = json.dumps(row, separators=(",", ":")).encode("ascii")
    return (
        b"\x03"
        + struct.pack("<I", 2)
        + b"etag: ferry-fixture\0"
        + DEPENDENCY[1].encode()
        + b"\0"
        + encoded
        + b"\0"
    )


# render one independently pinned raw prepared declaration receipt


def declaration_receipt(plan_sha256, checksum, archive_bytes, license_name):
    return {
        "schema": "ferry-p3-cargo-prepared-license-declarations-v1",
        "source_license_verified": False,
        "admission_authorized": False,
        "archive_payload_acquired": False,
        "build_performed": False,
        "observation": {
            "inputs_sha256": {
                "cargo-prepared-staging-plan-v1.json": plan_sha256,
            },
        },
        "records": [
            [
                DEPENDENCY[0],
                DEPENDENCY[1],
                checksum,
                {
                    "archive_bytes": archive_bytes,
                    "cohort": "fixture_displayed",
                    "license": license_name,
                    "license_class": "listed_license_option",
                    "rust_version": None,
                    "sparse_rust_version": None,
                    "yanked": False,
                },
            ],
        ],
    }


# encode one declaration without inheriting host locale or formatting


def declaration_bytes(document):
    return (
        json.dumps(document, sort_keys=True, separators=(",", ":")).encode("ascii")
        + b"\n"
    )


# package one dependency and freeze all later operands


def prepare(output, cargo, rustc):
    assert output.is_dir() and not any(output.iterdir())
    assert file_digest(cargo) == CARGO_SHA256
    assert file_digest(rustc) == RUSTC_SHA256
    source = output / "source"
    package_home = output / "package-home"
    package_tmp = output / "package-tmp"
    stage = output / "stage"
    project = output / "project"
    index = output / "index" / NAMESPACE
    cache = index / ".cache" / "st" / "ag"
    mismatched_index = output / "mismatched-index" / NAMESPACE
    mismatched_cache = mismatched_index / ".cache" / "st" / "ag"
    # create only the deterministic package and cache fixture roles
    for path in (
        source / "src",
        package_home,
        package_tmp,
        stage,
        project,
        cache,
        mismatched_cache,
    ):
        path.mkdir(parents=True, mode=0o700, exist_ok=True)
    (source / "Cargo.toml").write_bytes(PACKAGE_MANIFEST)
    (source / "src/lib.rs").write_bytes(b"// inert canonical cache fixture\n")
    environment = {
        "CARGO_HOME": str(package_home),
        "CARGO_NET_OFFLINE": "true",
        "HOME": str(output / "package-user"),
        "LC_ALL": "C",
        "PATH": "/usr/bin:/bin",
        "RUSTC": str(rustc),
        "TMPDIR": str(package_tmp),
        "TZ": "UTC",
    }
    Path(environment["HOME"]).mkdir(mode=0o700)
    status, stdout, stderr = run_bounded(
        (
            str(cargo),
            "package",
            "--offline",
            "--allow-dirty",
            "--no-verify",
            "--manifest-path",
            str(source / "Cargo.toml"),
        ),
        source,
        environment,
    )
    assert status == 0 and stdout == b""
    assert b"Packaging stage-fixture v0.4.2" in stderr
    archive = source / "target/package/stage-fixture-0.4.2.crate"
    body = archive.read_bytes()
    checksum = digest(body)
    (stage / archive.name).write_bytes(body)
    lock = f'''version = 4

[[package]]
name = "fixture-root"
version = "0.1.0"
dependencies = [
 "stage-fixture",
]

[[package]]
name = "stage-fixture"
version = "0.4.2"
source = "{REGISTRY}"
checksum = "{checksum}"
'''.encode("ascii")
    (project / "Cargo.toml").write_bytes(ROOT_MANIFEST)
    (project / "Cargo.lock").write_bytes(lock)
    (project / "inert.rs").write_bytes(b"// inert fixture root\n")
    record = sparse_record(checksum)
    mismatched_record = sparse_record(checksum, "1.85")
    (index / "config.json").write_bytes(CONFIG)
    (cache / DEPENDENCY[0]).write_bytes(record)
    (mismatched_index / "config.json").write_bytes(CONFIG)
    (mismatched_cache / DEPENDENCY[0]).write_bytes(mismatched_record)
    identities = [[*DEPENDENCY]]
    plan = {
        "schema": "ferry-p3-cargo-prepared-staging-plan-v1",
        "admission_authorized": False,
        "build_performed": False,
        "source_verified": False,
        "objects": [[DEPENDENCY[0], DEPENDENCY[1], checksum, len(body)]],
        "prepared": identities,
        "prepared_sha256": digest(json.dumps(identities).encode("ascii")),
        "prepared_only": [],
        "not_prepared": [],
        "group_compressed_bytes": {
            "prepared_1": len(body),
            "prepared_only_0": 0,
            "not_prepared_0": 0,
        },
    }
    plan_bytes = json.dumps(plan, sort_keys=True, separators=(",", ":")).encode()
    (output / "plan.json").write_bytes(plan_bytes)
    plan_sha256 = digest(plan_bytes)
    declarations = declaration_bytes(
        declaration_receipt(plan_sha256, checksum, len(body), "MIT")
    )
    mismatched_declarations = declaration_bytes(
        declaration_receipt(plan_sha256, checksum, len(body), "Apache-2.0")
    )
    declarations_path = output / "declarations.json"
    mismatched_declarations_path = output / "mismatched-declarations.json"
    declarations_path.write_bytes(declarations)
    mismatched_declarations_path.write_bytes(mismatched_declarations)
    declarations_path.chmod(0o400)
    mismatched_declarations_path.chmod(0o400)
    pins = {
        "archive_bytes": len(body),
        "archive_sha256": checksum,
        "cache_sha256": digest(record),
        "cargo_sha256": CARGO_SHA256,
        "config_sha256": digest(CONFIG),
        "declarations_sha256": digest(declarations),
        "lock_sha256": digest(lock),
        "manifest_sha256": digest(ROOT_MANIFEST),
        "mismatched_cache_sha256": digest(mismatched_record),
        "mismatched_declarations_sha256": digest(mismatched_declarations),
        "plan_sha256": plan_sha256,
        "rustc_sha256": RUSTC_SHA256,
    }
    (output / "pins.json").write_text(
        json.dumps(pins, sort_keys=True, separators=(",", ":")), encoding="ascii"
    )
    # retain only immutable operands for the contained observation
    shutil.rmtree(source)
    shutil.rmtree(package_home)
    shutil.rmtree(package_tmp)
    shutil.rmtree(Path(environment["HOME"]))
    assert {path.name for path in output.iterdir()} == {
        "declarations.json",
        "index",
        "mismatched-declarations.json",
        "mismatched-index",
        "pins.json",
        "plan.json",
        "project",
        "stage",
    }


# import only the explicitly mounted reviewed tools


def load_modules():
    sys.path.insert(0, "/fixture/tools")
    try:
        import audit_cargo_source_join as source_join
        import audit_cargo_sparse_cache as sparse
        import audit_cargo_stage as stage
        import audit_cargo_targets as audit
        import cargo_capture_custody as custody
        import verify_cargo_capture_custody as readback
    finally:
        assert sys.path.pop(0) == "/fixture/tools"
    expected = {
        "audit_cargo_source_join": source_join,
        "audit_cargo_sparse_cache": sparse,
        "audit_cargo_stage": stage,
        "audit_cargo_targets": audit,
        "cargo_capture_custody": custody,
        "verify_cargo_capture_custody": readback,
    }
    # bind every import to the mounted source-only tool directory
    for name, module in expected.items():
        assert Path(module.__file__).resolve(strict=True) == Path(
            f"/fixture/tools/{name}.py"
        )
    return source_join, sparse, stage, audit, custody, readback


# run the exact custody command and preserve both complete streams


def make_invoker(custody, request, permitted):
    observed = {}

    # enforce one invocation of only each collector-provided command
    def invoke(command):
        assert isinstance(command, custody.Command)
        assert command.argv in permitted and command.argv not in observed
        assert command.cwd == request.cwd
        assert command.env == custody.clean_environment(request)
        environment = dict(command.env)
        status, stdout, stderr = run_bounded(
            command.argv,
            command.cwd,
            environment,
            command.stdout_limit,
            command.stderr_limit,
        )
        assert status == 0 and stderr == b""
        completed = custody.Completed(status, stdout, stderr)
        observed[command.argv] = completed
        return completed

    return invoke, observed


# require a precise offline failure instead of accepting an arbitrary error


def assert_negative(cargo, rustc, project, root, *, with_index):
    home = root / ("missing-archive" if with_index else "missing-index")
    cargo_home = home / "cargo"
    user_home = home / "home"
    tmpdir = home / "tmp"
    # make this attempt independent of the successful Cargo state
    for path in (cargo_home, user_home, tmpdir):
        path.mkdir(parents=True, mode=0o700)
    # isolate one missing source role while retaining the other verified source
    if with_index:
        # keep the verified index bytes but intentionally provide no archive
        source = Path("/scratch/cargo/registry/index")
        copied = cargo_home / "registry/index"
        shutil.copytree(source, copied)
        for relative in (
            Path(NAMESPACE, "config.json"),
            Path(NAMESPACE, ".cache/st/ag/stage-fixture"),
        ):
            # require the fresh negative to retain exact verified index bytes
            assert (source / relative).read_bytes() == (copied / relative).read_bytes()
    else:
        # keep the verified archive bytes but intentionally provide no index
        source = Path("/scratch/cargo/registry/cache")
        copied = cargo_home / "registry/cache"
        shutil.copytree(source, copied)
        relative = Path(NAMESPACE, "stage-fixture-0.4.2.crate")
        assert (source / relative).read_bytes() == (copied / relative).read_bytes()
    environment = {
        "CARGO_CACHE_RUSTC_INFO": "0",
        "CARGO_HOME": str(cargo_home),
        "CARGO_NET_OFFLINE": "true",
        "HOME": str(user_home),
        "LC_ALL": "C",
        "PATH": "/usr/bin:/bin",
        "RUSTC": str(rustc),
        "TMPDIR": str(tmpdir),
        "TZ": "UTC",
    }
    argv = (
        str(cargo),
        "tree",
        "--manifest-path",
        "Cargo.toml",
        "--package",
        ROOT[0],
        "--frozen",
        "--target",
        "x86_64-unknown-linux-gnu",
        "--no-default-features",
        "--features",
        "production",
        "--edges",
        "normal",
        "--no-dedupe",
        "--prefix",
        "none",
        "--format",
        "{p}|{f}",
        "--charset",
        "ascii",
        "--color",
        "never",
    )
    status, stdout, stderr = run_bounded(argv, project, environment)
    assert status == 101 and stdout == b""
    # bind each negative to its complete pinned Cargo diagnostic
    if with_index:
        # distinguish exact absent archive from resolution or network access
        expected = (
            b"error: failed to download `stage-fixture v0.4.2`\n\n"
            b"Caused by:\n"
            b"  attempting to make an HTTP request, but --frozen was specified\n"
        )
        assert stderr == expected
    else:
        # distinguish exact absent index from an archive or manifest failure
        expected = (
            b"error: no matching package named `stage-fixture` found\n"
            b"location searched: crates.io index\n"
            b"required by package `fixture-root v0.1.0 (/fixture/project)`\n"
            b"note: offline mode (via `--frozen`) can sometimes cause surprising "
            b"resolution failures\n"
            b"help: if this error is too confusing you may wish to retry without "
            b"`--frozen`\n"
        )
        assert stderr == expected
    return digest(stderr)


# reject every attempted child launch in one negative observation


def reject_process_launch(*_arguments, **_keywords):
    raise AssertionError("negative observation attempted to launch a process")


# emit one explicitly bounded machine-readable fixture result


def emit_summary(summary):
    encoded = json.dumps(summary, sort_keys=True, separators=(",", ":")).encode("ascii")
    assert len(encoded) <= 4096
    sys.stdout.buffer.write(encoded + b"\n")


# wrap every negative observation step in the process-launch sentinel


def observe(output, cargo, rustc, action):
    rejection = {
        "reject-declarations": (
            "stage-fixture 0.4.2: packaged license declaration mismatch"
        ),
        "reject-sparse-declarations": (
            "stage-fixture 0.4.2: native sparse rust-version disagrees with "
            "packaged declaration"
        ),
    }.get(action)
    prior_popen = subprocess.Popen
    # cover module loading through rejection without permitting a child process
    if rejection is not None:
        subprocess.Popen = reject_process_launch
    try:
        observe_guarded(output, cargo, rustc, action, rejection)
    finally:
        # restore launch authority after the complete guarded observation
        if rejection is not None:
            subprocess.Popen = prior_popen


# verify and execute the immutable native cache fixture


def observe_guarded(output, cargo, rustc, action, rejection):
    source_join, sparse, stage, audit, custody, readback = load_modules()
    pins = json.loads((output / "pins.json").read_text(encoding="ascii"))
    assert pins.keys() == {
        "archive_bytes",
        "archive_sha256",
        "cache_sha256",
        "cargo_sha256",
        "config_sha256",
        "declarations_sha256",
        "lock_sha256",
        "manifest_sha256",
        "mismatched_cache_sha256",
        "mismatched_declarations_sha256",
        "plan_sha256",
        "rustc_sha256",
    }
    assert file_digest(cargo) == pins["cargo_sha256"] == CARGO_SHA256
    assert file_digest(rustc) == pins["rustc_sha256"] == RUSTC_SHA256
    project = Path("/fixture/project")
    plan = Path("/fixture/plan.json")
    lock = project / "Cargo.lock"
    manifest = project / "Cargo.toml"
    stage_path = Path("/fixture/stage")
    archive = stage_path / "stage-fixture-0.4.2.crate"
    declarations = Path("/fixture/input/declarations.json")
    declaration_pin = (
        pins["mismatched_declarations_sha256"]
        if action == "reject-declarations"
        else pins["declarations_sha256"]
    )
    cache_pin = (
        pins["mismatched_cache_sha256"]
        if action == "reject-sparse-declarations"
        else pins["cache_sha256"]
    )
    try:
        stage_receipt = stage.verify_stage(
            plan,
            manifest,
            lock,
            stage_path,
            plan_sha256=pins["plan_sha256"],
            manifest_sha256=pins["manifest_sha256"],
            lock_sha256=pins["lock_sha256"],
            declarations=declarations,
            declarations_sha256=declaration_pin,
        )
        assert stage_receipt["archive_checksums_verified"] is True
        assert stage_receipt["production_admission_authorized"] is False
        assert stage_receipt["locked_objects"] == 1
        assert stage_receipt["compressed_bytes"] == pins["archive_bytes"]
        assert stage_receipt["archives"][0]["manifest"] == {
            "sha256": stage_receipt["archives"][0]["manifest"]["sha256"],
            "license": "MIT",
            "license_file": None,
            "license_file_sha256": None,
        }
        declared_metadata = stage_receipt["declared_metadata"]
        assert declared_metadata == {
            "receipt_sha256": pins["declarations_sha256"],
            "matching_archives": 1,
            "license_declaration_holds": [],
        }
        cache_root = Path("/scratch/cargo/registry/index") / NAMESPACE
        manifest_raw = manifest.read_bytes()
        lock_raw = lock.read_bytes()
        root, lock_objects = audit.locked_packages(manifest_raw, lock_raw)
        assert root == ROOT
        del lock_objects[root]
        assert lock_objects == {DEPENDENCY: pins["archive_sha256"]}
        sparse_receipt = sparse.verify_sparse_cache(
            cache_root,
            lock_objects,
            {DEPENDENCY[0]: cache_pin},
            config_sha256=pins["config_sha256"],
        )
        assert sparse_receipt["index_checksums_verified"] is True
        assert sparse_receipt["production_admission_authorized"] is False
        assert sparse_receipt["locked_objects"] == 1
        selected = sparse_receipt["files"][0]["locked_versions"][0]
        assert selected["archive_sha256"] == pins["archive_sha256"]
        source_receipt = source_join.reconcile(
            stage_receipt,
            sparse_receipt,
            manifest=manifest_raw,
            lock=lock_raw,
        )
        assert source_receipt == {
            "matching_prepared": 1,
            "production_admission_authorized": False,
        }
    except ValueError as error:
        # accept only the action's exact pre-capture source rejection
        if rejection is None or str(error) != rejection:
            raise
        emit_summary(
            {
                "action": action,
                "cargo_invocations": 0,
                "fixture_only": True,
                "production_admission_authorized": False,
                "rejection": rejection,
            }
        )
        return
    # a negative fixture must never proceed into Cargo capture
    if rejection is not None:
        raise AssertionError(f"{action} fixture was unexpectedly accepted")
    cargo_archive = Path("/scratch/cargo/registry/cache") / NAMESPACE / archive.name
    assert archive.stat().st_dev == cargo_archive.stat().st_dev
    assert archive.stat().st_ino == cargo_archive.stat().st_ino
    request = custody.CaptureRequest(
        cwd=project,
        cargo=cargo,
        rustc=rustc,
        home=Path("/scratch/home"),
        cargo_home=Path("/scratch/cargo"),
        tmpdir=Path("/scratch/tmp"),
        manifest_sha256=pins["manifest_sha256"],
        lock_sha256=pins["lock_sha256"],
        cargo_sha256=pins["cargo_sha256"],
        rustc_sha256=pins["rustc_sha256"],
    )
    permitted = {(str(cargo), "--version")}
    # admit exactly the existing four custody views
    for target in audit.TARGETS:
        # keep normal and build-inclusive evidence as distinct invocations
        for edges in audit.EDGE_SETS:
            permitted.add((str(cargo), *audit.tree_args(target, ROOT[0], edges)))
    invoke, observed = make_invoker(custody, request, permitted)
    bundle = custody.collect(request, invoke)
    assert set(observed) == permitted
    receipt_sha256 = digest(bundle.receipt)
    verdict = readback.verify(bundle, request, receipt_sha256=receipt_sha256)
    assert verdict["custody_consistent"] is True
    assert verdict["admission_authorized"] is False
    expected_tree = (
        b"fixture-root v0.1.0 (/fixture/project)|production\nstage-fixture v0.4.2|\n"
    )
    # require both targets and both edge selections to resolve only the pinned fixture
    for target in audit.TARGETS:
        assert verdict["targets"][target] == {
            "findings": EXPECTED_FINDINGS,
            "normal_packages": 2,
            "active_packages": 2,
        }
        # require identical exact identities in both edge selections
        for edges in audit.EDGE_SETS:
            assert bundle.views[target, edges].stdout == expected_tree
    extracted = Path("/scratch/cargo/registry/src") / NAMESPACE / "stage-fixture-0.4.2"
    assert extracted.is_dir() and (extracted / ".cargo-ok").is_file()
    assert not list(Path("/scratch").rglob("target"))
    negative_root = Path("/scratch/negative")
    negative_root.mkdir(mode=0o700)
    missing_index = assert_negative(
        cargo, rustc, project, negative_root, with_index=False
    )
    missing_archive = assert_negative(
        cargo, rustc, project, negative_root, with_index=True
    )
    summary = {
        "archive_sha256": pins["archive_sha256"],
        "cache_sha256": pins["cache_sha256"],
        "cargo_version": bundle.version.stdout.decode("ascii").strip(),
        "custody_consistent": True,
        "declaration_matching_archives": declared_metadata["matching_archives"],
        "declarations_sha256": pins["declarations_sha256"],
        "expected_findings_per_target": len(EXPECTED_FINDINGS),
        "fixture_only": True,
        "index_checksums_verified": True,
        "license_declaration_holds": len(
            declared_metadata["license_declaration_holds"]
        ),
        "missing_archive_stderr_sha256": missing_archive,
        "missing_index_stderr_sha256": missing_index,
        "native_sparse_rust_version": selected["rust_version"],
        "native_sparse_yanked": selected["yanked"],
        "production_admission_authorized": False,
        "raw_capture_retained": False,
        "receipt_sha256": receipt_sha256,
        "source_join_matching_prepared": source_receipt["matching_prepared"],
        "stage_checksums_verified": True,
        "tree_sha256": digest(expected_tree),
    }
    emit_summary(summary)


# dispatch only the explicit contained fixture phases


def main():
    assert sys.flags.optimize == 0
    assert len(sys.argv) == 5 and sys.argv[1] in (
        "prepare",
        "observe",
        "reject-declarations",
        "reject-sparse-declarations",
    )
    action = sys.argv[1]
    output = Path(sys.argv[2]).resolve(strict=True)
    cargo = Path(sys.argv[3]).resolve(strict=True)
    rustc = Path(sys.argv[4]).resolve(strict=True)
    # keep preparation and observation as separate OS-isolated phases
    if action == "prepare":
        prepare(output, cargo, rustc)
    else:
        observe(output, cargo, rustc, action)


# keep imports side-effect free
if __name__ == "__main__":
    main()
