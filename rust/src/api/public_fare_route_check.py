#!/usr/bin/env python3
"""Verify the public fare adapter and exact controller bytes without I/O."""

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
PINS = API / "public_fare_route_pins.json"
ORACLE = API / "public_fare_route_node_fixture.cjs"
GENERATOR = API / "public_fare_route_wire_generate.mjs"
GENERATOR_TEST = API / "public_fare_route_wire_generate.test.mjs"
LABEL = "public fare route oracle"
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
RUST_SOURCES = (
    API / "public_fare_route.rs",
    API / "public_fare_route_wire.rs",
    API / "public_fare_route_tests.rs",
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
    """Reject source, dependency, or tool drift before and after execution."""
    pins = json.loads(PINS.read_text(encoding="utf-8"))
    # Every listed byte contributes to the reviewed differential result.
    for name, expected in pins.items():
        path = Path(name)
        # Repository paths remain relocatable while tool paths stay absolute.
        if not path.is_absolute():
            path = ROOT / path
        actual = digest(path)
        # Stop rather than silently blessing a changed executable or authority.
        if actual != expected:
            raise RuntimeError(
                f"changed public fare route authority: {path} ({actual})"
            )


def run(*command: object, home: Path) -> str:
    """Run one deterministic local command inside the inherited network namespace."""
    arguments = [str(part) for part in command]
    completed = subprocess.run(
        arguments,
        cwd=ROOT,
        env={
            "HOME": str(home),
            "LC_ALL": "C",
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


def compile_json_libraries(directory: Path) -> Path:
    """Compile the existing decoded-JSON traits without a package or Cargo."""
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
    """Compose only the actual fare route and its direct production owners."""
    path.write_text(
        "\n".join(
            (
                "#![forbid(unsafe_code)]",
                "#![allow(dead_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] pub mod contract;',
                "pub mod ssr {",
                f'#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;',
                "}",
                "pub mod http {",
                f'#[path = r"{HTTP / "api_policy.rs"}"] pub mod api_policy;',
                f'#[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;',
                f'#[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;',
                f'#[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;',
                f'#[path = r"{HTTP / "js_safe_integer.rs"}"] pub mod js_safe_integer;',
                f'#[path = r"{HTTP / "rate_limit.rs"}"] pub mod rate_limit;',
                "}",
                "pub mod api {",
                f'#[path = r"{API / "fares.rs"}"] pub mod fares;',
                f'#[path = r"{API / "public_fare_task_owner.rs"}"] pub mod public_fare_task_owner;',
                f'#[path = r"{API / "public_fare_catalog_service.rs"}"] pub mod public_fare_catalog_service;',
                f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;',
                f'#[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;',
                f'#[path = r"{API / "public_fare_route_wire.rs"}"] pub mod public_fare_route_wire;',
                f'#[path = r"{API / "public_fare_route.rs"}"] pub mod public_fare_route;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


def marked_lines(output: str) -> list[str]:
    """Extract the exact ordered rows from one fixture execution."""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # Each run must contain one complete protocol block only.
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete fare wire protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def test_count(output: str) -> int:
    """Require one complete successful focused Rust summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # Partial output cannot establish the requested validation count.
    if match is None:
        raise RuntimeError(f"missing fare route test summary:\n{output}")
    return int(match.group(1))


def check() -> None:
    """Run formatting, static checks, both Rust profiles, and direct Node parity."""
    verify_pins()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-public-fare-route."
    ) as temporary:
        scratch = Path(temporary)
        run(RUFF, "check", "--no-cache", __file__, home=scratch)
        run(RUFF, "format", "--no-cache", "--check", __file__, home=scratch)
        run(NODE, "--check", ORACLE, home=scratch)
        run(NODE, "--check", GENERATOR, home=scratch)
        run(NODE, "--check", GENERATOR_TEST, home=scratch)
        run(NODE, PRETTIER, "--check", ORACLE, GENERATOR, GENERATOR_TEST, home=scratch)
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
        # The representative protocol intentionally covers all response states plus HEAD.
        if len(expected) != 10:
            raise RuntimeError(
                f"unexpected Node fare route case count: {len(expected)}"
            )

        json_library = compile_json_libraries(scratch)
        crate = scratch / "fare_route.rs"
        binary = scratch / "fare_route_tests"
        write_crate(crate)
        flags = (
            "--extern",
            f"js_json_text={json_library}",
            "-L",
            f"dependency={scratch}",
        )
        # Check both ordinary production wiring and the complete focused test graph.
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
                scratch / "fare_route.rmeta",
                home=scratch,
            )

        counts = []
        # Debug and optimized code generation must preserve exact response bytes.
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
                "api::public_fare_route_wire::tests::",
                "--test-threads=1",
                "--nocapture",
                home=scratch,
            )
            counts.append(test_count(route_output))
            actual = marked_lines(route_output)
            # Direct actual controller bytes, lengths, ETags, and HEAD behavior must match.
            if actual != expected:
                raise RuntimeError(
                    "public fare route wire differs\n"
                    f"Node:\n{expected}\nRust:\n{actual}"
                )
            service_output = run(
                binary,
                "api::public_fare_catalog_service::tests::",
                "--test-threads=1",
                home=scratch,
            )
            # Keep the connected cache/provider/task owner behavior intact.
            if test_count(service_output) != 11:
                raise RuntimeError(service_output)
        # Both compilation profiles must run the same five route tests.
        if counts != [5, 5]:
            raise RuntimeError(f"unexpected fare route test counts: {counts}")
    verify_pins()
    print(
        "public fare route: 10 actual TypeScript controller/Express byte cases "
        "matched 5 Rust route tests in debug and optimized profiles; 11 connected "
        "service tests passed per profile; Clippy/rustfmt/Ruff/Prettier/generator passed"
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
