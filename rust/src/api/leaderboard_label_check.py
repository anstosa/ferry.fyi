#!/usr/bin/env python3
"""Compare actual TypeScript public labels with the shared ECMAScript whitespace path."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
API = ROOT / "rust/src/api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
ORACLE = API / "leaderboard_label_actual_oracle.cjs"
TESTS = API / "tests.rs"
INPUTS = (
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    NODE,
    BWRAP,
    API / "leaderboards.rs",
    ROOT / "rust/spikes/js_whitespace.rs",
    ROOT / "rust/src/http/js_safe_integer.rs",
    TESTS,
    ORACLE,
    ROOT / "server/lib/leaderboards.ts",
    ROOT / "node_modules/typescript/lib/typescript.js",
)
PINS: tuple[str, ...] = (
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    "2eeac0602a94fdae2243c718c45f9de0e71bcdf0d5f2e4ceb2b2e367146ba725",
    "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "ffd0e50ec468184373900f0169de8b2e17d3bd84c03416469765b01d09e86951",
    "3a5cb5ed49377d0aab76fd6010eed81ce9008cc9351bc2b67573d9f6b40f5f27",
    "125b056032db81b7928626660ad37e2610b043a063e83bd0f1de1c3e230d2c3f",
    "1d468fe2d326eb86c4a9a91e10fe06de7142d7fc199dda058ee877faff9032cb",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
)
PREFIX = "LEADERBOARD_LABEL\t"


def digest(path: Path) -> str:
    """Hash each direct source or executable."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify() -> None:
    """Reject any changed direct proof input."""
    for path, expected in zip(INPUTS, PINS, strict=True):
        if digest(path) != expected:
            raise RuntimeError(f"changed leaderboard label input: {path}")


def rows(output: str) -> tuple[str, ...]:
    """Preserve exact UTF-8 hex observations from the actual label projector."""
    return tuple(
        line[line.index(PREFIX) :] for line in output.split("\n") if PREFIX in line
    )


def check() -> None:
    """Compile the real API owner and compare the focused source rows in both profiles."""
    verify()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-leaderboard-label-"
    ) as name:
        scratch = Path(name)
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
            f"TMPDIR={scratch}",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
        ]

        def run(*args: object) -> str:
            """Execute one closed command inside the read-only networkless namespace."""
            return subprocess.check_output(
                [*sandbox, *map(str, args)],
                text=True,
                stderr=subprocess.STDOUT,
                env=os.environ.copy(),
            )

        run(NODE, "--check", ORACLE)
        run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
        run(
            RUST / "rustfmt",
            "--edition=2024",
            "--config",
            "skip_children=true",
            "--check",
            API / "leaderboards.rs",
            ROOT / "rust/spikes/js_whitespace.rs",
            ROOT / "rust/src/http/js_safe_integer.rs",
            TESTS,
        )
        expected = rows(run(NODE, ORACLE))
        if len(expected) != 8 or expected != rows(run(NODE, ORACLE)):
            raise RuntimeError("unstable actual JavaScript label observations")
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            TESTS,
            "-o",
            scratch / "label.rmeta",
        )
        for profile in ("0", "3"):
            binary = scratch / f"label-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                TESTS,
                "-o",
                binary,
            )
            result = run(
                binary,
                "matches_actual_leaderboard_label_whitespace",
                "--nocapture",
                "--test-threads=1",
            )
            if "1 passed; 0 failed" not in result or rows(result) != expected:
                raise RuntimeError(result)
            regression = run(binary, "leaderboard", "--test-threads=1")
            if "0 failed" not in regression:
                raise RuntimeError(regression)
    verify()
    print(
        "Public leaderboard labels: 8 exact TypeScript Unicode cases, debug/opt3 and existing leaderboard tests passed"
    )


if __name__ == "__main__":
    check()
