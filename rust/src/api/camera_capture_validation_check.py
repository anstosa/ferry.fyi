#!/usr/bin/env python3
"""Verify native capture-request validation against the actual TypeScript service."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
LABEL = "camera capture validation"


def module(directory: Path, name: str) -> str:
    """Mount one actual reviewed source file."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def marked_lines(output: str) -> list[str]:
    """Extract one complete deterministic source-comparison protocol."""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # a partial protocol cannot establish source parity
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete capture validation protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def check() -> None:
    """Compare actual source behavior and both compiler profiles networklessly."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-capture-validation-"
    ) as temporary:
        scratch = Path(temporary)
        crate = scratch / "validation.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            # production graph excludes application-owner test introspection
            + "#[allow(dead_code)]\n"
            + module(HTTP, "application_owner")
            + "".join(
                module(HTTP, name)
                for name in (
                    "application_auth",
                    "api_policy",
                    "js_safe_integer",
                    "rate_limit",
                    "camera_diagnostic_rate",
                )
            )
            + "}\npub mod api {\n"
            + module(API, "camera_diagnostic_reads")
            + module(API, "camera_diagnostic_document_mutation")
            + module(API, "camera_capture_mutation")
            + module(API, "camera_capture_validation")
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
            """Run one isolated command and retain complete failure diagnostics."""
            completed = subprocess.run(
                [*sandbox, *map(str, command)],
                cwd=ROOT,
                check=False,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
            )
            # surface the exact failed command rather than hiding compiler output
            if completed.returncode:
                raise RuntimeError(
                    f"{' '.join(map(str, command))}:\n{completed.stdout}"
                )
            return completed.stdout

        oracle = API / "camera_capture_validation_node_fixture.cjs"
        expected = marked_lines(run(NODE, oracle))
        # reject missing or nondeterministic TypeScript observations
        if len(expected) != 15 or expected != marked_lines(run(NODE, oracle)):
            raise RuntimeError("unexpected camera capture validation observations")
        common = ("--edition=2024", "-Dwarnings", crate)
        # keep production and test configurations strict-Clippy clean
        for mode in ("--crate-type=rlib", "--test"):
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "validation.rmeta",
            )
        for profile in ("0", "3"):
            binary = scratch / "validation"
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
            focused = [
                test for test in listing if "camera_capture_validation::tests::" in test
            ]
            # inventory prevents silently dropping a focused validation case
            if len(focused) != 6:
                raise RuntimeError(f"unexpected capture validation tests: {focused!r}")
            result = run(binary, "camera_capture_validation::tests::")
            if "6 passed; 0 failed" not in result:
                raise RuntimeError(f"capture validation tests failed: {result!r}")
            emitted = run(
                binary,
                "camera_capture_validation::tests::emits_camera_capture_validation",
                "--nocapture",
            )
            actual = marked_lines(emitted)
            # compare exact success normalization, errors, and config read ordering
            if actual != expected:
                raise RuntimeError(
                    f"capture validation mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Camera capture validation: fifteen actual TypeScript observations matched Rust opt0/opt3; six focused tests and strict Clippy passed"
        )


if __name__ == "__main__":
    check()
