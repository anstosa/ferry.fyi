"""Read back a complete Cargo bundle without accessing its capture paths."""

import hashlib
import json
import tomllib
from itertools import combinations, product
from pathlib import Path

import audit_cargo_targets as audit
from audit_cargo_targets import require
from cargo_capture_custody import (
    MAX_ANCESTORS,
    MAX_STDERR,
    MAX_VERSION,
    Bundle,
    CaptureRequest,
    Completed,
    clean_environment,
)


# work from the reviewed spelling, never the current filesystem
def config_candidates(expected):
    dirs = (expected.cwd, expected.home, expected.cargo_home, expected.tmpdir)
    require(
        all(
            isinstance(path, Path)
            and path.is_absolute()
            and path.root == "/"
            and ".." not in path.parts
            and str(path).isprintable()
            for path in (*dirs, expected.cargo, expected.rustc)
        ),
        "noncanonical expected capture path",
    )
    require(
        len(set(dirs)) == len(dirs)
        and not any(
            left in right.parents or right in left.parents
            for left, right in combinations(dirs, 2)
        ),
        "expected capture directories overlap",
    )
    parents = expected.cwd.parents
    require(len(parents) <= MAX_ANCESTORS, "too many expected capture ancestors")
    return [
        str(folder / name)
        for folder in (
            *(parent / ".cargo" for parent in (expected.cwd, *parents)),
            expected.cargo_home,
            expected.home / ".cargo",
        )
        for name in ("config", "config.toml")
    ]


# bound original metadata before hashing or parsing it
def metadata_digest(raw):
    require(
        isinstance(raw, bytes) and 0 < len(raw) <= audit.MAX_METADATA_INPUT,
        "incomplete or oversized capture metadata",
    )
    return hashlib.sha256(raw).hexdigest()


# compare fixed declarations and reject schema extensions until reviewed
def exact_fields(record, fixed, *remaining):
    return (
        isinstance(record, dict)
        and record.keys() == fixed.keys() | set(remaining)
        and all(record[key] == value for key, value in fixed.items())
    )


# independently bind one command record to the entire original result
def check_command(record, argv, result, limit, inputs):
    require(
        isinstance(result, Completed)
        and type(result.status) is int
        and result.status == 0,
        "invalid captured command status",
    )
    require(
        isinstance(result.stdout, bytes)
        and 0 < len(result.stdout) <= limit
        and result.stdout.endswith(b"\n")
        and isinstance(result.stderr, bytes)
        and len(result.stderr) <= MAX_STDERR,
        "incomplete or oversized captured command output",
    )
    required = {
        "argv": argv,
        "status": 0,
        "stdout_sha256": hashlib.sha256(result.stdout).hexdigest(),
        "stdout_bytes": len(result.stdout),
        "stderr_sha256": hashlib.sha256(result.stderr).hexdigest(),
        "stderr_bytes": len(result.stderr),
        "input_sha256_before": inputs,
        "input_sha256_after": inputs,
    }
    require(
        exact_fields(record, required)
        and all(
            type(record[key]) is int
            for key in ("status", "stdout_bytes", "stderr_bytes")
        ),
        "captured command record mismatch",
    )


# authenticate no process: compare receipt claims to independent intake inputs
def verify(bundle: Bundle, expected: CaptureRequest, *, receipt_sha256: str) -> dict:
    """Verify all original streams; report policy findings without granting admission.

    Supply the request and receipt digest from outside the bundle. A matching bundle
    does not prove who ran Cargo, isolation, physical path identity or trusted sources.
    """
    require(
        isinstance(bundle, Bundle) and isinstance(expected, CaptureRequest),
        "invalid capture readback input",
    )
    candidates = config_candidates(expected)
    inputs = {
        "manifest": expected.manifest_sha256,
        "lock": expected.lock_sha256,
        "cargo": expected.cargo_sha256,
        "rustc": expected.rustc_sha256,
    }
    require(
        all(
            isinstance(digest, str) and audit.SHA256.fullmatch(digest)
            for digest in (*inputs.values(), receipt_sha256)
        ),
        "invalid expected capture fingerprint",
    )
    require(
        metadata_digest(bundle.manifest) == inputs["manifest"]
        and metadata_digest(bundle.lock) == inputs["lock"]
        and metadata_digest(bundle.receipt) == receipt_sha256,
        "capture metadata does not match reviewed fingerprints",
    )
    try:
        evidence = json.loads(bundle.receipt, object_pairs_hook=audit.unique_object)
        project = tomllib.loads(bundle.manifest.decode("utf-8"))
    except (ValueError, RecursionError) as error:
        raise ValueError("invalid capture receipt or manifest") from error
    package = project.get("package")
    require(
        isinstance(package, dict)
        and isinstance(package.get("name"), str)
        and "workspace" not in package,
        "invalid or redirected capture workspace",
    )

    declarations = {
        "schema": 1,
        "admission_authorized": False,
        "cwd": str(expected.cwd),
        "manifest_sha256": inputs["manifest"],
        "lock_sha256": inputs["lock"],
        "cargo_sha256": inputs["cargo"],
    }
    require(
        exact_fields(evidence, declarations, "cargo_version", "custody", "targets")
        and type(evidence["schema"]) is int
        and evidence["admission_authorized"] is False,
        "invalid capture receipt declarations",
    )
    custody = evidence["custody"]
    require(
        exact_fields(
            custody,
            {
                "cargo_path": str(expected.cargo),
                "rustc_path": str(expected.rustc),
                "rustc_sha256": inputs["rustc"],
                "configuration": "absent-at-all-probed-paths",
                "config_candidates": candidates,
                "environment": dict(clean_environment(expected)),
                "snapshots": "matched-before-and-after-every-command",
                "admission_authorized": False,
            },
            "version",
        )
        and custody["admission_authorized"] is False,
        "unexpected capture custody declarations",
    )
    check_command(
        custody["version"], ["--version"], bundle.version, MAX_VERSION, inputs
    )
    raw_version = bundle.version.stdout
    require(raw_version.isascii(), "invalid captured Cargo version")
    version = raw_version[:-1].decode("ascii")
    require(
        version.isprintable()
        and version.split()[:2] == ["cargo", audit.CARGO_RELEASE]
        and evidence["cargo_version"] == version,
        "invalid captured Cargo version",
    )

    matrix = tuple(product(audit.TARGETS, audit.EDGE_SETS))
    targets = evidence["targets"]
    require(
        isinstance(bundle.views, dict)
        and bundle.views.keys() == set(matrix)
        and isinstance(targets, dict)
        and targets.keys() == set(audit.TARGETS),
        "unexpected capture target matrix",
    )
    # reject unknown or missing edge sets before reading any command record
    for records in targets.values():
        require(
            isinstance(records, dict) and records.keys() == set(audit.EDGE_SETS),
            "unexpected capture edge matrix",
        )
    # check each stream against its specific command instead of its array position
    for target, edges in matrix:
        check_command(
            targets[target][edges],
            audit.tree_args(target, package["name"], edges),
            bundle.views[target, edges],
            audit.MAX_TREE_INPUT,
            inputs,
        )
    # keep target policy independent of bundle consistency
    screened = audit.screen(
        bundle.manifest,
        bundle.lock,
        bundle.receipt,
        {key: bundle.views[key].stdout for key in matrix},
        cargo_sha256=inputs["cargo"],
    )
    return {"custody_consistent": True, **screened}
