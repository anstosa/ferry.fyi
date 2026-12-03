#!/usr/bin/env python3
"""Verify owner notification previews without final sends or physical effects."""

from __future__ import annotations

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SOURCE = API / "ordinary_admin_notification_preview_application.rs"
TESTS = API / "ordinary_admin_notification_preview_application_tests.rs"
GRAPH = SRC / "supporter_source_library.rs"
GRAPH_CHECK = SRC / "supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_admin_notification_preview_application;\n"
ANCHOR = "    pub mod ordinary_application_dispatch;\n"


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
    """Insert this module in memory without rewriting the mounted source graph."""
    source = GRAPH.read_text(encoding="utf-8")
    # reuse later unified mounting without duplicating the declaration
    if MODULE not in source:
        # fail closed if the reviewed ordinary application insertion point moved
        if ANCHOR not in source:
            raise RuntimeError("ordinary application graph anchor is missing")
        source = source.replace(ANCHOR, ANCHOR + MODULE, 1)
    return source


def check_boundaries() -> None:
    """Require exact preview owners and reject send, persistence, or replacement security."""
    source = SOURCE.read_text(encoding="utf-8")
    required = (
        "dispatch_admin_business_ordinary(&resolution, input)",
        "route.operation().path",
        "BROADCAST_PREVIEW_PATH",
        "TARGETED_PREVIEW_PATH",
        "TEST_PREVIEW_PATH",
        "AdminBusinessMethod::Post",
        "AdminBusinessRoute::NotificationPolicy(route)",
        "ports.authorizer",
        "ports.user",
        "ports.effects",
        "ports.status",
        ".execute(",
        "self.response.plan(self.method.as_str(), freshness)",
    )
    # report every missing canonical owner call together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(f"missing notification preview composition: {missing}")
    forbidden = (
        "pub trait",
        "AuthMode",
        "authorize(",
        "authorize_owner(",
        "require_admin_typed_confirmation",
        "preview_admin_notification_broadcast_route(",
        "preview_admin_notification_targeted_route(",
        "preview_admin_notification_test_route(",
        "send_admin_notification",
        "pause_admin_notifications",
        "resume_admin_notifications",
        "AdminBusinessRoute::NotificationSend",
        "AdminNotificationSendEffects",
        "impl AdminNotificationPolicyEffects",
        "impl AdminConfirmationComparison",
        "std::fs",
        "std::net",
        "std::process",
        "TcpListener",
        "Command::",
        "reqwest",
        "tokio",
        "DATABASE_URL",
        "FCM_",
        "AUTH0_",
    )
    # no local auth, send, persistence, provider or transport authority belongs here
    present = [token for token in forbidden if token in source]
    if present:
        raise RuntimeError(f"unexpected notification preview authority: {present}")


def check() -> None:
    """Compile strict production/test graphs and run seven inert tests per profile."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph = temporary_graph_source()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ordinary-notification-preview."
    ) as directory:
        scratch = Path(directory)
        # prove strict analysis and independent debug/release code generation
        for profile in ("0", "3"):
            dependencies = graph_check["compile_internal_source_libraries"](
                scratch / f"internal-{profile}", profile
            )
            common = (
                "--crate-name",
                "ordinary_admin_notification_preview_application_check",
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
                "api::ordinary_admin_notification_preview_application::tests::",
                "--test-threads=1",
            )
            # inventory prevents silently dropping privacy, validation or no-send branches
            if "test result: ok. 7 passed; 0 failed" not in output:
                raise RuntimeError(f"unexpected notification preview tests:\n{output}")
    print(
        "Ordinary notification previews: seven tests/profile and strict production/test Clippy passed"
    )


if __name__ == "__main__":
    check()
