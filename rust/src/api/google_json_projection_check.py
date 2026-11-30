#!/usr/bin/env python3
"""Verify decoded JSON projections against actual Rust and TypeScript owners."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
TOOL_HASHES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
}
SOURCE_HASHES = {
    ROOT
    / "server/lib/googleRoutes.ts": "842f32ef9673db9f4b1ee78d64da3becdfa092f67e7a001fe51be79cee432545",
    ROOT
    / "server/lib/googlePlaces.ts": "4474d5464c44dcd4852042b95944511b599c81b07d1b12f1382d3e89083f08b7",
    ROOT
    / "server/services/public/sailingRecommendations.ts": "c010dfdd56c20693de55b62c5f6869f2e36519fb65d2cf2056ccbc41d6878ad1",
    ROOT
    / "shared/contracts/addressSuggestions.ts": "f76f96c7b599afae52dd62b71b67b7cd07b098a44838dc97d8369ed00514cd5b",
    ROOT
    / "shared/data/boardingRules.ts": "f549aa3d31c74ca42b427db3c92c361ed9f8b9e4021794ab2f7f8b473e5bfb9b",
    ROOT
    / "shared/data/route-terminal-ids.json": "b95e49daaf81e7ef2d3055a5e8e2fbff08f844b105a1ae36599fe612d6b42b43",
    ROOT
    / "shared/lib/sailingRecommendationResponse.ts": "b3fff7b42bab5c17913bdea25668b058bf9dc66868140bfbb5bed81f342af750",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    ROOT
    / "rust/spikes/js_json_text.rs": "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    ROOT
    / "rust/src/api/google_json_projection_node_oracle.cjs": "59d46277f4c1f87cec84efbc13abdfd3c4922b83f3e4c56a528168492d079d7d",
    ROOT
    / "rust/src/api/google_json_projection_cases.tsv": "f1979a187106338c9edcc34e26974b6157b3419c7536f1c85b9b75b9f66944c0",
    ROOT
    / "rust/src/api/google_json_projection_replay.rs": "59dfcf2256d22fea36246f146485621d5c4a6f04f6c8e6bd4797c7d8b2f9ee2a",
}


def run(*command: object, home: Path) -> str:
    """Run one pinned local command with no network namespace."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments],
        check=False,
        cwd=ROOT,
        env={
            "HOME": str(home),
            "LC_ALL": "C",
            "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
            "TMPDIR": "/dev/shm",
        },
        capture_output=True,
        text=True,
    )
    # surface complete local diagnostics rather than continuing after failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def verify_hashes() -> None:
    """Reject replaced local tools or drifted TypeScript fixture authorities."""
    # compare every reviewed executable and source before running it
    for path, expected in {**TOOL_HASHES, **SOURCE_HASHES}.items():
        actual = hashlib.sha256(path.read_bytes()).hexdigest()
        # stop rather than silently blessing a changed oracle graph
        if actual != expected:
            label = path.relative_to(ROOT) if path.is_relative_to(ROOT) else path
            raise RuntimeError(f"unrecognized or drifted {label}: {actual}")


def write_root(directory: Path) -> Path:
    """Compose the actual provider and paid-request canonical type owners."""
    root = directory / "root.rs"
    root.write_text(
        f'''#![forbid(unsafe_code)]
pub mod contract {{
 #[derive(Clone, Copy, Debug, Eq, PartialEq)]
 pub struct WsfStatus {{ pub core_ready: Option<bool>, pub offline: bool, pub warming: Option<bool> }}
}}
pub mod ssr {{ #[path="{ROOT / "rust/src/ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}
pub mod jobs {{
 #[path="{ROOT / "rust/src/jobs/schedule.rs"}"] pub mod schedule;
 #[path="{ROOT / "rust/src/jobs/google_routes_usage_export.rs"}"] pub mod google_routes_usage_export;
}}
pub mod persistence {{
 #[path="{ROOT / "rust/src/persistence/google_routes_usage.rs"}"] pub mod google_routes_usage;
}}
pub mod api {{
 #[path="{ROOT / "rust/src/api/address_suggestions.rs"}"] pub mod address_suggestions;
 #[path="{ROOT / "rust/src/api/sailing_recommendations.rs"}"] pub mod sailing_recommendations;
 #[path="{ROOT / "rust/src/api/google_routes_provider.rs"}"] pub mod google_routes_provider;
 #[path="{ROOT / "rust/src/api/google_places_provider.rs"}"] pub mod google_places_provider;
 #[path="{ROOT / "rust/src/api/google_provider_json.rs"}"] pub mod google_provider_json;
 #[path="{ROOT / "rust/src/api/paid_public_request_json.rs"}"] pub mod paid_public_request_json;
}}
'''
    )
    return root


