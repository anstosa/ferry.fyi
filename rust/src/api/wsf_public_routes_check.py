#!/usr/bin/env python3
"""Verify actual WSF public route bytes and the focused wire graph offline."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
BWRAP = Path("/usr/bin/bwrap")
ROUTES = API / "wsf_public_routes.rs"
ROUTE_TESTS = API / "wsf_public_routes_tests.rs"
WIRE = API / "wsf_public_route_wire.rs"
TESTS = API / "wsf_public_route_wire_tests.rs"
STATUS_WIRE = API / "public_read_wire.rs"
ORACLE = API / "wsf_public_routes_actual_oracle.cjs"
SOURCES = (
    ROUTES,
    ROUTE_TESTS,
    WIRE,
    TESTS,
    STATUS_WIRE,
    ORACLE,
    API / "public_schedule_json.rs",
    API / "camera_line_detection.rs",
    API / "terminals.rs",
    API / "wsf_terminal_public_wire.rs",
    API / "wsf_terminal_public_wire_tests.rs",
    SRC / "contract/mod.rs",
    SRC / "contract/generated.rs",
    SRC / "contract/generated_schedule.rs",
    SRC / "http/buffered_response.rs",
    SRC / "http/freshness.rs",
    SRC / "http/http_entity_digest.rs",
    SRC / "ssr/snapshot_scalars.rs",
    SRC / "jobs/public_camera_frame_service.rs",
    SRC / "jobs/public_camera_line_detection_cache.rs",
    SRC / "jobs/javascript_object_key_order.rs",
    SRC / "jobs/wsf_terminal_model_cache.rs",
    SRC / "jobs/wsf_terminal_model_cache_tests.rs",
    SRC / "jobs/wsf_terminal_cache_effects.rs",
    ROOT / "rust/spikes/js_number_text.rs",
    ROOT / "server/controllers/api/terminals.ts",
    ROOT / "server/controllers/api/vessels.ts",
    ROOT / "server/controllers/api/cameras.ts",
    ROOT / "server/services/public/cameras.ts",
    ROOT / "server/lib/httpApiPolicy.ts",
    ROOT / "server/lib/httpCachePolicy.ts",
)
TOOLS = (RUST / "rustc", RUST / "rustfmt", RUST / "clippy-driver", NODE, RUFF, BWRAP)
SOURCE_PINS = {
    ROUTES: "ff3cbda9e4d3196461a1a3d8b386d53d6a04c754cbeefeeb590e05e2e9805ecb",
    ROUTE_TESTS: "c985b1df200c836b5fb0687ce1933e290057ade43137fa7204caed4c393389fd",
    WIRE: "86785ed3f089ada7049e7e991728fe91b5f2d1bd7537e09219fc44be516afc67",
    TESTS: "4743d4b5ed57a387751e09a4f0fade5f03d29b4165f290b0b985e74ffad4ee96",
    STATUS_WIRE: "bf3f6f53ab4ecf30badcbe1cbeaed59f4a891abaf29eb482f964f705e3a38959",
    ORACLE: "f076ef923ae19b9cf2a9c784341dc2d89a3c341358f1a993601f29e74f33a960",
    API
    / "public_schedule_json.rs": "f9528ccc96b3951e3536eca34dcfb294c8f4c28652480d4dc21ba82cb409e61f",
    API
    / "camera_line_detection.rs": "e6eaa8198fceed51642591fcd9d7f9d9925c30bd6e3438b2dfc2f395c1e0e20e",
    API
    / "terminals.rs": "0b6766fffe50e932c75385d8be5c0e10c1c4968f75267c40171c3dc32a0edbbc",
    API
    / "wsf_terminal_public_wire.rs": "25e0a8717a0f75f467bfb6a7013830561ef7d04ac120873d9345cff1819b4293",
    API
    / "wsf_terminal_public_wire_tests.rs": "195a2559fc70347538c192b7d2f291ec9a00f6cb1ac78f379c68e64e88ce7999",
    SRC
    / "contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    SRC
    / "contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    SRC
    / "contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    SRC
    / "http/buffered_response.rs": "6b75291af569d8f7185946fc6cbdade61944cde4f387f5f04f4f32afcfe2654c",
    SRC
    / "http/freshness.rs": "0133055399d034f3ef38297514dfa8be7e0b98bf78bd05ede218c1137d4a5aaf",
    SRC
    / "http/http_entity_digest.rs": "927ac3c065f14709c284ca462c7a5be49d17abbdc24a2e81c5f85dc79da5f710",
    SRC
    / "ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    SRC
    / "jobs/public_camera_frame_service.rs": "bf93e3698ca66dff5c5f84de29dff242fe674166089bfe6370654bd5e47dc5b6",
    SRC
    / "jobs/public_camera_line_detection_cache.rs": "eed30f906a3e0faf934bf5055111c18dfcd13fd7dfb6696043df3a199fb6a53d",
    SRC
    / "jobs/javascript_object_key_order.rs": "50e3dabff07ffc51c1ebb6ea6995b7f7f8c2d9d1da4b1bc0bc409b32d5dc8be4",
    SRC
    / "jobs/wsf_terminal_model_cache.rs": "07092624a8a18fb3956e3a8ddbf804b5a428d9dbc93ca831a85a2ff43fe64330",
    SRC
    / "jobs/wsf_terminal_model_cache_tests.rs": "98440652598db9a70c25823fb8f1fb4a9931521eec1d5ea33360ce2bd5796a86",
    SRC
    / "jobs/wsf_terminal_cache_effects.rs": "10259244841409e7b4724f91637325ed1eaefb07ffbb204f34c9cb002c3b3fde",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    ROOT
    / "server/controllers/api/terminals.ts": "3c1e01142dd42ec39a1dd2d339821a7948f9f486e8141e6c72ce09437d20ad8c",
    ROOT
    / "server/controllers/api/vessels.ts": "2ae226d07f8de5b0df57112b32d5dea9b6c32887f2477c9cde771ff3c6880b31",
    ROOT
    / "server/controllers/api/cameras.ts": "4a3b3f04dd6b17b82d848181b883819aebd9a76312159c7879a21c96d0d40dd4",
    ROOT
    / "server/services/public/cameras.ts": "ea6703787d94efec14dbb3f5a97c9ff5daea63ed8f3917673e4b770c6c48eb8d",
    ROOT
    / "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    ROOT
    / "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
}


def digest(path: Path) -> str:
    """Hash one exact source or tool in bounded chunks."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def verify_pins() -> None:
    """Reject any reviewed source or tool drift."""
    for source, expected in SOURCE_PINS.items():
        # every pinned byte contributes to the reviewed result
        if digest(source) != expected:
            raise RuntimeError(f"changed WSF public route authority: {source}")


