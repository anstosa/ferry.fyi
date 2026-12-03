#!/usr/bin/env python3
"""Compare actual ad controller bytes against the actual Rust POST adapters without I/O."""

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
    """Mount an actual reviewed source file rather than a fixture implementation."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def check() -> None:
    """Run source parity and both compiler profiles in bounded temporary storage."""
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-ad-wire-") as temp:
        scratch = Path(temp)
        crate = scratch / "routes.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + "".join(
                module(SRC / "http", name)
                for name in (
                    "application_auth",
                    "body_policy",
                    "buffered_response",
                    "freshness",
                    "http_entity_digest",
                )
            )
            + "}\npub mod api {\n"
            + "".join(
                module(API, name)
                for name in ("ad_exposure_route", "ad_mutation_route", "ad_route_wire")
            )
            # the focused ad library deliberately uses only the string/object writer subset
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
            """Capture one isolated command, preserving its failure output."""
            return subprocess.check_output(
                [*sandbox, *map(str, args)], text=True, stderr=subprocess.STDOUT
            )

        oracle = API / "ad_route_wire_node_fixture.cjs"
        expected = run(NODE, oracle).splitlines()
        # ensure no missing or nondeterministic actual controller observations
        if len(expected) != 7 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unexpected ad source observations")
        for profile in ("0", "3"):
            libraries = []
            # build only the existing canonical in-repo scalar libraries
            for name in ("js_number_text", "js_json_text"):
                output = scratch / f"lib{name}.rlib"
                run(
                    RUST / "rustc",
                    "--edition=2024",
                    "--crate-type=rlib",
                    "-Dwarnings",
                    "-C",
                    f"opt-level={profile}",
                    *libraries,
                    ROOT / f"rust/spikes/{name}.rs",
                    "-o",
                    output,
                )
                libraries.extend(("--extern", f"{name}={output}"))
            common = (
                "--edition=2024",
                "-Dwarnings",
                "-L",
                f"dependency={scratch}",
                *libraries,
                crate,
            )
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
                "api::ad_route_wire::tests::emits_ad_wire_observations",
                "--nocapture",
            )
            actual = (
                result.split("ad wire begin\n", 1)[1]
                .split("\nad wire end", 1)[0]
                .splitlines()
            )
            # compare status, body, length, etag, headers and observed effect order
            if actual != expected:
                raise RuntimeError(f"ad wire mismatch: {actual!r} != {expected!r}")
        print(
            "ad POST wire: seven actual TypeScript observations matched Rust opt0/opt3; strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
