#!/usr/bin/env python3
"""Compare actual capture import orchestration to the native domain service."""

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
    """Run the actual TypeScript oracle and strict native checks in temporary storage."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-capture-import-"
    ) as temp:
        scratch = Path(temp)
        crate = scratch / "service.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + module(SRC / "http", "application_auth")
            + module(SRC / "http", "api_policy")
            + module(SRC / "http", "js_safe_integer")
            + module(SRC / "http", "rate_limit")
            + module(SRC / "http", "camera_diagnostic_rate")
            + "#[allow(dead_code)]\n"
            + module(SRC / "http", "application_owner")
            + "}\npub mod api {\n"
            + module(API, "camera_diagnostic_reads")
            + module(API, "camera_diagnostic_document_mutation")
            + module(API, "camera_capture_validation")
            + module(API, "camera_capture_mutation")
            + module(API, "camera_capture_import_service")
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
            """Capture one isolated command and retain its failure output."""
            return subprocess.check_output(
                [*sandbox, *map(str, args)], text=True, stderr=subprocess.STDOUT
            )

        oracle = API / "camera_capture_import_service_node_fixture.cjs"
        expected = run(NODE, oracle).strip()
        # require one deterministic actual-source observation before native compilation
        if not expected.startswith("2|existing,session,records,manifest,ensure,"):
            raise RuntimeError(f"unexpected capture import oracle: {expected!r}")
        if expected != run(NODE, oracle).strip():
            raise RuntimeError("capture import oracle is nondeterministic")
        # compiler profile pass
        for profile in ("0", "3"):
            common = ("--edition=2024", "-Dwarnings", crate)
            # keep both production and test configurations warning-free
            for mode in ("--crate-type=rlib", "--test"):
                run(
                    RUST / "clippy-driver",
                    *common,
                    mode,
                    "--emit=metadata",
                    "-o",
                    scratch / "service.rmeta",
                )
            binary = scratch / "service"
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
                "camera_capture_import_service",
                "--nocapture",
                "--test-threads=1",
            )
            actual = result.split("capture import begin\n", 1)[1].split(
                "\ncapture import end", 1
            )[0]
            # compare the actual source projection plus all focused failure checks
            if actual != expected or "6 passed; 0 failed" not in result:
                raise RuntimeError(
                    f"capture import mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Capture import service: actual TypeScript projection matched Rust opt0/opt3; six tests/profile and strict Clippy passed"
        )


# direct checker entry
if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
