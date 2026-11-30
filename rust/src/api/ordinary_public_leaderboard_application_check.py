#!/usr/bin/env python3
"""Verify admitted public leaderboard application composition without physical effects."""

from __future__ import annotations

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SOURCE = API / "ordinary_public_leaderboard_application.rs"
TESTS = API / "ordinary_public_leaderboard_application_tests.rs"
GRAPH = SRC / "supporter_source_library.rs"
GRAPH_CHECK = SRC / "supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_public_leaderboard_application;\n"
FARE_QUOTE_MODULE = "    pub mod ordinary_fare_quote_application;\n"
ANCHOR = "    pub mod ordinary_public_nonwsf_application;\n"


def run(*command: object, cwd: Path = ROOT, source: str | None = None) -> str:
    """Run one bounded local source-only command with complete diagnostics."""
    completed = subprocess.run(
        [*map(str, command)],
        cwd=cwd,
        check=False,
        input=source,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        env={
            "HOME": "/nonexistent",
            "PATH": "/usr/bin:/bin",
            "LC_ALL": "C",
            "TMPDIR": "/dev/shm",
            "TZ": "UTC",
        },
    )
    # surface the exact failed command and complete diagnostics
    if completed.returncode:
        raise RuntimeError(f"{' '.join(map(str, command))}:\n{completed.stdout}")
    return completed.stdout


def temporary_graph_source() -> str:
    """Insert this module in memory without writing a temporary repository graph."""
    source = GRAPH.read_text(encoding="utf-8")
    # reuse later unified integration without duplicating the declaration
    if MODULE not in source:
        # fail closed if the reviewed public application insertion point moved
        if ANCHOR not in source:
            raise RuntimeError("ordinary public leaderboard graph anchor is missing")
        source = source.replace(ANCHOR, ANCHOR + MODULE, 1)
    # a concurrent unmounted fare-quote adapter owns these prepared helper branches
    if FARE_QUOTE_MODULE not in source:
        source = source.replace(
            ANCHOR,
            "    #[allow(dead_code)]\n" + ANCHOR,
            1,
        )
    return source


def check_boundaries() -> None:
    """Require canonical owners and reject replacement privacy or physical logic."""
    source = SOURCE.read_text(encoding="utf-8")
    required = (
        "dispatch_public_nonwsf(&resolution, input)",
        "PublicNonWsfRoute::TerminalLeaderboard(route)",
        "PublicNonWsfRoute::VesselLeaderboard(route)",
        "route.execute(effects, status).await?",
        "self.response.plan_read(self.method, freshness)",
    )
    # report every missing canonical owner call together
    missing = [needle for needle in required if needle not in source]
    if missing:
        raise RuntimeError(f"missing public leaderboard composition: {missing}")
    forbidden = (
        "read_public_terminal_leaderboard_route(",
        "read_public_vessel_leaderboard_route(",
        "get_public_leaderboard(",
        "assemble_public_leaderboard(",
        "subject",
        "std::fs",
        "std::net",
        "std::process",
        "DATABASE_URL",
    )
    # no local privacy projection, route reimplementation or physical capability belongs here
    present = [needle for needle in forbidden if needle in source]
    if present:
        raise RuntimeError(f"unexpected public leaderboard authority: {present}")


def check() -> None:
    """Compile strict production/test graphs and run focused tests in both profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph = temporary_graph_source()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ordinary-public-leaderboard."
    ) as directory:
        scratch = Path(directory)
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            common = (
                "--crate-name",
                "ordinary_public_leaderboard_application_check",
                "--edition=2024",
                "-Dwarnings",
                "-",
                *dependencies,
            )
            # strict production and test Clippy share the same in-memory source graph
            if profile == "0":
                for mode in ("--crate-type=rlib", "--test"):
                    run(
                        RUST / "clippy-driver",
                        *common,
                        mode,
                        "--emit=metadata",
                        "-o",
                        scratch / "graph.rmeta",
                        cwd=SRC,
                        source=graph,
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
                cwd=SRC,
                source=graph,
            )
            output = run(
                binary,
                "api::ordinary_public_leaderboard_application::tests::",
                "--test-threads=1",
            )
            # inventory prevents silently dropping a route, privacy or sender branch
            if "test result: ok. 5 passed; 0 failed" not in output:
                raise RuntimeError(f"unexpected public leaderboard tests:\n{output}")
    print(
        "Ordinary public leaderboard application: five tests/profile and strict production/test Clippy passed"
    )


if __name__ == "__main__":
    check()
