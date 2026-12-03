#!/usr/bin/env python3
"""Verify the held outer asynchronous WSF capacity path offline."""

from __future__ import annotations

import hashlib
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
PERSISTENCE = ROOT / "rust/src/persistence"
SPIKES = ROOT / "rust/spikes"
CONTRACT = ROOT / "rust/src/contract/generated_schedule.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")

FORECAST_CHECK = JOBS / "forecast_worker_held_batch_check.py"
PROVIDER_CHECK = JOBS / "wsf_job_json_provider_check.py"
VESSEL_CHECK = JOBS / "wsf_vessel_status_async_check.py"
CAPACITY_GROUP_CHECK = JOBS / "wsf_capacity_group_async_check.py"
PIPELINE_CHECK = JOBS / "forecast_slot_pipeline_check.py"
BRIDGE_CHECK = JOBS / "forecast_schedule_held_slot_check.py"
COORDINATOR_CHECK = JOBS / "forecast_schedule_coordinator_check.py"

ADDED_JOB_MODULES = (
    "wsf_schedule_refresh",
    "wsf_route_refresh",
    "wsf_camera_refresh",
    "wsf_terminal_refresh",
    "wsf_vessel_metadata_refresh",
    "wsf_json_provider",
    "wsf_json_shape",
    "wsf_schedule_route_json",
    "wsf_metadata_json",
    "wsf_short_refresh_json",
    "wsf_fare_source",
    "wsf_fare_endpoint",
    "wsf_job_json_provider",
    "wsf_job_json_async_provider",
    "wsf_capacity_provider",
    "wsf_vessel_status_provider",
    "wsf_capacity_async_cache",
    "wsf_capacity_group_async",
    "wsf_capacity_refresh_async",
    "wsf_normal_route_vessels",
)
PERSISTENCE_MODULES = (
    "wsf_capacity_observation_insert",
    "wsf_capacity_crossing_sql",
)
ADDED_RUST_INPUTS = (
    *(JOBS / f"{module}.rs" for module in ADDED_JOB_MODULES),
    JOBS / "wsf_capacity_refresh_async_tests.rs",
    JOBS / "wsf_capacity_group_async_tests.rs",
    JOBS / "wsf_capacity_schedule_cache_tests.rs",
    *(PERSISTENCE / f"{module}.rs" for module in PERSISTENCE_MODULES),
    JOBS / "wsf_terminal_refresh_async.rs",
    JOBS / "wsf_terminal_refresh_async_tests.rs",
    JOBS / "wsf_job_json_async_provider_tests.rs",
)
JSON_INPUTS = (
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    SPIKES / "js_string_number.rs",
)
VALIDATOR_INPUTS = (
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    RUFF,
    BWRAP,
    FORECAST_CHECK,
    PROVIDER_CHECK,
    VESSEL_CHECK,
    CAPACITY_GROUP_CHECK,
    PIPELINE_CHECK,
    BRIDGE_CHECK,
    COORDINATOR_CHECK,
)
PINNED_INPUTS = (
    *VALIDATOR_INPUTS,
    *JSON_INPUTS,
    CONTRACT,
    *ADDED_RUST_INPUTS,
    JOBS / "wsf_terminal_coordinate_presence.rs",
    JOBS / "wsf_terminal_coordinate_presence_tests.rs",
    ROOT / "server/lib/sailingLifecycleNotifications.ts",
    ROOT / "server/lib/wsf/updateTerminals.ts",
    ROOT / "server/typings/wsf.ts",
)
PINNED_HASHES = (
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "7a033f7e69cd66b934d8c0a57b96f7f792f4ee94d7eceae0dcd388968edefc26",
    "150472813e0a0ec3263ec8252c233be7521a1156d22b3604ba761d0c9ffd2964",
    "068842fdf5dfc2667ed9db1ee4147230e557ee445b7808cb5a1a884953179264",
    "d360c5cf256dfc22bc53166e428e26e21dbeb1b7e3647a1714a70e177dadae11",
    "80f3724f4b3d38f08dbb43d48670f89732ce96c7273a59b1ab9ce1d1aa353f30",
    "22d13727b03cf1387163dfa7ed5dbc9640fb8878e044369cd32139f1068adc3e",
    "f0878f59ba769d9b2879c00238a7f80f3a7d8dabadf20bae4db0ca3680f2a667",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "6c6fa0a59cdeaeebff17f884e2783f5dc3e8b6ea1452dafe45fc223b6b287e75",
    "35a3b9a310c97eed968a3bcfe6462be339b7a2c3cdce88f2367a1c7a37350283",
    "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    "992cfcf44dbd218618803c37663669a24cdb7b9a4d931da9222e2f8b7f164d79",
    "b55c3ed8a1f40d9b90c0b1a706019a0246f159774f713ce5dc3bf593867d0ab7",
    "e4e5b0d49c63a77a5207af4b14a52d2b43fe61b34f5d11b05e37f264d2b9bb17",
    "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    "69253d4a019f2a1a9087c2ff9b9ba3ca3272e9b319bb85ee1e3f7ac9fc8eaff0",
    "fd4a80ea9416a5cf106f54a8a0c1c392ca79e9175fe5264a0d0da8ab6e23d52a",
    "9566320f7de8d8817601f5eb7a5deb359261f6c3c7fbf5634b12ad24012be2fa",
    "e109f0b4c2351d6a6dbe3e699861142f7084d6da35cc4d996aceee5bebcfd4f8",
    "4bf1b6a1d95e5660a2b616b1ff109679263e996fb8557d88517d5a32a3ba2770",
    "f3ad6c369b58e466c3730def135e680d507582821623b34a815a9c784d972748",
    "030b05dc8ef84aefc9f211c1b86c7ccb7518d8106981d96ae786ac3a2b3aa729",
    "6d2e81d5edbc5b2d42e0e99684df24a445efa4afab2ca48f1a3665d480a9a701",
    "46086d53c657038102a529f4770866c14ab22a048ce1bb19ec94f81a1f23152c",
    "550005d29b699514b338ce390bcc9fca79aae304f1e11f1ee6a2644abb7a315e",
    "88d9789513d4c075fe2137a81841519b89a7bcf72a45c42cc4ec51f7aeaf10ec",
    "3e4df75ff204c9c739928852d49a2e3b793f70161801d30ee1617946e3f5f33c",
    "7fa2b4dde21fd9e79739ead840f0c18536b705fe34c28d44006550faf9d7ea5f",
    "d6681b2f152acc37c5b052aa60633545f09e6cb0b261b2dbf63717f5c01514cb",
    "7341b1bc3c9c895e793e850975724a968cf9e91cb67fb032afa7b50f041c6e20",
    "49c50da7eb037e7e53d69fb7afa1bbd74afd6a6d599f4968c218e4ebbec80053",
    "d3942d13cad55f590824c5f3910bbe72c134c7a06b82e18fd944eae63f023aaf",
    "319a49270d8587be218409ea1ddcccb1899449f3eed547a1a03b2ee42d65b20a",
    "6b749890f4aa672486c6fdbe5583b546c0818eb0bf2f17e45e8d77916e94f9f0",
    "6df5f25cfeeb6d8b4a7db71463191272455f0ab35cc6f301e9be4a666c3f3018",
    "7a2ec796b430422f228404aa34db50d67fef4c3cf41eba2a083ecf9dd49e950c",
    "e2b58b3b45455e3995e379e4012ce1be8e7520062e4cc9ba6e736fa68bc7face",
    "42b4cc91721e51e1f3b9d1c2f7bae9f0845548ddd101ee306b0a90af867221de",
    "ca56799195527ce5a01341f250cf11940c834b1ad82aaf1ce70c671d5feea45c",
    "3a0a9b1b06c76dc37575ec0e7b39acb902de8c691e2de45ca723653d22cf9847",
    "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
)
PINNED = dict(zip(PINNED_INPUTS, PINNED_HASHES, strict=True))

