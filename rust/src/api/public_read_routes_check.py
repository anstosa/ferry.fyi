#!/usr/bin/env python3
"""Compare actual public feature and leaderboard routes with focused Rust adapters."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
ROUTES = (
    "public_feature_route",
    "public_leaderboard_route",
)
ORACLES = (
    (API / "public-features-node-oracle.cjs", "public feature route oracle", 6),
    (API / "leaderboards-node-oracle.cjs", "public leaderboard route oracle", 10),
)
FORMAT_RUST = (
    API / "public_feature_route.rs",
    API / "public_feature_route_tests.rs",
    API / "public_leaderboard_route.rs",
    API / "public_leaderboard_route_tests.rs",
)
PINNED_INPUTS = {
    "rust/src/api/leaderboards-node-oracle.cjs": "ece3a9a0e42acec3a87f3b6bb760c32416873354dcfb8931718c395ecafa6ec8",
    "rust/src/api/leaderboards_cases.tsv": "8a086c401bdce2eb2fef2fe915d4e2e3387d8d110b280400502543fc2a9080f7",
    "rust/src/api/public-features-node-oracle.cjs": "8633cb52e24d3ead48aa7c5e256535bfb9c8d609f62c079a8a0bb9b82df15896",
    "rust/src/api/public_features_cases.tsv": "7751e5a749958dfe3984f482f4e0e8df28ce94f8187c1beeeb746d20c9a051a1",
    "server/controllers/api/features.ts": "f9a14f3e2f50088c8b8ce2383484376db5383f23ff46d7134ec080884d325e76",
    "server/controllers/api/leaderboards.ts": "b496157fcd2824d59b57491b1165da0ad9be560008adc3a03c15f8d5310be216",
    "server/lib/httpApiPolicy.ts": "f4f22e41f6f2bc8429f2d745108772bfddb873d2a2125531bf425b3af65d8419",
    "server/lib/httpCachePolicy.ts": "9647e0e92709d0c3b0f65bb5dc0004cb8583748113806ac7a0dd8d759bd2d7ad",
    "server/lib/leaderboardFlags.ts": "cccb6c73c2dfa1a956b8d4b745eb8e83e13447733298f5d5d87d91971374bf9d",
    "server/lib/leaderboards.ts": "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
    "server/services/public/leaderboards.ts": "e39eade110adf70e68b70cd1b5ccf0809781eecf519bd84164712253b3ab4048",
    "node_modules/express/package.json": "9645053f08f43135ec21f46ae434e49e10528c9062fde7776b150f38a2335afe",
    "node_modules/supertest/package.json": "42757ec06c59b82b4179d7e821c0c866b7346dd56dce1a8a3da930a6746d6f8c",
    "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
}


def digest(path: Path) -> str:
    """Hash one exact reference input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_inputs() -> None:
    """Reject source or installed-reference drift before and after the proof."""
    # compare every fixed input without accepting a missing reference
    for name, expected in PINNED_INPUTS.items():
        actual = digest(ROOT / name)
        if actual != expected:
            raise RuntimeError(f"changed public route input: {name}")


def marked_lines(output: str, label: str) -> list[str]:
    """Extract one complete ordered protocol section."""
    opener = f"{label} begin\n"
    closer = f"\n{label} end"
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(output)
    return output.split(opener, 1)[1].split(closer, 1)[0].split("\n")


