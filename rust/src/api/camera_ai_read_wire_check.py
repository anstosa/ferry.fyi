#!/usr/bin/env python3
"""Compare actual owner camera AI reads with the Rust application and wire."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = "/usr/bin/bwrap"


def module(directory: Path, name: str) -> str:
    """Mount one actual reviewed source file."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def check() -> None:
    """Run source parity and both compiler profiles in bounded temporary storage."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-ai-read-wire-"
    ) as temp:
        scratch = Path(temp)
        crate = scratch / "route.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + "".join(
                module(SRC / "http", name)
                for name in (
                    "api_policy",
                    "js_safe_integer",
                    "rate_limit",
                    "camera_diagnostic_rate",
                    "application_auth",
                    "buffered_response",
                    "freshness",
                    "http_entity_digest",
                )
            )
            + "#[allow(dead_code)]\n"
            + module(SRC / "http", "application_owner")
            + "}\npub mod api {\n"
            + "".join(
                module(API, name)
                for name in (
                    "camera_diagnostic_reads",
                    "camera_ai_read_application",
                    "camera_ai_read_wire",
                )
            )
            + "#[allow(dead_code)]\n"
            + module(API, "public_schedule_json")
            + module(API, "public_read_wire")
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
            temp,
            temp,
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            f"TMPDIR={temp}",
        ]

        def run(*args: object) -> str:
            """Capture one isolated command and preserve failure output."""
            return subprocess.check_output(
                [*sandbox, *map(str, args)], text=True, stderr=subprocess.STDOUT
            )

        oracle = API / "camera_ai_read_wire_node_fixture.cjs"
        expected = run(NODE, oracle).splitlines()
        # reject missing or nondeterministic source observations
        if len(expected) != 8 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unexpected camera AI read observations")

        for profile in ("0", "3"):
            common = ("--edition=2024", "-Dwarnings", crate)
            # keep production and test configurations warning-free
            for mode in ("--crate-type=rlib", "--test"):
                run(
                    RUST / "clippy-driver",
                    *common,
                    mode,
                    "--emit=metadata",
                    "-o",
                    scratch / "route.rmeta",
                )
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
            application = [
                test
                for test in listing
                if "camera_ai_read_application::tests::" in test
            ]
            if len(application) != 7:
                raise RuntimeError(
                    f"unexpected camera AI application inventory: {application!r}"
                )
            result = run(binary, "camera_ai_read_application::tests::")
            if "7 passed; 0 failed" not in result:
                raise RuntimeError(f"camera AI application tests failed: {result!r}")
            result = run(
                binary,
                "api::camera_ai_read_wire::tests::emits_camera_ai_read_wire",
                "--nocapture",
            )
            actual = (
                result.split("camera ai read wire begin\n", 1)[1]
                .split("\ncamera ai read wire end", 1)[0]
                .splitlines()
            )
            # compare status, headers, field order, bytes, HEAD, and effect arguments
            if actual != expected:
                raise RuntimeError(
                    f"camera AI read wire mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Camera AI reads: eight actual TypeScript observations matched Rust opt0/opt3; seven application tests and strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
