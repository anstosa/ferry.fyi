#!/usr/bin/env python3
"""Verify admitted supporter mutations without physical provider effects."""

from __future__ import annotations

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SOURCE = API / "ordinary_supporter_application.rs"
TESTS = API / "ordinary_supporter_application_tests.rs"
GRAPH = SRC / "supporter_source_library.rs"
GRAPH_CHECK = SRC / "supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_supporter_application;\n"
ANCHORS = (
    "    pub mod ordinary_account_mutation_application;\n",
    "    pub mod ordinary_account_status_application;\n",
    "    pub mod ordinary_account_read_application;\n",
    "    pub mod ordinary_application_dispatch;\n",
)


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
    """Insert this module in memory without writing the mounted source graph."""
    source = GRAPH.read_text(encoding="utf-8")
    # reuse later unified mounting without duplicating the declaration
    if MODULE not in source:
        anchor = next((value for value in ANCHORS if value in source), None)
        # fail closed if every reviewed supporter insertion point moved
        if anchor is None:
            raise RuntimeError("ordinary supporter application graph anchor is missing")
        source = source.replace(anchor, anchor + MODULE, 1)
    return source


def check_boundaries() -> None:
    """Require existing typed owners and reject replacement or physical logic."""
    source = SOURCE.read_text(encoding="utf-8")
    required = (
        "dispatch_account_ordinary(&resolution)",
        "AccountOrdinaryRoute::SupporterPreferences(route)",
        "route.execute(user, json, root, status, effects).await?",
        "AccountOrdinaryRoute::SupporterReconcile(route)",
        "route.execute(user, effects, status).await?",
        "AccountOrdinaryRoute::SupporterManagement(route)",
        ".start(application, user, caller_ip, ports, status)",
        "deliver_supporter_management_wire(",
        "user: &AuthorizedUser<'_>",
        "SupporterManagementWireStart::Pending(pending)",
    )
    # report every missing existing owner call together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing ordinary supporter composition: {missing}")
    forbidden = (
        "authorize(",
        "AuthMode::",
        "handle_put_supporter_preferences",
        "handle_post_supporter_reconcile",
        "admit_supporter_management(",
        "start_management_url(",
        "hmac_sha256_hex(",
        "std::fs",
        "std::net",
        "std::process",
        "DATABASE_URL",
        "AUTH0_",
        "REVENUECAT_",
    )
    # no local auth, crypto, credential, business-policy reimplementation, or physical authority belongs here
    present = [token for token in forbidden if token in source]
    if present:
        raise RuntimeError(f"unexpected ordinary supporter authority: {present}")


def check() -> None:
    """Compile strict production/test graphs and run five inert tests per profile."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph = temporary_graph_source()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ordinary-supporter."
    ) as directory:
        scratch = Path(directory)
        # prove strict debug analysis and independent debug/release code generation
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            common = (
                "--crate-name",
                "ordinary_supporter_application_check",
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
                "api::ordinary_supporter_application::tests::",
                "--test-threads=1",
            )
            # inventory prevents silently dropping consent, fallback, management, or handoff branches
            if "test result: ok. 5 passed; 0 failed" not in output:
                raise RuntimeError(f"unexpected ordinary supporter tests:\n{output}")
    print(
        "Ordinary supporter application: five tests/profile and strict production/test Clippy passed"
    )


if __name__ == "__main__":
    check()