def write_crate(path: Path) -> None:
    """Mount only the actual modules needed by the two anonymous route adapters."""
    path.write_text(
        "#![allow(dead_code)]\n"
        "#![forbid(unsafe_code)]\n"
        f'#[path = r"{SRC / "contract/mod.rs"}"] pub mod contract;\n'
        f'#[path = r"{SRC / "ssr/pacific_projection.rs"}"] pub mod pacific_projection;\n'
        f'pub mod ssr {{ #[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] '
        "pub mod snapshot_scalars; }\n"
        "pub mod http {\n"
        f'#[path = r"{HTTP / "cache.rs"}"] pub mod cache;\n'
        f'#[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;\n'
        f'#[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;\n'
        f'#[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;\n'
        "}\n"
        "pub mod discovery {\n"
        "pub use crate::http::cache;\n"
        f'#[path = r"{SRC / "discovery/selection.rs"}"] mod selection;\n'
        f'#[path = r"{SRC / "discovery/robots.rs"}"] pub mod robots;\n'
        "}\n"
        "pub mod api {\n"
        f'#[path = r"{API / "leaderboards.rs"}"] pub mod leaderboards;\n'
        f'#[path = r"{API / "public_content_read.rs"}"] pub mod public_content_read;\n'
        f'#[path = r"{API / "public_features.rs"}"] pub mod public_features;\n'
        f'#[path = r"{API / "public_feature_read.rs"}"] pub mod public_feature_read;\n'
        f'#[path = r"{API / "public_leaderboard_read.rs"}"] pub mod public_leaderboard_read;\n'
        f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;\n'
        f'#[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;\n'
        f'#[path = r"{API / "public_feature_route.rs"}"] pub mod public_feature_route;\n'
        f'#[path = r"{API / "public_leaderboard_route.rs"}"] '
        "pub mod public_leaderboard_route;\n"
        "}\n"
        "fn main() {}\n",
        encoding="utf-8",
    )


def check() -> None:
    """Run byte, header, ordering, lint, and compiler-profile parity offline."""
    verify_inputs()
    with tempfile.TemporaryDirectory(
        prefix="public-read-routes-", dir="/dev/shm"
    ) as temp:
        scratch = Path(temp)
        crate = scratch / "routes.rs"
        binary = scratch / "routes"
        write_crate(crate)
        sandbox = [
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
            "--bind",
            str(scratch),
            str(scratch),
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            f"TMPDIR={scratch}",
        ]

        def run(*args: object) -> str:
            """Execute one bounded command in the read-only networkless namespace."""
            return subprocess.check_output(
                [*sandbox, *map(str, args)],
                text=True,
                stderr=subprocess.STDOUT,
                env=os.environ.copy(),
                timeout=30,
            )

        run(RUFF, "check", "--no-cache", __file__)
        run(RUFF, "format", "--no-cache", "--check", __file__)
        run(RUST / "rustfmt", "--edition=2024", "--check", *FORMAT_RUST)
        expected = []
        # execute the current controller/service closures twice for stable evidence
        for oracle, label, count in ORACLES:
            run(NODE, "--check", oracle)
            run(NODE, PRETTIER, "--check", oracle)
            first = run(NODE, oracle)
            if first != run(NODE, oracle):
                raise RuntimeError(f"unstable source route oracle: {oracle.name}")
            lines = marked_lines(first, label)
            if len(lines) != count:
                raise RuntimeError(first)
            expected.append(lines)
        # compile both production and test shapes before executing either profile
        for flags in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                scratch / "routes.rmeta",
            )
        # optimization cannot change bytes, ETags, metadata, or effect order
        for profile in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                crate,
                "-o",
                binary,
            )
            for index, route in enumerate(ROUTES):
                result = run(
                    binary,
                    f"api::{route}::tests::emits_",
                    "--nocapture",
                    "--test-threads=1",
                )
                if "1 passed; 0 failed" not in result:
                    raise RuntimeError(result)
                actual = marked_lines(result, ORACLES[index][1])
                if actual != expected[index]:
                    raise RuntimeError(
                        f"{route} mismatch:\nRust={actual}\nNode={expected[index]}"
                    )
    verify_inputs()
    print(
        "public read routes: 6 actual feature and 10 actual leaderboard "
        "controller/service GET+HEAD cases matched exact bytes, ETags, lengths, "
        "headers, feature-first/private-read ordering, privacy filtering, and "
        "late WSF status in debug/opt3; production/test Clippy, rustfmt, Ruff, "
        "Prettier passed offline"
    )


# execute only as the direct checker entrypoint
if __name__ == "__main__":
    check()
