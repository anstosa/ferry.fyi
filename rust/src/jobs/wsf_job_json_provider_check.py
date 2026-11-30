#!/usr/bin/env python3
"""Verify endpoint-bound WSF JSON composition in an isolated direct harness."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
SPIKES = ROOT / "rust/spikes"
CONTRACT = ROOT / "rust/src/contract/generated_schedule.rs"
TESTS = JOBS / "wsf_job_json_provider_tests.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")

RUST_MODULES = (
    "wsf_schedule_pair_refresh",
    "wsf_schedule_refresh",
    "wsf_route_refresh",
    "wsf_camera_refresh",
    "wsf_terminal_refresh",
    "wsf_vessel_metadata_refresh",
    "wsf_capacity_refresh",
    "wsf_json_provider",
    "wsf_json_shape",
    "wsf_schedule_route_json",
    "wsf_metadata_json",
    "wsf_short_refresh_json",
    "wsf_fare_source",
    "wsf_fare_endpoint",
    "wsf_job_json_provider",
    "wsf_normal_route_vessels",
)
RUST_SOURCES = (
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    SPIKES / "js_string_number.rs",
    CONTRACT,
    *(JOBS / f"{module}.rs" for module in RUST_MODULES),
    TESTS,
    JOBS / "wsf_terminal_refresh_async.rs",
    JOBS / "wsf_terminal_refresh_async_tests.rs",
)
TS_SOURCES = (
    ROOT / "server/lib/wsf/api.ts",
    ROOT / "server/lib/wsf/date.ts",
    ROOT / "server/lib/wsf/updateSchedules.ts",
    ROOT / "server/lib/wsf/updateRoutes.ts",
    ROOT / "server/lib/wsf/updateTerminals.ts",
    ROOT / "server/lib/wsf/updateCameras.ts",
    ROOT / "server/lib/wsf/updateVessels.ts",
    ROOT / "server/lib/wsf/updateCapacity.ts",
    ROOT / "shared/lib/math.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "shared/lib/objects.ts",
    ROOT / "shared/lib/projectedTiming.ts",
    ROOT / "server/typings/wsf.ts",
    ROOT / "shared/data/vessels.json",
)
ACCEPTED_ORACLES = (
    JOBS / "wsf_json_provider_node_oracle.cjs",
    JOBS / "wsf_json_projection_node_oracle.cjs",
    JOBS / "wsf_short_refresh_node_oracle.cjs",
)

PINNED = {
    JOBS
    / "wsf_normal_route_vessels.rs": "7fa2b4dde21fd9e79739ead840f0c18536b705fe34c28d44006550faf9d7ea5f",
    JOBS
    / "wsf_vessel_static_authority.rs": "36e6c67e83bb76e719be74bece3886e64091e594f84e707bba6e3a4968f44c1b",
    JOBS
    / "wsf_vessel_static_authority_tests.rs": "a1e86dac67deba4c829dbaad97edb44eb580a384fe8fcde22ece3a8fbec8c297",
    JOBS
    / "wsf_vessel_static_catalog.generated.rs": "46aa03e10b39184ab468b5320a2f44b27aca93a449e52e014b9c40f964568903",
    JOBS
    / "generate_wsf_vessel_static_authority.cjs": "10e694c30aaf25c2c01e7e58a3708d38230434f853b20512dbbbb4fdfb53db24",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    SPIKES
    / "js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    SPIKES
    / "js_json_text.rs": "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    SPIKES
    / "js_string_number.rs": "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    CONTRACT: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    JOBS
    / "wsf_schedule_pair_refresh.rs": "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    JOBS
    / "wsf_schedule_refresh.rs": "6c6fa0a59cdeaeebff17f884e2783f5dc3e8b6ea1452dafe45fc223b6b287e75",
    JOBS
    / "wsf_route_refresh.rs": "35a3b9a310c97eed968a3bcfe6462be339b7a2c3cdce88f2367a1c7a37350283",
    JOBS
    / "wsf_camera_refresh.rs": "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    JOBS
    / "wsf_terminal_refresh.rs": "992cfcf44dbd218618803c37663669a24cdb7b9a4d931da9222e2f8b7f164d79",
    JOBS
    / "wsf_vessel_metadata_refresh.rs": "b55c3ed8a1f40d9b90c0b1a706019a0246f159774f713ce5dc3bf593867d0ab7",
    JOBS
    / "wsf_capacity_refresh.rs": "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c",
    JOBS
    / "wsf_json_provider.rs": "e4e5b0d49c63a77a5207af4b14a52d2b43fe61b34f5d11b05e37f264d2b9bb17",
    JOBS
    / "wsf_json_shape.rs": "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    JOBS
    / "wsf_schedule_route_json.rs": "69253d4a019f2a1a9087c2ff9b9ba3ca3272e9b319bb85ee1e3f7ac9fc8eaff0",
    JOBS
    / "wsf_metadata_json.rs": "fd4a80ea9416a5cf106f54a8a0c1c392ca79e9175fe5264a0d0da8ab6e23d52a",
    JOBS
    / "wsf_short_refresh_json.rs": "9566320f7de8d8817601f5eb7a5deb359261f6c3c7fbf5634b12ad24012be2fa",
    JOBS
    / "wsf_fare_source.rs": "e109f0b4c2351d6a6dbe3e699861142f7084d6da35cc4d996aceee5bebcfd4f8",
    JOBS
    / "wsf_fare_endpoint.rs": "4bf1b6a1d95e5660a2b616b1ff109679263e996fb8557d88517d5a32a3ba2770",
    JOBS
    / "wsf_job_json_provider.rs": "f3ad6c369b58e466c3730def135e680d507582821623b34a815a9c784d972748",
    TESTS: "0bae874ca068e424b399a2c44096418ee72a733c9c82fe644fe67aa83c2b4e58",
    TS_SOURCES[0]: "f40000c50906a1e70a027c58e23987defd25a9336bf5ef9fd5e3eab630c4da6f",
    TS_SOURCES[1]: "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    TS_SOURCES[2]: "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2",
    TS_SOURCES[3]: "85dfb1a344dbf542302eba35dccf94e20903b08de8156cc02ecfefff4996a7d1",
    TS_SOURCES[4]: "3a0a9b1b06c76dc37575ec0e7b39acb902de8c691e2de45ca723653d22cf9847",
    TS_SOURCES[5]: "ad5d5161fc8750320b5a7a73aea440a47893fbabe2230925c33cc08e5621f9e4",
    TS_SOURCES[6]: "73ef0d38c888eab1a731502d6f23f284f9582eec47ad750d4ec12de6f45c3be4",
    TS_SOURCES[7]: "6470594f93866f78a03bf81274bfb4e83a55348233b20ae69c02a5de330f5fe8",
    TS_SOURCES[8]: "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    TS_SOURCES[9]: "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    TS_SOURCES[10]: "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    TS_SOURCES[11]: "8fe145fb643dbea2e3c5e53668949a56e0b87e0c8337077e212f5e4bd347ec2e",
    TS_SOURCES[12]: "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
    TS_SOURCES[13]: "da97052c472a3e18699bbf6e1d44a7d4d711add14dad20d7cffcc2b97289def6",
    ACCEPTED_ORACLES[
        0
    ]: "5700038d045ee30c54c10233f2ba91c1f84cf8999574369a57a423ecdf4ed5d0",
    ACCEPTED_ORACLES[
        1
    ]: "feff157681ab4ccaefbe146adff0bdd1319f9e6aefe6b5a1768974690a13fb28",
    ACCEPTED_ORACLES[
        2
    ]: "ca4b2213233cb727423b4f16452491d00edde58e9d28e723ca198e137c688b20",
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
    """Hash one exact compiler, owner, oracle, or source input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject every changed dependency or accepted source-evidence input."""
    # prior source-exact oracles are pinned rather than rerun as accepted baselines
    for path, expected in PINNED.items():
        actual = digest(path)
        if actual != expected:
            raise RuntimeError(f"changed WSF job JSON input: {path}; got {actual}")


def run(*command: object) -> str:
    """Run one bounded command without ambient credentials or caches."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            env={
                "HOME": "/nonexistent",
                "LC_ALL": "C",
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
    """Compile the three accepted decoded-JSON support crates."""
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
    """Compose exact accepted projections, provider facade, and focused tests."""
    lines = [
        "#![forbid(unsafe_code)]",
        f'#[path = r"{CONTRACT}"] pub mod contract;',
    ]
    # use exact live source paths without copying implementation code
    for module in RUST_MODULES:
        if module == "wsf_schedule_pair_refresh":
            lines.append(
                '#[expect(dead_code, reason = "tidal_scope is used by the omitted accepted prepared schedule pool")]'
            )
        lines.append(f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};')
    lines.append(f'#[path = r"{TESTS}"] mod wsf_job_json_provider_tests;')
    return "\n".join(lines) + "\n"


def check() -> None:
    """Run warning-denied endpoint composition in independent codegen profiles."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *RUST_SOURCES[3:])
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-job-json-provider-"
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
            scratch / "job-json-provider.rmeta",
        )
        # require identical assertions under independent Rust code generation
        for profile in ("0", "3"):
            binary = scratch / f"job-json-provider-{profile}"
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
                "wsf_job_json_provider_tests::",
                "--test-threads=1",
            )
            if "test result: ok. 10 passed; 0 failed" not in output:
                raise RuntimeError(output)
    print(
        "WSF job JSON provider: 10 focused composition tests passed in debug and "
        "optimized profiles against pinned accepted source oracles"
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
