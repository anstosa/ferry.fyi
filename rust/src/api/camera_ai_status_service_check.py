#!/usr/bin/env python3
"""Verify native camera-AI status behavior against the actual TypeScript service."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
LABEL = "camera ai status service"


def module(directory: Path, name: str) -> str:
    """mount one actual reviewed source file"""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def marked_lines(output: str) -> list[str]:
    """extract one complete deterministic source-comparison protocol"""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # a partial protocol cannot establish source parity
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete camera AI status protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def check() -> None:
    """compare actual source behavior and both compiler profiles networklessly"""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-ai-status-"
    ) as temporary:
        scratch = Path(temporary)
        crate = scratch / "status.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod http {\n"
            + module(HTTP, "application_auth")
            + module(HTTP, "api_policy")
            + module(HTTP, "js_safe_integer")
            + "#[allow(dead_code)]\n"
            + module(HTTP, "application_owner")
            + module(HTTP, "camera_diagnostic_rate")
            + module(HTTP, "rate_limit")
            + "}\n"
            "pub mod api {\n"
            + module(API, "camera_diagnostic_reads")
            + module(API, "camera_ai_read_application")
            + module(API, "camera_ai_status_service")
            + module(API, "camera_ai_status_service_adapter")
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
            """run one isolated command and retain complete failure diagnostics"""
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

        oracle = API / "camera_ai_status_service_node_fixture.cjs"
        expected = marked_lines(run(NODE, oracle))
        # reject missing or nondeterministic TypeScript observations
        if len(expected) != 9 or expected != marked_lines(run(NODE, oracle)):
            raise RuntimeError("unexpected camera AI status observations")
        common = ("--edition=2024", "-Dwarnings", crate)
        # keep production and test configurations strict-Clippy clean
        for mode in ("--crate-type=rlib", "--test"):
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "status.rmeta",
            )
        # compare both unoptimized and optimized native behavior
        for profile in ("0", "3"):
            binary = scratch / "status"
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
                test for test in listing if "camera_ai_status_service::tests::" in test
            ]
            # inventory prevents silently dropping a focused service case
            if len(focused) != 7:
                raise RuntimeError(f"unexpected camera AI status tests: {focused!r}")
            adapter = [
                test
                for test in listing
                if "camera_ai_status_service_adapter::tests::" in test
            ]
            # compile and retain both existing-port adapter checks
            if len(adapter) != 2:
                raise RuntimeError(
                    f"unexpected camera AI status adapter tests: {adapter!r}"
                )
            result = run(binary, "camera_ai_status_service::tests::")
            if "7 passed; 0 failed" not in result:
                raise RuntimeError(f"camera AI status tests failed: {result!r}")
            adapter_result = run(binary, "camera_ai_status_service_adapter::tests::")
            if "2 passed; 0 failed" not in adapter_result:
                raise RuntimeError(
                    f"camera AI status adapter tests failed: {adapter_result!r}"
                )
            emitted = run(
                binary,
                "camera_ai_status_service::tests::emits_camera_ai_status_service",
                "--nocapture",
            )
            actual = marked_lines(emitted)
            # compare DTO fields, exact failures, ordering, and initialization reuse
            if actual != expected:
                raise RuntimeError(
                    f"camera AI status mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Camera AI status service: nine actual TypeScript observations matched Rust opt0/opt3; seven service and two existing-port adapter tests plus strict Clippy passed"
        )


if __name__ == "__main__":
    check()
