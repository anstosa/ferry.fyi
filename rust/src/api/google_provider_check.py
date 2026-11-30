#!/usr/bin/env python3
"""Verify fixed-host Google provider adapters against exact TypeScript offline."""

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
    RUST / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
}
SOURCE_HASHES = {
    ROOT / "server/lib/googleRoutes.ts": "842f32ef9673db9f4b1ee78d64da3becdfa092f67e7a001fe51be79cee432545",
    ROOT / "server/lib/googlePlaces.ts": "4474d5464c44dcd4852042b95944511b599c81b07d1b12f1382d3e89083f08b7",
    ROOT / "shared/contracts/addressSuggestions.ts": "f76f96c7b599afae52dd62b71b67b7cd07b098a44838dc97d8369ed00514cd5b",
    ROOT / "shared/contracts/sailingRecommendations.ts": "c9d013ad202c33694ea33651ab6b8721f60a36416a2c1f5a8bdc1941e9821194",
    ROOT / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    ROOT / "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    ROOT / "rust/src/jobs/schedule.rs": "6ee2f29d45eadc9ea3c0dadfecfb22301ae9ab1eb237d767f8ff58c886c9b63b",
    ROOT / "rust/src/jobs/google_routes_usage_export.rs": "51e5a2540d3883350f6a10da7c4140a1d521cb36c8295bacaf6f0ebc54d9a94e",
    ROOT / "rust/src/persistence/google_routes_usage.rs": "c5148f02e03a6caa18afdfd978dc7c29820471e159a7f4768f76629b7c0882dd",
    ROOT / "rust/src/api/address_suggestions.rs": "01fab1944cc2b581967b040290ff90abc6300c37f5f815d1b04489b52b6af0be",
    ROOT / "rust/src/api/generated_address_suggestions.rs": "f5c54231ffcc19cb725d13197b0e9209713ed491ab239060e100b0c686746628",
    ROOT / "rust/src/api/generated_sailing_recommendation_request.rs": "00a612f8dba1ffccf12a5928e21754cd6947060231a0910d37f406b7691264cc",
    ROOT / "rust/src/api/google_routes_provider.rs": "fd3612b5ff9876bb1e91b3172106eeee5eba3920c497f50eb0fef8945745da97",
    ROOT / "rust/src/api/google_routes_provider_tests.rs": "9d12426252be2de97e57f2217229ec1b2f79a500ac5ddd1a172282aaa146075c",
    ROOT / "rust/src/api/google_places_provider.rs": "5298b9258f8e54b67bd1875047fad5d1c95bec940ad314c42831b92fe8c5fb3d",
    ROOT / "rust/src/api/google_places_provider_tests.rs": "8afcf899153a2b5492171fc45e97419cc87c136f61eb63bc76da122cc174433b",
    ROOT / "rust/src/api/google_provider_node_oracle.cjs": "a3410922f1ee6f58ea8e3e09d020b96a68f9fd31991e348a7cc9564e7cc00e72",
    ROOT / "rust/src/api/google_provider_cases.tsv": "fd68ebe766704c04811c7d077f38e1942f76bbf46108ef079b8619524a97cc94",
}


def run(*command: object, home: Path) -> str:
    """Run one pinned local command without network access."""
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
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def verify_hashes() -> None:
    """Reject replaced tools, canonical authorities, or provider source drift."""
    for path, expected in {**TOOL_HASHES, **SOURCE_HASHES}.items():
        actual = hashlib.sha256(path.read_bytes()).hexdigest()
        if actual != expected:
            label = path.relative_to(ROOT) if path.is_relative_to(ROOT) else path
            raise RuntimeError(f"unrecognized or drifted {label}: {actual}")


def write_root(directory: Path) -> Path:
    """Compose only the actual provider, canonical usage, and scalar owners."""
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
 pub mod sailing_recommendations {{
  #[path="{ROOT / "rust/src/api/generated_sailing_recommendation_request.rs"}"] pub(crate) mod generated_request;
 }}
 #[path="{ROOT / "rust/src/api/google_routes_provider.rs"}"] pub mod google_routes_provider;
 #[path="{ROOT / "rust/src/api/google_places_provider.rs"}"] pub mod google_places_provider;
}}
'''
    )
    return root


def test_count(output: str) -> int:
    """Require one complete passing test summary."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed; 0 ignored", output)
    if match is None:
        raise RuntimeError(f"missing provider test summary:\n{output}")
    return int(match.group(1))


def main() -> None:
    """Format, lint, test both profiles, and compare the direct TS oracle."""
    verify_hashes()
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-google-provider-") as temporary:
        scratch = Path(temporary)
        root = write_root(scratch)
        sources = [
            ROOT / "rust/src/api/google_routes_provider.rs",
            ROOT / "rust/src/api/google_routes_provider_tests.rs",
            ROOT / "rust/src/api/google_places_provider.rs",
            ROOT / "rust/src/api/google_places_provider_tests.rs",
        ]
        run(RUST / "rustfmt", "--edition=2024", "--check", *sources, home=scratch)
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            root,
            "--emit=metadata",
            "-o",
            scratch / "provider.rmeta",
            home=scratch,
        )
        counts = []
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
                "-o",
                binary,
                home=scratch,
            )
            counts.append(test_count(run(binary, "--quiet", home=scratch)))
        if counts != [37, 37]:
            raise RuntimeError(f"unexpected provider graph test counts: {counts}")
        expected = (ROOT / "rust/src/api/google_provider_cases.tsv").read_text()
        actual = run(NODE, ROOT / "rust/src/api/google_provider_node_oracle.cjs", home=scratch)
        if actual != expected:
            raise RuntimeError("direct TypeScript provider oracle differs from pinned cases")
        print(
            "Google provider actual source: 18 focused Rust tests, "
            "37 graph tests/profile, 6 direct TypeScript cases"
        )


if __name__ == "__main__":
    main()
