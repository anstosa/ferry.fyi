#!/usr/bin/env python3
"""Compile and test ordinary ads dispatch without mounting or physical effects."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ads_ordinary_dispatch.rs"
TESTS = API / "ads_ordinary_dispatch_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ads_ordinary_dispatch;\n"
ANCHOR = "    pub mod account_ordinary_dispatch;\n"


def run(*command: object) -> str:
    """Run one bounded local source-only check."""
    # normalize command arguments
    return subprocess.check_output(
        [str(value) for value in command],
        cwd=ROOT,
        text=True,
        stderr=subprocess.STDOUT,
    )


def temporary_graph() -> tuple[Path, bool]:
    """Return the real graph when mounted or one adjacent temporary patched copy."""
    text = GRAPH.read_text()
    # reuse later unified integration without rewriting it
    if MODULE in text:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if ANCHOR not in text:
        raise RuntimeError("ordinary dispatcher module anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ads_ordinary_dispatch_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_direct_owners() -> None:
    """Require direct calls to all fifteen reviewed wire owners."""
    source = SOURCE.read_text()
    owners = (
        "serve_ad_exposure_json_route(",
        "serve_ad_measure_json_route(",
        "serve_ad_click_json_route(",
        "read_admin_ad_configuration_route(",
        "put_admin_ad_global_route(",
        "read_admin_ad_campaigns_route(",
        "post_admin_ad_campaign_route(",
        "post_end_admin_ad_campaign_route(",
        "read_admin_ad_inventory_route(",
        "read_admin_ad_campaign_report_csv_route(",
        "read_admin_ad_campaign_report_route(",
        "read_admin_ad_report_shares_route(",
        "post_admin_ad_report_share_route(",
        "post_revoke_admin_ad_report_share_route(",
        "put_admin_ad_placement_route(",
    )
    # report every missing direct owner together
    missing = [owner for owner in owners if owner not in source]
    # reject partial handler coverage
    if missing:
        raise RuntimeError(f"missing direct ads wire owners: {missing}")
    # forbid a replacement abstraction over existing handlers
    if "pub trait" in source:
        raise RuntimeError("ads dispatch introduced an opaque replacement handler port")


def check() -> None:
    """Verify format, direct composition, strict compilation, and both profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_direct_owners()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ads-ordinary-dispatch."
        ) as directory:
            scratch = Path(directory)
            # prove debug and optimized code generation independently
            for profile in ("0", "3"):
                dependencies = graph_check["compile_internal_source_libraries"](
                    scratch / f"internal-{profile}", profile
                )
                # run strict clippy once over the same tested source graph
                if profile == "0":
                    run(
                        RUST / "clippy-driver",
                        "--crate-name",
                        "ads_ordinary_dispatch_check",
                        "--edition=2024",
                        "--test",
                        "-Dwarnings",
                        graph,
                        *dependencies,
                        "--emit=metadata",
                        "-o",
                        scratch / "graph.rmeta",
                    )
                binary = scratch / f"tests-{profile}"
                run(
                    RUST / "rustc",
                    "--crate-name",
                    "ads_ordinary_dispatch_check",
                    "--edition=2024",
                    "--test",
                    "-Dwarnings",
                    "-C",
                    f"opt-level={profile}",
                    graph,
                    *dependencies,
                    "-o",
                    binary,
                )
                output = run(
                    binary,
                    "api::ads_ordinary_dispatch::tests::",
                    "--test-threads=1",
                )
                # require the complete focused test inventory
                if "test result: ok. 6 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print("Ordinary ads dispatch: 15 registrations, 21 methods, 6 tests/profile passed")


# expose direct script execution
if __name__ == "__main__":
    check()
