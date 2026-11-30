"""Review supplied exact-byte fixture capture facts in a disjoint held dialect.

This codec performs no capture and cannot authenticate execution provenance.
"""

from __future__ import annotations

import hashlib
import json
import re
from types import ModuleType

from a0_clean_fixture_proposal import EVIDENCE

SCHEMA = "ferry-p2-a0-exact-byte-fixture-projection-review-v1"
STATUS = "fixture-projection-shape-reviewed"
MAX_ARTICLE = 65536
CANDIDATE_SHA = "dff6028d0e05dcc24425a6ee8329bc95e9765e1da5a61b8f26826ac859c6de64"
RETIRED_PREPARATION_SHA = (
    "23f7df200104490568084adc286ef0e3de2758f7c1636ee8dcbb35ee6f7d3748"
)
U64 = 2**64 - 1
SHA = re.compile(r"[0-9a-f]{64}\Z")
SOURCES = (
    (
        "compiled-default-a0-installed-contract-v1/installed_article.py",
        "1ff09632f026affec7eaf156c842b0cd33d883d366d32b1027db56b472b2ead7",
    ),
    (
        "compiled-default-a0-review-v1/projection.py",
        "e8e23cae22181420ef6e39d519684478e3922fcc5b4b80a9ab426fd31e55926a",
    ),
    (
        "compiled-default-a0-article-v1/fixture_article.py",
        "7f32e2a5ab0d8ace4aa24be597483bcc26ff5a6ed9fcca746f9d0c4978b67a2f",
    ),
)
OBJECTS = {
    "main": (
        "322130b6d17329b000fbc2a8f928110be5f4ee607753556d7346692d97cd30de",
        48037672,
    ),
    "pt-interp": (
        "c0b20d6e1ced12abfe0b1ef2b5b68017950beaaea3df69eb6949d73e0ecf7b40",
        254864,
    ),
    "dt-needed": (
        "9941dc28e68bc5fd788d9cd024c69e68c791d63799e7538a97b6040dd9f50fb6",
        2190608,
    ),
}
NEGATIVES = {
    "installed_host_attestation": False,
    "installed_path_attested": False,
    "installed_revision": False,
    "signed_source_authenticity_verified": False,
    "actual_capture_provenance_verified": False,
    "compiled_defaults_equivalent": False,
    "whole_host_cap_verified": False,
    "authority": False,
    "a0_ready": False,
}


# load only the exact frozen validators from their fixed repository artifacts
def validators() -> tuple[ModuleType, ModuleType, ModuleType]:
    modules = []
    # bind all reviewed source bytes before loading definitions
    pinned = []
    for path, expected in SOURCES:
        with (EVIDENCE / path).open("rb") as stream:
            raw = stream.read(65537)
        # reject altered or oversized predecessor definitions
        if len(raw) > 65536 or hashlib.sha256(raw).hexdigest() != expected:
            raise ValueError("frozen validator differs")
        pinned.append(raw)
    # compile only the reviewed pure definitions, not external input
    for index, raw in enumerate(pinned):
        module = ModuleType(f"fixture_review_{index}")
        exec(compile(raw, module.__name__, "exec", dont_inherit=True), module.__dict__)  # noqa: S102 - exact pinned definitions
        modules.append(module)
    return tuple(modules)


# require closed independent evidence maps, never article-defined authority
def fields(value: object, expected: set[str]) -> dict:
    # reject unknown or omitted facts
    if type(value) is not dict or value.keys() != expected:
        raise ValueError("fixture fact shape differs")
    return value


# require canonical opaque identities
def digest(value: object) -> str:
    # reject non-string or malformed identity
    if type(value) is not str or not SHA.fullmatch(value):
        raise ValueError("fixture identity differs")
    return value


# validate strict finite monotonic values
def uint(value: object) -> int:
    # bool is not a clock value
    if type(value) is not int or not 0 <= value <= U64:
        raise ValueError("fixture timing differs")
    return value


# serialize finite canonical metadata without retaining raw stream bytes
def canonical(value: dict) -> bytes:
    return json.dumps(
        value,
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=False,
        allow_nan=False,
    ).encode("utf-8")


