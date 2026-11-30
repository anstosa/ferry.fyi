#!/usr/bin/env python3
"""Compare actual owner settings controllers with Rust wire adapters without I/O."""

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


def rows(output: str, begin: str, end: str) -> list[str]:
    """Extract only the deterministic rows printed inside one test marker pair."""
    return output.split(begin, 1)[1].split(end, 1)[0].strip().splitlines()


def check() -> None:
    """Run source parity and both compiler profiles in bounded temporary storage."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-settings-wire-"
    ) as temp:
        scratch = Path(temp)
        crate = scratch / "routes.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + module(SRC / "http", "admin_typed_confirmation")
            + module(SRC / "http", "application_auth")
            # standalone production compilation does not expose test introspection
            + "#[allow(dead_code)]\n"
            + module(SRC / "http", "application_owner")
            + "".join(
                module(SRC / "http", name)
                for name in ("buffered_response", "freshness", "http_entity_digest")
            )
            + "}\npub mod api {\n"
            + module(API, "admin_ticket_settings")
            + module(API, "admin_ticket_settings_route_wire")
            + module(API, "admin_terminal_locations")
            + module(API, "admin_terminal_locations_route_wire")
            # the adapters need only the shared JSON writer subset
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

        oracle = API / "admin_settings_route_wire_node_fixture.cjs"
        expected = run(NODE, oracle).splitlines()
        # reject missing or nondeterministic actual controller observations.
        if len(expected) != 10 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unexpected admin settings source observations")
        for profile in ("0", "3"):
            common = ("--edition=2024", "-Dwarnings", crate)
            # keep production and test configurations warning-free.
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
            ticket = run(
                binary,
                "api::admin_ticket_settings_route_wire::tests::emits_admin_ticket_settings_wire",
                "--nocapture",
            )
            terminal = run(
                binary,
                "api::admin_terminal_locations_route_wire::tests::emits_admin_terminal_locations_wire",
                "--nocapture",
            )
            actual = rows(
                ticket,
                "admin ticket settings wire begin\n",
                "\nadmin ticket settings wire end",
            ) + rows(
                terminal,
                "admin terminal locations wire begin\n",
                "\nadmin terminal locations wire end",
            )
            # compare status, headers, validators, body order, and exact bytes.
            if actual != expected:
                raise RuntimeError(
                    f"admin settings wire mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Admin settings wire: ten actual TypeScript observations matched Rust opt0/opt3; strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
