#!/usr/bin/env python3
"""Verify supporter route bytes against the socketless TypeScript controller."""

from __future__ import annotations

import hashlib
import json
import os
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
PINS = API / "supporter_status_route_wire_pins.json"
ORACLE = API / "supporter_status_route_wire_node_fixture.cjs"
GENERATOR = API / "supporter_status_route_wire_generate.mjs"
GENERATOR_TEST = API / "supporter_status_route_wire_generate.test.mjs"
LABEL = "supporter status route oracle"
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
RUST_SOURCES = (
    API / "supporter_status_route.rs",
    API / "supporter_status_route_wire.rs",
    API / "supporter_status_route_wire_tests.rs",
    API / "supporter_preferences.rs",
    API / "supporter_preferences_route_wire.rs",
)


def digest(path: Path) -> str:
    """Hash one reviewed authority in bounded chunks."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # Keep validation memory independent from source size.
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def verify_pins() -> None:
    """Reject source, dependency, or tool drift around validation."""
    pins = json.loads(PINS.read_text(encoding="utf-8"))
    # Every listed byte contributes to the reviewed differential result.
    for name, expected in pins.items():
        path = Path(name)
        # Repository paths remain relocatable while tool paths stay absolute.
        if not path.is_absolute():
            path = ROOT / path
        actual = digest(path)
        # Stop rather than silently blessing changed authority bytes.
        if actual != expected:
            raise RuntimeError(
                f"changed supporter status wire authority: {path} ({actual})"
            )


def run(*command: object, home: Path) -> str:
    """Run one deterministic local command in the inherited namespace."""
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
    # Surface complete diagnostics for the first failing command.
    if completed.returncode:
        raise RuntimeError(f"{' '.join(arguments)}:\n{completed.stdout}")
    return completed.stdout


def write_crate(path: Path) -> None:
    """Compose only the supporter route wire and its direct production owners."""
    path.write_text(
        "\n".join(
            (
                "#![forbid(unsafe_code)]",
                "#![allow(dead_code)]",
                f'#[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter;',
                "pub mod contract {",
                "pub use crate::generated_supporter;",
                "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
                "pub struct WsfStatus {",
                "pub core_ready: Option<bool>,",
                "pub offline: bool,",
                "pub warming: Option<bool>,",
                "}",
                "}",
                "pub mod ssr {",
                f'#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;',
                "}",
                "pub mod http {",
                f'#[path = r"{HTTP / "application_auth.rs"}"] pub mod application_auth;',
                f'#[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;',
                f'#[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;',
                f'#[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;',
                "}",
                "pub mod api {",
                f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;',
                f'#[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;',
                f'#[path = r"{API / "supporter_status_route.rs"}"] pub mod supporter_status_route;',
                f'#[path = r"{API / "supporter_status_route_wire.rs"}"] pub mod supporter_status_route_wire;',
                f'#[path = r"{API / "supporter_preferences.rs"}"] pub mod supporter_preferences;',
                f'#[path = r"{API / "supporter_preferences_route_wire.rs"}"] pub mod supporter_preferences_route_wire;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


def marked_lines(output: str) -> list[str]:
    """Extract one complete ordered differential protocol block."""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # Each execution must contain exactly one complete protocol block.
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete supporter wire protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def test_count(output: str) -> int:
    """Require one complete successful focused Rust summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # Partial output cannot establish the requested validation count.
    if match is None:
        raise RuntimeError(f"missing supporter wire test summary:\n{output}")
    return int(match.group(1))


def build_scalar_libraries(scratch: Path, profile: str) -> list[str]:
    """Compile only the existing in-repo scalar and decoded JSON view crates."""
    flags = ["-L", f"dependency={scratch}"]
    # the compiler receives each previously built exact dependency
    for name in ("js_number_text", "js_json_text"):
        output = scratch / f"lib{name}.rlib"
        run(
            RUST / "rustc",
            "--edition=2024",
            "-Dwarnings",
            "--crate-type=rlib",
            "-C",
            f"opt-level={profile}",
            *flags,
            ROOT / f"rust/spikes/{name}.rs",
            "-o",
            output,
            home=scratch,
        )
        flags.extend(("--extern", f"{name}={output}"))
    return flags


def check() -> None:
    """Run static checks, both Rust profiles, and exact controller parity."""
    verify_pins()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-status-wire."
    ) as temporary:
        scratch = Path(temporary)
        run(RUFF, "check", "--no-cache", __file__, home=scratch)
        run(RUFF, "format", "--no-cache", "--check", __file__, home=scratch)
        run(NODE, "--check", ORACLE, home=scratch)
        run(NODE, "--check", GENERATOR, home=scratch)
        run(NODE, "--check", GENERATOR_TEST, home=scratch)
        run(
            NODE,
            PRETTIER,
            "--check",
            ORACLE,
            GENERATOR,
            GENERATOR_TEST,
            home=scratch,
        )
        run(NODE, GENERATOR, "--check", home=scratch)
        run(NODE, GENERATOR_TEST, home=scratch)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--config",
            "skip_children=true",
            "--check",
            *RUST_SOURCES,
            home=scratch,
        )

        expected = marked_lines(run(NODE, ORACLE, home=scratch))
        # The fixture covers GET, HEAD, both auth branches, and reconcile fallbacks.
        if len(expected) != 12:
            raise RuntimeError(
                f"unexpected TypeScript supporter wire case count: {len(expected)}"
            )

        crate = scratch / "supporter_status_wire.rs"
        binary = scratch / "supporter_status_wire_tests"
        write_crate(crate)
        scalar_flags = build_scalar_libraries(scratch, "0")
        # Check ordinary production wiring and the focused test graph independently.
        for test_flag in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *test_flag,
                *scalar_flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                scratch / "supporter-status-wire.rmeta",
                home=scratch,
            )

        counts = []
        # Debug and optimized code generation must preserve response bytes.
        for profile in ("0", "3"):
            # match existing scalar code generation to the tests
            if profile == "3":
                scalar_flags = build_scalar_libraries(scratch, profile)
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                *scalar_flags,
                crate,
                "-o",
                binary,
                home=scratch,
            )
            output = run(
                binary,
                "api::supporter_status_route_wire::tests::",
                "--test-threads=1",
                "--nocapture",
                home=scratch,
            )
            counts.append(test_count(output))
            actual = marked_lines(output)
            # Bytes, ETags, lengths, metadata, effect order, and final status must match.
            if actual != expected:
                raise RuntimeError(
                    f"supporter status wire differs\nNode:\n{expected}\nRust:\n{actual}"
                )
        # Both profiles must execute the four focused wire tests.
        if counts != [4, 4]:
            raise RuntimeError(f"unexpected supporter wire test counts: {counts}")
    verify_pins()
    print(
        "supporter status/preference route wire: 12 socketless TypeScript controller/Express "
        "cases matched 4 Rust tests in debug and optimized profiles; "
        "Clippy/rustfmt/Ruff/Prettier/generator passed"
    )


def main() -> None:
    """Re-execute the checker inside one local networkless namespace."""
    verify_pins()
    environment = os.environ.copy()
    environment.update({"LC_ALL": "C", "TMPDIR": "/dev/shm"})
    result = subprocess.run(
        [
            *ISOLATION,
            sys.executable,
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        cwd=ROOT,
        env=environment,
        check=False,
    )
    # Preserve the isolated checker's exact failure status.
    if result.returncode:
        raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
