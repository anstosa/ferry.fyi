#!/usr/bin/env python3
"""Bind a fresh paid OPTIONS replay to the held P2 route inventory."""

import argparse
import hashlib
import json
import os
import re
import stat
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = "tests/fixtures/backend-operations/inventory.json"
CANONICAL = "shared/contracts/backendOperations.ts"
PUBLIC_CONTRACT = "shared/contracts/publicApiOperations.ts"
COVERAGE = "docs/backend-inventory/operation-coverage.json"
STATIC_BINDING = ".omx/performance/backend/rust-rewrite-20261113/p2/current-static-query-binding-v1.json"
ORACLE = "rust/src/http/paid_fallback_node_oracle.cjs"
WIRE = "rust/src/http/paid_fallback_wire_rows.tsv"
TOOL_SOURCES = (
    "rust/tools/paid_options_inventory_binding.py",
    "rust/tools/check_paid_options_inventory.bash",
    "rust/tools/test_paid_options_inventory_binding.py",
)
VERSION = "p2-82b4401fd3f6f950ad74850ed7925a15f5e51d65efe8475b6746d9497f608680"
RECOMMEND = "/api/sailing-recommendations"
ADDRESS = RECOMMEND + "/address-suggestions"
V2_ID = "http.api-sailing-recommendations.post.api-sailing-recommendations-v2"
API = "server/controllers/api/index.ts"
SAILING = "server/controllers/api/sailingRecommendations.ts"
SUGGEST = "server/controllers/api/addressSuggestions.ts"
ROUTE_SOURCES = (
    "server/server.ts",
    API,
    SAILING,
    SUGGEST,
    "server/lib/httpApiPolicy.ts",
    "server/lib/httpCachePolicy.ts",
    PUBLIC_CONTRACT,
)
PINS = {
    MANIFEST: "ca1d16a2c473f6316240face62cde823f4b79d596ef309138217191342395f58",
    CANONICAL: "132a4ac6e10a581e74f182dfde564ebb98a528b744ed4ae056e983a84d3cf591",
    COVERAGE: "3a73265668b3783057f432065f2f8d475ee5bf2797d8c04a2775ee03380d5352",
    STATIC_BINDING: "3e76043b7c6cc4de11a98face52fa7756f2759e47001fda1fb4a2b02a4b6b32b",
    ORACLE: "20d6b53fcb696de51d2170616d5c5e64db7b0e2e7b162f467370f6890fcae1f9",
    WIRE: "aaf597cd9780830e6e1391650550e4b9670908e180f73251828a714c64a94cd6",
    "package.json": "920f65116db4c9327a09bdf6b24c723ae34bdb5a85b73d641601d3294f1796f0",
    "tsconfig.json": "cc31850c8d66ea835b686fa798a55f85af7b9e55f88ba26640b1f4908dddf1ec",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "shared/lib/sailingRecommendationResponse.ts": "b3fff7b42bab5c17913bdea25668b058bf9dc66868140bfbb5bed81f342af750",
    "node_modules/express/index.js": "4d2f5afc192178c5b0dc418d2da5826d52a8b6998771b011aede7fdba9118140",
    "node_modules/router/index.js": "fcc39d49329e5701e3fbd195060834398434b8e136a59949a654f6f402f6e31b",
    "node_modules/cors/lib/index.js": "ea5c1ee247ad5204dad41a86326197d9d85a3bc46e8c9078cc4f1f323a828697",
    "node_modules/body-parser/lib/types/json.js": "ae364afecbc19e0b13b8a177498d773f325f550b025314d1720fcee4d14e39b0",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
}

