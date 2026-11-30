#!/usr/bin/env python3
"""Verify owner operation GET HEAD and POST wire composition offline."""

from __future__ import annotations

import hashlib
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
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
ROUTE = API / "admin_operations_route.rs"
ROUTE_TESTS = API / "admin_operations_route_tests.rs"
WIRE = API / "admin_operations_route_wire.rs"
WIRE_TESTS = API / "admin_operations_route_wire_tests.rs"
ORACLE = API / "admin_operations_route_wire_actual_oracle.cjs"
SOURCES = (
    ROUTE,
    ROUTE_TESTS,
    WIRE,
    WIRE_TESTS,
    ORACLE,
    API / "public_read_wire.rs",
    API / "public_schedule_json.rs",
    HTTP / "admin_typed_confirmation.rs",
    HTTP / "application_auth.rs",
    HTTP / "application_owner.rs",
    HTTP / "buffered_response.rs",
    HTTP / "freshness.rs",
    HTTP / "http_entity_digest.rs",
    SRC / "ssr/snapshot_scalars.rs",
    SRC / "contract/generated_admin.rs",
    ROOT / "server/controllers/api/admin/operations.ts",
    ROOT / "server/lib/httpApiPolicy.ts",
    ROOT / "server/lib/httpCachePolicy.ts",
)
SOURCE_PINS = {
    ROUTE: "e26c1b2082c6f634148695ea802d98f9f2cf5c701f8780420aeba1adbc37ba6c",
    ROUTE_TESTS: "8611e48b82e3c46fd8abbe95946a4ad3531c6fcb47a9a5f26d808266b2b23b45",
    WIRE: "df62ed5b72ace75e3dd408ea38e4102fef14b71c87cdf7360cc802d4edbcd99e",
    WIRE_TESTS: "54f58c7e1f2e12c32731177f1bb4d39caa399ae53c7ca043cc0a6c1181b8aa8e",
    ORACLE: "ff824faf21b65376b731f19b8ad25fb5db36ec8a52e1b9155b79d5e90df58042",
    API
    / "public_read_wire.rs": "bf3f6f53ab4ecf30badcbe1cbeaed59f4a891abaf29eb482f964f705e3a38959",
    API
    / "public_schedule_json.rs": "f9528ccc96b3951e3536eca34dcfb294c8f4c28652480d4dc21ba82cb409e61f",
    HTTP
    / "admin_typed_confirmation.rs": "8e3e6ebaa94129143ba10a94627ab41c2497541f21f4ef181b0532e1a74d3d13",
    HTTP
    / "application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    HTTP
    / "application_owner.rs": "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    HTTP
    / "buffered_response.rs": "6b75291af569d8f7185946fc6cbdade61944cde4f387f5f04f4f32afcfe2654c",
    HTTP
    / "freshness.rs": "0133055399d034f3ef38297514dfa8be7e0b98bf78bd05ede218c1137d4a5aaf",
    HTTP
    / "http_entity_digest.rs": "927ac3c065f14709c284ca462c7a5be49d17abbdc24a2e81c5f85dc79da5f710",
    SRC
    / "ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    SRC
    / "contract/generated_admin.rs": "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    ROOT
    / "server/controllers/api/admin/operations.ts": "ccf512ff0c96c3f23a5951d0557954b9d19bb263f03ff75015e3fe0ad363d740",
    ROOT
    / "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    ROOT
    / "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
}


def digest(path: Path) -> str:
    """Hash one reviewed source in bounded chunks."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # bound checker memory independently of source size
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def verify_pins() -> None:
    """Reject any reviewed source drift before or after validation."""
    # every connected response dependency must retain its reviewed bytes
    for source, expected in SOURCE_PINS.items():
        # stop before executing against a mixed authority set
        if digest(source) != expected:
            raise RuntimeError(f"changed admin operation route authority: {source}")


def run(*command: object) -> str:
    """Run one deterministic local command and retain merged diagnostics."""
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # surface the exact failed command output
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


def write_wire_root(path: Path) -> None:
    """Compose the focused actual route and wire modules without runtime owners."""
    path.write_text(
        f'''#![forbid(unsafe_code)]
#![allow(dead_code)]
#[path = r"{SRC / "contract/generated_admin.rs"}"] pub mod generated_admin;
pub mod contract {{
    pub use crate::generated_admin;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {{
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }}
}}
pub mod ssr {{
    #[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;
}}
pub mod http {{
    #[path = r"{HTTP / "admin_typed_confirmation.rs"}"] pub mod admin_typed_confirmation;
    #[path = r"{HTTP / "application_auth.rs"}"] pub mod application_auth;
    #[path = r"{HTTP / "application_owner.rs"}"] pub mod application_owner;
    #[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;
    #[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;
    #[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;
}}
pub mod api {{
    #[path = r"{ROUTE}"] pub mod admin_operations_route;
    #[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;
    #[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;
    #[path = r"{WIRE}"] pub mod admin_operations_route_wire;
}}
''',
        encoding="utf-8",
    )


def check_test_count(output: str, count: int) -> None:
    """Reject filtered partial test execution."""
    # require the complete selected suite
    if f"test result: ok. {count} passed; 0 failed" not in output:
        raise RuntimeError(output)


def check() -> None:
    """Compare actual TypeScript bytes and strict focused Rust execution."""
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
    )
    observed = run(NODE, ORACLE)
    rows = [
        line
        for line in observed.splitlines()
        if line.startswith("ADMIN_OPERATIONS_ROUTE\t")
    ]
    # require GET HEAD both POST results unknown and service failure evidence
    if len(rows) != 6 or observed != run(NODE, ORACLE):
        raise RuntimeError(
            "admin operation route observations are incomplete or unstable"
        )
    print(observed, end="")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-operations-route."
    ) as directory:
        scratch = Path(directory)
        root = scratch / "root.rs"
        write_wire_root(root)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            root,
            "-o",
            scratch / "wire.rmeta",
        )
        # identical focused sources must execute in debug and optimized profiles
        for profile in ("0", "3"):
            route_binary = scratch / f"route-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                ROUTE_TESTS,
                "-o",
                route_binary,
            )
            check_test_count(run(route_binary, "--test-threads=1"), 13)

            wire_binary = scratch / f"wire-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                root,
                "-o",
                wire_binary,
            )
            output = run(
                wire_binary,
                "api::admin_operations_route_wire::tests::",
                "--test-threads=1",
            )
            check_test_count(output, 4)
            print(
                f"admin operation route opt-level={profile}: "
                "13 boundary and 4 wire tests passed"
            )
    verify_pins()


# isolate network and temporary state while keeping reviewed sources read-only
if __name__ == "__main__":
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
