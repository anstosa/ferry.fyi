#!/usr/bin/env python3
"""Verify authenticated enrollment list and disable routes without I/O."""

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
PERSISTENCE = SRC / "persistence"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
SERVICE = PERSISTENCE / "authenticated_enrollment_account.rs"
ROUTE = API / "authenticated_enrollment_account_route.rs"
TESTS = API / "authenticated_enrollment_account_route_tests.rs"
ORACLE = API / "authenticated_enrollment_account_route_actual_oracle.cjs"
SOURCES = (
    SERVICE,
    ROUTE,
    TESTS,
    ORACLE,
    API / "authenticated_enrollment_revoke_route.rs",
    API / "authenticated_enrollment_revoke_route_tests.rs",
    API / "public_read_wire.rs",
    API / "public_schedule_json.rs",
    HTTP / "application_auth.rs",
    HTTP / "buffered_response.rs",
    HTTP / "freshness.rs",
    HTTP / "http_entity_digest.rs",
    PERSISTENCE / "automatic_enrollment_cleanup.rs",
    PERSISTENCE / "native_enrollment_revocation.rs",
    PERSISTENCE / "native_enrollment_expiry.rs",
    PERSISTENCE / "native_enrollment_expiry_tests.rs",
    PERSISTENCE / "native_subject_policy_transaction.rs",
    SRC / "ssr/snapshot_scalars.rs",
    SRC / "contract/source_graph.rs",
    ROOT / "shared/contracts/leaderboards.ts",
    ROOT / "server/controllers/api/leaderboards.ts",
    ROOT / "server/services/leaderboardAutomaticEnrollment.ts",
    ROOT / "server/lib/leaderboardAutomaticPolicy.ts",
    ROOT / "server/lib/leaderboardFlags.ts",
    ROOT / "server/models/LeaderboardAutomaticEnrollment.ts",
    ROOT / "server/lib/httpApiPolicy.ts",
    ROOT / "server/lib/httpCachePolicy.ts",
)
SOURCE_PINS = {
    SERVICE: "78d1305670a3846583872f1b278f96ef6c8f414e1ea55f1b5db911d3d130bbae",
    ROUTE: "344194563646fa347428073cf339aa85ba40e8ec49b8138e4410fdbc150a7b00",
    TESTS: "563275d9d9d5fe76f2de30a8b15f979e6771b228a85c11b436cad8ada4fa7706",
    ORACLE: "e8afc46619647af6437b952e64bae450335e4b9da8c989cac98514535cc19749",
    API
    / "authenticated_enrollment_revoke_route.rs": "2546b3f17aa5aa7ad57cdfd56c1cd039ad80798d3cc9e51c257e95d3651b0459",
    API
    / "authenticated_enrollment_revoke_route_tests.rs": "b99e70339acc760cc84b08b3926ec5746b14f04f9d58b5157363edd7ac0c69a2",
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
    PERSISTENCE
    / "automatic_enrollment_cleanup.rs": "b94024ac589169fe5fe93e73c353045e5e8fa706488464e5cead06d23a46d8b0",
    PERSISTENCE
    / "native_enrollment_revocation.rs": "e7bad882caac33d2d21f2a6623845421c9ae46cfb45fa55a22b53eada9a23412",
    PERSISTENCE
    / "native_enrollment_expiry.rs": "4771ab89a1de4bbb1639cdd7a1f9e402c56400a1b5d197710526b6d82da2d55b",
    PERSISTENCE
    / "native_enrollment_expiry_tests.rs": "c654996cb5426f9886b45dc55120a5d10b51c0b4667fb4495f107207814bada3",
    PERSISTENCE
    / "native_subject_policy_transaction.rs": "c7e52947ecb21b02d3b5b516bafa85926c109b93f047c6aa299e072fe77ebac1",
    SRC
    / "ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    SRC
    / "contract/source_graph.rs": "11cf312e9368951ace5b0aa38c9279bf8725829ce47633a0f7b9cc298ee48a09",
    ROOT
    / "shared/contracts/leaderboards.ts": "194e4f8642ebe0f0513b406fd5cabe48fcb5f23bbec6b3caee01f2a4a4dbceea",
    ROOT
    / "server/controllers/api/leaderboards.ts": "b496157fcd2824d59b57491b1165da0ad9be560008adc3a03c15f8d5310be216",
    ROOT
    / "server/services/leaderboardAutomaticEnrollment.ts": "2ec197a69a1e72a8eeac41ac17ac8b8aeb580d1f88aa1eb4c2f93bd96749a6e6",
    ROOT
    / "server/lib/leaderboardAutomaticPolicy.ts": "87cf5a82900d7d119a60cb1edbb8a17c2018c539634309904855a7c02b2333ee",
    ROOT
    / "server/lib/leaderboardFlags.ts": "cccb6c73c2dfa1a956b8d4b745eb8e83e13447733298f5d5d87d91971374bf9d",
    ROOT
    / "server/models/LeaderboardAutomaticEnrollment.ts": "a81966cd8e9d058c43553e179def1d88ae82a38b994f9321154c1b6e0f399813",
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
            raise RuntimeError(f"changed enrollment-account authority: {source}")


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
    """Compose only verified auth, managed policy, service, and route modules."""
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
pub mod persistence {{
    #[path = r"{PERSISTENCE / "automatic_enrollment_cleanup.rs"}"] pub mod automatic_enrollment_cleanup;
    #[path = r"{PERSISTENCE / "native_enrollment_revocation.rs"}"] pub mod native_enrollment_revocation;
    #[path = r"{PERSISTENCE / "native_enrollment_expiry.rs"}"] pub mod native_enrollment_expiry;
    #[path = r"{PERSISTENCE / "native_subject_policy_transaction.rs"}"] pub mod native_subject_policy_transaction;
    #[path = r"{SERVICE}"] pub mod authenticated_enrollment_account;
}}
pub mod api {{
    #[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;
    #[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;
    #[path = r"{API / "authenticated_enrollment_revoke_route.rs"}"] pub mod authenticated_enrollment_revoke_route;
    #[path = r"{ROUTE}"] pub mod authenticated_enrollment_account_route;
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
    """Compare actual TypeScript effects and bytes with focused Rust tests."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", SERVICE, ROUTE, TESTS)
    observed = run(NODE, ORACLE)
    rows = [
        line
        for line in observed.splitlines()
        if line.startswith("AUTH_ENROLLMENT_ACCOUNT\t")
    ]
    # require list GET/HEAD, disable, binding rejection, and feature denial evidence
    if len(rows) != 5 or observed != run(NODE, ORACLE):
        raise RuntimeError("enrollment-account observations are incomplete or unstable")
    print(observed, end="")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-auth-enrollment-account."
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
                "api::authenticated_enrollment_account_route::tests::",
                "--test-threads=1",
            )
            check_test_count(output, 5)
            print(
                f"authenticated enrollment account opt-level={profile}: 5 tests passed"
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
