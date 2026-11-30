#!/usr/bin/env python3
"""verify owner-admin operation-run composition without executing jobs."""

from __future__ import annotations

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SOURCE = API / "ordinary_admin_operation_run_application.rs"
TESTS = API / "ordinary_admin_operation_run_application_tests.rs"
GRAPH = SRC / "supporter_source_library.rs"
GRAPH_CHECK = SRC / "supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_admin_operation_run_application;\n"
ANCHORS = (
    "    pub mod ordinary_admin_operations_read_application;\n",
    "    pub mod ordinary_admin_mutation_application;\n",
    "    pub mod ordinary_admin_read_application;\n",
)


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
        anchor = next((value for value in ANCHORS if value in source), None)
        # fail closed if every reviewed admin operation insertion point moved
        if anchor is None:
            raise RuntimeError("ordinary admin operation-run graph anchor is missing")
        source = source.replace(anchor, anchor + MODULE, 1)
    return source


def check_boundaries() -> None:
    """require the exact run owner and reject auth, job or physical authority."""
    source = SOURCE.read_text(encoding="utf-8")
    required = (
        "select_owner_admin_operation_run(&resolution, body)",
        "OrdinaryAdminOperationRunApplication::Other { request, body }",
        "OrdinaryAdminOperationRunHandoff { dispatch, body }",
        "ports.authorizer,",
        "ports.user,",
        "ports.effects,",
        "ports.status)",
        "self.response.plan_post(freshness)",
    )
    # report every missing existing owner call together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing admin operation-run composition: {missing}")
    forbidden = (
        "authorize(",
        "AuthMode::",
        "authorize_owner(",
        "require_admin_typed_confirmation(",
        "handle_post_admin_operation_run(",
        "run_admin_operation_wire(",
        "AdminOperationName::parse",
        "run_operation(",
        "operation_states(",
        "spawn",
        "std::fs",
        "std::net",
        "std::process",
        "DATABASE_URL",
        "AUTH0_",
        "credential",
        "signature",
    )
    # no local auth, confirmation, registry, job, provider or physical authority belongs here
    present = [token for token in forbidden if token in source]
    if present:
        raise RuntimeError(f"unexpected admin operation-run authority: {present}")


def check() -> None:
    """compile strict production/test graphs and run nine inert tests per profile."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph = temporary_graph_source()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ordinary-admin-operation-run."
    ) as directory:
        scratch = Path(directory)
        # prove strict analysis and independent debug/release code generation
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            common = (
                "--crate-name",
                "ordinary_admin_operation_run_application_check",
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
                "api::ordinary_admin_operation_run_application::tests::",
                "--test-threads=1",
            )
            # inventory prevents dropping owner, confirmation, allowlist, lease or handoff paths
            if "test result: ok. 9 passed; 0 failed" not in output:
                raise RuntimeError(f"unexpected admin operation-run tests:\n{output}")
    print(
        "Ordinary admin operation run: nine tests/profile and strict production/test Clippy passed"
    )


if __name__ == "__main__":
    check()
