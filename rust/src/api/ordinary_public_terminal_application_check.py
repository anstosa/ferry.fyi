#!/usr/bin/env python3
"""Compile the public terminal composition and run its exact existing owner cases."""

import hashlib
import re
import runpy
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SOURCE = Path(__file__).with_name("ordinary_public_terminal_application.rs")
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
CALLS = (
    "execute_ordinary_sync_terminal(",
    "execute_ordinary_wsf_schedule_terminal(",
    "execute_ordinary_nonwsf_terminal(",
    "execute_ordinary_fare_quote_terminal(",
)
CASES = (
    "api::ordinary_public_terminal_application::tests::composition_reaches_each_terminal_stage_exclusively",
    "api::ordinary_public_terminal_application::tests::composition_preserves_unselected_preflight",
    "api::ordinary_public_terminal_application::tests::composition_preserves_unselected_admitted_route",
    "api::ordinary_public_terminal_application::tests::composition_writes_unmatched_not_found_once",
    "api::ordinary_public_terminal_application::tests::composition_propagates_sink_refusal_without_fallback",
    "api::ordinary_cached_wsf_terminal_application::tests::admitted_cached_reads_execute_and_write_existing_responses",
    "api::ordinary_cached_wsf_terminal_application::tests::unrelated_admitted_route_keeps_original_owner_without_output",
    "api::ordinary_wsf_schedule_terminal_application::tests::schedule_branch_executes_and_writes_exclusively",
    "api::ordinary_wsf_schedule_terminal_application::tests::terminal_branch_executes_without_schedule_owner",
    "api::ordinary_wsf_schedule_terminal_application::tests::unrelated_admitted_request_is_preserved",
    "api::ordinary_wsf_schedule_terminal_application::tests::held_preflight_is_preserved_without_effects",
    "api::ordinary_wsf_schedule_terminal_application::tests::sink_error_is_typed_and_stops_after_schedule_selection",
    "api::ordinary_nonwsf_terminal_application::tests::fare_catalog_executes_one_owner_and_writes",
    "api::ordinary_nonwsf_terminal_application::tests::features_execute_one_owner_and_write",
    "api::ordinary_nonwsf_terminal_application::tests::leaderboards_select_exact_family_and_write",
    "api::ordinary_nonwsf_terminal_application::tests::unselected_admitted_routes_remain_intact",
    "api::ordinary_fare_quote_terminal_application::tests::admitted_quote_executes_existing_owner_and_writes",
    "api::ordinary_fare_quote_terminal_application::tests::unrelated_admitted_dispatch_remains_owned",
    "api::ordinary_fare_quote_terminal_application::tests::preflight_dispatch_remains_held",
)


def verify_composition_source() -> None:
    """Require every terminal owner once and in source execution order."""
    source = SOURCE.read_text()
    graph = GRAPH.read_text()
    # require the canonical graph to own this module exactly once
    if graph.count("    pub mod ordinary_public_terminal_application;\n") != 1:
        raise RuntimeError("public terminal graph integration changed")
    positions = []
    # bind each owner to one call rather than a dead duplicate path
    for call in CALLS:
        if source.count(call) != 1:
            raise RuntimeError(f"unexpected public terminal owner count: {call}")
        positions.append(source.index(call))
    # reject reordered owners that could let a later family steal earlier custody
    if positions != sorted(positions):
        raise RuntimeError("public terminal owner order changed")


def check() -> None:
    """Compile the composed graph and execute every focused owner regression."""
    verify_composition_source()
    support = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-public-terminal-"
    ) as directory:
        scratch = Path(directory)
        dependencies = support["compile_internal_source_libraries"](
            scratch / "internal", "0"
        )
        binary = scratch / "tests"
        support["run"](
            support["RUST"] / "rustc",
            "--crate-name=ordinary_public_terminal_check",
            "--edition=2024",
            "-Dwarnings",
            GRAPH,
            "--test",
            *dependencies,
            "-o",
            binary,
        )
        listed = support["run"](binary, "--list", "--format=terse").splitlines()
        names = {line.removesuffix(": test") for line in listed}
        # require every existing parser-to-terminal case before executing it
        if not set(CASES) <= names:
            missing = sorted(set(CASES) - names)
            raise RuntimeError(f"missing public terminal cases: {missing}")
        # run exact cases so a similarly named test cannot satisfy this check
        for case in CASES:
            output = support["run"](binary, case, "--exact", "--test-threads=1")
            if re.search(r"test result: ok\. 1 passed; 0 failed;", output) is None:
                raise RuntimeError(output)
    digest = hashlib.sha256(SOURCE.read_bytes()).hexdigest()
    print(
        f"Public terminal composition: {len(CASES)} exact cases passed; source {digest}"
    )


if __name__ == "__main__":
    check()
