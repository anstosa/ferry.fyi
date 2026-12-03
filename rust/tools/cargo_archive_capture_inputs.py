#!/usr/bin/env python3
"""Bind inert Cargo archive requests to exact review and lock evidence."""

from __future__ import annotations

import hashlib
import json
import re
from dataclasses import dataclass, field
from urllib.parse import quote

import audit_cargo_targets as audit

SCHEMA = "ferry-p3-cargo-current-provider-review-v1"
CURRENT_REVIEW_SHA256 = (
    "5fe4acf3f248b23221d561a175bc7b481d1b31838486fa0e09b019257b2dd478"
)
MAX_REQUESTS = 1024
MAX_ARCHIVE_BYTES = 16 * 1024**2
MAX_TOTAL_BYTES = 128 * 1024**2
CDN = "https://static.crates.io/crates"
REQUEST_FIELDS = {
    "archive_sha256",
    "body_bytes",
    "cohort",
    "filename",
    "license_class",
    "license_declaration",
    "name",
    "rust_version_declaration",
    "size_basis",
    "url",
    "version",
}
TOP_LEVEL_FIELDS = {
    "admission_conditions",
    "advisory_observation",
    "archive_payload_acquired",
    "build_performed",
    "candidate_target_roles_verified",
    "excluded_lock_only",
    "execution_authorized",
    "execution_conditions",
    "historical_packet_preserved",
    "native_lock_sha256",
    "native_manifest_sha256",
    "production_admission_authorized",
    "request_policy_for_review",
    "requests",
    "review_holds",
    "review_only",
    "schema",
    "scope_delta",
    "source_pins",
    "source_verified",
    "stage_scope",
    "workspace_lock_written",
}
FALSE_SCOPE_FIELDS = (
    "execution_authorized",
    "source_verified",
    "archive_payload_acquired",
    "candidate_target_roles_verified",
    "workspace_lock_written",
    "build_performed",
    "production_admission_authorized",
)
EXECUTION_CONDITIONS = {
    "acquisition_and_custody_runner_reviewed",
    "current_host_and_storage_envelope_verified",
    "exact_materialized_lock_and_manifest_custody",
    "operator_authorized_exact_attempt",
}
ADMISSION_CONDITIONS = {
    "full_lock_advisory_disposition_current",
    "linux_target_host_and_native_linkage_verified",
    "source_inventory_notices_and_license_disposition_verified",
}
SOURCE_PINS = {
    "cargo-archive-request-scope-v1.json",
    "cargo-native-delta-osv-v1.json",
    "cargo-native-delta-registry-v1.json",
    "cargo-native-lock-edges-v1.json",
    "cargo-native-provider-preparation-v1.json",
    "cargo-prepared-license-declarations-v1.json",
    "cargo-prepared-staging-plan-v1.json",
    "cargo-provider-preparation-head-v1.json",
    "cargo-staged-osv-observation-v1.json",
}
LICENSE_CLASSES = {
    "listed_license_option",
    "manual_expression",
    "missing_declaration",
    "outside_listed_licenses",
}
RUST_FLOOR = re.compile(r"[0-9]{1,2}\.[0-9]{1,3}(?:\.[0-9]{1,3})?")


@dataclass(frozen=True, slots=True)
class ArchiveRequest:
    """Describe one checksum-bound crates.io response expected in memory."""

    name: str
    version: str
    filename: str
    url: str
    sha256: str
    body_bytes: int


@dataclass(frozen=True, slots=True)
class ReviewScope:
    """Retain the inert request partition and hashes of its source evidence."""

    requests: tuple[ArchiveRequest, ...]
    excluded: tuple[tuple[str, str, str], ...]
    manifest_sha256: str
    lock_sha256: str
    review_sha256: str


@dataclass(frozen=True, slots=True)
class LockedScope:
    """Carry exact bytes for revalidation at the custody boundary."""

    review: ReviewScope
    manifest: bytes = field(repr=False)
    lock: bytes = field(repr=False)


# reject duplicate JSON fields before any schema interpretation
def _unique_object(pairs):
    return audit.unique_object(pairs)


