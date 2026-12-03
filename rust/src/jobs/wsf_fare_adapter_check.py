#!/usr/bin/env python3
"""Verify the WSF fare adapter against its actual TypeScript behavior owners."""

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
TESTS = JOBS / "wsf_fare_adapter_tests.rs"
ORACLE = JOBS / "wsf_fare_adapter_node_oracle.cjs"
POLICY_GENERATED = JOBS / "wsf_fare_policy_generated.rs"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"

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
    "wsf_fare_policy",
    "wsf_fare_adapter",
    "wsf_normal_route_vessels",
)
RUST_SOURCES = (
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    SPIKES / "js_string_number.rs",
    CONTRACT,
    *(JOBS / f"{module}.rs" for module in RUST_MODULES),
    POLICY_GENERATED,
    TESTS,
    JOBS / "wsf_terminal_refresh_async.rs",
    JOBS / "wsf_terminal_refresh_async_tests.rs",
)
TS_SOURCES = (
    ROOT / "server/lib/wsf/fares.ts",
    ROOT / "shared/lib/fares.ts",
    ROOT / "shared/lib/fareCollectionPolicy.ts",
    ROOT / "shared/contracts/fares.ts",
    ROOT / "server/typings/wsf.ts",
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
    ROOT
    / "shared/data/vessels.json": "da97052c472a3e18699bbf6e1d44a7d4d711add14dad20d7cffcc2b97289def6",
    ROOT
    / "server/lib/wsf/updateVessels.ts": "73ef0d38c888eab1a731502d6f23f284f9582eec47ad750d4ec12de6f45c3be4",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    RUST_SOURCES[0]: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    RUST_SOURCES[1]: "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    RUST_SOURCES[2]: "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    RUST_SOURCES[3]: "32ed9d49739ad4c2a529308d55b0b8a992378c4a4dddab68370b97cfc06f8836",
    RUST_SOURCES[4]: "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    RUST_SOURCES[5]: "6c6fa0a59cdeaeebff17f884e2783f5dc3e8b6ea1452dafe45fc223b6b287e75",
    RUST_SOURCES[6]: "35a3b9a310c97eed968a3bcfe6462be339b7a2c3cdce88f2367a1c7a37350283",
    RUST_SOURCES[7]: "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    RUST_SOURCES[8]: "992cfcf44dbd218618803c37663669a24cdb7b9a4d931da9222e2f8b7f164d79",
    RUST_SOURCES[9]: "b55c3ed8a1f40d9b90c0b1a706019a0246f159774f713ce5dc3bf593867d0ab7",
    RUST_SOURCES[
        10
    ]: "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c",
    RUST_SOURCES[
        11
    ]: "e4e5b0d49c63a77a5207af4b14a52d2b43fe61b34f5d11b05e37f264d2b9bb17",
    RUST_SOURCES[
        12
    ]: "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    RUST_SOURCES[
        13
    ]: "69253d4a019f2a1a9087c2ff9b9ba3ca3272e9b319bb85ee1e3f7ac9fc8eaff0",
    RUST_SOURCES[
        14
    ]: "fd4a80ea9416a5cf106f54a8a0c1c392ca79e9175fe5264a0d0da8ab6e23d52a",
    RUST_SOURCES[
        15
    ]: "9ee4f5d599167689c82afb902915d1b439e68f585a171be5712d84e160fb5d99",
    RUST_SOURCES[
        16
    ]: "e109f0b4c2351d6a6dbe3e699861142f7084d6da35cc4d996aceee5bebcfd4f8",
    RUST_SOURCES[
        17
    ]: "4bf1b6a1d95e5660a2b616b1ff109679263e996fb8557d88517d5a32a3ba2770",
    RUST_SOURCES[
        18
    ]: "f3ad6c369b58e466c3730def135e680d507582821623b34a815a9c784d972748",
    RUST_SOURCES[
        19
    ]: "358fb15662db1dee7459fc2fd9d3420f8fca87aa40f181e7dc26da7666c0d385",
    RUST_SOURCES[
        20
    ]: "866bd6eff88770e1ec59fa7675d69ec227678a1b1755299dab819b3a98c94799",
    POLICY_GENERATED: "29cc1dc17a8d57305ccc53ea2437a810a3aa1b5886cfe5d1e3894e3b6009e65c",
    TESTS: "e76c2b1a7348c13258e85018fcbc5c70cf17b46a382e7bbf4cf5e6ef3d9a2e6a",
    ORACLE: "32260a796fe7d6078aaf6671ad08b931f0d41802549808d67004dd5f83226d3c",
    TS_SOURCES[0]: "613447e77d1a81b2ad67155ea8dece0da7fee4e07d0bf3d2436b89a5d75e13ca",
    TS_SOURCES[1]: "453ab024dcbf7ce1f4c98f51186fb28d620d0006660d30df41bd9cf27a8d9ba2",
    TS_SOURCES[2]: "9d3a35288441182d3d2bfc8e0d198190e0a39cf346ba6cf189d9a9e870aad432",
    TS_SOURCES[3]: "b8ad6d3e22c6d619fe17ed4d57ce9f846697cab4771109c58843f05e800ad182",
    TS_SOURCES[4]: "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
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
    ROOT
    / "server/lib/wsf/updateTerminals.ts": "3a0a9b1b06c76dc37575ec0e7b39acb902de8c691e2de45ca723653d22cf9847",
}

