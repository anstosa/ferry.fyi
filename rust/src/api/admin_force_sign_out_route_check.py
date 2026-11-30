#!/usr/bin/env python3
"""Verify owner force-sign-out composition without physical effects."""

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
ROUTE = API / "admin_force_sign_out_route.rs"
TESTS = API / "admin_force_sign_out_route_tests.rs"
ORACLE = API / "admin_force_sign_out_route_actual_oracle.cjs"
SOURCES = (
    ROUTE,
    TESTS,
    ORACLE,
    API / "public_read_wire.rs",
    API / "public_schedule_json.rs",
    HTTP / "admin_typed_confirmation.rs",
    HTTP / "application_auth.rs",
    HTTP / "application_owner.rs",
    HTTP / "application_revocation.rs",
    HTTP / "js_safe_integer.rs",
    HTTP / "buffered_response.rs",
    HTTP / "freshness.rs",
    HTTP / "http_entity_digest.rs",
    SRC / "ssr/snapshot_scalars.rs",
    SRC / "contract/source_graph.rs",
    ROOT / "server/controllers/api/admin/users.ts",
    ROOT / "server/lib/admin/users.ts",
    ROOT / "server/lib/admin/sessionRevocation.ts",
    ROOT / "server/lib/auth0Admin.ts",
    ROOT / "server/lib/httpApiPolicy.ts",
    ROOT / "server/lib/httpCachePolicy.ts",
)
SOURCE_PINS = {
    ROUTE: "3d889bdd19f5dd906406963ccb3ada43816164775973c7305ca9dd62f9363938",
    TESTS: "a03a78c7f668efa24374c1ce6b9d39f27eb5a8de0ccd416dad65c3e6e439d46a",
    ORACLE: "08a2ae3524e06cff81232164555de250a7c37903fb5a173db06c87e20269fa4e",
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
    / "application_revocation.rs": "f29343c987ddb7aeea08caafdf39cabca304c166c96a4b9dd156a2377578b2c1",
    HTTP
    / "js_safe_integer.rs": "ffd0e50ec468184373900f0169de8b2e17d3bd84c03416469765b01d09e86951",
    HTTP
    / "buffered_response.rs": "6b75291af569d8f7185946fc6cbdade61944cde4f387f5f04f4f32afcfe2654c",
    HTTP
    / "freshness.rs": "0133055399d034f3ef38297514dfa8be7e0b98bf78bd05ede218c1137d4a5aaf",
    HTTP
    / "http_entity_digest.rs": "927ac3c065f14709c284ca462c7a5be49d17abbdc24a2e81c5f85dc79da5f710",
    SRC
    / "ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    SRC
    / "contract/source_graph.rs": "11cf312e9368951ace5b0aa38c9279bf8725829ce47633a0f7b9cc298ee48a09",
    ROOT
    / "server/controllers/api/admin/users.ts": "4375c591e771add0e3f2bb3299b99d80e285c849f754a1123e40819e7b622c57",
    ROOT
    / "server/lib/admin/users.ts": "eb2b6b27d5292dfe5820f41c4095feb933f5708542685a9f99fa7b6e32703a5b",
    ROOT
    / "server/lib/admin/sessionRevocation.ts": "d3c50581ab3d1dac86db96469309c2519c71367896d9af8a764576e311c1a5f8",
    ROOT
    / "server/lib/auth0Admin.ts": "e73393eb56345276f4844e801bd56e129b8c61d370101c72ddc95983c2712261",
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


def verify_pins() -> None:
    """Reject connected source drift before or after execution."""
    # retain one reviewed authority set
    for source, expected in SOURCE_PINS.items():
        # stop before testing mixed source versions
        if digest(source) != expected:
            raise RuntimeError(f"changed force-sign-out authority: {source}")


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
    # surface exact failed-command output
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


def write_root(path: Path) -> None:
    """Compose only accepted auth revocation sender and route modules."""
    path.write_text(
        f'''#![forbid(unsafe_code)]
#![allow(dead_code)]
#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;
pub mod ssr {{
    #[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;
}}
pub mod http {{
    #[path = r"{HTTP / "admin_typed_confirmation.rs"}"] pub mod admin_typed_confirmation;
    #[path = r"{HTTP / "application_auth.rs"}"] pub mod application_auth;
    #[path = r"{HTTP / "application_owner.rs"}"] pub mod application_owner;
    #[path = r"{HTTP / "application_revocation.rs"}"] pub mod application_revocation;
    #[path = r"{HTTP / "js_safe_integer.rs"}"] pub mod js_safe_integer;
    #[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;
    #[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;
    #[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;
}}
pub mod api {{
    #[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;
    #[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;
    #[path = r"{ROUTE}"] pub mod admin_force_sign_out_route;
}}
''',
        encoding="utf-8",
    )


def check_test_count(output: str, count: int) -> None:
    """Reject partial focused test execution."""
    # require the complete selected suite
    if f"test result: ok. {count} passed; 0 failed" not in output:
        raise RuntimeError(output)


def check() -> None:
    """Compare actual TypeScript bytes with strict focused Rust tests."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", ROUTE, TESTS)
    observed = run(NODE, ORACLE)
    rows = [
        line
        for line in observed.splitlines()
        if line.startswith("ADMIN_FORCE_SIGN_OUT\t")
    ]
    # require complete partial and application-failure source evidence
    if len(rows) != 3 or observed != run(NODE, ORACLE):
        raise RuntimeError("force-sign-out observations are incomplete or unstable")
    print(observed, end="")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-force-sign-out."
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
        # execute identical sources in debug and optimized profiles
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
            output = run(
                binary,
                "api::admin_force_sign_out_route::tests::",
                "--test-threads=1",
            )
            check_test_count(output, 5)
            print(f"admin force-sign-out opt-level={profile}: 5 tests passed")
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
