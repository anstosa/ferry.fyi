#!/usr/bin/env python3
"""Verify connected ticket GET and HEAD bytes without physical effects."""

from __future__ import annotations

import hashlib
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PARENT = API / "ticket_lookup_service_check.py"
ROUTE = API / "ticket_read_route.rs"
ROUTE_TESTS = API / "ticket_read_route_tests.rs"
WIRE = API / "ticket_read_route_wire.rs"
WIRE_TESTS = API / "ticket_read_route_wire_tests.rs"
ORACLE = API / "ticket_read_route_actual_oracle.cjs"
SOURCES = (
    ROUTE,
    ROUTE_TESTS,
    WIRE,
    WIRE_TESTS,
    API / "ticket_delete.rs",
    API / "ticket_delete_route_wire.rs",
    ORACLE,
    API / "tickets.rs",
    API / "public_read_wire.rs",
    API / "public_schedule_json.rs",
    HTTP / "ticket_application_boundary.rs",
    HTTP / "ticket_application_boundary_tests.rs",
    HTTP / "buffered_response.rs",
    HTTP / "freshness.rs",
    HTTP / "http_entity_digest.rs",
    SRC / "ssr/snapshot_scalars.rs",
    ROOT / "server/controllers/api/tickets.ts",
    ROOT / "server/lib/httpApiPolicy.ts",
    ROOT / "server/lib/httpCachePolicy.ts",
)
SOURCE_PINS = {
    ROUTE: "13b900a73e44f886c1df953540f375d03dc91abbe260913b28f018984ddec11c",
    ROUTE_TESTS: "8c01028f03fd2361633f6615bd7324261862edbe2ad0792e265dd508c0b041fd",
    WIRE: "8e3a9f5489812e242654a75edd054a7e9a959421ff54cfa651202e01002371e2",
    WIRE_TESTS: "acf3909faeaeaacfbd6935483a81bccafbcf561bf7b936ac0e8da89bd6631894",
    ORACLE: "1141b57491735fa414eed7e2ef51bfa27d91485bdaa25627018c9ed97e0620a4",
    API
    / "ticket_delete.rs": "5f70e7b1376a0dbb2b2bb3de86654893d3c8882bf61d665b8a5952af302bd782",
    API
    / "ticket_delete_route_wire.rs": "e0e966c612adc1c2112c86894527ef286a6870db701b785bb3a6869e72898841",
    API
    / "tickets.rs": "71354ce9b2a942cc8e10fff164be3af47e6311e8817fd0e08d8ee0ff731b457d",
    API
    / "public_read_wire.rs": "bf3f6f53ab4ecf30badcbe1cbeaed59f4a891abaf29eb482f964f705e3a38959",
    API
    / "public_schedule_json.rs": "f9528ccc96b3951e3536eca34dcfb294c8f4c28652480d4dc21ba82cb409e61f",
    HTTP
    / "ticket_application_boundary.rs": "9d4ee8194b812a8719b0f25119c1311ca13328c0c88e03519c90afab057a1018",
    HTTP
    / "ticket_application_boundary_tests.rs": "d51f82ceac6b508cda886244be99c22a2607d8074e8d3588f7cc44a16b41a23e",
    HTTP
    / "buffered_response.rs": "6b75291af569d8f7185946fc6cbdade61944cde4f387f5f04f4f32afcfe2654c",
    HTTP
    / "freshness.rs": "0133055399d034f3ef38297514dfa8be7e0b98bf78bd05ede218c1137d4a5aaf",
    HTTP
    / "http_entity_digest.rs": "927ac3c065f14709c284ca462c7a5be49d17abbdc24a2e81c5f85dc79da5f710",
    SRC
    / "ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    ROOT
    / "server/controllers/api/tickets.ts": "ba517abdf38c7252175b8fef563d89a7348c48a993bf67fe3eda4a8a541891ca",
    ROOT
    / "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    ROOT
    / "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
}


