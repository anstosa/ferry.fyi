#!/usr/bin/env python3
"""Verify owner content route composition and bytes without physical effects."""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
ORACLE = API / "admin_content_route_wire_node_fixture.cjs"
LABEL = "admin content route oracle"
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
RUST_SOURCES = (
    API / "admin_content_application.rs",
    API / "admin_content_policy.rs",
    API / "admin_content_route_wire.rs",
    API / "admin_content_route_wire_tests.rs",
)


def run(*command: object, home: Path) -> str:
    """Run one deterministic command with complete diagnostics."""
    arguments = [str(part) for part in command]
    completed = subprocess.run(
        arguments,
        cwd=ROOT,
        env={
            "HOME": str(home),
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
            "TMPDIR": "/dev/shm",
        },
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # Surface the first failing command and all diagnostics.
    if completed.returncode:
        raise RuntimeError(f"{' '.join(arguments)}:\n{completed.stdout}")
    return completed.stdout


def compile_number_library(directory: Path) -> Path:
    """Compile the existing ECMAScript number formatter without Cargo."""
    number = directory / "libjs_number_text.rlib"
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_number_text",
        "--crate-type=rlib",
        "-Dwarnings",
        ROOT / "rust/spikes/js_number_text.rs",
        "-o",
        number,
        home=directory,
    )
    return number


def write_crate(path: Path) -> None:
    """Compose the route, service adapter, and exact shared dependencies."""
    path.write_text(
        "\n".join(
            (
                "#![forbid(unsafe_code)]",
                "#![allow(dead_code)]",
                f'#[path = r"{HTTP / "cache.rs"}"] pub mod cache;',
                f'#[path = r"{SRC / "discovery/mod.rs"}"] pub mod discovery;',
                "pub mod contract {",
                "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
                "pub struct WsfStatus {",
                "pub core_ready: Option<bool>,",
                "pub offline: bool,",
                "pub warming: Option<bool>,",
                "}",
                f'#[path = r"{SRC / "contract/generated_admin.rs"}"] pub mod generated_admin;',
                "}",
                "pub mod ssr {",
                f'#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;',
                "}",
                "pub mod http {",
                "pub use crate::cache;",
                f'#[path = r"{HTTP / "admin_typed_confirmation.rs"}"] pub mod admin_typed_confirmation;',
                f'#[path = r"{HTTP / "application_auth.rs"}"] pub mod application_auth;',
                f'#[path = r"{HTTP / "application_owner.rs"}"] pub mod application_owner;',
                f'#[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;',
                f'#[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;',
                f'#[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;',
                f'#[path = r"{HTTP / "js_safe_integer.rs"}"] pub mod js_safe_integer;',
                "}",
                "pub mod api {",
                f'#[path = r"{API / "admin_content_policy.rs"}"] pub mod admin_content_policy;',
                f'#[path = r"{API / "public_content_read.rs"}"] pub mod public_content_read;',
                f'#[path = r"{API / "admin_content_service.rs"}"] pub mod admin_content_service;',
                f'#[path = r"{API / "admin_content_application.rs"}"] pub mod admin_content_application;',
                f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;',
                f'#[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;',
                f'#[path = r"{API / "admin_content_route_wire.rs"}"] pub mod admin_content_route_wire;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


def marked_lines(output: str) -> list[str]:
    """Extract one complete ordered byte protocol."""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # Every execution must contain exactly one complete protocol block.
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete admin content protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def test_count(output: str) -> int:
    """Read one complete successful focused test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # Partial output cannot establish test completion.
    if match is None:
        raise RuntimeError(f"missing admin content test summary:\n{output}")
    return int(match.group(1))


def check() -> None:
    """Run source parity, strict checks, and both code-generation profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-content-wire."
    ) as temporary:
        scratch = Path(temporary)
        run(RUFF, "check", "--no-cache", __file__, home=scratch)
        run(RUFF, "format", "--no-cache", "--check", __file__, home=scratch)
        run(NODE, "--check", ORACLE, home=scratch)
        run(NODE, PRETTIER, "--check", ORACLE, home=scratch)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--config",
            "skip_children=true",
            "--check",
            *RUST_SOURCES,
            home=scratch,
        )
        expected = marked_lines(run(*ISOLATION, NODE, ORACLE, home=scratch))
        # Cover read/head, every mutation shape, typed refusal, and shared failure.
        if len(expected) != 10:
            raise RuntimeError(f"unexpected admin content case count: {len(expected)}")

        number_library = compile_number_library(scratch)
        crate = scratch / "admin_content_wire.rs"
        binary = scratch / "admin_content_wire_tests"
        write_crate(crate)
        flags = (
            "--extern",
            f"js_number_text={number_library}",
            "-L",
            f"dependency={scratch}",
        )
        # Check connected production wiring and the focused test graph separately.
        for test_flag in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *test_flag,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                *flags,
                "-o",
                scratch / "admin-content-wire.rmeta",
                home=scratch,
            )

        counts = []
        # Require identical bytes and effect ordering in both profiles.
        for profile in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                crate,
                *flags,
                "-o",
                binary,
                home=scratch,
            )
            output = run(
                *ISOLATION,
                binary,
                "api::admin_content_route_wire::tests::",
                "--test-threads=1",
                "--nocapture",
                home=scratch,
            )
            counts.append(test_count(output))
            actual = marked_lines(output)
            # Compare bytes, ordering, validators, and all route-owned metadata.
            if actual != expected:
                raise RuntimeError(
                    f"admin content wire differs\nNode:\n{expected}\nRust:\n{actual}"
                )
        # Both profiles execute the byte differential and two route invariants.
        if counts != [3, 3]:
            raise RuntimeError(f"unexpected admin content test counts: {counts}")
    print(
        "admin content route: 10 socketless TypeScript controller/Express "
        "responses matched 3 Rust route tests in debug and optimized profiles; "
        "connected service adapter, production/test clippy, and isolation passed"
    )


def main() -> None:
    """Return a nonzero exit status with one bounded failure diagnostic."""
    try:
        check()
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        print(error, file=sys.stderr)
        raise SystemExit(1) from error


if __name__ == "__main__":
    main()