def write_replay_root(root: Path, directory: Path, generated: Path) -> Path:
    """Compose the standalone differential driver over the same actual modules."""
    replay = directory / "replay_root.rs"
    replay.write_text(
        root.read_text()
        + f'''
mod differential_replay {{
 include!("{ROOT / "rust/src/api/google_json_projection_replay.rs"}");
 mod generated {{
  use super::*;
  include!("{generated}");
 }}
}}
fn main() {{ differential_replay::run(); }}
'''
    )
    return replay


def compile_json_libraries(directory: Path) -> Path:
    """Compile the existing decoded-JSON view without adding a package."""
    number = directory / "libjs_number_text.rlib"
    json = directory / "libjs_json_text.rlib"
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name",
        "js_number_text",
        "--crate-type",
        "rlib",
        "-Dwarnings",
        ROOT / "rust/spikes/js_number_text.rs",
        "-o",
        number,
        home=directory,
    )
    run(
        RUST / "rustc",
        "--edition=2024",
        "--crate-name",
        "js_json_text",
        "--crate-type",
        "rlib",
        "-Dwarnings",
        ROOT / "rust/spikes/js_json_text.rs",
        "--extern",
        f"js_number_text={number}",
        "-L",
        f"dependency={directory}",
        "-o",
        json,
        home=directory,
    )
    return json


def test_count(output: str) -> int:
    """Require one complete successful Rust test summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored", output)
    # reject partial or filtered test execution
    if match is None:
        raise RuntimeError(f"missing projection test summary:\n{output}")
    return int(match.group(1))


def main() -> None:
    """Format, lint, test both profiles, and compare direct TypeScript cases."""
    verify_hashes()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-google-json-projection-"
    ) as temporary:
        scratch = Path(temporary)
        json_library = compile_json_libraries(scratch)
        root = write_root(scratch)
        generated = scratch / "generated_fixtures.rs"
        generated.write_text(
            run(
                NODE,
                ROOT / "rust/src/api/google_json_projection_node_oracle.cjs",
                "--rust-fixtures",
                home=scratch,
            )
        )
        replay_root = write_replay_root(root, scratch, generated)
        sources = [
            ROOT / "rust/src/api/google_provider_json.rs",
            ROOT / "rust/src/api/google_provider_json_tests.rs",
            ROOT / "rust/src/api/google_json_projection_replay.rs",
            ROOT / "rust/src/api/paid_public_request_json.rs",
            ROOT / "rust/src/api/paid_public_request_json_tests.rs",
        ]
        run(RUST / "rustfmt", "--edition=2024", "--check", *sources, home=scratch)
        rust_flags = [
            "--extern",
            f"js_json_text={json_library}",
            "-L",
            f"dependency={scratch}",
        ]
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            root,
            *rust_flags,
            "--emit=metadata",
            "-o",
            scratch / "projection.rmeta",
            home=scratch,
        )
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "-Dwarnings",
            replay_root,
            *rust_flags,
            "--emit=metadata",
            "-o",
            scratch / "replay.rmeta",
            home=scratch,
        )
        counts = []
        # exercise debug and optimized code generation independently
        for profile in ("0", "3"):
            binary = scratch / f"tests-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                root,
                *rust_flags,
                "-o",
                binary,
                home=scratch,
            )
            counts.append(test_count(run(binary, "--quiet", home=scratch)))
        # bind this checker to every actual graph test plus eleven projection tests
        if counts != [48, 48]:
            raise RuntimeError(f"unexpected projection graph test counts: {counts}")
        expected = (ROOT / "rust/src/api/google_json_projection_cases.tsv").read_text()
        actual = run(
            NODE,
            ROOT / "rust/src/api/google_json_projection_node_oracle.cjs",
            home=scratch,
        )
        # compare the direct TypeScript executions byte for byte
        if actual != expected:
            raise RuntimeError("direct TypeScript JSON projection cases differ")
        replay_binary = scratch / "projection-replay"
        run(
            RUST / "rustc",
            "--edition=2024",
            "-Dwarnings",
            replay_root,
            *rust_flags,
            "-o",
            replay_binary,
            home=scratch,
        )
        rust_actual = run(replay_binary, home=scratch)
        # require actual rust normalization to match every typescript row byte for byte
        if rust_actual != actual:
            raise RuntimeError("Rust and TypeScript JSON projection replay differs")
        print(
            "Google JSON projection actual source: 11 focused Rust tests, "
            "48 graph tests/profile, 23 true Rust/TypeScript differential fixtures"
        )


# execute only as the local checker entry point
if __name__ == "__main__":
    main()
