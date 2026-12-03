#!/usr/bin/env python3
"""verify legacy feature and ticket settings composition without physical effects."""

from __future__ import annotations

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SOURCE = API / "ordinary_admin_legacy_settings_application.rs"
TESTS = API / "ordinary_admin_legacy_settings_application_tests.rs"
GRAPH = SRC / "supporter_source_library.rs"
GRAPH_CHECK = SRC / "supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_admin_legacy_settings_application;\n"
ANCHORS = (
    "    pub mod ordinary_admin_mutation_application;\n",
    "    pub mod ordinary_admin_read_application;\n",
    "    pub mod ordinary_application_dispatch;\n",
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
        # fail closed if every reviewed admin insertion point moved
        if anchor is None:
            raise RuntimeError("ordinary admin legacy settings graph anchor is missing")
        source = source.replace(anchor, anchor + MODULE, 1)
    return source


def check_boundaries() -> None:
    """require exact route owners and reject replacement auth or physical authority."""
    source = SOURCE.read_text(encoding="utf-8")
    required = (
        "select_owner_admin_legacy_settings(&resolution, input.into_dispatch_input())",
        "OrdinaryAdminLegacySettingsInput::from_dispatch_input(input)",
        "OwnerAdminLegacySettingsRoute::LegacyFeatureRead(route)",
        "OwnerAdminLegacySettingsRoute::LegacyFeatureUpdate(route)",
        "OwnerAdminLegacySettingsRoute::TicketSettingsRead(route)",
        "OwnerAdminLegacySettingsRoute::TicketSettingsUpdate(route)",
        "OrdinaryAdminLegacySettingsApplication::Other { request, input }",
        "OrdinaryAdminLegacySettingsHandoff { dispatch, input }",
        "ports.authorizer,",
        "ports.user,",
        "ports.feature_effects,",
        "ports.feature_reads,",
        "ports.ticket_effects,",
        "response.plan_put(freshness)",
    )
    # report every missing existing owner call together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing admin legacy settings composition: {missing}")
    forbidden = (
        "authorize(",
        "AuthMode::",
        "authorize_owner(",
        "require_admin_typed_confirmation(",
        "dispatch_owner_admin_ordinary(",
        "read_admin_legacy_features(",
        "update_admin_legacy_features(",
        "read_admin_ticket_settings_route(",
        "put_admin_ticket_settings_route(",
        "timing_safe_equal(",
        "std::fs",
        "std::net",
        "std::process",
        "DATABASE_URL",
        "AUTH0_",
        "crypto",
        "signature",
    )
    # no local auth, confirmation, security, provider or physical authority belongs here
    present = [token for token in forbidden if token in source]
    if present:
        raise RuntimeError(f"unexpected admin legacy settings authority: {present}")


def check() -> None:
    """compile strict production/test graphs and run nine inert tests per profile."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph = temporary_graph_source()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ordinary-admin-legacy-settings."
    ) as directory:
        scratch = Path(directory)
        # prove strict analysis and independent debug/release code generation
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            common = (
                "--crate-name",
                "ordinary_admin_legacy_settings_application_check",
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
                "api::ordinary_admin_legacy_settings_application::tests::",
                "--test-threads=1",
            )
            # inventory prevents dropping read, update, confirmation, persistence or handoff paths
            if "test result: ok. 9 passed; 0 failed" not in output:
                raise RuntimeError(f"unexpected admin legacy settings tests:\n{output}")
    print(
        "Ordinary admin legacy settings: nine tests/profile and strict production/test Clippy passed"
    )


if __name__ == "__main__":
    check()