# compare fresh supplied same-run custody to the exact historical object set
def custody(value: object, run: str, timing: dict) -> dict:
    facts = fields(
        value,
        {"run_sha256", "opened_ns", "retired_ns", "objects", "all_objects_retired"},
    )
    opened = uint(facts["opened_ns"])
    retired = uint(facts["retired_ns"])
    # require overlapping held custody and retirement inside the actual capture window
    if (
        facts["run_sha256"] != run
        or facts["all_objects_retired"] is not True
        or not opened
        <= timing["started_monotonic_ns"]
        < timing["terminal_monotonic_ns"]
        <= retired
        <= timing["completed_monotonic_ns"]
    ):
        raise ValueError("fixture custody window differs")
    rows = facts["objects"]
    # require exactly every target object, not the prior retired staging receipt
    if type(rows) is not list or len(rows) != len(OBJECTS):
        raise ValueError("fixture object inventory differs")
    normalized = {}
    # compare independent opening and closing content identities
    for row in rows:
        item = fields(
            row,
            {
                "role",
                "sha256",
                "size_bytes",
                "opening_identity_sha256",
                "closing_identity_sha256",
                "source_bookends_sha256",
            },
        )
        role = item["role"]
        # reject duplicates, unknown dependencies, changed digest or extent
        if (
            type(role) is not str
            or role not in OBJECTS
            or role in normalized
            or (item["sha256"], uint(item["size_bytes"])) != OBJECTS[role]
        ):
            raise ValueError("fixture object differs")
        opening = digest(item["opening_identity_sha256"])
        # require exact opening/closing identity agreement
        if digest(item["closing_identity_sha256"]) != opening:
            raise ValueError("fixture object drift")
        digest(item["source_bookends_sha256"])
        normalized[role] = item.copy()
    # independent copies must not alias the same held object identity
    if len({row["opening_identity_sha256"] for row in normalized.values()}) != len(
        OBJECTS
    ):
        raise ValueError("fixture object identity collision")
    return {
        "run_sha256": run,
        "opened_ns": opened,
        "retired_ns": retired,
        "objects": [normalized[role] for role in OBJECTS],
        "all_objects_retired": True,
    }


# construct the distinct nonauthorizing dialect from independently supplied shapes
def encode(facts: dict, stdout: bytes, expected_launch_sha256: str) -> bytes:
    wire, projector, checker = validators()
    facts = fields(
        facts,
        {
            "scope",
            "run_sha256",
            "launch_contract_sha256",
            "custody",
            "process",
            "streams",
        },
    )
    run = digest(facts["run_sha256"])
    # a retired preparation or manifest hash is not a new run identity
    if run in {CANDIDATE_SHA, RETIRED_PREPARATION_SHA}:
        raise ValueError("fixture run identity is historical")
    # an expected launch pin must come from outside the article under review
    if facts["scope"] != "independent-exact-byte-fixture" or digest(
        facts["launch_contract_sha256"]
    ) != digest(expected_launch_sha256):
        raise ValueError("fixture launch binding differs")
    process = wire._process(facts["process"])
    streams = wire._streams(facts["streams"])
    # independently bind actual supplied stdout length and digest before projection
    if (
        type(stdout) is not bytes
        or len(stdout) != streams["stdout"]["size_bytes"]
        or hashlib.sha256(stdout).hexdigest() != streams["stdout"]["sha256"]
    ):
        raise ValueError("fixture stream binding differs")
    projection = projector.project_defaults(stdout)
    # reject held parsing or inconsistent catalog structure
    if type(projection) is not dict:
        raise ValueError("fixture projection rejected")
    normalized = checker._projection(projection)
    article = {
        "schema": SCHEMA,
        "status": STATUS,
        "scope": facts["scope"],
        "authority": False,
        "a0_ready": False,
        "candidate_manifest_sha256": CANDIDATE_SHA,
        "retired_preparation_sha256": RETIRED_PREPARATION_SHA,
        "candidate_architecture": "x86_64",
        "validator_source_sha256": {name: sha for name, sha in SOURCES},
        "run_sha256": run,
        "launch_contract_sha256": expected_launch_sha256,
        "custody": custody(facts["custody"], run, process["timing"]),
        "process": process,
        "streams": streams,
        "compiled_projection": normalized,
        "limitations": NEGATIVES.copy(),
    }
    article["article_sha256"] = hashlib.sha256(canonical(article)).hexdigest()
    raw = canonical(article)
    # preserve the original bounded article retention ceiling
    if len(raw) > MAX_ARTICLE:
        raise ValueError("fixture review article exceeds ceiling")
    return raw


# review a canonical exact-byte fixture article against separate supplied facts
def review(raw: bytes, facts: dict, stdout: bytes, expected_launch_sha256: str) -> dict:
    # exact reconstruction rejects alternate dialects, forged fields and noncanonical bytes
    if (
        type(raw) is not bytes
        or len(raw) > MAX_ARTICLE
        or raw != encode(facts, stdout, expected_launch_sha256)
    ):
        raise ValueError("fixture review article differs")
    return {
        "schema": SCHEMA,
        "status": STATUS,
        "reviewed_wire_sha256": hashlib.sha256(raw).hexdigest(),
        "reviewed_wire_bytes": len(raw),
        **NEGATIVES,
    }


# no actual execution or publication entrypoint exists
if __name__ == "__main__":
    raise SystemExit("held: supplied fixture article shape only")
