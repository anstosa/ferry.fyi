#!/usr/bin/env python3
"""Compare the actual cached OpenAI camera route with Rust exact bytes."""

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
        dir="/dev/shm", prefix="ferry-admin-openai-camera-wire-"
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
            # standalone production compilation does not expose test introspection
            + "#[allow(dead_code)]\n"
            + module(SRC / "http", "application_owner")
            + "".join(
                module(SRC / "http", name)
                for name in ("buffered_response", "freshness", "http_entity_digest")
            )
            + "}\npub mod api {\n"
            + module(API, "admin_openai_camera")
            + module(API, "admin_openai_camera_route_wire")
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

        oracle = API / "admin_openai_camera_route_wire_node_fixture.cjs"
        expected = run(NODE, oracle).splitlines()
        # reject missing or nondeterministic source observations
        if len(expected) != 2 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unexpected admin OpenAI camera observations")

        semantic_source = API / "admin_openai_camera_tests.rs"
        semantic_binary = scratch / "semantic"
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "-Dwarnings",
            semantic_source,
            "--test",
            "--emit=metadata",
            "-o",
            scratch / "semantic.rmeta",
        )
        run(
            RUST / "rustc",
            "--edition=2024",
            "-Dwarnings",
            semantic_source,
            "--test",
            "-o",
            semantic_binary,
        )
        semantic = run(semantic_binary)
        # retain all existing owner, cache, and configuration checks
        if "5 passed; 0 failed" not in semantic:
            raise RuntimeError(
                f"admin OpenAI camera semantic tests failed: {semantic!r}"
            )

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
                "api::admin_openai_camera_route_wire::tests::emits_admin_openai_camera_wire",
                "--nocapture",
            )
            actual = (
                result.split("admin openai camera wire begin\n", 1)[1]
                .split("\nadmin openai camera wire end", 1)[0]
                .splitlines()
            )
            # compare status, headers, validators, map order, and exact bytes
            if actual != expected:
                raise RuntimeError(
                    f"admin OpenAI camera wire mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Admin OpenAI camera wire: two actual TypeScript observations matched Rust opt0/opt3; five semantic tests and strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
