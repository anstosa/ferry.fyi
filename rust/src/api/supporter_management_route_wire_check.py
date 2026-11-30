#!/usr/bin/env python3
"""Verify the supporter management route adapter without physical I/O."""

from __future__ import annotations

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
PERSISTENCE = SRC / "persistence"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
ORACLE = API / "supporter_management_route_wire_node_fixture.cjs"
LABEL = "supporter management route oracle"
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
RUST_SOURCES = (
    API / "supporter_management_route_wire.rs",
    API / "supporter_management_route_wire_tests.rs",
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


def compile_json_libraries(directory: Path) -> Path:
    """Compile the existing decoded-JSON traits without Cargo or packages."""
    number = directory / "libjs_number_text.rlib"
    json_library = directory / "libjs_json_text.rlib"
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
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_json_text",
        "--crate-type=rlib",
        "-Dwarnings",
        ROOT / "rust/spikes/js_json_text.rs",
        "--extern",
        f"js_number_text={number}",
        "-L",
        f"dependency={directory}",
        "-o",
        json_library,
        home=directory,
    )
    return json_library


def write_crate(path: Path) -> None:
    """Compose the adapter and its exact application dependencies only."""
    path.write_text(
        "\n".join(
            (
                "#![forbid(unsafe_code)]",
                "#![allow(dead_code)]",
                "pub mod contract {",
                "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
                "pub struct WsfStatus {",
                "pub core_ready: Option<bool>,",
                "pub offline: bool,",
                "pub warming: Option<bool>,",
                "}",
                f'#[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter;',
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
                f'#[path = r"{PERSISTENCE / "supporter_management_admission.rs"}"] pub mod supporter_management_admission;',
                "pub mod persistence {",
                "pub use crate::supporter_management_admission;",
                f'#[path = r"{PERSISTENCE / "supporter_runtime_read.rs"}"] pub mod supporter_runtime_read;',
                f'#[path = r"{PERSISTENCE / "supporter_management_read_sql.rs"}"] pub mod supporter_management_read_sql;',
                "}",
                "pub mod api {",
                f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;',
                f'#[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;',
                f'#[path = r"{API / "supporter_management.rs"}"] pub mod supporter_management;',
                f'#[path = r"{API / "supporter_management_application.rs"}"] pub mod supporter_management_application;',
                f'#[path = r"{API / "supporter_management_route_wire.rs"}"] pub mod supporter_management_route_wire;',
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
        raise RuntimeError(f"incomplete management wire protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def test_count(output: str) -> int:
    """Read one complete successful focused test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # Partial output cannot establish test completion.
    if match is None:
        raise RuntimeError(f"missing management wire test summary:\n{output}")
    return int(match.group(1))


def check() -> None:
    """Run source parity, strict checks, and both code-generation profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-management-wire."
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
        expected = marked_lines(run(NODE, ORACLE, home=scratch))
        # The actual controller exposes success, rate refusal, and shared failure.
        if len(expected) != 3:
            raise RuntimeError(f"unexpected management case count: {len(expected)}")

        json_library = compile_json_libraries(scratch)
        crate = scratch / "supporter_management_wire.rs"
        binary = scratch / "supporter_management_wire_tests"
        write_crate(crate)
        flags = (
            "--extern",
            f"js_json_text={json_library}",
            "-L",
            f"dependency={scratch}",
        )
        # Check production wiring and the focused test graph separately.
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
                scratch / "supporter-management-wire.rmeta",
                home=scratch,
            )

        route_counts = []
        application_counts = []
        # Require identical bytes and application behavior in both profiles.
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
            route_output = run(
                binary,
                "api::supporter_management_route_wire::tests::",
                "--test-threads=1",
                "--nocapture",
                home=scratch,
            )
            route_counts.append(test_count(route_output))
            actual = marked_lines(route_output)
            # Compare bytes, ordering, validators, and all route-owned metadata.
            if actual != expected:
                raise RuntimeError(
                    "supporter management wire differs\n"
                    f"Node:\n{expected}\nRust:\n{actual}"
                )
            application_output = run(
                binary,
                "api::supporter_management_application::tests::",
                "--test-threads=1",
                home=scratch,
            )
            application_counts.append(test_count(application_output))
        # Both profiles execute four adapter and four connected application tests.
        if route_counts != [4, 4] or application_counts != [4, 4]:
            raise RuntimeError(
                f"unexpected test counts: route={route_counts}, app={application_counts}"
            )
    print(
        "supporter management route: 3 socketless TypeScript controller/Express "
        "responses matched 4 Rust adapter tests in debug and optimized profiles; "
        "4 connected application tests/profile and strict checks passed"
    )


def main() -> None:
    """Re-execute validation inside one local networkless namespace."""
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
    # Preserve the isolated checker's failure status.
    if result.returncode:
        raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