# recognize one exact Cargo package identity
def _package_key(name, version):
    audit.require(
        type(name) is str
        and re.fullmatch(audit.NAME, name)
        and type(version) is str
        and re.fullmatch(audit.VERSION, version),
        "invalid archive package identity",
    )
    return name, version


# require one exact object shape
def _fields(value, expected, message):
    audit.require(type(value) is dict and set(value) == expected, message)


# retain only a closed set of false readiness conditions
def _false_conditions(value, expected, message):
    _fields(value, expected, message)
    audit.require(all(item is False for item in value.values()), message)


# normalize a sorted identity-pair list without hiding duplicates
def _identity_pairs(rows, message):
    audit.require(type(rows) is list, message)
    result = []
    # check every two-column package row before sorting comparisons
    for row in rows:
        audit.require(type(row) is list and len(row) == 2, message)
        result.append(_package_key(*row))
    audit.require(result == sorted(set(result)), message)
    return tuple(result)


# parse one request row while retaining only transport-relevant fields
def _request(row):
    _fields(row, REQUEST_FIELDS, "invalid archive request fields")
    name, version = _package_key(row.get("name"), row.get("version"))
    filename = f"{name}-{version}.crate"
    expected_url = f"{CDN}/{name}/{quote(filename, safe='-_.')}"
    audit.require(
        row.get("filename") == filename and row.get("url") == expected_url,
        "non-canonical archive request path",
    )
    checksum = row.get("archive_sha256")
    size = row.get("body_bytes")
    audit.require(
        type(checksum) is str
        and audit.SHA256.fullmatch(checksum)
        and type(size) is int
        and 0 < size <= MAX_ARCHIVE_BYTES,
        "invalid archive request checksum or size",
    )
    audit.require(
        row.get("cohort") in {"fixture_displayed", "prepared_only"}
        and row.get("license_class") in LICENSE_CLASSES
        and type(row.get("license_declaration")) is str
        and bool(row["license_declaration"])
        and row.get("size_basis") in {"current_exact_head", "retained_exact_head"},
        "invalid archive request review metadata",
    )
    rust_floor = row.get("rust_version_declaration")
    audit.require(
        rust_floor is None
        or (type(rust_floor) is str and RUST_FLOOR.fullmatch(rust_floor)),
        "invalid archive request Rust declaration",
    )
    return ArchiveRequest(name, version, filename, expected_url, checksum, size)


# parse sorted checksum-only lock members with no archive path material
def _excluded(rows):
    audit.require(
        type(rows) is list and len(rows) <= MAX_REQUESTS, "invalid excluded group"
    )
    result = []
    # validate the exact three-column checksum representation
    for row in rows:
        audit.require(type(row) is list and len(row) == 3, "invalid excluded row")
        name, version = _package_key(row[0], row[1])
        checksum = row[2]
        audit.require(
            type(checksum) is str and audit.SHA256.fullmatch(checksum),
            "invalid excluded checksum",
        )
        result.append((name, version, checksum))
    audit.require(result == sorted(set(result)), "unsorted or duplicate excluded group")
    return tuple(result)


