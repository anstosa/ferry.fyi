#!/usr/bin/env python3
"""Compile and test OTA and schedule POST dispatch without physical effects."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ota_schedule_ordinary_dispatch.rs"
TESTS = API / "ota_schedule_ordinary_dispatch_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ota_schedule_ordinary_dispatch;\n"
ANCHOR = "    pub mod ota_manifest_route_wire;\n"


def run(*command: object) -> str:
    """Run one bounded local source-only check."""
    # normalize command arguments
    try:
        return subprocess.check_output(
            [str(value) for value in command],
            cwd=ROOT,
            text=True,
            stderr=subprocess.STDOUT,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(error.output) from error


def temporary_graph() -> tuple[Path, bool]:
    """Return the real graph when mounted or one adjacent temporary patched copy."""
    text = GRAPH.read_text()
    # reuse later unified integration without rewriting it
    if MODULE in text:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if ANCHOR not in text:
        raise RuntimeError("OTA manifest module anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ota_schedule_ordinary_dispatch_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_direct_owners() -> None:
    """Require direct retained owners and forbid replacement handler abstractions."""
    source = SOURCE.read_text()
    owners = (
        "serve_ota_manifest_route(",
        "read_cached_public_schedule_route(",
    )
    # report every missing direct owner together
    missing = [owner for owner in owners if owner not in source]
    # reject partial owner coverage
    if missing:
        raise RuntimeError(f"missing direct OTA or schedule route owners: {missing}")
    # forbid a replacement abstraction over the existing effects and cache ports
    if "pub trait" in source:
        raise RuntimeError("dispatch introduced an opaque replacement handler port")
    # reject accidental active-read or refresh ownership in this cache-only POST slice
    forbidden = (
        "read_public_schedule_route(",
        "launch_live_refresh(",
        "launch_schedule_forecast(",
    )
    leaked = [owner for owner in forbidden if owner in source]
    # fail closed on any active worker or provider path
    if leaked:
        raise RuntimeError(
            f"cache-only schedule dispatch gained active effects: {leaked}"
        )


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
            dir="/dev/shm", prefix="ferry-ota-schedule-ordinary-dispatch."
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
                        "ota_schedule_ordinary_dispatch_check",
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
                    "ota_schedule_ordinary_dispatch_check",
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
                    "api::ota_schedule_ordinary_dispatch::tests::",
                    "--test-threads=1",
                )
                # require the complete focused test inventory
                if "test result: ok. 5 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print("OTA/schedule ordinary dispatch: 3 registrations and 5 tests/profile passed")


# expose direct script execution
if __name__ == "__main__":
    check()
