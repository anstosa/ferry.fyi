#!/usr/bin/env python3
"""Verify static and private ad-report responses without physical I/O."""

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
ORACLE = API / "ad_report_route_wire_node_fixture.cjs"
LABEL = "ad report route oracle"
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
RUST_SOURCES = (
    API / "ad_report_surface.rs",
    API / "ad_report_surface_tests.rs",
    API / "ad_report_application.rs",
    API / "ad_report_route_wire.rs",
    API / "ad_report_route_wire_tests.rs",
)


def run(*command: object, home: Path) -> str:
    """Run one deterministic command with complete diagnostics."""
    # Normalize every command component before process admission.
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
    """Compose report service, retained application, and transport dependencies."""
    path.write_text(
        "\n".join(
            (
                "#![forbid(unsafe_code)]",
                "#![allow(dead_code)]",
                "pub mod contract {",
                f'#[path = r"{SRC / "contract/generated_ads.rs"}"] pub mod generated_ads;',
                "}",
                "pub mod ssr {",
                f'#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;',
                "}",
                "pub mod http {",
                f'#[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;',
                f'#[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;',
                f'#[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;',
                "}",
                "pub mod api {",
                f'#[path = r"{API / "ad_report_service.rs"}"] pub mod ad_report_service;',
                f'#[path = r"{API / "ad_report_surface.rs"}"] pub mod ad_report_surface;',
                f'#[path = r"{API / "ad_report_application.rs"}"] pub mod ad_report_application;',
                f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;',
                f'#[path = r"{API / "ad_report_route_wire.rs"}"] pub mod ad_report_route_wire;',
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
        raise RuntimeError(f"incomplete ad report protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def test_count(output: str) -> int:
    """Read one complete successful focused test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # Partial output cannot establish test completion.
    if match is None:
        raise RuntimeError(f"missing ad report test summary:\n{output}")
    return int(match.group(1))


def check() -> None:
    """Run source parity, strict checks, and both code-generation profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ad-report-wire."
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
        # Cover both static routers, HEAD, JSON, CSV, not-found, and rate refusal.
        if len(expected) != 13:
            raise RuntimeError(f"unexpected ad report case count: {len(expected)}")

        number_library = compile_number_library(scratch)
        crate = scratch / "ad_report_wire.rs"
        binary = scratch / "ad_report_wire_tests"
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
                scratch / "ad-report-wire.rmeta",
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
                "api::ad_report_route_wire::tests::",
                "--test-threads=1",
                "--nocapture",
                home=scratch,
            )
            counts.append(test_count(output))
            actual = marked_lines(output)
            # Compare exact bytes, headers, validators, and rate metadata.
            if actual != expected:
                raise RuntimeError(
                    f"ad report wire differs\nNode:\n{expected}\nRust:\n{actual}"
                )
        # Both profiles execute the differential and three route invariants.
        if counts != [4, 4]:
            raise RuntimeError(f"unexpected ad report test counts: {counts}")
    print(
        "ad report route: 13 socketless TypeScript controller/Express responses "
        "matched 4 Rust route tests in debug and optimized profiles; retained "
        "token-private application and strict checks passed"
    )


def main() -> None:
    """Return a nonzero exit status with one bounded failure diagnostic."""
    try:
        check()
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        print(error, file=sys.stderr)
        raise SystemExit(1) from error


# Run only when invoked as the focused validation entry point.
if __name__ == "__main__":
    main()
