#!/usr/bin/env python3
"""Verify the source-only manual camera-AI lifecycle owner."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")


def module(name: str) -> str:
    """Mount one actual reviewed API source file."""
    return f'#[path = r"{API / (name + ".rs")}"] pub mod {name};\n'


def check() -> None:
    """Compile, lint, and execute focused lifecycle tests networklessly."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-ai-lifecycle-"
    ) as temporary:
        scratch = Path(temporary)
        crate = scratch / "lifecycle.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod api {\n"
            + module("camera_ai_status_service")
            + module("camera_ai_lifecycle_service")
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
            f"TMPDIR={temporary}",
        ]

        def run(*command: object) -> str:
            """Run one isolated command and preserve complete diagnostics."""
            completed = subprocess.run(
                [*sandbox, *map(str, command)],
                cwd=ROOT,
                check=False,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
            )
            # surface the exact failed command instead of hiding compiler output
            if completed.returncode:
                raise RuntimeError(
                    f"{' '.join(map(str, command))}:\n{completed.stdout}"
                )
            return completed.stdout

        common = ("--edition=2024", "-Dwarnings", crate)
        # keep both production and test configurations strict-Clippy clean
        for mode in ("--crate-type=rlib", "--test"):
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "lifecycle.rmeta",
            )
        # source behavior must remain identical with and without optimization
        for profile in ("0", "3"):
            binary = scratch / "lifecycle"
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
                test
                for test in listing
                if "camera_ai_lifecycle_service::tests::" in test
            ]
            # inventory prevents silently dropping a lifecycle contract case
            if len(focused) != 10:
                raise RuntimeError(f"unexpected lifecycle tests: {focused!r}")
            result = run(
                binary,
                "camera_ai_lifecycle_service::tests::",
                "--test-threads=1",
            )
            if "10 passed; 0 failed" not in result:
                raise RuntimeError(f"camera AI lifecycle tests failed: {result!r}")
        print(
            "Camera AI lifecycle service: ten focused source-parity tests passed at opt0/opt3 with strict Clippy"
        )


# direct execution runs the bounded checker once
if __name__ == "__main__":
    check()
