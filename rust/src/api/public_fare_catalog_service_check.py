#!/usr/bin/env python3
"""Verify the actual public fare owner and its borrowed SSR bridge without I/O."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
SSR = SRC / "ssr"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = API / "public_fare_catalog_service.rs"
TESTS = API / "public_fare_catalog_service_tests.rs"
ORACLE = API / "public_fare_catalog_service_node_oracle.cjs"
TASK_OWNER = API / "public_fare_task_owner.rs"
BRIDGE = SSR / "snapshot_public_fare_catalog_read.rs"
BRIDGE_TESTS = SSR / "snapshot_public_fare_catalog_read_tests.rs"
SOURCE_PINS = {
    MODULE: "7c13c0a2d176cef5c08bf56ef2ce5cb46f02869a06654f74dc7f0b6397a8744c",
    TESTS: "dafcd736c06f2b683e2053df7371c08292aa0b572141ec47360778099ad685ea",
    ORACLE: "1b06ce72f51807001fbfab40010daf20c652c4c83760cc6253ba576b99d0acf7",
    TASK_OWNER: "67c8260cc7cbce299932cbd511279c942c323cf97e7e04e9d667352ade953efc",
    BRIDGE: "d99ff2f0a8945437df021e69a25c3233697547b60b92c5c22bfc107f6b517bd6",
    BRIDGE_TESTS: "af8433b28d44eb58ae553814bb1dcdb083438d8cbcf9dd2ac4a66ffac1094499",
    API
    / "fares.rs": "e37daca24ea49f482b046bb722d121695c09da88935eba7610683766579cc834",
    ROOT
    / "server/services/public/fares.ts": "b43b8ad6a08cace1d15fa6d65260002ee1b7a6551a83da6dc2a51680aadba086",
    ROOT
    / "server/lib/fares.ts": "6b21f5707904197558c335c72ec5acb53018d79b9d45aa4a0156a4c27df7f751",
    ROOT
    / "shared/lib/fareDefaults.ts": "7d1775f2c7105bff9daab4918ea2a0a551651733b924dd160b6d0c24eb78f833",
    ROOT
    / "shared/lib/fareCollectionPolicy.ts": "049dd33987cfb6e4f93f374f2201bf22ce112f337591647c2189988071ddd4de",
    SRC
    / "contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    SRC
    / "contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    SRC
    / "contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}
SSR_MODULES = (
    "admission",
    "canonical_resolver",
    "document_admission",
    "document_cache",
    "document_cache_fill",
    "document_render",
    "pacific_projection",
    "protocol",
    "query_policy",
    "render_request",
    "route_match",
    "snapshot_camera_frames_projection",
    "snapshot_camera_frames_source",
    "snapshot_camera_route_sources",
    "snapshot_directional_fare_document",
    "snapshot_directional_fare_loader",
    "snapshot_directional_fare_source",
    "snapshot_directional_schedule_document",
    "snapshot_directional_schedule_loader",
    "snapshot_directional_schedule_sources",
    "snapshot_generation",
    "snapshot_home",
    "snapshot_notice_reads",
    "snapshot_identity",
    "snapshot_json",
    "snapshot_scalars",
    "snapshot_schedule_projection",
    "snapshot_terminal_projection",
    "snapshot_today",
    "snapshot_today_document",
    "supervisor",
    "snapshot_public_fare_catalog_read",
)
SSR_SOURCE_PINS = {
    SSR
    / "admission.rs": "e46d2d8d8508237d9a4a84f3cd327b672332c39ec0ca7bd452301336e75008f3",
    SSR
    / "canonical_resolver.rs": "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    SSR
    / "document_admission.rs": "214ae3d94f2e5128b05a06e55faa5185d583cd78d5de1d0b6dc45737da02574d",
    SSR
    / "document_cache.rs": "11a8a7462557392072bcb9ea48e300eaf6cb12d28867c97a883774fc0889483d",
    SSR
    / "document_cache_fill.rs": "706c409db7eb191afdad9408ece67d03447ae5dd6030534def1c32a149a469e4",
    SSR
    / "document_render.rs": "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    SSR
    / "pacific_projection.rs": "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    SSR
    / "protocol.rs": "14a782bd4cfaac45b0e6e097d4d8c5c48df412cb0e74760e23e8ff0d678e24a5",
    SSR
    / "query_policy.rs": "67ef51920af833c79c0ff88efc356d0478cbbb4102c58c2c26d0d3f742d24beb",
    SSR
    / "render_request.rs": "328e882f501db33516d3a42739a580d9d726765e2c7ae03801ed16b05ebfdfef",
    SSR
    / "route_match.rs": "2e06abd8a8d4fc044332dd4862006e34112872a9ad0370637a22828c8f6f9d68",
    SSR
    / "snapshot_camera_frames_projection.rs": "56e01adb7e1edaeeec853bb6bb4231f47871848d4af1420e8cba0b182f403f08",
    SSR
    / "snapshot_camera_frames_source.rs": "418347b807c6d4bffc5b222b014d29496c83bc4c42093a2bd75c7ab04a11bee6",
    SSR
    / "snapshot_camera_route_sources.rs": "85f1e5cedd4fa799a3316d49b204d5e231377138c5fe20e1fac315749e44da35",
    SSR
    / "snapshot_directional_fare_document.rs": "a2ad3f61a303baf69a01151a793458bfdffe119d33353a78b087d54a3b136f55",
    SSR
    / "snapshot_directional_fare_loader.rs": "905ab8635c9519493d4f49b4c982ade823620ee8205e99db3f1a19e37b6d0dfb",
    SSR
    / "snapshot_directional_fare_source.rs": "67172192e93156b939ea07d62acd4e49ca75e5ca35fb0111c2718e6b3ed1237d",
    SSR
    / "snapshot_directional_schedule_document.rs": "71a1cfc79e55262c07d80f37a7b2bcd78dd0af61e2d82326df00f8c70f740f0f",
    SSR
    / "snapshot_directional_schedule_loader.rs": "f1a024f469494888f02bc3b4ede08878c3ad56e0f20f7ddad255cea5ac8cfd00",
    SSR
    / "snapshot_directional_schedule_sources.rs": "8ef2f1f60f7a87e1d5cca1adbacc1497064cc1649bdc2e60e37d2abbeb003f69",
    SSR
    / "snapshot_generation.rs": "05933d2d823b26ccea811f05b6801b3cc218fdc5ddc0c318ddf56049dde421bf",
    SSR
    / "snapshot_home.rs": "a6bef9660f200494cf27c68ee6642e2946c2cff2cc84b50e00bdc687b2f99704",
    SSR
    / "snapshot_notice_reads.rs": "d51b4848d3edc4a3098c6472bdd591557355d1d5c71ae71cff5eda6cf5e7ba48",
    SSR
    / "snapshot_identity.rs": "09998744926c84ed6e170d21d3cf51c7bcf65c3e291f65bcecb81eae8270c7d4",
    SSR
    / "snapshot_json.rs": "08ae2cdc6333ea320eb9850e792212d30a3210f014ce69fb400b9a0bc954b8cd",
    SSR
    / "snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    SSR
    / "snapshot_schedule_projection.rs": "14e483e54050d616480444bec733918568de712e34d0d9e7910bd812803d0994",
    SSR
    / "snapshot_terminal_projection.rs": "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
    SSR
    / "snapshot_today.rs": "a90ab301af4a2655d043acc7ceee9adc4b3ccb08adebf14b008433f1f6c6e9b7",
    SSR
    / "snapshot_today_document.rs": "c401da105c6330b287a2fbd7d457bb33165fc2d24a12bf4a12cb1306bbcd1add",
    SSR
    / "supervisor.rs": "835b2f911fdd3a39731159533db6945b6772a12f00801d31e306349ba82f30b1",
    BRIDGE: "d99ff2f0a8945437df021e69a25c3233697547b60b92c5c22bfc107f6b517bd6",
}
COMPILED_SUPPORT_PINS = {
    SSR
    / "generated_renderer_contract.rs": "221f0eda25e1d4d4e937f31fb616e977606f1ed9fde31ba1dbb702bcb87e4a7e",
    SSR
    / "canonical_resolver_catalog.rs": "2316425c084313c4727b5d5ac57e67f0cefcfd9d50c3b104aeaf08a6d5f3e18f",
    SSR
    / "refresh_window_transitions.rs": "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    ROOT
    / "rust/spikes/js_number_text_tests.rs": "bbb4c0f6b04502010c36cdccdbf1040a0ec848d6c780bfdc4e3fcd97cded303d",
    SRC
    / "contract/generated_ads.rs": "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    SSR
    / "route_projection.rs": "3b9f8b283c63c4a4b51bbc14d62f01dd6955197804c11c11e27e2c98a06dae57",
    SSR
    / "snapshot_schema_projection.rs": "a558d2f1b9ed0d340130e01fc6318769bd5d1f9de8c6c90a119a6347fe15e456",
}
SOURCE_PINS.update(SSR_SOURCE_PINS | COMPILED_SUPPORT_PINS)


# hash one pinned authority in bounded chunks
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# reject source or tool drift before and after validation
def verify_pins() -> None:
    for source, expected in SOURCE_PINS.items():
        # every pinned byte contributes to the reviewed result
        if digest(source) != expected:
            raise RuntimeError(f"changed public fare authority: {source}")


# run one deterministic command and retain its merged output
def run(*command: object) -> str:
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # surface the exact failing command and diagnostics
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# write the actual API module ancestry used by focused tests
def write_service_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod contract;',
                "mod api {",
                f'#[path = r"{API / "fares.rs"}"] pub mod fares;',
                f'#[path = r"{TASK_OWNER}"] pub mod public_fare_task_owner;',
                f'#[path = r"{MODULE}"] pub mod public_fare_catalog_service;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# write the actual directional loader graph plus the owned fare bridge
def write_bridge_root(path: Path) -> None:
    lines = [
        "#![allow(dead_code, unused_imports)]",
        "#![allow(clippy::duplicate_mod)]",
        "#![forbid(unsafe_code)]",
        f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;',
        "pub mod api {",
        f'#[path = r"{API / "fares.rs"}"] pub mod fares;',
        f'#[path = r"{TASK_OWNER}"] pub mod public_fare_task_owner;',
        f'#[path = r"{MODULE}"] pub mod public_fare_catalog_service;',
        "}",
        "pub mod ssr {",
    ]
    # use production module ancestry rather than a copied test trait
    for name in SSR_MODULES:
        lines.append(f'#[path = r"{SSR / f"{name}.rs"}"] pub mod {name};')
    lines.extend(("}", "fn main() {}"))
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


# exercise exact source observations and both Rust profile graphs
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        MODULE,
        TESTS,
        TASK_OWNER,
        BRIDGE,
        BRIDGE_TESTS,
    )
    observed = run(NODE, ORACLE)
    rows = tuple(
        line
        for line in observed.splitlines()
        if line.startswith("PUBLIC_FARE_SERVICE\t")
    )
    # the actual source oracle must retain all four stable observations on repeat
    if len(rows) != 4 or observed != run(NODE, ORACLE):
        raise RuntimeError("actual public fare observations are incomplete or unstable")
    print(observed, end="")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-public-fare-service."
    ) as directory:
        temp = Path(directory)
        service_root = temp / "service.rs"
        bridge_root = temp / "bridge.rs"
        write_service_root(service_root)
        write_bridge_root(bridge_root)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            service_root,
            "-o",
            temp / "service.rmeta",
        )
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            bridge_root,
            "-o",
            temp / "bridge.rmeta",
        )
        # identical source bytes must pass debug and optimized tests
        for profile in ("0", "3"):
            service = temp / f"service-{profile}"
            bridge = temp / f"bridge-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                service_root,
                "-o",
                service,
            )
            service_output = run(
                service,
                "api::public_fare_catalog_service::tests::",
                "--test-threads=1",
            )
            if "test result: ok. 11 passed; 0 failed" not in service_output:
                raise RuntimeError(service_output)
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                bridge_root,
                "-o",
                bridge,
            )
            bridge_output = run(
                bridge,
                "ssr::snapshot_public_fare_catalog_read::tests::",
                "--test-threads=1",
            )
            if "test result: ok. 2 passed; 0 failed" not in bridge_output:
                raise RuntimeError(bridge_output)
    verify_pins()
    print(
        "Actual public fare owner: 13 focused tests/profile and 4 source observations"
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
            f"REPO_ROOT={ROOT}",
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
