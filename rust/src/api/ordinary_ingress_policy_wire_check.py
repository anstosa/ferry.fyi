#!/usr/bin/env python3
"""Compile and test the ordinary policy terminal wire without physical effects."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ordinary_ingress_policy_wire.rs"
TESTS = API / "ordinary_ingress_policy_wire_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_ingress_policy_wire;\n"
ANCHOR = "    pub mod ordinary_api_dispatch;\n"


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
    """Return the mounted graph or one adjacent temporary patched copy."""
    text = GRAPH.read_text()
    # reuse later unified integration without rewriting it
    if MODULE in text:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if ANCHOR not in text:
        raise RuntimeError("ordinary policy wire module anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ordinary_ingress_policy_wire_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_boundaries() -> None:
    """Require the exact terminal owners and reject physical or preflight adoption."""
    source = SOURCE.read_text()
    required = (
        "OrdinaryIngressAdmission::OriginDenied",
        "OrdinaryIngressAdmission::RateLimited",
        "OrdinaryIngressAdmission::AccountingFailed",
        "plan_buffered(",
        "api_error(",
        'envelope.field("body"',
        'envelope.field("wsfStatus"',
    )
    # report every missing terminal owner together
    missing = [token for token in required if token not in source]
    # reject incomplete response ownership
    if missing:
        raise RuntimeError(f"missing ordinary policy wire owners: {missing}")
    forbidden = (
        "TcpListener",
        "std::net",
        "reqwest",
        "tokio",
        "terminal_preflight.unwrap",
    )
    # forbid listeners, provider clients, runtimes, and automatic OPTIONS responses
    leaked = [token for token in forbidden if token in source]
    if leaked:
        raise RuntimeError(f"ordinary policy wire gained forbidden effects: {leaked}")


def check() -> None:
    """Verify format, boundaries, strict compilation, and both profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ordinary-ingress-policy-wire."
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
                        "ordinary_ingress_policy_wire_check",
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
                    "ordinary_ingress_policy_wire_check",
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
                    "api::ordinary_ingress_policy_wire::tests::",
                    "--test-threads=1",
                )
                # require the complete focused test inventory
                if "test result: ok. 4 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print("Ordinary ingress policy wire: 3 terminals and 4 tests/profile passed")


# expose direct script execution
if __name__ == "__main__":
    check()
