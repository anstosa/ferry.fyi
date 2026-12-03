#!/usr/bin/env python3
"""Verify WSF short-refresh projections against their actual TypeScript owners."""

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
TESTS = JOBS / "wsf_short_refresh_tests.rs"
ORACLE = JOBS / "wsf_short_refresh_node_oracle.cjs"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
LUXON = ROOT / "node_modules/luxon/build/node/luxon.js"

RUST_MODULES = (
    "wsf_capacity_refresh",
    "wsf_json_provider",
    "wsf_json_shape",
    "wsf_short_refresh_json",
    "wsf_gps_delay",
    "wsf_schedule_pair_refresh",
    "wsf_corrected_departure",
    "wsf_vessel_status_refresh",
    "wsf_vessel_status_projection",
)
RUST_SOURCES = (
    SPIKES / "js_number_text.rs",
    SPIKES / "js_json_text.rs",
    CONTRACT,
    *(JOBS / f"{module}.rs" for module in RUST_MODULES),
    TESTS,
)
TS_SOURCES = (
    ROOT / "server/lib/wsf/date.ts",
    ROOT / "server/lib/wsf/gpsDelay.ts",
    ROOT / "server/lib/wsf/updateCapacity.ts",
    ROOT / "server/lib/wsf/updateVessels.ts",
    ROOT / "shared/lib/math.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "shared/lib/objects.ts",
    ROOT / "shared/lib/projectedTiming.ts",
    ROOT / "server/typings/wsf.ts",
)
# The inert oracle cache implements only the pinned getByIndex/update/save owner contract.
MODEL_SOURCES = (
    ROOT / "server/models/CacheableModel.ts",
    ROOT / "server/models/Vessel.ts",
)

PINNED = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    LUXON: "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ORACLE: "ca4b2213233cb727423b4f16452491d00edde58e9d28e723ca198e137c688b20",
    RUST_SOURCES[0]: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    RUST_SOURCES[1]: "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    RUST_SOURCES[2]: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    RUST_SOURCES[3]: "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c",
    RUST_SOURCES[4]: "e4e5b0d49c63a77a5207af4b14a52d2b43fe61b34f5d11b05e37f264d2b9bb17",
    RUST_SOURCES[5]: "939e0f5cba0c29b54ddfb6f21f8ede92d7a681ee477b98847accd97ff7218db4",
    RUST_SOURCES[6]: "9566320f7de8d8817601f5eb7a5deb359261f6c3c7fbf5634b12ad24012be2fa",
    RUST_SOURCES[7]: "e076949263f94ec2908368755358eaa7fe83d0b46447ff670ceb036f4541eb4f",
    RUST_SOURCES[8]: "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963",
    RUST_SOURCES[9]: "b4f1dd03e5f2d1625cf5da2ce1156609c8543f5dd75de5ef883abfec087367db",
    RUST_SOURCES[
        10
    ]: "ad5053d6dda63d55e01369191d0846c03d8a24e0e59de0f9a7fbfdb252f728dc",
    RUST_SOURCES[
        11
    ]: "91beee7e4910de24c5bf3b9812866ebf16bfdd24676f1cf682d2d32f760c72cf",
    RUST_SOURCES[
        12
    ]: "5af7d382ab7cd66c604b64ed3af860069d883a4bfe07883dc96a1837dd646093",
    TS_SOURCES[0]: "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    TS_SOURCES[1]: "a2b2d8fb15342dc2a7046a52f12ffd09a4511cd9feb51f8c4fafb2271291cd38",
    TS_SOURCES[2]: "6470594f93866f78a03bf81274bfb4e83a55348233b20ae69c02a5de330f5fe8",
    TS_SOURCES[3]: "73ef0d38c888eab1a731502d6f23f284f9582eec47ad750d4ec12de6f45c3be4",
    TS_SOURCES[4]: "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    TS_SOURCES[5]: "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    TS_SOURCES[6]: "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    TS_SOURCES[7]: "8fe145fb643dbea2e3c5e53668949a56e0b87e0c8337077e212f5e4bd347ec2e",
    TS_SOURCES[8]: "4f706d9285bfe4810c21aa5886026b1589c1cc5b3e8db5235062a6d236348ccf",
    MODEL_SOURCES[
        0
    ]: "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
    MODEL_SOURCES[
        1
    ]: "3777624733295d6ca9e75432358a773156b4a55c212b8a0874ae28ed5c9949df",
}


def digest(path: Path) -> str:
    """Hash one exact source, compiler, or formatter input."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject every changed source, compiler, and formatter input."""
    # pin all executed and compiled inputs before isolated validation
    for path, expected in PINNED.items():
        actual = digest(path)
        if actual != expected:
            raise RuntimeError(f"changed WSF short-refresh input: {path}; got {actual}")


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
    """Compile the two accepted decoded-JSON support crates."""
    number = scratch / "libjs_number_text.rlib"
    json_text = scratch / "libjs_json_text.rlib"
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
    return (
        "-L",
        f"dependency={scratch}",
        "--extern",
        f"js_number_text={number}",
        "--extern",
        f"js_json_text={json_text}",
    )


def harness_text() -> str:
    """Compose only accepted actors, new projections, and focused tests."""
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
    lines.append(f'#[path = r"{TESTS}"] mod wsf_short_refresh_tests;')
    return "\n".join(lines) + "\n"


def check() -> None:
    """Run actual-source evidence and warning-denied Rust in two profiles."""
    verify_pins()
    # bind package resolution to the exact installed implementations pinned above
    if Path(run(NODE, "-p", "require.resolve('typescript')").strip()) != TYPESCRIPT:
        raise RuntimeError("changed TypeScript implementation resolution")
    if Path(run(NODE, "-p", "require.resolve('luxon')").strip()) != LUXON:
        raise RuntimeError("changed Luxon implementation resolution")
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", *RUST_SOURCES[2:])
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    oracle_lines = run(NODE, ORACLE, "--emit").rstrip("\n").split("\n")
    expected_oracle = [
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
    ]
    if oracle_lines != expected_oracle:
        raise RuntimeError(f"unexpected TypeScript oracle shape: {oracle_lines!r}")

    # Sparse arrays, accessors, prototypes, and undefined elements are outside decoded JSON.
    # Finite declared schedule inputs bound libm parity; overflow is a typed shape failure.
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-short-refresh-"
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
            scratch / "short-refresh.rmeta",
        )
        # require identical assertions under independent Rust code generation
        for profile in ("0", "3"):
            binary = scratch / f"short-refresh-{profile}"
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
                "wsf_short_refresh_tests::",
                "--test-threads=1",
            )
            if "test result: ok. 12 passed; 0 failed" not in output:
                raise RuntimeError(output)
    print(
        "WSF short refresh: 6 actual TypeScript observations and 12 focused Rust "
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
