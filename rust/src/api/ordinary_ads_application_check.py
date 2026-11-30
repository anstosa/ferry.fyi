#!/usr/bin/env python3
"""Compile and test admitted ordinary ads application composition."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ordinary_ads_application.rs"
TESTS = API / "ordinary_ads_application_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_ads_application;\n"
ANCHOR = "    pub mod ordinary_application_dispatch;\n"


def run(*command: object) -> str:
    """Run one bounded source-only command with complete diagnostics."""
    completed = subprocess.run(
        [str(value) for value in command],
        cwd=ROOT,
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # surface the exact failed command and compiler output
    if completed.returncode:
        raise RuntimeError(f"{' '.join(map(str, command))}:\n{completed.stdout}")
    return completed.stdout


def temporary_graph() -> tuple[Path, bool]:
    """Return the mounted graph or one adjacent checker-owned patched copy."""
    text = GRAPH.read_text()
    # reuse later unified integration without rewriting it
    if MODULE in text:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if ANCHOR not in text:
        raise RuntimeError("ordinary ads application module anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ordinary_ads_application_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_boundaries() -> None:
    """Require existing route owners and reject replacement policy or physical effects."""
    source = SOURCE.read_text()
    required = (
        "dispatch_ads_ordinary(",
        "AdsOrdinaryRoute::AdExposure(route)",
        "AdsOrdinaryRoute::AdMeasure(route)",
        "AdsOrdinaryRoute::AdClick(route)",
        "AdsOrdinaryRoute::AdminConfiguration(route)",
        ".execute(",
        "response.plan_post(freshness)",
        "response.plan_read(self.method, freshness)",
    )
    # report every missing retained owner together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing ordinary ads owners: {missing}")
    forbidden = (
        "pub trait",
        "AuthMode",
        "authorize(",
        "is_trusted_mutation_origin",
        "AdMeasurementEvent::parse",
        "TcpListener",
        "std::net",
        "reqwest",
        "tokio",
        "DATABASE_URL",
    )
    # this application may compose typed owners but cannot reproduce their policies or effects
    leaked = [token for token in forbidden if token in source]
    if leaked:
        raise RuntimeError(
            f"ordinary ads application gained forbidden ownership: {leaked}"
        )


def check() -> None:
    """Verify boundaries, formatting, strict compilation, and both profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ordinary-ads-application."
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
                        "ordinary_ads_application_check",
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
                    "ordinary_ads_application_check",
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
                    "api::ordinary_ads_application::tests::",
                    "--test-threads=1",
                )
                # require the complete focused application inventory
                if "test result: ok. 5 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print(
        "Ordinary ads application: public POSTs, owner configuration read, and 5 tests/profile passed"
    )


if __name__ == "__main__":
    check()
