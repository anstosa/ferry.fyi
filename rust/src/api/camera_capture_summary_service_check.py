#!/usr/bin/env python3
"""Compare the actual capture list service to native route composition."""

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
        dir="/dev/shm", prefix="ferry-capture-summary-"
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
            + module(API, "camera_diagnostic_document_mutation")
            + module(API, "camera_capture_validation")
            + module(API, "camera_capture_mutation")
            + module(API, "camera_capture_summary_service")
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

        oracle = API / "camera_capture_summary_service_node_fixture.cjs"
        expected = run(NODE, oracle).strip()
        # compare a deterministic complete source projection
        if not expected.startswith("[") or expected != run(NODE, oracle).strip():
            raise RuntimeError("unexpected capture list observations")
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
                "camera_capture_summary_service",
                "--nocapture",
                "--test-threads=1",
            )
            actual = result.split("capture summary begin\n", 1)[1].split(
                "\ncapture summary end", 1
            )[0]
            # compare exact route response bytes plus all three service checks
            if actual != expected or "3 passed; 0 failed" not in result:
                raise RuntimeError(
                    f"capture summary mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Capture summary service: three actual TypeScript run projections matched native route, three tests/profile and strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
