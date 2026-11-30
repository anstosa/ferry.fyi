#!/usr/bin/env python3
"""Verify the held asynchronous WSF vessel-status composition offline."""

from __future__ import annotations

import hashlib
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
SPIKES = ROOT / "rust/spikes"
CONTRACT = ROOT / "rust/src/contract/generated_schedule.rs"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
LUXON = ROOT / "node_modules/luxon/build/node/luxon.js"
VITEST = ROOT / "node_modules/vitest/vitest.mjs"
ORACLE = JOBS / "wsf_short_refresh_node_oracle.cjs"
SHORT_TESTS = JOBS / "wsf_short_refresh_tests.rs"
ASYNC_TESTS = JOBS / "wsf_vessel_status_async_tests.rs"
ACCEPTED_CHECKER = JOBS / "wsf_short_refresh_check.py"
UPDATE_TEST = ROOT / "tests/server/update-vessels.test.ts"
SNAPSHOT_TEST = ROOT / "tests/server/leaderboard-vessel-snapshots.test.ts"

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
    "wsf_job_json_async_provider",
    "wsf_gps_delay",
    "wsf_corrected_departure",
    "wsf_vessel_status_refresh",
    "wsf_vessel_status_projection",
    "wsf_corrected_departure_async",
    "leaderboard_vessel_snapshot_row",
    "leaderboard_vessel_snapshot_ingestion",
    "wsf_vessel_status_provider",
    "wsf_capacity_provider",
    "wsf_vessel_status_async",
    "wsf_normal_route_vessels",
)
RUST_INPUTS = (
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    SPIKES / "js_string_number.rs",
    CONTRACT,
    *(JOBS / f"{module}.rs" for module in RUST_MODULES),
    JOBS / "leaderboard_vessel_snapshot_ingestion_tests.rs",
    SHORT_TESTS,
    ASYNC_TESTS,
    JOBS / "wsf_terminal_refresh_async.rs",
    JOBS / "wsf_terminal_refresh_async_tests.rs",
    JOBS / "wsf_job_json_async_provider_tests.rs",
)
TS_INPUTS = (
    ROOT / "server/lib/wsf/date.ts",
    ROOT / "server/lib/wsf/gpsDelay.ts",
    ROOT / "server/lib/wsf/updateCapacity.ts",
    ROOT / "server/lib/wsf/updateVessels.ts",
    ROOT / "server/lib/wsf/api.ts",
    ROOT / "shared/lib/math.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "shared/lib/objects.ts",
    ROOT / "shared/lib/projectedTiming.ts",
    ROOT / "server/typings/wsf.ts",
    ROOT / "shared/data/vessels.json",
    ROOT / "server/models/CacheableModel.ts",
    ROOT / "server/models/Vessel.ts",
    ROOT / "server/services/leaderboardVesselSnapshotIngestion.ts",
    ROOT / "shared/contracts/leaderboards.ts",
    ROOT / "server/lib/leaderboards.ts",
    ROOT
    / "server/migrations/20260817000500-create-leaderboard-vessel-verification-snapshots.js",
    UPDATE_TEST,
    SNAPSHOT_TEST,
    ROOT / "vitest.config.ts",
    ROOT / "package.json",
    ROOT / "tsconfig.json",
)
CACHE_MOUNTS = (
    ROOT / "node_modules/.vite",
    ROOT / "node_modules/.vite-temp",
    ROOT / ".vitest",
    ROOT / ".vitest-cache",
)

