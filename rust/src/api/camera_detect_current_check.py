#!/usr/bin/env python3
"""Verify the actual detector debugger route without physical image or network effects."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE = API / "camera_detect_current_node_fixture.cjs"
LABEL = "camera detect current wire"


def module(directory: Path, name: str) -> str:
    """Mount one reviewed source file."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def marked_lines(output: str) -> list[str]:
    """Extract one complete ordered exact-byte protocol."""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # reject partial protocols
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete detector protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def check() -> None:
    """Compare actual TypeScript bytes and Rust semantics in both profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-detect-current-"
    ) as temporary:
        scratch = Path(temporary)
        crate = scratch / "route.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + module(HTTP, "api_policy")
            + module(HTTP, "js_safe_integer")
            + module(HTTP, "rate_limit")
            + module(HTTP, "camera_diagnostic_rate")
            + module(HTTP, "application_auth")
            + "#[allow(dead_code)]\n"
            + module(HTTP, "application_owner")
            + module(HTTP, "buffered_response")
            + module(HTTP, "freshness")
            + module(HTTP, "http_entity_digest")
            + "}\npub mod api {\n"
            + module(API, "camera_diagnostic_document_mutation")
            + module(API, "camera_diagnostic_reads")
            + module(API, "camera_detect_current")
            + module(API, "camera_detect_current_wire")
            + "#[allow(dead_code)]\n"
            + module(API, "public_schedule_json")
            + module(API, "public_read_wire")
            + "}\n",
            encoding="utf-8",
        )
        sandbox = [
            "/usr/bin/bwrap",
            "--unshare-net",
            "--unshare-pid",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--bind",
            temporary,
            temporary,
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            f"TMPDIR={temporary}",
        ]

        def run(*command: object) -> str:
            """Run one networkless command and retain its complete diagnostics."""
            completed = subprocess.run(
                [*sandbox, *map(str, command)],
                cwd=ROOT,
                check=False,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
            )
            # surface complete diagnostics
            if completed.returncode:
                raise RuntimeError(
                    f"{' '.join(map(str, command))}:\n{completed.stdout}"
                )
            return completed.stdout

        expected = run(NODE, ORACLE).splitlines()
        # reject missing or nondeterministic evidence
        if len(expected) != 4 or expected != run(NODE, ORACLE).splitlines():
            raise RuntimeError("unexpected detector source observations")
        common = ("--edition=2024", "-Dwarnings", crate)
        # keep production and test lint strict
        for mode in ("--crate-type=rlib", "--test"):
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "route.rmeta",
            )
        # prove debug and optimized equivalence
        for profile in ("0", "3"):
            binary = scratch / "route"
            run(
                RUST / "rustc",
                *common,
                "--test",
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            listing = run(binary, "--list", "--format=terse").splitlines()
            focused = [line for line in listing if "camera_detect_current" in line]
            # freeze the focused inventory
            if len(focused) != 9:
                raise RuntimeError(f"unexpected detector test inventory: {focused!r}")
            result = run(binary, "camera_detect_current::tests::")
            # require every application invariant
            if "6 passed; 0 failed" not in result:
                raise RuntimeError(f"detector application tests failed: {result!r}")
            wire = run(
                binary,
                "camera_detect_current_wire::tests::emits_camera_detect_current_wire",
                "--nocapture",
            )
            actual = marked_lines(wire)
            # compare complete source rows
            if actual != expected:
                raise RuntimeError(
                    f"detector wire mismatch: {actual!r} != {expected!r}"
                )
            wire_policy = run(binary, "camera_detect_current_wire::tests::")
            # require every wire policy invariant
            if "3 passed; 0 failed" not in wire_policy:
                raise RuntimeError(f"detector wire tests failed: {wire_policy!r}")
        print(
            "Camera current detector: four actual TypeScript observations matched Rust opt0/opt3; nine focused tests and strict Clippy passed"
        )


# run only as the explicit checker
if __name__ == "__main__":
    check()
