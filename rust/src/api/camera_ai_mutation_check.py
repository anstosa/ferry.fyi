#!/usr/bin/env python3
"""Verify actual AI diagnostics POST responses and installed router budgets."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")


def module(directory: Path, name: str) -> str:
    """Mount the reviewed source file."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def check() -> None:
    """Run the actual source differential without physical driver effects."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-ai-post-"
    ) as temp:
        scratch = Path(temp)
        crate = scratch / "route.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            # isolated graph excludes application-owner waiter introspection tests
            + "#[allow(dead_code)]\n"
            + module(SRC / "http", "application_owner")
            + "".join(
                module(SRC / "http", name)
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
            # this adapter needs only the exact shared encoder subset
            + "#[allow(dead_code)]\n"
            + module(API, "public_schedule_json")
            + module(API, "public_read_wire")
            + module(API, "camera_ai_mutation")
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
            """Capture an isolated invocation and preserve failure output."""
            try:
                return subprocess.check_output(
                    [*sandbox, *map(str, args)], text=True, stderr=subprocess.STDOUT
                )
            except subprocess.CalledProcessError as error:
                raise RuntimeError(error.output) from error

        oracle = API / "camera_ai_mutation_node_fixture.cjs"
        expected = run(NODE, oracle).splitlines()
        # reject missing or nondeterministic observations
        if len(expected) != 5 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unexpected AI mutation source observations")
        common = ("--edition=2024", "-Dwarnings", crate)
        # retain strict production and test lint
        for mode in ("--crate-type=rlib", "--test"):
            run(
                RUST / "clippy-driver",
                *common,
                mode,
                "--emit=metadata",
                "-o",
                scratch / "route.rmeta",
            )
        for profile in ("0", "3"):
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
            output = run(
                binary, "camera_ai_mutation", "--nocapture", "--test-threads=1"
            )
            actual = (
                output.split("camera ai mutation wire begin\n", 1)[1]
                .split("\ncamera ai mutation wire end", 1)[0]
                .splitlines()
            )
            # compare exact raw or wrapped bytes and metadata, not only status
            if actual != expected or "7 passed; 0 failed" not in output:
                raise RuntimeError(
                    f"AI mutation wire mismatch: {actual!r} != {expected!r}"
                )
            if "2 passed; 0 failed" not in run(binary, "camera_diagnostic_rate"):
                raise RuntimeError("camera diagnostic router budget regression")
        print(
            "Camera AI POST: five actual TypeScript observations; nine Rust tests opt0/opt3; strict Clippy passed"
        )


if __name__ == "__main__":
    check()