FOCUSED_TESTS = (
    ("jobs::wsf_capacity_refresh_async::tests::", 7),
    ("jobs::wsf_capacity_async_cache::tests::", 5),
    ("jobs::wsf_capacity_schedule_cache::tests::", 6),
    ("jobs::wsf_public_schedule_cache::tests::", 4),
    ("jobs::wsf_capacity_provider::tests::", 7),
    ("jobs::wsf_vessel_status_provider::tests::", 8),
    ("jobs::wsf_capacity_group_async::tests::", 7),
    ("jobs::wsf_capacity_transaction::tests::", 4),
    ("persistence::wsf_capacity_observation_insert::tests::", 6),
    ("persistence::wsf_capacity_crossing_sql::tests::", 8),
)


def digest(path: Path) -> str:
    """Hash one exact helper, compiler, source, or test input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject drift in direct inputs and every accepted checker ancestry."""
    # an incomplete freeze cannot authorize compiler execution
    if len(PINNED) != len(PINNED_INPUTS):
        raise RuntimeError("outer capacity checker pins are not frozen")
    # direct source and tool bytes must remain exact
    for path, expected in PINNED.items():
        actual = digest(path)
        # fail closed rather than refreshing evidence implicitly
        if actual != expected:
            raise RuntimeError(f"changed outer capacity input: {path}; got {actual}")
    forecast = runpy.run_path(str(FORECAST_CHECK), run_name="capacity_forecast_pins")
    provider = runpy.run_path(str(PROVIDER_CHECK), run_name="capacity_provider_pins")
    vessel = runpy.run_path(str(VESSEL_CHECK), run_name="capacity_vessel_pins")
    capacity = runpy.run_path(str(CAPACITY_GROUP_CHECK), run_name="capacity_group_pins")
    forecast["verify_ancestry"]()
    provider["verify_pins"]()
    vessel["verify_pins"]()
    capacity["verify_pins"]()


