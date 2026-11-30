#!/usr/bin/env python3
"""verify owner-admin leaderboard mutations without physical effects."""

from __future__ import annotations

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SOURCE = API / "ordinary_admin_leaderboard_mutation_application.rs"
TESTS = API / "ordinary_admin_leaderboard_mutation_application_tests.rs"
GRAPH = SRC / "supporter_source_library.rs"
GRAPH_CHECK = SRC / "supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_admin_leaderboard_mutation_application;\n"
ANCHOR = "    pub mod admin_business_ordinary_dispatch;\n"


def run(*command: object, cwd: Path = ROOT, source: str | None = None) -> str:
    """run one bounded local source-only command with complete diagnostics."""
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
    """insert this module in memory without writing the mounted source graph."""
    source = GRAPH.read_text(encoding="utf-8")
    # reuse later unified mounting without duplicating the declaration
    if MODULE not in source:
        # fail closed if the reviewed admin-business insertion point moved
        if ANCHOR not in source:
            raise RuntimeError("admin business dispatch graph anchor is missing")
        source = source.replace(ANCHOR, ANCHOR + MODULE, 1)
    return source


def check_boundaries() -> None:
    """require typed mutation owners and reject replacement auth or read authority."""
    source = SOURCE.read_text(encoding="utf-8")
    required = (
        "select_admin_leaderboard_mutation(&resolution, input)",
        "route.method()",
        "OrdinaryAdminLeaderboardMutation::Other { request, input }",
        "OrdinaryAdminLeaderboardMutationHandoff",
        "dispatch: OrdinaryParsedDispatch::Admitted(request)",
        ".map_err(Error::Wire)?",
        "ports.authorizer",
        "ports.user",
        "ports.effects",
        "self.response.plan(self.method.as_str(), freshness)",
        "request.rate_headers",
    )
    # report every missing canonical owner call together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing admin leaderboard mutation composition: {missing}")
    forbidden = (
        "authorize(",
        "authorize_owner(",
        "delete_admin_leaderboard_checkin_route(",
        "hide_admin_leaderboard_subject_route(",
        "opt_out_admin_leaderboard_subject_route(",
        "reset_admin_leaderboard_subject_route(",
        "rebuild_admin_leaderboard_route(",
        "read_admin_leaderboard_metrics_route(",
        "read_admin_leaderboard_subject_route(",
        "AdminTypedConfirmation",
        "std::fs",
        "std::net",
        "std::process",
        "DATABASE_URL",
        "AUTH0_",
    )
    # no local auth, confirmation, database, provider or network authority belongs here
    present = [token for token in forbidden if token in source]
    if present:
        raise RuntimeError(
            f"unexpected admin leaderboard mutation authority: {present}"
        )


def check() -> None:
    """compile strict production/test graphs and run eleven inert tests per profile."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph = temporary_graph_source()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ordinary-admin-leaderboard-mutation."
    ) as directory:
        scratch = Path(directory)
        # prove strict analysis and independent debug/release code generation
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            common = (
                "--crate-name",
                "ordinary_admin_leaderboard_mutation_application_check",
                "--edition=2024",
                "-Dwarnings",
                "-",
                *dependencies,
            )
            # strict production and test Clippy use the same in-memory graph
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
                "api::ordinary_admin_leaderboard_mutation_application::tests::",
                "--test-threads=1",
            )
            # inventory prevents silently dropping auth, privacy or sender branches
            if "test result: ok. 11 passed; 0 failed" not in output:
                raise RuntimeError(
                    f"unexpected admin leaderboard mutation tests:\n{output}"
                )
    print(
        "Ordinary admin leaderboard mutations: eleven tests/profile and strict production/test Clippy passed"
    )


if __name__ == "__main__":
    check()
