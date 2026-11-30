#!/usr/bin/env python3
"""Verify the unmounted native capture-import application adapter."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = "/usr/bin/bwrap"


def module(directory: Path, name: str) -> str:
    """Mount one actual reviewed source file."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def check() -> None:
    """Compile and test the adapter under strict isolated production and test graphs."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-capture-import-application-"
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
            + "#[allow(dead_code)]\n"
            + module(API, "public_schedule_json")
            + module(API, "public_read_wire")
            + module(API, "camera_diagnostic_reads")
            + module(API, "camera_diagnostic_read_wire")
            + module(API, "camera_diagnostic_document_mutation")
            + module(API, "camera_capture_validation")
            + module(API, "camera_capture_mutation")
            + module(API, "camera_capture_summary_service")
            + module(API, "camera_capture_lifecycle_service")
            + module(API, "camera_capture_import_service")
            + module(API, "camera_capture_import_service_application")
            + "}\n",
            encoding="utf-8",
        )
        sandbox = [
            BWRAP,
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
                text=True,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
            )
            # failed command guard
            if completed.returncode:
                raise RuntimeError(
                    f"{' '.join(map(str, command))}:\n{completed.stdout}"
                )
            return completed.stdout

        common = ("--edition=2024", "-Dwarnings", crate)
        runtime_error = run(
            NODE,
            "-e",
            "try { const frame = null; `${frame.cameraId}:${frame.sha256}`; } "
            "catch (error) { process.stdout.write(error.message); }",
        )
        # pin the exact current Error text used for the outside-schema null frame
        if runtime_error != "Cannot read properties of null (reading 'cameraId')":
            raise RuntimeError(f"unexpected null-frame Error text: {runtime_error!r}")
        # strict graph pass
        for mode in ("--crate-type=rlib", "--test"):
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "application.rmeta",
            )
        # optimizer profile pass
        for profile in ("0", "3"):
            binary = scratch / f"application-{profile}"
            run(
                RUST / "rustc",
                *common,
                "--test",
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            result = run(
                binary,
                "camera_capture_import_service_application::tests::",
                "--test-threads=1",
            )
            # focused inventory guard
            if "4 passed; 0 failed" not in result:
                raise RuntimeError(f"unexpected import application tests:\n{result}")
        print(
            "Capture import application: four tests/profile and strict production/test Clippy passed"
        )


# direct checker entry
if __name__ == "__main__":
    check()