# The public registry owns the first two POSTs; the v5 manifest owns the v2 alias.
ROUTES = (
    (
        "recommendSailing",
        RECOMMEND,
        SAILING,
        "createSailingRecommendationRouter",
        50,
        (
            "options-root-no-origin",
            "options-root-slash-no-origin",
            "options-root-double-slash-no-origin",
        ),
    ),
    (
        "suggestStartingAddress",
        ADDRESS,
        SUGGEST,
        "createAddressSuggestionRouter",
        33,
        (
            "options-address-no-origin",
            "options-address-case-query-slash-no-origin",
            "options-address-double-slash-no-origin",
        ),
    ),
    (
        V2_ID,
        RECOMMEND + "/v2",
        SAILING,
        "createSailingRecommendationRouter",
        50,
        ("options-v2-no-origin", "options-v2-case-query-slash-no-origin"),
    ),
)
AUTO = {case: path for _, path, _, _, _, cases in ROUTES for case in cases}
PAST = {
    "unknown-post-allowed",
    "address-head-allowed",
    "address-head-blocked",
    "unknown-post-blocked",
}
OTHER = {
    "options-root-trusted-origin": (204, "cors-terminal"),
    "options-address-trusted-origin": (204, "cors-terminal"),
    "options-root-untrusted-origin": (403, "origin-denial"),
    "options-address-untrusted-origin": (403, "origin-denial"),
    "options-root-malformed-json": (400, "parser-error"),
    "options-v2-descendant-no-origin": (404, "unregistered-descendant"),
    "options-address-descendant-no-origin": (404, "unregistered-descendant"),
    "options-root-minute-blocked-parsed-mode": (429, "minute-denial"),
    "options-address-minute-blocked": (429, "minute-denial"),
    "options-address-double-slash-minute-blocked": (429, "minute-denial"),
    "post-root-minute-blocked-before-daily-provider": (429, "post-control"),
    "post-address-minute-blocked-before-daily-provider": (429, "post-control"),
}
MINUTE = "json,cors,wrap,sensitive,paid-origin,minute:paid-provider"
MINUTE_POLICY = '"paid-provider"; q=15; w=60; pk=:MDAwMDAwMDAwMDAw:'
MAX_REPLAY = 16_384
MAX_INPUT = 16 * 1024 * 1024
WIRE_FIELDS = (
    "caseId",
    "status",
    "body",
    "cacheControl",
    "allowOrigin",
    "robots",
    "rate",
    "policy",
    "retryAfter",
    "contentType",
    "contentLength",
    "etag",
    "trace",
)


def require(condition: bool, error: str) -> None:
    """Reject stale or structurally inconsistent evidence."""
    if not condition:  # keep failures specific without emitting fixture contents
        raise ValueError(error)


def digest(data: bytes) -> str:
    """Return a stable identity for raw bytes."""
    return hashlib.sha256(data).hexdigest()


def read_input(root: Path, relative: str) -> bytes:
    """Read a regular input leaf once and refuse descriptor drift."""
    try:  # reject symlink and special leaves without blocking on them
        descriptor = os.open(
            root / relative, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
        )
    except OSError:
        raise ValueError(f"unreadable input: {relative}") from None
    with os.fdopen(descriptor, "rb") as stream:
        before = os.fstat(stream.fileno())
        require(
            stat.S_ISREG(before.st_mode) and before.st_size <= MAX_INPUT,
            f"invalid input: {relative}",
        )
        data = stream.read(MAX_INPUT + 1)
        after = os.fstat(stream.fileno())
    # ignore access time updates caused by the read itself
    require(
        len(data) == before.st_size == after.st_size
        and before.st_mtime_ns == after.st_mtime_ns
        and before.st_ctime_ns == after.st_ctime_ns,
        f"input changed during read: {relative}",
    )
    return data


def stage_inputs(root: Path, destination: Path) -> None:
    """Copy just the sealed project inputs into the private replay scratch."""
    destination.mkdir(mode=0o700)
    # installed dependencies stay read-only and are not claimed as a full byte closure
    paths = {path for path in PINS if not path.startswith("node_modules/")}
    for relative in sorted(paths | set(ROUTE_SOURCES) | set(TOOL_SOURCES)):
        contents = read_input(root, relative)
        target = destination / relative
        target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        target.write_bytes(contents)
        target.chmod(0o400)
    (destination / "node_modules").symlink_to(
        root / "node_modules", target_is_directory=True
    )