VALIDATOR_INPUTS = (
    NODE,
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    RUFF,
    BWRAP,
    PRETTIER,
    TYPESCRIPT,
    LUXON,
    VITEST,
    ORACLE,
    ACCEPTED_CHECKER,
    ROOT / "node_modules/vitest/dist/cli.js",
    ROOT / "node_modules/vite/dist/node/index.js",
    ROOT / "node_modules/esbuild/lib/main.js",
    ROOT / "node_modules/@esbuild/linux-x64/bin/esbuild",
    ROOT / "node_modules/rollup/dist/native.js",
    ROOT / "node_modules/@rollup/rollup-linux-x64-gnu/rollup.linux-x64-gnu.node",
)
PINNED_INPUTS = (
    *VALIDATOR_INPUTS,
    *RUST_INPUTS,
    *TS_INPUTS,
    JOBS / "wsf_vessel_static_authority.rs",
    JOBS / "wsf_vessel_static_authority_tests.rs",
    JOBS / "wsf_vessel_static_catalog.generated.rs",
    JOBS / "generate_wsf_vessel_static_authority.cjs",
    JOBS / "wsf_terminal_coordinate_presence.rs",
    JOBS / "wsf_terminal_coordinate_presence_tests.rs",
    ROOT / "server/lib/sailingLifecycleNotifications.ts",
    ROOT / "server/lib/wsf/updateTerminals.ts",
)
PINNED_HASHES = (
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    "39db22f579acf5639bbb17a261408debbde03f4692c0c439e77e7f13aeba74d6",
    "ca4b2213233cb727423b4f16452491d00edde58e9d28e723ca198e137c688b20",
    "bd40d33da2f319179a638686b8682a2f22a8127d9fe825ff79fd3d06bdfbd992",
    "bd388cea93d2f6554bd9898d3be5aad868bc3dccfca47388a2092e29068f7283",
    "3f6680590bb474e6f3ce3cb86c0b7ff18acccf393a36c48c82e67fdca470ed19",
    "61ec0ba144ff93f4bf0e96ad6fab6f430ede0aa13e27ace8063ed63ba416b3cd",
    "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100",
    "b49f0d463c34c828529f5e5e48cd3f44393a45988d05c133c30c9419f6863992",
    "0b7f8d79e811d3a3e5a59be2bab617e4e1714a30ef8c32cafba33140750396d5",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    "00cff93640b013a8b63ea597d04ef1a1ae4ee4758b5eb546a684d383ef694ce0",
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    "6c6fa0a59cdeaeebff17f884e2783f5dc3e8b6ea1452dafe45fc223b6b287e75",
    "35a3b9a310c97eed968a3bcfe6462be339b7a2c3cdce88f2367a1c7a37350283",
    "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    "992cfcf44dbd218618803c37663669a24cdb7b9a4d931da9222e2f8b7f164d79",
    "b55c3ed8a1f40d9b90c0b1a706019a0246f159774f713ce5dc3bf593867d0ab7",
    "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c",
    "e4e5b0d49c63a77a5207af4b14a52d2b43fe61b34f5d11b05e37f264d2b9bb17",
    "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    "69253d4a019f2a1a9087c2ff9b9ba3ca3272e9b319bb85ee1e3f7ac9fc8eaff0",
    "fd4a80ea9416a5cf106f54a8a0c1c392ca79e9175fe5264a0d0da8ab6e23d52a",
    "9566320f7de8d8817601f5eb7a5deb359261f6c3c7fbf5634b12ad24012be2fa",
    "e109f0b4c2351d6a6dbe3e699861142f7084d6da35cc4d996aceee5bebcfd4f8",
    "4bf1b6a1d95e5660a2b616b1ff109679263e996fb8557d88517d5a32a3ba2770",
    "f3ad6c369b58e466c3730def135e680d507582821623b34a815a9c784d972748",
    "030b05dc8ef84aefc9f211c1b86c7ccb7518d8106981d96ae786ac3a2b3aa729",
    "e076949263f94ec2908368755358eaa7fe83d0b46447ff670ceb036f4541eb4f",
    "b4f1dd03e5f2d1625cf5da2ce1156609c8543f5dd75de5ef883abfec087367db",
    "ad5053d6dda63d55e01369191d0846c03d8a24e0e59de0f9a7fbfdb252f728dc",
    "91beee7e4910de24c5bf3b9812866ebf16bfdd24676f1cf682d2d32f760c72cf",
    "4ef1964e80e2b2188aa65054112b7ac6b3eeb5030eff01b884cbf351c8284dd2",
    "604041c4e30f615d09c6fcbc8711835f9eb4677560dc947082a0413d642f5ffd",
    "108902c81e4a508117bf625e4c16a2065937977925867fc45efa1522aa7d028c",
    "46086d53c657038102a529f4770866c14ab22a048ce1bb19ec94f81a1f23152c",
    "6d2e81d5edbc5b2d42e0e99684df24a445efa4afab2ca48f1a3665d480a9a701",
    "99410efd108e7b7ef52203ca3dd0c1c2988f8d73e2abd203cd1f23a97f6505f9",
    "7fa2b4dde21fd9e79739ead840f0c18536b705fe34c28d44006550faf9d7ea5f",
    "89c9e9675bec8803beeaa9376b74ab87e5775630a63b6376094691c448c6d1b5",
    "5af7d382ab7cd66c604b64ed3af860069d883a4bfe07883dc96a1837dd646093",
    "3a0624ee436a2af9cf3f3b48960cc350fb8ff9753c54b56950a100d85d3cd20f",
    "6b749890f4aa672486c6fdbe5583b546c0818eb0bf2f17e45e8d77916e94f9f0",
    "6df5f25cfeeb6d8b4a7db71463191272455f0ab35cc6f301e9be4a666c3f3018",
    "7a2ec796b430422f228404aa34db50d67fef4c3cf41eba2a083ecf9dd49e950c",
    "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    "a2b2d8fb15342dc2a7046a52f12ffd09a4511cd9feb51f8c4fafb2271291cd38",
    "6470594f93866f78a03bf81274bfb4e83a55348233b20ae69c02a5de330f5fe8",
    "73ef0d38c888eab1a731502d6f23f284f9582eec47ad750d4ec12de6f45c3be4",
    "f40000c50906a1e70a027c58e23987defd25a9336bf5ef9fd5e3eab630c4da6f",
    "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "8fe145fb643dbea2e3c5e53668949a56e0b87e0c8337077e212f5e4bd347ec2e",
    "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
    "da97052c472a3e18699bbf6e1d44a7d4d711add14dad20d7cffcc2b97289def6",
    "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
    "3777624733295d6ca9e75432358a773156b4a55c212b8a0874ae28ed5c9949df",
    "ee2431b6bf66855b4f83cd1dc708775fa6c3c30175d054a1ad82eb3cafb0cb86",
    "194e4f8642ebe0f0513b406fd5cabe48fcb5f23bbec6b3caee01f2a4a4dbceea",
    "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
    "b0035e3784ec940f78468416bf099f460740610ae4e6ac521cf56d0f239c439a",
    "e46ec39f3b1fd0ad42da7a75585edf3d17bfe80a57d7f3215be1f456ade5b854",
    "48ba1faa1df9735e6a267297085a5cb18ed350e49d1943ea8df58e858cfcb6bc",
    "fd4c1629ea161ef110310cdb890cc31c20e22521c94a113cb1f50ccfa038ef0a",
    "920f65116db4c9327a09bdf6b24c723ae34bdb5a85b73d641601d3294f1796f0",
    "cc31850c8d66ea835b686fa798a55f85af7b9e55f88ba26640b1f4908dddf1ec",
    "36e6c67e83bb76e719be74bece3886e64091e594f84e707bba6e3a4968f44c1b",
    "a1e86dac67deba4c829dbaad97edb44eb580a384fe8fcde22ece3a8fbec8c297",
    "46aa03e10b39184ab468b5320a2f44b27aca93a449e52e014b9c40f964568903",
    "10e694c30aaf25c2c01e7e58a3708d38230434f853b20512dbbbb4fdfb53db24",
    "e2b58b3b45455e3995e379e4012ce1be8e7520062e4cc9ba6e736fa68bc7face",
    "42b4cc91721e51e1f3b9d1c2f7bae9f0845548ddd101ee306b0a90af867221de",
    "ca56799195527ce5a01341f250cf11940c834b1ad82aaf1ce70c671d5feea45c",
    "3a0a9b1b06c76dc37575ec0e7b39acb902de8c691e2de45ca723653d22cf9847",
)
PINNED = dict(zip(PINNED_INPUTS, PINNED_HASHES, strict=True))
FOCUSED_TESTS = (
    ("wsf_short_refresh_tests::", 12),
    ("wsf_corrected_departure_async::tests::", 4),
    ("wsf_vessel_status_provider::tests::", 8),
    ("wsf_capacity_provider::tests::", 7),
    ("wsf_vessel_status_async::tests::", 6),
)

