#!/usr/bin/env python3
"""Compile and test admitted owner-admin notification dashboard reads."""

import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
SOURCE = API / "ordinary_admin_notification_read_application.rs"
TESTS = API / "ordinary_admin_notification_read_application_tests.rs"
GRAPH = ROOT / "rust/src/supporter_source_library.rs"
GRAPH_CHECK = ROOT / "rust/src/supporter_source_library_check.py"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
MODULE = "    pub mod ordinary_admin_notification_read_application;\n"
ANCHOR = "    pub mod ordinary_application_dispatch;\n"


def run(*command: object) -> str:
    """Run one bounded source-only command with complete diagnostics."""
    completed = subprocess.run(
        [str(value) for value in command],
        cwd=ROOT,
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # surface the exact failed command and compiler output
    if completed.returncode:
        raise RuntimeError(f"{' '.join(map(str, command))}:\n{completed.stdout}")
    return completed.stdout


def temporary_graph() -> tuple[Path, bool]:
    """Return the mounted graph or one adjacent checker-owned patched copy."""
    text = GRAPH.read_text()
    # reuse later unified integration without rewriting it
    if MODULE in text:
        return GRAPH, False
    # fail closed if the canonical insertion point moved
    if ANCHOR not in text:
        raise RuntimeError("ordinary admin notification read module anchor is missing")
    with tempfile.NamedTemporaryFile(
        dir=GRAPH.parent,
        prefix="ordinary_admin_notification_read_application_graph_",
        suffix=".rs",
        mode="w",
        delete=False,
    ) as handle:
        handle.write(text.replace(ANCHOR, ANCHOR + MODULE, 1))
        path = Path(handle.name)
    return path, True


def check_boundaries() -> None:
    """Require the dashboard owner and reject mutation, send, or replacement security."""
    source = SOURCE.read_text()
    required = (
        "dispatch_admin_business_ordinary(",
        "AdminBusinessDispatchInput::without_body()",
        "AdminBusinessDispatch::Route(route)",
        "let method = route.method();",
        "AdminBusinessMethod::Get | AdminBusinessMethod::Head",
        "AdminBusinessRoute::NotificationPolicy(route)",
        ".execute(",
        "self.response.plan(self.method.as_str(), freshness)",
    )
    # report every missing retained boundary together
    missing = [token for token in required if token not in source]
    if missing:
        raise RuntimeError(
            f"missing ordinary admin notification read owners: {missing}"
        )
    forbidden = (
        "pub trait",
        "AuthMode",
        "authorize(",
        "OwnerIdentity",
        "timing_safe_equal",
        "AdminTypedConfirmationBody",
        "AdminNotificationSend",
        "send_admin_notification",
        "TcpListener",
        "std::net",
        "reqwest",
        "tokio",
        "DATABASE_URL",
        "WSDOT_API_KEY",
    )
    # this application owns no confirmation, send, provider, or credential behavior
    leaked = [token for token in forbidden if token in source]
    if leaked:
        raise RuntimeError(
            f"ordinary admin notification read gained forbidden ownership: {leaked}"
        )


def check() -> None:
    """Verify boundaries, formatting, strict compilation, and both profiles."""
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    check_boundaries()
    graph, remove_graph = temporary_graph()
    graph_check = runpy.run_path(str(GRAPH_CHECK))
    try:
        with tempfile.TemporaryDirectory(
            dir="/dev/shm", prefix="ferry-ordinary-admin-notification-read."
        ) as directory:
            scratch = Path(directory)
            # prove debug and optimized code generation independently
            for profile in ("0", "3"):
                dependencies = graph_check["compile_internal_source_libraries"](
                    scratch / f"internal-{profile}", profile
                )
                # run strict clippy once over the same tested source graph
                if profile == "0":
                    run(
                        RUST / "clippy-driver",
                        "--crate-name",
                        "ordinary_admin_notification_read_application_check",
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
                    "ordinary_admin_notification_read_application_check",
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
                    "api::ordinary_admin_notification_read_application::tests::",
                    "--test-threads=1",
                )
                # require the complete focused read-only inventory
                if "test result: ok. 6 passed; 0 failed" not in output:
                    raise RuntimeError(output)
    finally:
        # remove only the checker-owned adjacent graph copy
        if remove_graph:
            graph.unlink(missing_ok=True)
    print(
        "Ordinary admin notification read: aggregate dashboard and 6 tests/profile passed"
    )


if __name__ == "__main__":
    check()
