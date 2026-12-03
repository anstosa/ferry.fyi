#!/usr/bin/env python3
"""Compare the actual debug-alert controller with its source-only Rust owner."""

import re
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "development_alert_route.rs"
TESTS = API / "development_alert_route_tests.rs"
WIRE = API / "development_alert_route_wire.rs"
WIRE_TESTS = API / "development_alert_route_wire_tests.rs"
ORACLE = API / "development_alert_route_node_oracle.cjs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
MODULE = "    pub mod development_alert_route;\n"
WIRE_MODULE = "    pub mod development_alert_route_wire;\n"
ANCHOR = "    pub mod camera_diagnostic_dispatch;\n"
PARALLEL_MODULE = "    pub mod admin_test_safe_confirmation;\n"
PARALLEL_ANCHOR = "    pub mod admin_force_sign_out_route;\n"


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
    """Return the mounted graph or one adjacent temporary patched copy."""
    text = GRAPH.read_text()
    needs_module = MODULE not in text
    needs_wire_module = WIRE_MODULE not in text
    needs_parallel_module = (
        "admin_test_safe_confirmation::"
        in (API / "owner_admin_ordinary_dispatch.rs").read_text()
        and PARALLEL_MODULE not in text
    )
    # reuse later unified integration without rewriting it
    if not needs_module and not needs_wire_module and not needs_parallel_module:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if needs_module and ANCHOR not in text:
        raise RuntimeError("development alert module anchor is missing")
    if needs_wire_module and ANCHOR not in text:
        raise RuntimeError("development alert wire module anchor is missing")
    # reconcile the parallel source-only owner required by the current dispatcher
    if needs_parallel_module and PARALLEL_ANCHOR not in text:
        raise RuntimeError("parallel admin fixture module anchor is missing")
    # patch only the temporary graph for concurrent unmounted source owners
    if needs_module:
        text = text.replace(ANCHOR, ANCHOR + MODULE, 1)
    if needs_wire_module:
        wire_anchor = MODULE if MODULE in text else ANCHOR
        text = text.replace(wire_anchor, wire_anchor + WIRE_MODULE, 1)
    if needs_parallel_module:
        text = text.replace(PARALLEL_ANCHOR, PARALLEL_ANCHOR + PARALLEL_MODULE, 1)
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="development_alert_route_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text)
        path = Path(handle.name)
    return path, True


def check_direct_owner() -> None:
    """Require create-only composition of the actual cache and serialization owners."""
    source = SOURCE.read_text()
    required = (
        "OrdinaryApiResolution",
        '"http.api-debug.post.api-debug-alert"',
        "cache.get(&index)",
        ".get_or_update(input, authority)",
        ".serialize(authority)",
        "WsfBulletinCreationNotification",
    )
    # report all missing owner calls together
    missing = [owner for owner in required if owner not in source]
    # reject partial or opaque route ownership
    if missing or "pub trait" in source:
        raise RuntimeError(f"invalid development alert owner composition: {missing}")
    wire = WIRE.read_text()
    wire_required = (
        ".execute(input, cache, authority)",
        "write_wsf_status(writer, wsf_status)",
        "write_bulletin(writer, serialized)",
        "plan_buffered(",
        "WsfBulletinCreationNotification",
    )
    # report all missing wire owners together
    missing_wire = [owner for owner in wire_required if owner not in wire]
    # reject a replacement effect boundary around the actual model owner
    if missing_wire or "pub trait" in wire:
        raise RuntimeError(
            f"invalid development alert wire composition: {missing_wire}"
        )


def oracle_command(temp: str) -> tuple[object, ...]:
    """Return one networkless command for the actual TypeScript source oracle."""
    return (
        BWRAP,
        "--unshare-net",
        "--unshare-pid",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--bind",
        temp,
        temp,
        "--chdir",
        ROOT,
        "--",
        "/usr/bin/env",
        "-i",
        "PATH=/usr/bin:/bin",
        "HOME=/nonexistent",
        "LC_ALL=C",
        "NODE_DISABLE_COMPILE_CACHE=1",
        f"TMPDIR={temp}",
        NODE,
        ORACLE,
    )


def traces(output: str) -> list[str]:
    """Extract the two deterministic controller observations from command output."""
    return sorted(re.findall(r'TRACE \["development-alert-[^\n]+', output))


def check() -> None:
    """Verify source parity, strict compilation, and both code-generation profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        SOURCE,
        TESTS,
        WIRE,
        WIRE_TESTS,
    )
    check_direct_owner()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-development-alert-route."
        ) as directory:
            scratch = Path(directory)
            expected_output = run(*oracle_command(directory))
            # require two stable observations from the actual installed owners
            expected = traces(expected_output)
            if len(expected) != 4 or expected != traces(
                run(*oracle_command(directory))
            ):
                raise RuntimeError("unexpected development alert source observations")
            # prove debug and optimized code generation independently
            for profile in ("0", "3"):
                dependencies = graph_check["compile_internal_source_libraries"](
                    scratch / f"internal-{profile}", profile
                )
                common = (
                    "--crate-name",
                    "development_alert_route_check",
                    "--edition=2024",
                    "-Dwarnings",
                    graph,
                    *dependencies,
                )
                # keep production and test configurations warning-free
                if profile == "0":
                    for mode in ("--crate-type=rlib", "--test"):
                        run(
                            RUST / "clippy-driver",
                            *common,
                            mode,
                            "--emit=metadata",
                            "-o",
                            scratch / "graph.rmeta",
                        )
                binary = scratch / f"tests-{profile}"
                run(
                    RUST / "rustc",
                    *common,
                    "--test",
                    "-C",
                    f"opt-level={profile}",
                    "-o",
                    binary,
                )
                output = run(
                    binary,
                    "api::development_alert_route",
                    "--nocapture",
                    "--test-threads=1",
                )
                # require the complete focused inventory and exact source observations
                if "test result: ok. 6 passed; 0 failed" not in output:
                    raise RuntimeError(output)
                if traces(output) != expected:
                    raise RuntimeError(
                        f"development alert parity mismatch: {traces(output)!r} != {expected!r}"
                    )
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print(
        "Development alert route: actual TypeScript domain/wire create and cache-hit observations matched Rust opt0/opt3; strict Clippy passed"
    )


# expose direct script execution
if __name__ == "__main__":
    check()
