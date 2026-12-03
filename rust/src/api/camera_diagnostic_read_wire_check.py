#!/usr/bin/env python3
"""Compare actual development camera diagnostic reads with Rust exact bytes."""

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
        dir="/dev/shm", prefix="ferry-camera-diagnostic-read-wire-"
    ) as temp:
        scratch = Path(temp)
        crate = scratch / "route.rs"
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
            + module(SRC / "http", "buffered_response")
            + module(SRC / "http", "freshness")
            + module(SRC / "http", "http_entity_digest")
            # standalone production compilation does not expose test introspection
            + "#[allow(dead_code)]\n"
            + module(SRC / "http", "application_owner")
            + "}\npub mod api {\n"
            + module(API, "camera_diagnostic_reads")
            + module(API, "camera_diagnostic_read_wire")
            # the adapter needs only the shared JSON writer subset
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

        oracle = API / "camera_diagnostic_read_wire_node_fixture.cjs"
        expected = run(NODE, oracle).splitlines()
        # reject missing or nondeterministic source observations
        if len(expected) != 8 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unexpected camera diagnostic read observations")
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
            result = run(
                binary,
                "api::camera_diagnostic_read_wire::tests::emits_camera_diagnostic_read_wire",
                "--nocapture",
            )
            actual = (
                result.split("camera diagnostic read wire begin\n", 1)[1]
                .split("\ncamera diagnostic read wire end", 1)[0]
                .splitlines()
            )
            # compare raw bytes, absent validators and lengths, headers, and HEAD
            if actual != expected:
                raise RuntimeError(
                    f"camera diagnostic read wire mismatch: {actual!r} != {expected!r}"
                )
            semantic = run(binary, "api::camera_diagnostic_reads::tests")
            # retain every focused environment, authorization and effect-order check
            if "5 passed; 0 failed" not in semantic:
                raise RuntimeError(
                    f"camera diagnostic read semantic tests failed: {semantic!r}"
                )
        print(
            "Camera diagnostic reads: eight actual TypeScript observations matched Rust opt0/opt3; five semantic tests and strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
