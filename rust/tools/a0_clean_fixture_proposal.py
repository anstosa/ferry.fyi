"""Describe a new independent A0 fixture from frozen metadata only.

No host inspection, source-body acquisition, provisioning, or execution.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path, PurePosixPath

import a0_package_layout_evidence as previous

EVIDENCE = (
    Path(__file__).resolve().parents[2]
    / ".omx/performance/backend/rust-rewrite-20261113/p2"
)
PINS = {
    "compiled-default-a0-launch-review-v1/held-parent-physical-request-v1.json": previous.HELD_REQUEST_SHA256,
    "compiled-default-a0-runtime-closure-v1/runtime-model-v1.json": "3a0c354296e91ddcf21700724c3049aecb66dc74b36f74768480e7d290af97eb",
    "compiled-default-a0-installed-composed-v1/installed-content-receipt.json": "82a78600ad4e0e43112130d51a6f9b08b831816a1ab1b74b26ad43eb4fda4349",
    "a0-package-layout-public-provenance-v1.json": previous.PUBLISHED_RECEIPT_SHA256,
}
MAIN_MAX_BYTES = 128 * 1024 * 1024
OVERHEAD_BYTES = 64 * 1024 * 1024
PEAK_LIMIT_BYTES = 512 * 1024 * 1024


# describe a regular file inside the independent fixture only
def layout_row(path: str, source: dict) -> dict:
    return {
        "path": path,
        "source_candidate": source["path"],
        "sha256": source["expected_sha256"],
        "max_bytes": source["max_bytes"],
        "exact_bytes": source["exact_bytes"],
        "kind": "independent-regular-file",
    }


# check purely lexical fixture topology without resolving host paths
def validate_layout(rows: list[dict], selectors: list[str]) -> list[str]:
    paths = {row["path"] for row in rows}
    # require a unique destination for every regular file
    if len(paths) != len(rows):
        raise ValueError("duplicate fixture destination")
    dirs = set()
    # collect all directory ancestors from normalized absolute fixture paths
    for path in (*paths, *selectors):
        lexical = PurePosixPath(path)
        # reject ambiguous path spellings without filesystem traversal
        if (
            not lexical.is_absolute()
            or path.startswith("//")
            or str(lexical) != path
            or ".." in lexical.parts
            or path == "/"
        ):
            raise ValueError("invalid fixture path")
        # only file entries establish directories
        if path in paths:
            dirs.update(
                str(parent)
                for parent in lexical.parents
                if parent != PurePosixPath("/")
            )
    # reject file-directory conflicts or a present negative selector
    if paths & dirs or (paths | dirs) & set(selectors):
        raise ValueError("fixture destination conflicts with absence or directory")
    return sorted(dirs)


# require exact historical receipt bytes, not caller-supplied host observations
def proposal(receipts: dict[str, bytes]) -> dict:
    # reject missing or substituted evidence before interpretation
    if receipts.keys() != PINS.keys():
        raise ValueError("receipt inventory differs")
    # authenticate the entire frozen input set
    for name, expected in PINS.items():
        raw = receipts[name]
        # bound the offline receipt input
        if len(raw) > 65536 or hashlib.sha256(raw).hexdigest() != expected:
            raise ValueError(f"receipt differs: {name}")
    parent, runtime, main_receipt, _ = (json.loads(receipts[name]) for name in PINS)
    sources = {row["path"]: row for row in parent["physical_rows"]}
    # retain the previously accepted main digest without asserting current identity
    if runtime["main"]["sha256"] != main_receipt["sha256"]:
        raise ValueError("main digest differs")
    main_path = runtime["main"]["path"]
    sources[main_path] = {
        "path": main_path,
        "role": "target-main",
        "expected_sha256": main_receipt["sha256"],
        "exact_bytes": None,
        "max_bytes": MAIN_MAX_BYTES,
    }
    # describe independent fixture files using metadata only
    parent_layout = [layout_row(row["path"], row) for row in parent["physical_rows"]]
    # describe candidate target files without inspecting or executing them
    target_layout = [layout_row(main_path, sources[main_path])]
    # reconcile historical target candidate pins with canonical source metadata
    for row in runtime["exact_candidate_objects"]:
        source = sources[row["source"]]
        # require exact agreement between independent frozen receipts
        if (
            source["expected_sha256"] != row["sha256"]
            or source["exact_bytes"] != row["size"]
        ):
            raise ValueError("target candidate differs")
        target_layout.append(layout_row(row["sandbox_path"], source))
    # retain the historical alternate names as inert independent fixture entries
    aliases = parent["alias_rows"]
    directories = [
        row for row in aliases if row["proposed_physical_target"] not in sources
    ]
    # require the historical directory metadata to match the pinned inventory
    if len(directories) != 1:
        raise ValueError("unexpected historical directory inventory")
    # account for regular-file entries only inside the proposed independent root
    for row in aliases:
        # directory entries are handled as real directories, never as aliases
        if row in directories:
            continue
        parent_layout.append(
            layout_row(row["path"], sources[row["proposed_physical_target"]])
        )
    interpreter = runtime["exact_candidate_objects"][0]
    parent_layout.append(
        layout_row(interpreter["sandbox_path"], sources[interpreter["source"]])
    )
    selectors = sorted(row["path"] for row in parent["selector_rows"])
    parent_dirs = validate_layout(parent_layout, selectors)
    target_dirs = validate_layout(target_layout, [])
    parent_max = sum(row["max_bytes"] for row in parent_layout)
    target_max = sum(row["max_bytes"] for row in target_layout)
    source_max = sum(row["max_bytes"] for row in sources.values())
    peak = source_max + parent_max + target_max + OVERHEAD_BYTES
    # limit the proposed footprint before any separate admission
    if peak > PEAK_LIMIT_BYTES:
        raise ValueError("proposal exceeds peak envelope")
    return {
        "schema": "ferry-p2-a0-independent-clean-fixture-proposal-v1",
        "status": "held-metadata-only",
        "fixture_identity": "new-independent-fixture-not-installed-host",
        "source_pins": PINS.copy(),
        "historical_source_candidates": sorted(
            sources.values(), key=lambda row: row["path"]
        ),
        "parent_layout": sorted(parent_layout, key=lambda row: row["path"]),
        "parent_directories": parent_dirs,
        "target_layout": sorted(target_layout, key=lambda row: row["path"]),
        "target_directories": target_dirs,
        "parent_candidate_count": len(parent["physical_rows"]),
        "parent_negative_selectors": selectors,
        "parent_regular_file_copy_count": len(parent_layout)
        - len(parent["physical_rows"]),
        "target_candidate_count": 1 + len(runtime["exact_candidate_objects"]),
        "policy": {
            "independent_roots_required": True,
            "only_regular_files_and_directories": True,
            "no_symlinks_or_hardlinks": True,
            "no_installed_alias_traversal": True,
            "cannot_attest_installed_host": True,
            "fresh_host_budget_required": True,
            "separate_source_custody_and_review_required": True,
            "separate_execution_approval_required": True,
        },
        "previous_v5": {
            "terminal_key": previous.TERMINAL_KEY,
            "terminal_evidence_sha256": previous.TERMINAL_EVIDENCE_SHA256,
            "category": previous.OBSERVATION_CATEGORY,
            "permanently_spent": True,
        },
        "bytes": {
            "candidate_source_max": source_max,
            "parent_fixture_max": parent_max,
            "target_fixture_max": target_max,
            "proposed_overhead": OVERHEAD_BYTES,
            "proposed_peak": peak,
            "proposal_peak_limit": PEAK_LIMIT_BYTES,
            "retained_binary_bytes": 0,
            "whole_host_docker_containerd_cap": 640 * 1024**3,
        },
        "fixture_provisioned": False,
        "physical_sources_verified": False,
        "whole_host_cap_verified": False,
        "host_alias_followed": False,
        "host_alias_modified": False,
        "authority": False,
        "execution_authorized": False,
        "a0_ready": False,
    }


# read only fixed repository receipts within the metadata limit
def load_receipts() -> dict[str, bytes]:
    receipts = {}
    # cap each read without accessing any candidate paths
    for name in PINS:
        with (EVIDENCE / name).open("rb") as stream:
            receipts[name] = stream.read(65537)
    return receipts


# print the inert proposal without staging or allocating runtime files
def main() -> None:
    print(json.dumps(proposal(load_receipts()), sort_keys=True, indent=2))


# expose the metadata-only command
if __name__ == "__main__":
    main()
