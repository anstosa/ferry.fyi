#!/usr/bin/env python3
"""Verify the unmounted admitted ordinary schedule-read composition."""

from __future__ import annotations

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SOURCE = API / "ordinary_schedule_read_application.rs"
TESTS = API / "ordinary_schedule_read_application_tests.rs"
GRAPH = SRC / "supporter_source_library.rs"
GRAPH_CHECK = SRC / "supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_schedule_read_application;\n"
ANCHOR = "    pub mod ordinary_cached_wsf;\n"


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
    # surface the exact failed command and full diagnostics
    if completed.returncode:
        raise RuntimeError(f"{' '.join(map(str, command))}:\n{completed.stdout}")
    return completed.stdout


def temporary_graph_source() -> str:
    """Return the mounted graph or an in-memory module insertion without repository writes."""
    source = GRAPH.read_text(encoding="utf-8")
    # reuse later unified integration without duplicating the module declaration
    if MODULE in source:
        return source
    # fail closed if the reviewed application insertion point moved
    if ANCHOR not in source:
        raise RuntimeError("ordinary schedule application graph anchor is missing")
    return source.replace(ANCHOR, ANCHOR + MODULE, 1)


def check_composition() -> None:
    """Require direct canonical route execution and forbid replacement schedule logic."""
    source = SOURCE.read_text(encoding="utf-8")
    required = (
        "WsfOrdinaryRoute::CurrentSchedule(route)",
        "WsfOrdinaryRoute::DatedSchedule(route)",
        "route.execute(service, date, ports).await?",
        "route.execute(service, ports).await?",
        "response.plan_read(self.method, freshness)",
        "select_ordinary_application(&resolution)",
    )
    # report every missing canonical owner call together
    missing = [needle for needle in required if needle not in source]
    if missing:
        raise RuntimeError(f"missing ordinary schedule composition: {missing}")
    forbidden = (
        "read_public_schedule_route(",
        "get_public_schedule(",
        "std::fs",
        "std::net",
        "std::process",
    )
    # no local route/service reimplementation or physical capability belongs here
    present = [needle for needle in forbidden if needle in source]
    if present:
        raise RuntimeError(f"unexpected schedule application authority: {present}")


def check() -> None:
    """Compile strict production/test graphs and run focused tests in both profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_composition()
    graph = temporary_graph_source()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ordinary-schedule-application."
    ) as directory:
        scratch = Path(directory)
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            common = (
                "--crate-name",
                "ordinary_schedule_read_application_check",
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
                "api::ordinary_schedule_read_application::tests::",
                "--test-threads=1",
            )
            # inventory prevents silently dropping an outer-policy or route branch
            if "test result: ok. 4 passed; 0 failed" not in output:
                raise RuntimeError(f"unexpected ordinary schedule tests:\n{output}")
    print(
        "Ordinary schedule read application: four tests/profile and strict production/test Clippy passed"
    )


if __name__ == "__main__":
    check()