def digest(path: Path) -> str:
    """Hash one reviewed source in bounded chunks."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep checker memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def parent() -> dict[str, object]:
    """Load the accepted actual lookup checker."""
    return runpy.run_path(str(PARENT), run_name="ticket_route_parent")


def verify_pins() -> None:
    """Reject route source drift before executing tools."""
    parent()["verify_pins"]()
    for source, expected in SOURCE_PINS.items():
        # every connected route byte contributes to the reviewed result
        if digest(source) != expected:
            raise RuntimeError(f"changed ticket read route authority: {source}")


def run(*command: object) -> str:
    """Run one deterministic local command with merged diagnostics."""
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # surface exact diagnostics from any failed command
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


def write_root(path: Path) -> None:
    """Extend the actual lookup graph with its HTTP application owner."""
    parent()["write_root"](path)
    source = path.read_text(encoding="utf-8")
    http_marker = "mod http {"
    api_marker = "mod api {"
    # exact inherited boundaries prevent accidental graph duplication
    if source.count(http_marker) != 1 or source.count(api_marker) != 1:
        raise RuntimeError("unexpected ticket lookup graph")
    source = source.replace(
        http_marker,
        "\n".join(
            (
                f'mod ssr {{ #[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}',
                http_marker,
                *(
                    f'#[path = r"{HTTP / f"{module}.rs"}"] pub mod {module};'
                    for module in (
                        "buffered_response",
                        "freshness",
                        "http_entity_digest",
                        "ticket_application_boundary",
                    )
                ),
            )
        ),
        1,
    )
    source = source.replace(
        api_marker,
        "\n".join(
            (
                api_marker,
                *(
                    f'#[path = r"{API / f"{module}.rs"}"] pub mod {module};'
                    for module in (
                        "public_schedule_json",
                        "public_read_wire",
                        "ticket_delete",
                        "ticket_delete_route_wire",
                        "ticket_read_route_wire",
                        "ticket_read_route",
                    )
                ),
            )
        ),
        1,
    )
    path.write_text(source + "\npub use api::tickets;\n", encoding="utf-8")


def check() -> None:
    """Compare actual TS bytes and strict connected Rust tests."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        ROUTE,
        ROUTE_TESTS,
        WIRE,
        WIRE_TESTS,
        API / "ticket_delete.rs",
        API / "ticket_delete_route_wire.rs",
        API / "tickets.rs",
        HTTP / "ticket_application_boundary.rs",
    )
    observed = run(NODE, ORACLE)
    rows = [
        line for line in observed.splitlines() if line.startswith("TICKET_READ_ROUTE\t")
    ]
    deletes = [
        line
        for line in observed.splitlines()
        if line.startswith("TICKET_DELETE_ROUTE\t")
    ]
    # exact controller evidence covers success and every lookup result branch
    if len(rows) != 5 or len(deletes) != 3 or observed != run(NODE, ORACLE):
        raise RuntimeError("ticket read route observations are incomplete or unstable")
    print(observed, end="")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ticket-read-route."
    ) as directory:
        scratch = Path(directory)
        root = scratch / "root.rs"
        write_root(root)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            root,
            "-o",
            scratch / "route.rmeta",
        )
        # identical sources must pass debug and optimized execution
        for profile in ("0", "3"):
            binary = scratch / f"route-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                root,
                "-o",
                binary,
            )
            for owner, count in (
                ("api::ticket_read_route::tests::", 3),
                ("api::ticket_read_route_wire::tests::", 4),
            ):
                output = run(binary, owner, "--test-threads=1")
                # reject partial or filtered connected route execution
                if f"test result: ok. {count} passed; 0 failed" not in output:
                    raise RuntimeError(output)
            delete_output = run(
                binary,
                "api::ticket_read_route::tests::emits_connected_delete_wire_observations",
                "--nocapture",
            )
            actual_deletes = [
                line
                for line in delete_output.splitlines()
                if line.startswith("TICKET_DELETE_ROUTE\t")
            ]
            if actual_deletes != deletes:
                raise RuntimeError(
                    f"ticket delete route byte mismatch: {actual_deletes!r} != {deletes!r}"
                )
            print(
                f"ticket read/delete route opt-level={profile}: 7 tests and 3 exact delete cases passed"
            )
    verify_pins()


if __name__ == "__main__":
    # isolate network and temporary files while keeping repository sources read-only
    subprocess.run(
        [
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
            "--tmpfs",
            "/dev/shm",
            "--chdir",
            str(ROOT),
            "--setenv",
            "HOME",
            "/nonexistent",
            "--setenv",
            "LC_ALL",
            "C",
            "--setenv",
            "NODE_DISABLE_COMPILE_CACHE",
            "1",
            "--setenv",
            "PATH",
            "/usr/bin:/bin",
            "--setenv",
            "TZ",
            "UTC",
            "--",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            str(Path(__file__).resolve()),
        ],
        check=True,
        env=os.environ.copy(),
    )
