#!/usr/bin/env python3
"""Compile and test admitted ordinary OTA manifest integration."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ordinary_ota_manifest_application.rs"
TESTS = API / "ordinary_ota_manifest_application_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
MODULE = "    pub mod ordinary_ota_manifest_application;\n"
ANCHOR = "    pub mod ota_schedule_ordinary_dispatch;\n"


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
        raise RuntimeError(f"{' '.join(map(str, command))}:\n{completed.stdout}")
    return completed.stdout


def temporary_graph() -> tuple[Path, bool]:
    """Return the mounted graph or one adjacent checker-owned temporary copy."""
    text = GRAPH.read_text()
    # reuse later unified integration without rewriting it
    if MODULE in text:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if ANCHOR not in text:
        raise RuntimeError("ordinary OTA manifest application anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ordinary_ota_manifest_application_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_boundaries() -> None:
    """Require the existing decoded dispatcher and raw owner without physical effects."""
    source = SOURCE.read_text()
    required = (
        "request.body().cloned()",
        "dispatch_ota_schedule_ordinary(",
        "OtaScheduleOrdinaryRoute::OtaManifest(route)",
        "route.execute(effects).await?",
        "self.response.plan_post(freshness)",
        "self.response.representation()",
    )
    # report every missing retained owner together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing ordinary OTA owners: {missing}")
    forbidden = ("TcpListener", "std::net", "reqwest", "tokio", "DATABASE_URL", "S3")
    # forbid listeners, runtimes, provider clients, database, and storage adapters
    leaked = [token for token in forbidden if token in source]
    if leaked:
        raise RuntimeError(f"ordinary OTA application gained physical effects: {leaked}")


def check() -> None:
    """Verify boundaries, strict unified compilation, and both profiles."""
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ordinary-ota-manifest."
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
                        "ordinary_ota_manifest_application_check",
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
                    "ordinary_ota_manifest_application_check",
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
                    "api::ordinary_ota_manifest_application::tests::",
                    "--test-threads=1",
                )
                # require the complete focused integration inventory
                if "test result: ok. 3 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print(
        "Ordinary OTA manifest application: admitted body, raw POST protocol, and 3 tests/profile passed"
    )


# direct execution runs the bounded checker once
if __name__ == "__main__":
    check()
