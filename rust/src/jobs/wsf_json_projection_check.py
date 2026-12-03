#!/usr/bin/env python3
"""Verify decoded WSF job projections against their actual TypeScript owners."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
SPIKES = ROOT / "rust/spikes"
TESTS = JOBS / "wsf_json_projection_tests.rs"
ORACLE = JOBS / "wsf_json_projection_node_oracle.cjs"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")

RUST_SOURCES = (
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    SPIKES / "js_string_number.rs",
    JOBS / "wsf_schedule_pair_refresh.rs",
    JOBS / "wsf_schedule_refresh.rs",
    JOBS / "wsf_route_refresh.rs",
    JOBS / "wsf_camera_refresh.rs",
    JOBS / "wsf_terminal_refresh.rs",
    JOBS / "wsf_vessel_metadata_refresh.rs",
    JOBS / "wsf_json_provider.rs",
    JOBS / "wsf_json_shape.rs",
    JOBS / "wsf_schedule_route_json.rs",
    JOBS / "wsf_metadata_json.rs",
    JOBS / "wsf_terminal_refresh_async.rs",
    JOBS / "wsf_terminal_refresh_async_tests.rs",
    JOBS / "wsf_normal_route_vessels.rs",
)
TS_SOURCES = tuple(
    ROOT / f"server/lib/wsf/{name}.ts"
    for name in (
        "date",
        "updateSchedules",
        "updateRoutes",
        "updateTerminals",
        "updateCameras",
        "updateVessels",
    )
) + (
    ROOT / "shared/data/vessels.json",
    ROOT / "shared/lib/math.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "server/typings/wsf.ts",
)

PINNED = {
    JOBS
    / "wsf_normal_route_vessels.rs": "7fa2b4dde21fd9e79739ead840f0c18536b705fe34c28d44006550faf9d7ea5f",
    TESTS: "d0ad065dc9a7d994f0afd479abf6be2f9cf855d7b925bd2ae703176aa30da5ac",
    ORACLE: "feff157681ab4ccaefbe146adff0bdd1319f9e6aefe6b5a1768974690a13fb28",
    JOBS
    / "wsf_vessel_static_authority.rs": "36e6c67e83bb76e719be74bece3886e64091e594f84e707bba6e3a4968f44c1b",
    JOBS
    / "wsf_vessel_static_authority_tests.rs": "a1e86dac67deba4c829dbaad97edb44eb580a384fe8fcde22ece3a8fbec8c297",
    JOBS
    / "wsf_vessel_static_catalog.generated.rs": "46aa03e10b39184ab468b5320a2f44b27aca93a449e52e014b9c40f964568903",
    JOBS
    / "generate_wsf_vessel_static_authority.cjs": "10e694c30aaf25c2c01e7e58a3708d38230434f853b20512dbbbb4fdfb53db24",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    RUST_SOURCES[0]: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    RUST_SOURCES[1]: "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    RUST_SOURCES[2]: "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    RUST_SOURCES[3]: "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    RUST_SOURCES[4]: "6c6fa0a59cdeaeebff17f884e2783f5dc3e8b6ea1452dafe45fc223b6b287e75",
    RUST_SOURCES[5]: "35a3b9a310c97eed968a3bcfe6462be339b7a2c3cdce88f2367a1c7a37350283",
    RUST_SOURCES[6]: "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    RUST_SOURCES[7]: "992cfcf44dbd218618803c37663669a24cdb7b9a4d931da9222e2f8b7f164d79",
    RUST_SOURCES[8]: "b55c3ed8a1f40d9b90c0b1a706019a0246f159774f713ce5dc3bf593867d0ab7",
    RUST_SOURCES[9]: "e4e5b0d49c63a77a5207af4b14a52d2b43fe61b34f5d11b05e37f264d2b9bb17",
    RUST_SOURCES[
        10
    ]: "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    RUST_SOURCES[
        11
    ]: "69253d4a019f2a1a9087c2ff9b9ba3ca3272e9b319bb85ee1e3f7ac9fc8eaff0",
    RUST_SOURCES[
        12
    ]: "fd4a80ea9416a5cf106f54a8a0c1c392ca79e9175fe5264a0d0da8ab6e23d52a",
    TS_SOURCES[0]: "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    TS_SOURCES[1]: "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2",
    TS_SOURCES[2]: "85dfb1a344dbf542302eba35dccf94e20903b08de8156cc02ecfefff4996a7d1",
    TS_SOURCES[3]: "3a0a9b1b06c76dc37575ec0e7b39acb902de8c691e2de45ca723653d22cf9847",
    TS_SOURCES[4]: "ad5d5161fc8750320b5a7a73aea440a47893fbabe2230925c33cc08e5621f9e4",
    TS_SOURCES[5]: "73ef0d38c888eab1a731502d6f23f284f9582eec47ad750d4ec12de6f45c3be4",
    TS_SOURCES[6]: "da97052c472a3e18699bbf6e1d44a7d4d711add14dad20d7cffcc2b97289def6",
    TS_SOURCES[7]: "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    TS_SOURCES[8]: "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    TS_SOURCES[9]: "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
    JOBS
    / "wsf_terminal_refresh_async.rs": "6b749890f4aa672486c6fdbe5583b546c0818eb0bf2f17e45e8d77916e94f9f0",
    JOBS
    / "wsf_terminal_refresh_async_tests.rs": "6df5f25cfeeb6d8b4a7db71463191272455f0ab35cc6f301e9be4a666c3f3018",
    JOBS
    / "wsf_terminal_coordinate_presence.rs": "e2b58b3b45455e3995e379e4012ce1be8e7520062e4cc9ba6e736fa68bc7face",
    JOBS
    / "wsf_terminal_coordinate_presence_tests.rs": "42b4cc91721e51e1f3b9d1c2f7bae9f0845548ddd101ee306b0a90af867221de",
    ROOT
    / "server/lib/sailingLifecycleNotifications.ts": "ca56799195527ce5a01341f250cf11940c834b1ad82aaf1ce70c671d5feea45c",
}


def digest(path: Path) -> str:
    """Hash one exact compiler, source, or implementation input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject every changed source, compiler, and formatter input."""
    # pin all directly executed or compiled inputs before the isolated run
    for path, expected in PINNED.items():
        actual = digest(path)
        if actual != expected:
            raise RuntimeError(f"changed WSF projection input: {path}; got {actual}")


def run(*command: object) -> str:
    """Run one bounded command with no ambient credentials or caches."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            env={
                "HOME": "/nonexistent",
                "LC_ALL": "C",
                "NODE_DISABLE_COMPILE_CACHE": "1",
                "PATH": "/usr/bin:/bin",
                "PYTHONDONTWRITEBYTECODE": "1",
                "TMPDIR": "/dev/shm",
                "TZ": "UTC",
            },
            stderr=subprocess.STDOUT,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(error.output) from error