def parse_replay(replay: bytes) -> dict:
    """Reject sentinel results and prove the paid automatic responses and controls."""
    require(
        len(replay) <= MAX_REPLAY and replay.endswith(b"\n"), "invalid replay bounds"
    )
    rows = {}
    # bind each observed row to its one fixed case identity
    for line in replay.decode("ascii").splitlines():
        values = line.split("\t")
        require(len(values) == len(WIRE_FIELDS), "invalid replay columns")
        row = dict(zip(WIRE_FIELDS, values, strict=True))
        case = row["caseId"]
        require(case not in rows, "duplicate replay case")
        rows[case] = row
    require(set(rows) == PAST | set(AUTO) | set(OTHER), "unexpected replay case set")
    # only a direct Allow response can be associated with a registration
    for case, path in AUTO.items():
        row = rows[case]
        require(
            row["status"] == "200"
            and row["body"] == "POST"
            and row["trace"] == MINUTE + ",allow:POST"
            and row["rate"] == '"paid-provider"; r=14; t=60'
            and row["policy"] == MINUTE_POLICY
            and row["allowOrigin"] == "-"
            and row["retryAfter"] == "-"
            and row["contentType"] == "text/plain"
            and row["contentLength"] == "4"
            and row["etag"] == "-",
            f"{case}: expected observed automatic response",
        )
        require(
            row["robots"] == ("noindex, noarchive" if path == ADDRESS else "-"),
            f"{case}: invalid router privacy",
        )
    # protect the first owner and distinguish the admitted 404 from a selected route
    for case, (status, classification) in OTHER.items():
        row = rows[case]
        trace = row["trace"]
        require(row["status"] == str(status), f"{case}: invalid terminal status")
        # establish exact terminal ownership rather than trusting an apparent status
        if classification == "parser-error":
            valid = trace == "json,api-error"
        elif classification == "cors-terminal":
            echo = "authorization" if "address" in case else "content-type"
            valid = (
                trace
                == "json,cors,cors-methods:DELETE,GET,HEAD,OPTIONS,POST,PUT,"
                f"cors-headers:{echo},vary:Origin, Access-Control-Request-Headers"
                and row["contentLength"] == "0"
            )
        elif classification == "origin-denial":
            valid = (
                trace == "json,cors,wrap,sensitive,cors-methods:-,cors-headers:-,vary:-"
            )
        elif classification == "unregistered-descendant":
            valid = (
                trace == MINUTE + ",not-found,allow:-"
                and row["rate"] == '"paid-provider"; r=14; t=60'
                and row["policy"] == MINUTE_POLICY
            )
        else:
            valid = (
                trace == MINUTE
                and row["retryAfter"] == "60"
                and row["rate"] == '"paid-provider"; r=0; t=60'
                and row["policy"] == MINUTE_POLICY
            )
        # prove that earlier terminals did not attach an outer limiter response
        if status in {204, 400, 403}:
            valid = valid and all(
                row[name] == "-" for name in ("rate", "policy", "retryAfter")
            )
        require(valid, f"{case}: invalid terminal owner")
    return rows