def run(*command: object, env: dict[str, str] | None = None) -> str:
    """Run one deterministic local command and retain merged output."""
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        env=env,
    )
    # surface the exact command with its diagnostics
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


def write_wire_root(path: Path) -> None:
    """Write the focused production ancestry for the public wire tests."""
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod contract;',
                "mod ssr {",
                f'#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;',
                "}",
                "mod http {",
                f'#[path = r"{SRC / "http/freshness.rs"}"] pub mod freshness;',
                f'#[path = r"{SRC / "http/buffered_response.rs"}"] pub mod buffered_response;',
                f'#[path = r"{SRC / "http/http_entity_digest.rs"}"] pub mod http_entity_digest;',
                "}",
                "mod api {",
                f'#[path = r"{API / "camera_line_detection.rs"}"] pub mod camera_line_detection;',
                f'#[path = r"{API / "terminals.rs"}"] pub mod terminals;',
                f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;',
                f'#[path = r"{STATUS_WIRE}"] pub mod public_read_wire;',
                f'#[path = r"{WIRE}"] pub mod wsf_public_route_wire;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


def verify_actual_composition() -> None:
    """Require the concrete cache, SQL, refresh, and cached-only service boundaries."""
    source = ROUTES.read_text(encoding="utf-8")
    required = (
        "encode_wsf_terminal_directory_wire_from_sql",
        "read_wsf_public_terminal_wire_from_sql",
        "WsfRefreshTerminalCacheRead",
        "encode_wsf_vessel_snapshot_wire_from_view",
        "read_wsf_vessel_refresh_wire",
        "PublicCameraFrameServiceResult",
        "CameraLineDetectionReadOutcome",
        "status.core_ready()",
        "status.wsf_status()",
    )
    # every actual boundary must remain visible in the mounted orchestration source
    for token in required:
        if token not in source:
            raise RuntimeError(f"missing actual WSF route composition: {token}")
    tests = ROUTE_TESTS.read_text(encoding="utf-8")
    route_cases = (
        "terminal_directory_observes_membership_changes_after_dock_lookup",
        "terminal_directory_orders_dock_warning_before_status",
        "terminal_detail_miss_skips_docks_and_orders_readiness_before_status",
        "terminal_detail_nonfinite_value_serializes_after_dock_before_status",
    )
    # exact suspended-route cases must stay attached to the production composition module
    for case in route_cases:
        # reject missing source-level regression coverage before focused wire compilation
        if case not in tests:
            raise RuntimeError(f"missing actual WSF terminal route case: {case}")
    forbidden = ("reqwest", "fetch(", "start_provider", "refresh_camera_line_detection")
    # route composition must not acquire a new provider-start capability
    for token in forbidden:
        if token in source:
            raise RuntimeError(f"unexpected WSF route provider capability: {token}")


