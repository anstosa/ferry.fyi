#!/usr/bin/env python3
"""Verify the held actual daily normal-route source graph without network access."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
JOBS = SRC / "jobs"
PERSISTENCE = SRC / "persistence"
SPIKES = ROOT / "rust/spikes"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
ORACLE = JOBS / "wsf_normal_route_daily_actual_node_oracle.cjs"
CAPACITY_ORACLE = JOBS / "wsf_normal_route_capacity_node_oracle.cjs"

MODULES = (
    "wsf_corrected_departure",
    "wsf_gps_delay",
    "wsf_vessel_status_refresh",
    "wsf_camera_refresh",
    "wsf_capacity_refresh",
    "wsf_fare_source",
    "wsf_fare_endpoint",
    "wsf_json_provider",
    "wsf_json_shape",
    "wsf_metadata_json",
    "wsf_route_refresh",
    "wsf_schedule_pair_refresh",
    "wsf_schedule_refresh",
    "wsf_short_refresh_json",
    "wsf_terminal_refresh",
    "wsf_vessel_metadata_refresh",
    "wsf_vessel_status_projection",
    "wsf_normal_route_vessels",
    "wsf_schedule_route_json",
    "wsf_job_json_provider",
    "wsf_job_json_async_provider",
    "wsf_route_model_cache",
    "wsf_vessel_model_cache",
    "wsf_route_refresh_async",
    "wsf_route_static_authority",
    "wsf_normal_route_daily_actual",
)

SOURCES = (
    *(JOBS / f"{module}.rs" for module in MODULES),
    JOBS / "wsf_normal_route_daily_actual_tests.rs",
    JOBS / "wsf_job_json_provider_tests.rs",
    JOBS / "wsf_job_json_async_provider_tests.rs",
    JOBS / "wsf_route_model_cache_tests.rs",
    JOBS / "wsf_vessel_model_cache_tests.rs",
    JOBS / "wsf_route_refresh_async_tests.rs",
    JOBS / "wsf_route_static_authority_tests.rs",
    JOBS / "wsf_route_static_catalog.generated.rs",
    JOBS / "wsf_normal_route_capacity_node_oracle.cjs",
    ORACLE,
    PERSISTENCE / "normal_route_vessel_sql.rs",
    PERSISTENCE / "normal_route_vessel_sql_tests.rs",
    SRC / "contract/mod.rs",
    SRC / "contract/generated.rs",
    SRC / "contract/generated_schedule.rs",
    SPIKES / "js_number_text.rs",
    SPIKES / "js_string_number.rs",
    SPIKES / "js_json_text.rs",
    ROOT / "server/lib/wsf/updateNormalRouteVessels.ts",
    ROOT / "tests/server/normal-route-vessels.test.ts",
    ROOT / "server/models/NormalRouteVessel.ts",
    ROOT / "server/models/Route.ts",
    ROOT / "server/models/Vessel.ts",
    ROOT / "server/models/CacheableModel.ts",
    ROOT / "server/lib/wsf/updateRoutes.ts",
    ROOT / "node_modules/typescript/lib/typescript.js",
    PRETTIER,
    ROOT / "yarn.lock",
    RUST / "rustc",
    RUST / "rustfmt",
    RUST / "clippy-driver",
    NODE,
    RUFF,
    BWRAP,
)

PINNED_HASHES = (
    "b4f1dd03e5f2d1625cf5da2ce1156609c8543f5dd75de5ef883abfec087367db",
    "e076949263f94ec2908368755358eaa7fe83d0b46447ff670ceb036f4541eb4f",
    "ad5053d6dda63d55e01369191d0846c03d8a24e0e59de0f9a7fbfdb252f728dc",
    "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c",
    "e109f0b4c2351d6a6dbe3e699861142f7084d6da35cc4d996aceee5bebcfd4f8",
    "4bf1b6a1d95e5660a2b616b1ff109679263e996fb8557d88517d5a32a3ba2770",
    "e4e5b0d49c63a77a5207af4b14a52d2b43fe61b34f5d11b05e37f264d2b9bb17",
    "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    "fd4a80ea9416a5cf106f54a8a0c1c392ca79e9175fe5264a0d0da8ab6e23d52a",
    "35a3b9a310c97eed968a3bcfe6462be339b7a2c3cdce88f2367a1c7a37350283",
    "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    "6c6fa0a59cdeaeebff17f884e2783f5dc3e8b6ea1452dafe45fc223b6b287e75",
    "9566320f7de8d8817601f5eb7a5deb359261f6c3c7fbf5634b12ad24012be2fa",
    "992cfcf44dbd218618803c37663669a24cdb7b9a4d931da9222e2f8b7f164d79",
    "b55c3ed8a1f40d9b90c0b1a706019a0246f159774f713ce5dc3bf593867d0ab7",
    "91beee7e4910de24c5bf3b9812866ebf16bfdd24676f1cf682d2d32f760c72cf",
    "7fa2b4dde21fd9e79739ead840f0c18536b705fe34c28d44006550faf9d7ea5f",
    "69253d4a019f2a1a9087c2ff9b9ba3ca3272e9b319bb85ee1e3f7ac9fc8eaff0",
    "f3ad6c369b58e466c3730def135e680d507582821623b34a815a9c784d972748",
    "030b05dc8ef84aefc9f211c1b86c7ccb7518d8106981d96ae786ac3a2b3aa729",
    "564cccb0bb9af51c3cebffe2c8a51cadf9d327e6e08fe6fcbf740430185b45e0",
    "e2efc8c3e7b32ce22504abcdf5746a2958dd0f027bada9fe1a9b0b04775be266",
    "e2841b1db31d29e35a6a14826c944e0d68d31a5d1cf84750c9e9494532d8cca7",
    "e915d2fb78a84d0c8c3e685389165586db7581579e0db832a36a0a15565a4837",
    "60c2c1bb01bafec1a09b06efe200dce6506a56f5720879cfc6ec85c276c3e373",
    "92ff0feb947f3880ec1fd2a0e2ab5a9bc548ce4c14afb6e18f3ab37cd86acef3",
    "0bae874ca068e424b399a2c44096418ee72a733c9c82fe644fe67aa83c2b4e58",
    "7a2ec796b430422f228404aa34db50d67fef4c3cf41eba2a083ecf9dd49e950c",
    "1537acca566914d4030f310638d0684af53b6b7c6fa1bb2976de3fa6201395f3",
    "16b431f9c9872d48e87faff5057a344804f96697080fbdd8db9950d4adf86ab3",
    "0c3981502f3955b08ef989a3964149f4ffc20b56dfaab62871b283e10924ccbb",
    "b9b5dd0b848671eeab1b562f68bfb9a87430b7c8a9550dff1c0e6fdb78777fe1",
    "f1a0f73201b630db144e93629c5941c26ea00faf8a869c6ad83759f1a06ca76e",
    "18124f23eeba548e4db3164816265733f8a6e3f9b81d7bfcfc80ed67c2f07978",
    "4232dc07168f6a22e65a589c52c09360ed5be9980cefe6c4bf8236aa2973dcff",
    "28fc68f068cfd17255d728c4194563cff42ff6014950cfc46763be6a2a85b742",
    "b2cb9bbd9f2fe31b3a98fb1faa51e4c3a47c9f4cf2e14d37a61d23d1dd95118d",
    "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    "c282903387095ed26a9a97b8ca146e7d19339574b36fde69be41237c395eb5bf",
    "fa39206837387331bd295b79dc83260fdd61bc6a2032f07c2ac07d7a15ca057b",
    "2d66cef45a1c3cd119aa78dfbfd7382323c4ad17cc9dd02c0eeb92b03d5b28e6",
    "d0f191f5d9077535489c559bf17e64ba4361afd5c688dda98911308082ba4a62",
    "3777624733295d6ca9e75432358a773156b4a55c212b8a0874ae28ed5c9949df",
    "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
    "85dfb1a344dbf542302eba35dccf94e20903b08de8156cc02ecfefff4996a7d1",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
)
PINS = dict(zip(SOURCES, PINNED_HASHES, strict=True))


# hash one reviewed input in bounded chunks
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# reject source, fixture, dependency or tool drift
def verify_pins() -> None:
    if tuple(PINS) != SOURCES:
        raise RuntimeError("normal-route actual pin order is incomplete")
    # every actual graph input must retain its reviewed bytes
    for source, expected in PINS.items():
        if digest(source) != expected:
            raise RuntimeError(f"changed normal-route actual authority: {source}")


# run one deterministic command and surface merged diagnostics
def run(*command: object) -> str:
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # retain the failed command beside its complete bounded output
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# compose the actual provider, cache and SQL owners in one isolated crate graph
def write_root(path: Path) -> None:
    modules = [
        f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};' for module in MODULES
    ]
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod contract;',
                "mod jobs {",
                *modules,
                f'#[cfg(test)] #[path = r"{JOBS / "wsf_job_json_provider_tests.rs"}"] mod wsf_job_json_provider_tests;',
                "}",
                "pub use jobs::*;",
                "mod persistence {",
                f'#[path = r"{PERSISTENCE / "normal_route_vessel_sql.rs"}"] pub mod normal_route_vessel_sql;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# compile dependency-free JSON helpers used by the actual common provider
def compile_helpers(scratch: Path) -> tuple[Path, Path, Path]:
    number = scratch / "libjs_number_text.rlib"
    string_number = scratch / "libjs_string_number.rlib"
    json_text = scratch / "libjs_json_text.rlib"
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-type=rlib",
        "--crate-name=js_number_text",
        SPIKES / "js_number_text.rs",
        "-o",
        number,
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-type=rlib",
        "--crate-name=js_string_number",
        SPIKES / "js_string_number.rs",
        "--extern",
        f"js_number_text={number}",
        "-o",
        string_number,
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-type=rlib",
        "--crate-name=js_json_text",
        SPIKES / "js_json_text.rs",
        "--extern",
        f"js_number_text={number}",
        "-o",
        json_text,
    )
    return number, string_number, json_text


# return the exact dependency arguments for one isolated graph compile
def dependencies(
    scratch: Path, number: Path, string_number: Path, json_text: Path
) -> tuple[str, ...]:
    return (
        "-L",
        f"dependency={scratch}",
        "--extern",
        f"js_number_text={number}",
        "--extern",
        f"js_string_number={string_number}",
        "--extern",
        f"js_json_text={json_text}",
    )


# compare actual TypeScript observations and focused Rust profiles
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    observed = run(NODE, ORACLE).strip()
    expected = (
        '["normal-route-daily-actual",[[5,["3","6","9","10","12"]],'
        '[5,[["d1",0.5],["d3",null],["d4",null],["d5",null],["d6",null],'
        '["d7",null]]],[[0,1,2,3,4,5,6],[1,2,3,4,5,6]]]]'
    )
    if observed != expected:
        raise RuntimeError(
            f"actual normal-route source observation changed: {observed}"
        )
    capacity = run(NODE, CAPACITY_ORACLE).strip()
    if capacity != (
        '["normal-capacity-retention",[120.5,140],[120.5,140,'
        '["14","5"],"new"],[null,null]]'
    ):
        raise RuntimeError(f"actual normal capacity observation changed: {capacity}")
    formatted = (
        JOBS / "wsf_normal_route_daily_actual.rs",
        JOBS / "wsf_normal_route_daily_actual_tests.rs",
        JOBS / "wsf_normal_route_vessels.rs",
        JOBS / "wsf_schedule_route_json.rs",
        JOBS / "wsf_job_json_provider.rs",
        JOBS / "wsf_job_json_provider_tests.rs",
    )
    run(RUST / "rustfmt", "--edition=2024", "--check", *formatted)
    with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
        scratch = Path(temporary)
        root = scratch / "normal_route_actual.rs"
        write_root(root)
        number, string_number, json_text = compile_helpers(scratch)
        deps = dependencies(scratch, number, string_number, json_text)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            root,
            *deps,
            "-Dwarnings",
            "-o",
            scratch / "clippy-tests",
        )
        # debug and optimized profiles must execute the same actual graph assertions
        for profile in (0, 3):
            binary = scratch / f"normal-route-actual-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                root,
                *deps,
                "-o",
                binary,
            )
            output = run(
                binary,
                "wsf_normal_route_daily_actual::tests::",
                "--test-threads=1",
            )
            if "test result: ok. 4 passed; 0 failed" not in output:
                raise RuntimeError(f"actual normal-route tests changed:\n{output}")
            provider_output = run(
                binary,
                "wsf_job_json_provider_tests::",
                "--test-threads=1",
            )
            if "test result: ok. 10 passed; 0 failed" not in provider_output:
                raise RuntimeError(
                    f"normal-route endpoint tests changed:\n{provider_output}"
                )
            domain_output = run(
                binary,
                "wsf_normal_route_vessels::tests::",
                "--test-threads=1",
            )
            if "test result: ok. 7 passed; 0 failed" not in domain_output:
                raise RuntimeError(
                    f"normal-route domain tests changed:\n{domain_output}"
                )
            sql_output = run(
                binary,
                "normal_route_vessel_sql::tests::",
                "--test-threads=1",
            )
            if "test result: ok. 4 passed; 0 failed" not in sql_output:
                raise RuntimeError(
                    f"normal-route SQL custody tests changed:\n{sql_output}"
                )
    verify_pins()
    print(
        "Actual normal-route daily: 4 graph, 10 provider, 7 domain and 4 SQL custody tests/profile, bounded-5 source oracle, survivor drain, cache-before-SQL composition"
    )


if __name__ == "__main__":
    verify_pins()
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
            "--",
            "/usr/bin/env",
            "-i",
            "HOME=/nonexistent",
            "PATH=/usr/bin:/bin",
            "LC_ALL=C",
            "NODE_ENV=test",
            "NODE_DISABLE_COMPILE_CACHE=1",
            "PYTHONDONTWRITEBYTECODE=1",
            "TMPDIR=/dev/shm",
            "TZ=America/Los_Angeles",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            str(Path(__file__).resolve()),
        ],
        check=True,
        env=os.environ.copy(),
    )
    verify_pins()