def registrations(manifest: dict, rows: dict) -> list[dict]:
    """Join the three disjoint registration identities against the v5 manifest."""
    discovered = manifest["sourceDiscovery"]["expressRegistrations"]
    public = manifest["operationCoverage"]["operations"]
    backend = [
        row
        for row in manifest["httpOperations"]
        if row["path"] == RECOMMEND or row["path"].startswith(RECOMMEND + "/")
    ]
    require([row["id"] for row in backend] == [V2_ID], "paid backend registry drift")
    require(
        {
            key
            for key, row in public.items()
            if row.get("inputDescriptor", {}).get("rateClass") == "paid-provider"
        }
        == {"recommendSailing", "suggestStartingAddress"},
        "paid public registry drift",
    )
    mount_paths = [[ADDRESS.removeprefix("/api")], [RECOMMEND.removeprefix("/api")]]
    # both source API mounts must retain their specific-to-general precedence
    mounts = [
        row
        for row in discovered
        if row["source"] == API
        and row["receiver"] == "apiRouter"
        and row["method"] == "USE"
        and row["paths"] in mount_paths
    ]
    require([row["paths"] for row in mounts] == mount_paths, "paid API mount drift")
    result = []
    # link observed automatic OPTIONS without inheriting the POST effects or changing its methods
    for original, path, source, factory, line, cases in ROUTES:
        declared = [
            item
            for item in discovered
            if item["source"] == source
            and item["functionName"] == factory
            and item["method"] == "POST"
        ]
        local_paths = ["/"] if source == SUGGEST else ["/", "/v2"]
        require(
            len(declared) == 1
            and declared[0]["line"] == line
            and declared[0]["paths"] == local_paths
            and declared[0]["environment"] == "all",
            f"{original}: installed declaration drift",
        )
        anchor = f"{source}:{factory}@{line}"
        if original == V2_ID:  # the undocumented alias is owned by the backend manifest
            row = backend[0]
            require(
                row["source"] == anchor
                and row["path"] == path
                and row["methods"] == ["POST"],
                f"{original}: backend identity drift",
            )
            authority = CANONICAL
        else:  # the two public registrations are projected from publicApiOperations
            row = public[original]
            descriptor = row["inputDescriptor"]
            require(
                row["currentImplementation"]["source"] == anchor
                and descriptor["path"] == path
                and descriptor["effectiveMethods"] == ["POST"],
                f"{original}: public identity drift",
            )
            authority = PUBLIC_CONTRACT
        coverage = public[original]
        descriptor = coverage["inputDescriptor"]
        require(
            coverage["id"] == original
            and descriptor["path"] == path
            and descriptor["effectiveMethods"] == ["POST"]
            and descriptor["implicitHead"] is False
            and coverage["currentImplementation"]["source"] == anchor,
            f"{original}: canonical coverage drift",
        )
        result.append(
            {
                "dispatch": "express-router-automatic-options",
                "id": f"{original}.candidate-options",
                "methods": ["OPTIONS"],
                "originalRegistrationAuthority": authority,
                "originalRegistrationId": original,
                "path": path,
                "registrationSource": anchor,
                "registrationHandlerHash": declared[0]["handlerExpressionsSha256"],
                "registeredOperation": {
                    "methods": descriptor["effectiveMethods"],
                    "implicitHead": descriptor["implicitHead"],
                    "owner": coverage["currentOwner"],
                    "status": coverage["currentStatus"],
                    "effectScope": coverage["effectScope"],
                },
                "status": "candidate-not-adopted",
                "evidenceCaseIds": list(cases),
                "admittedRobots": rows[cases[0]]["robots"],
            }
        )
    return result


def verify_v2_contract(contract: bytes, manifest: dict) -> None:
    """Verify the canonical generated row rather than treating its JSON copy as authority."""
    text = contract.decode("utf-8")
    blocks = [block for block in text.split("\n  },\n") if f'id: "{V2_ID}",' in block]
    require(len(blocks) == 1, "canonical v2 declaration missing or duplicated")
    row = manifest["operationCoverage"]["operations"][V2_ID]
    expected = row["currentImplementation"]
    chain = re.search(r"handlerChain: \[(.*?)\]", blocks[0], re.DOTALL)
    require(
        'methods: ["POST"],' in blocks[0]
        and f'path: "{RECOMMEND}/v2",' in blocks[0]
        and f'"{expected["source"]}",' in blocks[0]
        and chain is not None
        and re.findall(r'"(sha256:[0-9a-f]{64})"', chain[1])
        == expected["handlerChain"],
        "canonical v2 implementation differs from held coverage",
    )


