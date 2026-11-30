#!/usr/bin/env python3
"""Compile and test admitted ordinary public non-WSF read integration."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ordinary_public_nonwsf_application.rs"
TESTS = API / "ordinary_public_nonwsf_application_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
MODULE = "    pub mod ordinary_public_nonwsf_application;\n"
ANCHOR = "    pub mod ordinary_cached_wsf;\n"


def run(*command: object) -> str:
    """Run one bounded local source-only check with complete diagnostics."""
    completed = subprocess.run(
        [str(value) for value in command],
        cwd=ROOT,
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # surface the exact failed command instead of hiding compiler output
    if completed.returncode:
        raise RuntimeError(
            f"{' '.join(map(str, command))}:\n{completed.stdout}"
        )
    return completed.stdout


def temporary_graph() -> tuple[Path, bool]:
    """Return the mounted graph or one adjacent checker-owned temporary copy."""
    text = GRAPH.read_text()
    # reuse later unified integration without rewriting it
    if MODULE in text:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if ANCHOR not in text:
        raise RuntimeError("ordinary public non-WSF application anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ordinary_public_nonwsf_application_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_boundaries() -> None:
    """Require direct existing owners and reject physical or replacement logic."""
    source = SOURCE.read_text()
    required = (
        "dispatch_public_nonwsf(",
        "PublicFareExecution {",
        "route.execute(effects, status)",
        "response.plan_read(*method, freshness)",
        "limit.draft8_headers(partition_digest)",
    )
    # report every missing retained owner together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing public non-WSF owners: {missing}")
    forbidden = ("TcpListener", "std::net", "reqwest", "tokio", "DATABASE_URL")
    # forbid listeners, runtimes, provider clients, and database configuration
    leaked = [token for token in forbidden if token in source]
    if leaked:
        raise RuntimeError(f"public non-WSF application gained physical effects: {leaked}")


def check() -> None:
    """Verify boundaries, strict unified compilation, and both profiles."""
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ordinary-public-nonwsf."
        ) as directory:
            scratch = Path(directory)
            # prove debug and optimized code generation independently
            for profile in ("0", "3"):
                dependencies = graph_check["compile_internal_source_libraries"](
                    scratch / f"internal-{profile}", profile
                )
                # run strict clippy once over the same complete source graph
                if profile == "0":
                    run(
                        RUST / "clippy-driver",
                        "--crate-name",
                        "ordinary_public_nonwsf_application_check",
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
                    "ordinary_public_nonwsf_application_check",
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
                    "api::ordinary_public_nonwsf_application::tests::",
                    "--test-threads=1",
                )
                # require the complete focused integration inventory
                if "test result: ok. 5 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print(
        "Ordinary public non-WSF application: fare/features headers, methods, freshness, and 5 tests/profile passed"
    )


# direct execution runs the bounded checker once
if __name__ == "__main__":
    check()