def compile_json_dependencies(scratch: Path) -> tuple[str | Path, ...]:
    """Compile the three already-accepted JSON coercion crates."""
    number = scratch / "libjs_number_text.rlib"
    json_text = scratch / "libjs_json_text.rlib"
    string_number = scratch / "libjs_string_number.rlib"
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_number_text",
        "--crate-type=rlib",
        "-Dwarnings",
        RUST_SOURCES[0],
        "-o",
        number,
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_json_text",
        "--crate-type=rlib",
        "-Dwarnings",
        "--extern",
        f"js_number_text={number}",
        RUST_SOURCES[1],
        "-o",
        json_text,
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_string_number",
        "--crate-type=rlib",
        "-Dwarnings",
        "--extern",
        f"js_number_text={number}",
        RUST_SOURCES[2],
        "-o",
        string_number,
    )
    return (
        "-L",
        f"dependency={scratch}",
        "--extern",
        f"js_number_text={number}",
        "--extern",
        f"js_json_text={json_text}",
        "--extern",
        f"js_string_number={string_number}",
    )


def harness_text() -> str:
    """Compose only the accepted mappers, new projections, and focused tests."""
    modules = (
        "wsf_schedule_pair_refresh",
        "wsf_schedule_refresh",
        "wsf_route_refresh",
        "wsf_camera_refresh",
        "wsf_terminal_refresh",
        "wsf_vessel_metadata_refresh",
        "wsf_json_provider",
        "wsf_json_shape",
        "wsf_schedule_route_json",
        "wsf_metadata_json",
        "wsf_normal_route_vessels",
    )
    lines = ["#![forbid(unsafe_code)]"]
    # use exact live source paths without copying implementation code
    for module in modules:
        if module == "wsf_schedule_pair_refresh":
            lines.append(
                '#[expect(dead_code, reason = "tidal_scope is used by the omitted accepted prepared pool")]'
            )
        lines.append(f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};')
    lines.append(f'#[path = r"{TESTS}"] mod wsf_json_projection_tests;')
    return "\n".join(lines) + "\n"