EXPECTED_ORACLE_GROUPS = (
    "catalog-success",
    "quote-success",
    "no-fare",
    "retry-success",
    "generation-race",
    "source-boundaries",
    "permanent-default",
    "invalid-request",
)
EXPECTED_ORACLE_SHA256 = (
    "80faffbdf18949294ee908173dd449bc2a554b515f91572284ada0a4d7335d0f"
)


def digest(path: Path) -> str:
    """Hash one exact compiler, source, test, oracle, or behavior owner."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject every changed implementation or validation input."""
    # verify every executed and compiled dependency before isolated work
    for path, expected in PINNED.items():
        actual = digest(path)
        # fail closed before executing any changed input
        if actual != expected:
            raise RuntimeError(f"changed WSF fare-adapter input: {path}; got {actual}")


def run(*command: object) -> str:
    """Run one bounded command without ambient credentials or caches."""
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
    """Compile the three pinned decoded-JSON support crates."""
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
    """Compose the exact provider, fare actor graph, and focused tests."""
    lines = [
        "#![forbid(unsafe_code)]",
        f'#[path = r"{CONTRACT}"] pub mod contract;',
    ]
    # load each accepted module from its live path without copying source
    for module in RUST_MODULES:
        # only the omitted accepted prepared schedule pool owns this helper
        if module == "wsf_schedule_pair_refresh":
            lines.append(
                '#[expect(dead_code, reason = "tidal_scope is used by the omitted accepted prepared schedule pool")]'
            )
        lines.append(f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};')
    lines.append(f'#[path = r"{TESTS}"] mod wsf_fare_adapter_tests;')
    return "\n".join(lines) + "\n"


def verify_oracle() -> None:
    """Execute and compare all eight deterministic actual-source groups."""
    output = run(NODE, ORACLE)
    lines = output.rstrip("\n").split("\n")
    groups = tuple(line.split("\t", 1)[0] for line in lines)
    # reject missing, reordered, or extra source behavior groups
    if groups != EXPECTED_ORACLE_GROUPS:
        raise RuntimeError(f"unexpected fare oracle groups: {groups!r}")
    actual = hashlib.sha256(output.encode()).hexdigest()
    # retain full exact behavior while keeping diagnostics bounded on success
    if actual != EXPECTED_ORACLE_SHA256:
        raise RuntimeError(
            f"changed fare oracle behavior: got {actual}; lines={lines!r}"
        )


def check() -> None:
    """Run source evidence and warning-denied Rust in two codegen profiles."""
    verify_pins()
    # bind source extraction to the exact pinned TypeScript implementation
    if Path(run(NODE, "-p", "require.resolve('typescript')").strip()) != TYPESCRIPT:
        raise RuntimeError("changed TypeScript implementation resolution")
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *RUST_SOURCES[3:])
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    verify_oracle()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-fare-adapter-"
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
            scratch / "fare-adapter.rmeta",
        )
        # require identical assertions under debug and optimized code generation
        for profile in ("0", "3"):
            binary = scratch / f"fare-adapter-{profile}"
            run(
                RUST / "rustc",
                *common,
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            output = run(binary, "wsf_fare_adapter_tests::", "--test-threads=1")
            # pin the focused test cardinality in both profiles
            if "test result: ok. 7 passed; 0 failed" not in output:
                raise RuntimeError(output)
    print(
        "WSF fare adapter: 8 actual-source oracle groups and 7 focused Rust "
        "tests passed in debug and optimized profiles"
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
        "NODE_DISABLE_COMPILE_CACHE=1",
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
