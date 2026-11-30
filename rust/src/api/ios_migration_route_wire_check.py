#!/usr/bin/env python3
"""Compare actual iOS migration controller bytes with the Rust route owner."""

import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")


def module(directory: Path, name: str) -> str:
    """Mount one actual reviewed source module."""
    return f'#[path = r"{directory / f"{name}.rs"}"] pub mod {name};\n'


def marked_lines(output: str) -> list[str]:
    """Extract the one complete ordered Rust observation section."""
    opener = "ios migration wire begin\n"
    closer = "\nios migration wire end"
    # require an unambiguous result section
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(output)
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def check() -> None:
    """Run source parity and strict both-profile compiler checks offline."""
    with tempfile.TemporaryDirectory(
        prefix="ferry-ios-migration-wire-", dir="/dev/shm"
    ) as directory:
        scratch = Path(directory)
        crate = scratch / "route.rs"
        binary = scratch / "route"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + "".join(
                module(HTTP, name)
                for name in (
                    "api_policy",
                    "application_auth",
                    "buffered_response",
                    "freshness",
                    "http_entity_digest",
                    "js_safe_integer",
                    "rate_limit",
                )
            )
            + "}\npub mod api {\n"
            + module(API, "ios_migration")
            + "#[allow(dead_code)] // focused fixture uses string object writes only\n"
            + module(API, "public_schedule_json")
            + module(API, "public_read_wire")
            + module(API, "ios_migration_route_wire")
            + "}\n/// satisfy the focused production crate shape\nfn main() {}\n",
            encoding="utf-8",
        )
        sandbox = [
            str(BWRAP),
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
            str(scratch),
            str(scratch),
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            f"TMPDIR={scratch}",
        ]

        def run(*command: object) -> str:
            """Execute one bounded command in the networkless namespace."""
            return subprocess.check_output(
                [*sandbox, *map(str, command)],
                text=True,
                stderr=subprocess.STDOUT,
                env=os.environ.copy(),
                timeout=30,
            )

        oracle = API / "ios_migration_route_node_fixture.cjs"
        run(RUFF, "check", "--no-cache", __file__)
        run(RUFF, "format", "--no-cache", "--check", __file__)
        run(NODE, "--check", oracle)
        run(NODE, PRETTIER, "--check", oracle)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            API / "ios_migration.rs",
            API / "ios_migration_tests.rs",
            API / "ios_migration_route_wire.rs",
            API / "ios_migration_route_wire_tests.rs",
        )
        expected = run(NODE, oracle).splitlines()
        # reject missing or unstable source observations
        if len(expected) != 6 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unstable iOS migration source observations")
        for profile in ("0", "3"):
            libraries = []
            # compile the existing canonical scalar libraries in dependency order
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
            # compile production and test shapes under strict clippy
            for flags in ((), ("--test",)):
                run(
                    RUST / "clippy-driver",
                    *common,
                    *flags,
                    "--emit=metadata",
                    "-o",
                    scratch / "route.rmeta",
                )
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
                "api::ios_migration_route_wire::tests::emits_ios_migration_wire_observations",
                "--nocapture",
            )
            # compare exact bytes, metadata, limiter fields, and effect order
            if marked_lines(result) != expected:
                raise RuntimeError("iOS migration bytes differ from current TypeScript")
        print(
            "iOS migration wire: six actual TypeScript cases matched Rust opt0/opt3; strict Clippy passed"
        )


# execute only as a direct focused checker
if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