def check() -> None:
    """Run actual-source evidence and warning-denied Rust in two profiles."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *RUST_SOURCES[10:], TESTS)
    run(NODE, "--check", ORACLE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    oracle_lines = run(NODE, ORACLE).splitlines()
    if len(oracle_lines) != 8:
        raise RuntimeError(f"unexpected TypeScript oracle shape: {oracle_lines!r}")
    joined = "\n".join(oracle_lines)
    for evidence in (
        "date\t0\t0\t1001",
        "/schedule/2026-11-24/1/2",
        "schedule\t2\t1001\t1001\ttrue\tfalse\tnull\tnull\t9999",
        "schedule-empty\tTypeError",
        "route\t7\tFST\tFirst\t0\t1,3,2\tupdate,save",
        "camera\t10\t1\t47.1\t640\tnull\tWSDOT\tnull",
        "terminal\tFirst,Second\t1001,0\t2000\tfalse\t2",
        "vessel\t74\ttrue\t10\ttrue",
    ):
        if evidence not in joined:
            raise RuntimeError(f"missing actual TypeScript evidence: {evidence}")

    # Sparse arrays, accessors, prototypes, and undefined array elements are outside decoded JSON.
    # JSON numeric overflow can decode to infinity; finite declared inputs reject it as a shape error.
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-json-projection-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        dependencies = compile_json_dependencies(scratch)
        common = (
            "--edition=2024",
            "--test",
            "-Dwarnings",
            *dependencies,
            harness,
        )
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "projection.rmeta",
        )
        # require identical assertions under independent Rust code generation
        for profile in ("0", "3"):
            binary = scratch / f"projection-{profile}"
            run(
                RUST / "rustc",
                *common,
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            output = run(
                binary,
                "wsf_json_projection_tests::",
                "--test-threads=1",
            )
            if "test result: ok. 9 passed; 0 failed" not in output:
                raise RuntimeError(output)
    print(
        "WSF JSON projections: 8 actual TypeScript mapper observations and 9 focused "
        "Rust tests passed in debug and optimized profiles"
    )


if __name__ == "__main__":
    verify_pins()
    isolation = [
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
        "--",
        "/usr/bin/env",
        "-i",
        "HOME=/nonexistent",
        "LC_ALL=C",
        "PATH=/usr/bin:/bin",
        "PYTHONDONTWRITEBYTECODE=1",
        "TMPDIR=/dev/shm",
        "TZ=UTC",
        "/usr/bin/python3",
        "-I",
        "-c",
        "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
        str(Path(__file__).resolve()),
    ]
    subprocess.run(isolation, check=True, env=os.environ.copy())
    verify_pins()