# verify review-only metadata that must never convey execution authority
def _review_boundary(document):
    _fields(document, TOP_LEVEL_FIELDS, "unknown current provider review shape")
    audit.require(document.get("schema") == SCHEMA, "unknown current provider review")
    audit.require(document.get("review_only") is True, "review packet is not inert")
    audit.require(
        all(document.get(field) is False for field in FALSE_SCOPE_FIELDS),
        "review packet claims execution or admission authority",
    )
    _false_conditions(
        document.get("execution_conditions"),
        EXECUTION_CONDITIONS,
        "invalid execution conditions",
    )
    _false_conditions(
        document.get("admission_conditions"),
        ADMISSION_CONDITIONS,
        "invalid admission conditions",
    )
    policy = document.get("request_policy_for_review")
    _fields(
        policy,
        {
            "allow_redirects_ranges_retries_or_alternate_hosts",
            "concurrent_archive_requests",
            "full_response_status",
            "require_exact_body_length_and_sha256",
        },
        "invalid request review policy",
    )
    audit.require(
        policy
        == {
            "allow_redirects_ranges_retries_or_alternate_hosts": False,
            "concurrent_archive_requests": 1,
            "full_response_status": 200,
            "require_exact_body_length_and_sha256": True,
        },
        "request review policy is not the closed single-response policy",
    )
    pins = document.get("source_pins")
    _fields(pins, SOURCE_PINS, "invalid review source pins")
    audit.require(
        all(
            type(value) is str and audit.SHA256.fullmatch(value)
            for value in pins.values()
        )
        and document.get("historical_packet_preserved")
        == pins["cargo-archive-request-scope-v1.json"],
        "invalid review source lineage",
    )
    audit.require(
        all(
            type(document.get(field)) is str and audit.SHA256.fullmatch(document[field])
            for field in ("native_manifest_sha256", "native_lock_sha256")
        ),
        "invalid native input hashes",
    )


# bind declared counts and totals to the exact request partition
def _stage_scope(document, requests, excluded):
    scope = document.get("stage_scope")
    _fields(
        scope,
        {
            "compressed_body_bytes",
            "excluded_lock_only",
            "fixture_displayed",
            "largest_body_bytes",
            "locked",
            "modelled_pages_4096_bytes",
            "prepared",
            "prepared_only",
        },
        "invalid review stage scope",
    )
    displayed = sum(
        row.get("cohort") == "fixture_displayed" for row in document["requests"]
    )
    hidden = sum(row.get("cohort") == "prepared_only" for row in document["requests"])
    total = sum(request.body_bytes for request in requests)
    expected = {
        "compressed_body_bytes": total,
        "excluded_lock_only": len(excluded),
        "fixture_displayed": displayed,
        "largest_body_bytes": max(request.body_bytes for request in requests),
        "locked": len(requests) + len(excluded),
        "modelled_pages_4096_bytes": sum(
            (request.body_bytes + 4095) // 4096 * 4096 for request in requests
        ),
        "prepared": len(requests),
        "prepared_only": hidden,
    }
    audit.require(scope == expected, "review stage scope does not match requests")
    audit.require(total <= MAX_TOTAL_BYTES, "archive request byte budget exceeded")


# validate non-operational review annotations against the retained requests
def _review_annotations(document, request_rows, request_keys):
    delta = document.get("scope_delta")
    _fields(delta, {"absent", "added", "retained"}, "invalid review scope delta")
    added = _identity_pairs(delta.get("added"), "invalid added review identities")
    absent = _identity_pairs(delta.get("absent"), "invalid absent review identities")
    retained = delta.get("retained")
    audit.require(
        type(retained) is int
        and retained >= 0
        and retained + len(added) == len(request_keys)
        and set(added) <= set(request_keys)
        and set(absent).isdisjoint(request_keys),
        "review scope delta does not match requests",
    )
    observation = document.get("advisory_observation")
    _fields(
        observation,
        {
            "freshness_or_clearance_established",
            "new_prepared_query_roles",
            "retained_prepared_query_roles",
            "timestamps_utc",
        },
        "invalid advisory observation",
    )
    timestamps = observation.get("timestamps_utc")
    audit.require(
        observation.get("freshness_or_clearance_established") is False
        and observation.get("new_prepared_query_roles") == len(added)
        and observation.get("retained_prepared_query_roles") == retained
        and type(timestamps) is list
        and len(timestamps) == 2
        and all(type(value) is str and value for value in timestamps),
        "advisory observation does not match review scope",
    )
    _review_holds(document.get("review_holds"), request_rows, request_keys)


