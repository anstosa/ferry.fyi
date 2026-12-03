#!/usr/bin/env python3
"""Compile the admitted ordinary WSF camera application without physical drivers."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ordinary_wsf_camera_application.rs"
TESTS = API / "ordinary_wsf_camera_application_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_wsf_camera_application;\n"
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
    # failed command guard
    if completed.returncode:
        raise RuntimeError(f"{' '.join(map(str, command))}:\n{completed.stdout}")
    return completed.stdout


def temporary_graph() -> tuple[Path, bool]:
    """Return the mounted graph or one checker-owned adjacent source snapshot."""
    text = GRAPH.read_text()
    # mounted integration needs no checker-owned source snapshot
    if MODULE in text:
        return GRAPH, False
    # stable insertion point guard
    if ANCHOR not in text:
        raise RuntimeError("ordinary WSF camera application anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ordinary_wsf_camera_application_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_direct_owners() -> None:
    """Require the admitted request and existing typed camera owners directly."""
    source = SOURCE.read_text()
    required = (
        "select_ordinary_application(",
        "WsfOrdinaryRoute::CameraFrames(route) =>",
        "WsfOrdinaryRoute::CameraLineDetection(route) =>",
        "self.route.finish(&result, status)",
        "self.route.finish(&outcome, status)",
        "self.read.observe_publication(publication)",
        "self.read.observe_abandoned(receipt)",
        "self.response.plan_read(self.method, freshness)",
    )
    # direct owner inventory
    missing = [owner for owner in required if owner not in source]
    if missing:
        raise RuntimeError(f"missing ordinary camera owners: {missing}")
    # replacement effects ports are outside this composition boundary
    if "pub trait" in source:
        raise RuntimeError(
            "ordinary camera application introduced a replacement effects port"
        )


def check() -> None:
    """Verify formatting, direct composition, strict compilation, and both profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_direct_owners()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ordinary-wsf-camera."
        ) as directory:
            scratch = Path(directory)
            # optimizer profile pass
            for profile in ("0", "3"):
                dependencies = graph_check["compile_internal_source_libraries"](
                    scratch / f"internal-{profile}", profile
                )
                # strict test graph pass
                if profile == "0":
                    run(
                        RUST / "clippy-driver",
                        "--crate-name",
                        "ordinary_wsf_camera_application_check",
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
                    "ordinary_wsf_camera_application_check",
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
                    "api::ordinary_wsf_camera_application::tests::",
                    "--test-threads=1",
                )
                # focused inventory guard
                if "test result: ok. 8 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # checker-owned graph cleanup
        if remove_graph:
            graph.unlink(missing_ok=True)
    print(
        "Ordinary WSF camera application: eight tests/profile and strict Clippy passed"
    )


# direct checker entry
if __name__ == "__main__":
    check()