def run(*command: object) -> str:
    """Run one bounded compiler, linter, or test command."""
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
        JSON_INPUTS[0],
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
        JSON_INPUTS[1],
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
        JSON_INPUTS[2],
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


def broad_modules() -> tuple[str, ...]:
    """Load the accepted forecast graph without copying or changing its owners."""
    forecast = runpy.run_path(str(FORECAST_CHECK), run_name="capacity_forecast_graph")
    pipeline = runpy.run_path(str(PIPELINE_CHECK), run_name="capacity_pipeline_graph")
    bridge = runpy.run_path(str(BRIDGE_CHECK), run_name="capacity_bridge_graph")
    coordinator = runpy.run_path(
        str(COORDINATOR_CHECK), run_name="capacity_coordinator_graph"
    )
    modules = (
        *pipeline["MODULES"],
        *bridge["ADDED_MODULES"],
        *coordinator["MODULES"],
        *forecast["EXTRA_MODULES"],
    )
    # duplicated graph owners would make module resolution ambiguous
    if len(modules) != len(set(modules)):
        raise RuntimeError("duplicate accepted forecast module")
    return modules


def harness_text() -> str:
    """Compose accepted forecast ancestry with the real outer capacity modules."""
    broad = broad_modules()
    added = tuple(module for module in ADDED_JOB_MODULES if module not in broad)
    modules = (*broad, *added)
    # every real owner appears exactly once in the shared jobs namespace
    if len(modules) != len(set(modules)):
        raise RuntimeError("duplicate outer capacity module")
    lines = [
        "#![forbid(unsafe_code)]",
        (
            '#![expect(clippy::duplicate_mod, reason = "pinned modules independently '
            'include the accepted number formatter")]'
        ),
        f'#[path = r"{CONTRACT}"] mod generated;',
        "pub mod contract { pub use super::generated::*; }",
        f'#[path = r"{ROOT / "rust/src/ssr/pacific_projection.rs"}"] pub mod pacific_projection;',
        "pub mod jobs {",
    ]
    # expose actual source files without copying their implementation
    for module in modules:
        # only the omitted prepared schedule pool consumes tidal_scope
        if module == "wsf_schedule_pair_refresh":
            lines.append(
                '#[expect(dead_code, reason = "used by the omitted accepted prepared schedule pool")]'
            )
        # the combined short checker compiles this module's async effects consumer
        if module == "wsf_scheduled_forecast":
            lines.append(
                '#[expect(dead_code, reason = "async short methods are used by the omitted accepted effects composition")]'
            )
        lines.append(f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};')
    lines.extend(("}", "pub mod persistence {"))
    # keep SQL adapters in their production crate namespace
    for module in PERSISTENCE_MODULES:
        lines.append(f'#[path = r"{PERSISTENCE / f"{module}.rs"}"] pub mod {module};')
    lines.extend(
        (
            "}",
            "pub use jobs::ownership;",
            "pub use jobs::wsf_job_json_provider;",
            "pub use jobs::wsf_json_provider;",
            "pub use jobs::wsf_json_shape;",
            "",
        )
    )
    return "\n".join(lines)


def run_rust_checks() -> None:
    """Compile the full graph and run focused tests in two codegen profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-capacity-refresh-async-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        dependencies = compile_json_dependencies(scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "capacity-refresh-async.rmeta",
        )
        # identical focused behavior must pass in debug and optimized builds
        for profile in ("0", "3"):
            binary = scratch / f"capacity-refresh-async-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            # execute only the held outer-capacity ownership slices
            for test_filter, expected in FOCUSED_TESTS:
                output = run(binary, test_filter, "--test-threads=1")
                marker = f"test result: ok. {expected} passed; 0 failed"
                # an empty or reshaped filter is not regression evidence
                if marker not in output:
                    raise RuntimeError(output)


def check() -> None:
    """Run pinned ancestry, formatting, lint, and two-profile focused tests."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *ADDED_RUST_INPUTS)
    run_rust_checks()
    total = sum(count for _, count in FOCUSED_TESTS)
    print(
        "WSF outer async capacity: warning-denied full graph and "
        f"{total} focused Rust tests passed in debug and optimized profiles"
    )


def isolated_command() -> list[str]:
    """Build the read-only no-network command with volatile compiler outputs."""
    return [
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


if __name__ == "__main__":
    verify_pins()
    subprocess.run(isolated_command(), check=True, env=os.environ.copy())
    verify_pins()