# preserve every declaration hold and validate advisory hold references
def _review_holds(holds, request_rows, request_keys):
    _fields(
        holds,
        {
            "advisories",
            "license_declarations",
            "rust_version_above_toolchain",
            "undeclared_rust_version",
        },
        "invalid review holds",
    )
    by_key = {(row["name"], row["version"]): row for row in request_rows}
    expected_license = tuple(
        (row["name"], row["version"], row["license_class"])
        for row in request_rows
        if row["license_class"] != "listed_license_option"
    )
    expected_missing = tuple(
        (row["name"], row["version"])
        for row in request_rows
        if row["rust_version_declaration"] is None
    )
    license_rows = holds.get("license_declarations")
    missing_rows = holds.get("undeclared_rust_version")
    audit.require(
        type(license_rows) is list and type(missing_rows) is list,
        "invalid declaration holds",
    )
    normalized_license = []
    # validate each declaration hold without coercing malformed rows
    for row in license_rows:
        audit.require(type(row) is list and len(row) == 3, "invalid license hold")
        _package_key(row[0], row[1])
        audit.require(row[2] in LICENSE_CLASSES, "invalid license hold class")
        normalized_license.append(tuple(row))
    normalized_missing = []
    # validate each missing-floor hold without coercing malformed rows
    for row in missing_rows:
        audit.require(type(row) is list and len(row) == 2, "invalid Rust floor gap")
        normalized_missing.append(_package_key(*row))
    audit.require(
        tuple(normalized_license) == expected_license
        and tuple(normalized_missing) == expected_missing,
        "declaration holds do not match requests",
    )
    advisories = holds.get("advisories")
    audit.require(type(advisories) is list, "invalid advisory holds")
    advisory_rows = []
    # bind each advisory hold to one exact request and cohort
    for row in advisories:
        audit.require(type(row) is list and len(row) == 4, "invalid advisory hold")
        key = _package_key(row[0], row[1])
        audit.require(
            key in by_key
            and type(row[2]) is str
            and bool(row[2])
            and row[3] == by_key[key]["cohort"],
            "advisory hold does not match a request",
        )
        advisory_rows.append(tuple(row))
    audit.require(
        advisory_rows == sorted(set(advisory_rows)), "unsorted advisory holds"
    )
    above = holds.get("rust_version_above_toolchain")
    audit.require(type(above) is list, "invalid Rust floor holds")
    above_rows = []
    # bind each compiler-floor hold to its exact declared request value
    for row in above:
        audit.require(type(row) is list and len(row) == 3, "invalid Rust floor hold")
        key = _package_key(row[0], row[1])
        audit.require(
            key in by_key and row[2] == by_key[key]["rust_version_declaration"],
            "Rust floor hold does not match a request",
        )
        above_rows.append(tuple(row))
    audit.require(above_rows == sorted(set(above_rows)), "unsorted Rust floor holds")
    audit.require(set(by_key) == set(request_keys), "ambiguous request review metadata")


# parse immutable review bytes without performing I/O or granting authority
def parse_review(raw: bytes, expected_sha256: str) -> ReviewScope:
    audit.require(
        type(raw) is bytes and 0 < len(raw) <= audit.MAX_METADATA_INPUT,
        "invalid current provider review bytes",
    )
    audit.require(
        type(expected_sha256) is str and audit.SHA256.fullmatch(expected_sha256),
        "invalid expected review checksum",
    )
    review_sha256 = hashlib.sha256(raw).hexdigest()
    audit.require(review_sha256 == expected_sha256, "current provider review changed")
    try:
        document = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique_object)
    except (RecursionError, UnicodeError, json.JSONDecodeError) as error:
        raise ValueError("invalid current provider review JSON") from error
    _review_boundary(document)
    rows = document.get("requests")
    audit.require(
        type(rows) is list and 0 < len(rows) <= MAX_REQUESTS,
        "invalid archive request count",
    )
    requests = tuple(_request(row) for row in rows)
    request_keys = tuple((request.name, request.version) for request in requests)
    audit.require(
        request_keys == tuple(sorted(set(request_keys)))
        and len({request.filename for request in requests}) == len(requests),
        "unsorted, duplicate or ambiguous archive requests",
    )
    excluded = _excluded(document.get("excluded_lock_only"))
    excluded_keys = {(name, version) for name, version, _checksum in excluded}
    audit.require(
        excluded_keys.isdisjoint(request_keys)
        and len(requests) + len(excluded) <= MAX_REQUESTS,
        "archive request and exclusion groups overlap or exceed the bound",
    )
    # freeze the retained packet's published cohort while allowing bounded fixtures
    if review_sha256 == CURRENT_REVIEW_SHA256:
        audit.require(
            len(requests) == 224 and len(excluded) == 61,
            "current provider cohort count drift",
        )
    _stage_scope(document, requests, excluded)
    _review_annotations(document, rows, request_keys)
    return ReviewScope(
        requests,
        excluded,
        document["native_manifest_sha256"],
        document["native_lock_sha256"],
        review_sha256,
    )


