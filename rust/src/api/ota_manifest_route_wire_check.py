#!/usr/bin/env python3
"""Compare actual top-level OTA response bytes with the Rust route adapter."""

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
BWRAP = Path("/usr/bin/bwrap")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")


def module(directory: Path, name: str) -> str:
    """Mount one actual source module in the focused crate."""
    return f'#[path = r"{directory / f"{name}.rs"}"] pub mod {name};\n'


def marked_lines(output: str) -> list[str]:
    """Extract the complete ordered Rust observation section."""
    opener = "ota manifest wire begin\n"
    closer = "\nota manifest wire end"
    # require one unambiguous observation block
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(output)
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def check() -> None:
    """Run byte parity, formatting, lint, and compiler-profile checks offline."""
    with tempfile.TemporaryDirectory(
        prefix="ferry-ota-wire-", dir="/dev/shm"
    ) as directory:
        scratch = Path(directory)
        crate = scratch / "route.rs"
        binary = scratch / "route"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            "pub mod contract {\n"
            + module(SRC / "contract", "generated_ota")
            + "}\npub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + "".join(
                module(HTTP, name)
                for name in ("buffered_response", "freshness", "http_entity_digest")
            )
            + "}\npub mod api {\n"
            + module(API, "ota_manifest")
            + "#[allow(dead_code)] // focused wire fixture uses only string objects\n"
            + module(API, "public_schedule_json")
            + module(API, "ota_manifest_route_wire")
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

        oracle = API / "ota_manifest_route_node_fixture.cjs"
        run(RUFF, "check", "--no-cache", __file__)
        run(RUFF, "format", "--no-cache", "--check", __file__)
        run(NODE, "--check", oracle)
        run(NODE, PRETTIER, "--check", oracle)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            API / "ota_manifest.rs",
            API / "ota_manifest_tests.rs",
            API / "ota_manifest_route_wire.rs",
            API / "ota_manifest_route_wire_tests.rs",
        )
        expected = run(NODE, oracle).splitlines()
        # reject missing or unstable source evidence
        if len(expected) != 4 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unstable OTA source observations")
        # compile the production and test shapes under strict warnings
        for flags in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                scratch / "route.rmeta",
            )
        # optimization must not change bytes, headers, tags, or effects
        for profile in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                crate,
                "-o",
                binary,
            )
            result = run(
                binary,
                "api::ota_manifest_route_wire::tests::emits_ota_manifest_wire_observations",
                "--nocapture",
            )
            # compare exact bytes and metadata
            if marked_lines(result) != expected:
                raise RuntimeError("OTA response bytes differ from current TypeScript")
        print(
            "OTA manifest wire: four actual TypeScript byte cases matched Rust opt0/opt3; strict Clippy passed"
        )


# execute only as a direct focused checker
if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