EXPECTED_ORACLE = (
    "capacity\tterminals=10,20\tgroups=3\tarrivals=5,1|7|9,8\treported=15|4|null",
    "gps-leg\tstable=9400\tboundary=2800\tbeyond=null",
    "gps-rollover\treported=10000\tresolved=2800\tlate=10000",
    "gps-delay\tprogress=0.25\tdelay=250\tconfidence=high",
    (
        "vessel-success\tevents=correct:1>update:1>save:1>update:2>save:2>"
        "snapshot:3:12000000>prune:12000000\tsummary=updated vessels: 2,"
        "skipped vessels: 1,at dock: 1,underway: 1\tv2=delta:77,"
        "docked:12000000,status:12000000"
    ),
    (
        "vessel-rejection\tevents=correct:1>update:1>save:1>update:2>save:2\t"
        "error=correction-failed\tsnapshot=0\tprune=0"
    ),
)


def digest(path: Path) -> str:
    """Hash one exact source, test, compiler, or runtime input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject changed inputs before executing any validation."""
    # an incomplete freeze cannot authorize execution
    if not PINNED or not FOCUSED_TESTS:
        raise RuntimeError("async vessel-status checker pins are not frozen")
    # every compiled or executed input retains its reviewed bytes
    for path, expected in PINNED.items():
        actual = digest(path)
        # fail closed instead of silently refreshing evidence
        if actual != expected:
            raise RuntimeError(
                f"changed async vessel-status input: {path}; got {actual}"
            )