# revalidate directly constructed typed scopes without collapsing duplicate rows
def _scope_inputs(review):
    audit.require(type(review) is ReviewScope, "invalid review scope")
    audit.require(
        type(review.requests) is tuple
        and 0 < len(review.requests) <= MAX_REQUESTS
        and type(review.excluded) is tuple
        and len(review.requests) + len(review.excluded) <= MAX_REQUESTS,
        "invalid typed review partition",
    )
    audit.require(
        all(
            type(value) is str and audit.SHA256.fullmatch(value)
            for value in (
                review.manifest_sha256,
                review.lock_sha256,
                review.review_sha256,
            )
        ),
        "invalid typed review hashes",
    )
    expected = {}
    total = 0
    request_keys = []
    filenames = set()
    # preserve every explicit request after repeating its transport invariants
    for request in review.requests:
        audit.require(type(request) is ArchiveRequest, "invalid typed archive request")
        key = _package_key(request.name, request.version)
        filename = f"{request.name}-{request.version}.crate"
        url = f"{CDN}/{request.name}/{quote(filename, safe='-_.')}"
        audit.require(
            request.filename == filename
            and request.url == url
            and type(request.sha256) is str
            and audit.SHA256.fullmatch(request.sha256)
            and type(request.body_bytes) is int
            and 0 < request.body_bytes <= MAX_ARCHIVE_BYTES,
            "invalid typed archive request fields",
        )
        audit.require(
            key not in expected and filename not in filenames,
            "duplicate typed archive request",
        )
        expected[key] = request.sha256
        request_keys.append(key)
        filenames.add(filename)
        total += request.body_bytes
    audit.require(
        request_keys == sorted(request_keys) and total <= MAX_TOTAL_BYTES,
        "unsorted typed requests or byte budget exceeded",
    )
    excluded_rows = []
    # preserve every explicit exclusion without permitting request overlap
    for row in review.excluded:
        audit.require(type(row) is tuple and len(row) == 3, "invalid typed exclusion")
        key = _package_key(row[0], row[1])
        checksum = row[2]
        audit.require(
            type(checksum) is str
            and audit.SHA256.fullmatch(checksum)
            and key not in expected,
            "invalid or overlapping typed exclusion",
        )
        expected[key] = checksum
        excluded_rows.append(row)
    audit.require(
        excluded_rows == sorted(set(excluded_rows)),
        "unsorted or duplicate typed exclusions",
    )
    return expected


# bind exact manifest and v4 lock bytes to the complete reviewed partition
def bind_lock(review: ReviewScope, manifest: bytes, lock: bytes) -> LockedScope:
    expected = _scope_inputs(review)
    audit.require(
        type(manifest) is bytes
        and 0 < len(manifest) <= audit.MAX_METADATA_INPUT
        and type(lock) is bytes
        and 0 < len(lock) <= audit.MAX_METADATA_INPUT,
        "invalid Cargo input bytes",
    )
    audit.require(
        hashlib.sha256(manifest).hexdigest() == review.manifest_sha256
        and hashlib.sha256(lock).hexdigest() == review.lock_sha256,
        "Cargo manifest or lock changed",
    )
    root, indexed = audit.locked_packages(manifest, lock)
    locked = {key: checksum for key, checksum in indexed.items() if key != root}
    audit.require(locked == expected, "review partition does not match Cargo.lock")
    return LockedScope(review, manifest, lock)