def check() -> None:
    """Run direct TypeScript evidence and strict focused Rust checks."""
    verify_pins()
    verify_actual_composition()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        ROUTES,
        ROUTE_TESTS,
        WIRE,
        TESTS,
        STATUS_WIRE,
        API / "camera_line_detection.rs",
        API / "wsf_terminal_public_wire.rs",
        API / "wsf_terminal_public_wire_tests.rs",
        SRC / "jobs/public_camera_frame_service.rs",
        SRC / "jobs/public_camera_line_detection_cache.rs",
        SRC / "jobs/javascript_object_key_order.rs",
        SRC / "jobs/wsf_terminal_model_cache.rs",
        SRC / "jobs/wsf_terminal_model_cache_tests.rs",
        SRC / "jobs/wsf_terminal_cache_effects.rs",
    )
    clean_env = {
        "HOME": "/nonexistent",
        "LC_ALL": "C",
        "NODE_DISABLE_COMPILE_CACHE": "1",
        "PATH": "/usr/bin:/bin",
        "TMPDIR": "/dev/shm",
        "TZ": "UTC",
    }
    observed = run(NODE, ORACLE, env=clean_env)
    rows = [
        line for line in observed.splitlines() if line.startswith("WSF_PUBLIC_ROUTE\t")
    ]
    # exact bytes must cover terminal, vessel, camera, line cache, and bulletin controllers
    if len(rows) != 5 or observed != run(NODE, ORACLE, env=clean_env):
        raise RuntimeError(
            "actual WSF public route observations are incomplete or unstable"
        )
    print(observed, end="")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-route-wire."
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
        # identical source bytes must pass debug and optimized tests
        for profile in ("0", "3"):
            binary = scratch / f"wire-{profile}"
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
            tests = run(binary, "--list", "--format=terse").splitlines()
            # eight route tests plus eight focused inherited scalar/http tests are exact
            if len(tests) != 16:
                raise RuntimeError(
                    f"unexpected WSF route wire test inventory: {len(tests)}"
                )
            output = run(binary, "--test-threads=1")
            result = re.search(
                r"test result: ok\. (\d+) passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
                output,
            )
            # reject partial or filtered execution
            if result is None or int(result[1]) != 16:
                raise RuntimeError(output)
            print(
                f"WSF public route wire opt-level={profile}: {result[1]} tests passed"
            )
    verify_pins()


if __name__ == "__main__":
    # isolate network and temporary writes while keeping the repository read-only
    print(
        run(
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
            "--tmpfs",
            "/dev/shm",
            "--chdir",
            ROOT,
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
            __file__,
        ),
        end="",
    )
