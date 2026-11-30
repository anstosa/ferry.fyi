#!/usr/bin/env python3
"""Verify normal authenticated leaderboard route bytes without live effects."""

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
ROUTE = API / "authenticated_leaderboard_route.rs"
TESTS = API / "authenticated_leaderboard_route_tests.rs"
ORACLE = API / "authenticated_leaderboard_route_actual_oracle.cjs"
GENERATED_NATIVE_CHECKIN_POLICY = SRC / "contract/generated_native_checkin_policy.rs"
SOURCES = (
    ROUTE,
    TESTS,
    ORACLE,
    GENERATED_NATIVE_CHECKIN_POLICY,
    API / "leaderboards.rs",
    API / "public_read_wire.rs",
    API / "public_schedule_json.rs",
    HTTP / "application_auth.rs",
    HTTP / "buffered_response.rs",
    HTTP / "freshness.rs",
    HTTP / "http_entity_digest.rs",
    SRC / "ssr/snapshot_scalars.rs",
    SRC / "contract/source_graph.rs",
    ROOT / "shared/contracts/leaderboards.ts",
    ROOT / "server/controllers/api/leaderboards.ts",
    ROOT / "server/lib/httpApiPolicy.ts",
    ROOT / "server/lib/httpCachePolicy.ts",
    ROOT / "server/lib/leaderboards.ts",
)
SOURCE_PINS = {
    ROUTE: "a8198fec6a93c80a21d1a71c7e961a9d0c994474d551793ac6f6aa3a55b46723",
    TESTS: "5b475e21c0b805b6668c0575cebfcbb74dc7d7fe1e750ce73abeec5954dd2ecc",
    ORACLE: "17aeda6d4cb3248e50185a047a679110a8b64e6a5fa55b0d9fa33b217938bd95",
    GENERATED_NATIVE_CHECKIN_POLICY: "31e004928222bdebb9760a1369ba0f574d04a706e49c22a0c8a5898886abc16b",
    API
    / "leaderboards.rs": "2eeac0602a94fdae2243c718c45f9de0e71bcdf0d5f2e4ceb2b2e367146ba725",
    API
    / "public_read_wire.rs": "bf3f6f53ab4ecf30badcbe1cbeaed59f4a891abaf29eb482f964f705e3a38959",
    API
    / "public_schedule_json.rs": "f9528ccc96b3951e3536eca34dcfb294c8f4c28652480d4dc21ba82cb409e61f",
    HTTP
    / "application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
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
    / "shared/contracts/leaderboards.ts": "194e4f8642ebe0f0513b406fd5cabe48fcb5f23bbec6b3caee01f2a4a4dbceea",
    ROOT
    / "server/controllers/api/leaderboards.ts": "b496157fcd2824d59b57491b1165da0ad9be560008adc3a03c15f8d5310be216",
    ROOT
    / "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    ROOT
    / "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    ROOT
    / "server/lib/leaderboards.ts": "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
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
            raise RuntimeError(f"changed authenticated leaderboard authority: {source}")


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
    """Compose only the existing auth sender contract and selected route."""
    path.write_text(
        f'''#![forbid(unsafe_code)]
#![allow(dead_code)]
#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;
pub mod ssr {{
    #[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;
}}
pub mod http {{
    #[path = r"{HTTP / "application_auth.rs"}"] pub mod application_auth;
    #[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;
    #[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;
    #[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;
}}
pub mod api {{
    #[path = r"{API / "leaderboards.rs"}"] pub mod leaderboards;
    #[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;
    #[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;
    #[path = r"{ROUTE}"] pub mod authenticated_leaderboard_route;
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
        if line.startswith("AUTH_LEADERBOARD_ROUTE\t")
    ]
    # require both reads every normal mutation presence and the bodyless delete
    if len(rows) != 9 or observed != run(NODE, ORACLE):
        raise RuntimeError(
            "authenticated leaderboard observations are incomplete or unstable"
        )
    print(observed, end="")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-auth-leaderboard-route."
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
                "api::authenticated_leaderboard_route::tests::",
                "--test-threads=1",
            )
            check_test_count(output, 5)
            print(
                f"authenticated leaderboard route opt-level={profile}: 5 tests passed"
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
