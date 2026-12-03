#!/usr/bin/env python3
"""Verify the request-local crop service composition through the actual mutation route."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")


def module(directory: Path, name: str) -> str:
    """Mount one actual reviewed source file."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def check() -> None:
    """Compile and run the actual route composition in both optimization profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-ai-crop-application-"
    ) as temporary:
        scratch = Path(temporary)
        crate = scratch / "application.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + "#[allow(dead_code)]\n"
            + module(HTTP, "application_owner")
            + "".join(
                module(HTTP, name)
                for name in (
                    "application_auth",
                    "admin_typed_confirmation",
                    "api_policy",
                    "js_safe_integer",
                    "rate_limit",
                    "camera_diagnostic_rate",
                    "buffered_response",
                    "freshness",
                    "http_entity_digest",
                )
            )
            + "}\npub mod api {\n"
            + module(API, "camera_diagnostic_reads")
            + module(API, "camera_diagnostic_document_mutation")
            + "#[allow(dead_code)]\n"
            + module(API, "public_schedule_json")
            + module(API, "public_read_wire")
            + module(API, "camera_ai_crop_service")
            + module(API, "camera_ai_mutation")
            + module(API, "camera_ai_crop_service_application")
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

        common = ("--edition=2024", "-Dwarnings", crate)
        # keep production and test configurations strict-Clippy clean
        for mode in ("--crate-type=rlib", "--test"):
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "application.rmeta",
            )
        for profile in ("0", "3"):
            binary = scratch / "application"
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
                if "camera_ai_crop_service_application::tests::" in test
            ]
            # inventory prevents silently dropping actual route-composition coverage
            if len(focused) != 3:
                raise RuntimeError(f"unexpected crop application tests: {focused!r}")
            output = run(
                binary,
                "camera_ai_crop_service_application::tests::",
                "--test-threads=1",
            )
            if "3 passed; 0 failed" not in output:
                raise RuntimeError(f"crop application tests failed: {output!r}")
        print(
            "Camera AI crop application: three actual route-composition tests passed opt0/opt3 with strict Clippy"
        )


if __name__ == "__main__":
    check()