def bind_inputs(root: Path) -> tuple[dict, dict, bytes]:
    """Authenticate the held inputs before either replay or detached projection."""
    checked = {}
    # validate every retained identity before interpreting an authority
    for relative, expected in PINS.items():
        data = read_input(root, relative)
        require(digest(data) == expected, f"pinned input drift: {relative}")
        if relative in (MANIFEST, CANONICAL, COVERAGE, STATIC_BINDING, WIRE):
            # retain only the exact evidence bytes needed below
            checked[relative] = data
    manifest = json.loads(checked[MANIFEST])
    require(
        manifest["formatVersion"] == "ferry-fyi-backend-operations-v5"
        and manifest["manifestVersion"] == VERSION == "p2-" + manifest["semanticHash"]
        and manifest["operationCoverage"]["manifestVersion"] == VERSION
        and VERSION.encode("ascii") in checked[CANONICAL],
        "invalid canonical binding",
    )
    require(
        json.loads(checked[COVERAGE]) == manifest["operationCoverage"],
        "canonical coverage file differs",
    )
    verify_v2_contract(checked[CANONICAL], manifest)
    held = json.loads(checked[STATIC_BINDING])
    held_hashes = {item["path"]: item["sha256"] for item in held["static_inputs"]}
    require(
        held["operation_manifest_id"] == VERSION
        and held["execution_authorized"] is False
        and held["p2_complete"] is False
        and all(
            held_hashes.get(path) == PINS[path]
            for path in (MANIFEST, COVERAGE, CANONICAL)
        ),
        "invalid held P2 lineage",
    )
    composition = {
        row["path"]: row["sha256"]
        for row in manifest["sourceDiscovery"]["compositionSources"]
    }
    source_hashes = {}
    # require live checkout source bytes, not only hash-shaped manifest fields
    for relative in ROUTE_SOURCES:
        actual = digest(read_input(root, relative))
        require(
            actual == composition.get(relative), f"canonical source drift: {relative}"
        )
        source_hashes[relative] = actual
    require(
        manifest["publicApiAuthority"]["source"]
        == PUBLIC_CONTRACT + ":publicApiOperations"
        and manifest["publicApiAuthority"]["sourceSha256"]
        == source_hashes[PUBLIC_CONTRACT],
        "invalid public registration authority",
    )
    return manifest, source_hashes, checked[WIRE]


def project(root: Path, replay: bytes) -> dict:
    """Compose a detached evidence binding from exact sources and fresh replay bytes."""
    manifest, source_hashes, expected_replay = bind_inputs(root)
    require(replay == expected_replay, "fresh oracle replay differs")
    rows = parse_replay(replay)
    return {
        "schema": "ferry-p2-candidate-paid-options-binding-v1",
        "binding": {
            "manifestVersion": VERSION,
            "coverageHash": manifest["operationCoverage"]["coverageHash"],
            "canonicalHttpRows": len(manifest["httpOperations"]),
            "canonicalPublicRows": manifest["publicApiAuthority"]["count"],
            "inputHashes": PINS.copy(),
            "sourceHashes": source_hashes,
            "toolHashes": {
                path: digest(read_input(root, path)) for path in TOOL_SOURCES
            },
        },
        "candidateOperations": registrations(manifest, rows),
        "replay": {
            "rows": len(rows),
            "admittedRouterRows": len(AUTO),
            "minuteStore": "deterministic-inert-admission-and-refusal-fixture",
            "dependencyScope": "sampled installed files only; transitive execution closure not verified",
            "earlierOrFallbackControls": {
                case: {"status": status, "classification": classification}
                for case, (status, classification) in OTHER.items()
            },
            "postRouteEffects": "not-entered; daily and provider sentinels must remain unreachable",
        },
        "canonicalMutation": False,
        "executedDependencyClosureVerified": False,
        "executionAuthorized": False,
        "operationalAdmission": False,
        "runtimeAuthority": False,
        "runtimeParity": False,
        "p2Complete": False,
        "remainingRuntimeGates": [
            "nonpaid nested API auth/router and native/static/development runtime evidence",
            "reviewed controller and physical host/capacity/application/dependency evidence",
            "separately authorized disposable PostgreSQL validation",
        ],
    }


def main() -> None:
    """Read a bounded fresh replay from the isolated wrapper and emit candidate JSON."""
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--validate-inputs", action="store_true")
    mode.add_argument("--stage", type=Path)
    args = parser.parse_args()
    # explicit internal staging mode runs only in the wrapper's private scratch
    if args.stage is not None:
        stage_inputs(ROOT, args.stage)
        return
    if args.validate_inputs:  # fail closed before the oracle can run
        bind_inputs(ROOT)
        return
    replay = sys.stdin.buffer.read(MAX_REPLAY + 1)
    print(json.dumps(project(ROOT, replay), indent=2, sort_keys=True))


if (
    __name__ == "__main__"
):  # permit source checks without running the command entry point
    main()