def run(*command: object) -> str:
    """Run one bounded command without ambient credentials or network state."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            env={
                "CI": "1",
                "FORCE_COLOR": "0",
                "HOME": "/nonexistent",
                "LC_ALL": "C",
                "NODE_DISABLE_COMPILE_CACHE": "1",
                "NODE_ENV": "test",
                "NO_COLOR": "1",
                "PATH": f"{NODE.parent}:/usr/bin:/bin",
                "PYTHONDONTWRITEBYTECODE": "1",
                "TMPDIR": "/dev/shm",
                "TZ": "UTC",
                "VITE_CONFIG_NATIVE_IGNORE_WARNING": "true",
            },
            stderr=subprocess.STDOUT,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(error.output) from error


def compile_json_dependencies(scratch: Path) -> tuple[str | Path, ...]:
    """Compile all three pinned decoded-JSON support crates."""
    number = scratch / "libjs_number_text.rlib"
    json_text = scratch / "libjs_json_text.rlib"
    string_number = scratch / "libjs_string_number.rlib"
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name=js_number_text",
        "--crate-type=rlib",
        "-Dwarnings",
        RUST_INPUTS[0],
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
        RUST_INPUTS[1],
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
        RUST_INPUTS[2],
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
    """Compose accepted dependencies, held actors, and focused tests."""
    lines = [
        "#![forbid(unsafe_code)]",
        f'#[path = r"{CONTRACT}"] pub mod contract;',
    ]
    # load exact live source paths without copying implementation code
    for module in RUST_MODULES:
        # only the omitted accepted prepared schedule pool consumes tidal_scope
        if module == "wsf_schedule_pair_refresh":
            lines.append(
                '#[expect(dead_code, reason = "used by the omitted accepted prepared schedule pool")]'
            )
        lines.append(f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};')
    lines.append(f'#[path = r"{SHORT_TESTS}"] mod wsf_short_refresh_tests;')
    return "\n".join(lines) + "\n"


def verify_oracle() -> None:
    """Execute the six accepted actual-source observations exactly."""
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    lines = tuple(run(NODE, ORACLE, "--emit").rstrip("\n").split("\n"))
    # missing, reordered, or additional observations invalidate the evidence
    if lines != EXPECTED_ORACLE:
        raise RuntimeError(f"unexpected WSF vessel oracle: {lines!r}")


def run_typescript_tests() -> None:
    """Run both actual mocked-effect TypeScript suites in volatile caches."""
    output = run(
        NODE,
        VITEST,
        "run",
        UPDATE_TEST,
        SNAPSHOT_TEST,
        "--no-file-parallelism",
        "--maxWorkers",
        "1",
    )
    plain = re.sub(r"\x1b\[[0-9;]*m", "", output)
    # a passing but missing or reshaped suite is not comparator evidence
    if "Tests  30 passed (30)" not in plain:
        raise RuntimeError(f"unexpected vessel-status Vitest result:\n{plain}")


def check() -> None:
    """Run actual-source and warning-denied two-profile verification."""
    verify_pins()
    # package resolution must select the exact pinned implementations
    if Path(run(NODE, "-p", "require.resolve('typescript')").strip()) != TYPESCRIPT:
        raise RuntimeError("changed TypeScript implementation resolution")
    if Path(run(NODE, "-p", "require.resolve('luxon')").strip()) != LUXON:
        raise RuntimeError("changed Luxon implementation resolution")
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *RUST_INPUTS[3:])
    verify_oracle()
    run_typescript_tests()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-vessel-status-async-"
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
            scratch / "vessel-status-async.rmeta",
        )
        # independent code generation must preserve every focused assertion
        for profile in ("0", "3"):
            binary = scratch / f"vessel-status-async-{profile}"
            run(RUST / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            # each focused owner retains its exact test cardinality
            for test_filter, count in FOCUSED_TESTS:
                output = run(binary, test_filter, "--test-threads=1")
                expected = f"test result: ok. {count} passed; 0 failed"
                if expected not in output:
                    raise RuntimeError(output)
    new_count = sum(
        count for name, count in FOCUSED_TESTS if name != "wsf_short_refresh_tests::"
    )
    print(
        "WSF vessel-status async: 30 actual TypeScript tests, 6 source oracle "
        f"groups, 12 accepted sync and {new_count} focused async Rust tests passed "
        "in debug and optimized profiles"
    )


def isolated_command() -> list[str]:
    """Build the read-only no-network command with volatile test caches."""
    command = [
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
    ]
    # hide every repository test cache behind an empty volatile mount
    for cache in CACHE_MOUNTS:
        command.extend(("--tmpfs", str(cache)))
    command.extend(
        (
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
        )
    )
    return command


if __name__ == "__main__":
    verify_pins()
    created: list[Path] = []
    # bwrap requires mount points before the read-only root is installed
    for cache in CACHE_MOUNTS:
        # retain every mount point that predates this invocation
        if not cache.exists():
            cache.mkdir()
            created.append(cache)
    try:
        subprocess.run(isolated_command(), check=True, env=os.environ.copy())
    finally:
        # remove only empty mount points created by this invocation
        for cache in reversed(created):
            cache.rmdir()
    verify_pins()
