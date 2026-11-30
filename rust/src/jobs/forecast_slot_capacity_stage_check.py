#!/usr/bin/python3
"""Compare held Rust capacity stages against actual buildSlotForecast."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
MODULE = JOBS / "forecast_slot_capacity_stage.rs"
TESTS = JOBS / "forecast_slot_capacity_stage_tests.rs"
FIXTURE = JOBS / "forecast_slot_capacity_stage_node_fixture.cjs"
PINS = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    JOBS
    / "forecast_capacity_blend.rs": "9a8e145372f2cc25e05a9b03a11d4fe6682099ce93fda27f0a7dba6c5a5c6b1d",
    JOBS
    / "forecast_capacity_reporting.rs": "cfb6ee93eed28ec8d034adc96b22a74f9b7dd0249ebff61062b3ec914c159d1d",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    ROOT
    / "shared/lib/math.ts": "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    FIXTURE: "b8b4d9654903543eb5bbd862559d13462fa4fcbceec7eb2a20a6d3bb6e39b67a",
}
BEGIN = "forecast slot capacity stage begin\n"
END = "\nforecast slot capacity stage end"


def run(scratch: Path, *arguments: str | Path) -> str:
    """Run one pinned tool with writable temporary output only."""
    command = [
        BWRAP,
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
        "--bind",
        scratch,
        scratch,
        "--chdir",
        ROOT,
        "--",
        *arguments,
    ]
    result = subprocess.run(
        command,
        capture_output=True,
        text=True,
        check=False,
        env={
            "FORECAST_SLOT_CAPACITY_STAGE_ORACLE": "1",
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "PATH": "/usr/bin:/bin",
            "TMPDIR": str(scratch),
            "TZ": "UTC",
        },
    )
    # retain exact command failure rather than relying on partial output
    if result.returncode != 0:
        raise RuntimeError(f"{arguments[0]} failed:\n{result.stdout}{result.stderr}")
    return result.stdout


def protocol(output: str) -> str:
    """Extract the unique defined Rust oracle from the ordinary test output."""
    # refuse a skipped or multiply emitted test oracle
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError("missing or duplicated Rust oracle")
    return output.split(BEGIN, 1)[1].split(END, 1)[0]


def main() -> None:
    """Run read-only debug, optimized and actual TypeScript checks."""
    # pin every source authority and parsed runtime before checking
    for path, expected in PINS.items():
        # read the same bytes used by the fixture
        with path.open("rb") as pinned:
            actual = hashlib.file_digest(pinned, "sha256").hexdigest()
        # reject source or tool drift
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned input: {path}")
    # leave no compiler output or child-owned artifacts in the checkout
    with tempfile.TemporaryDirectory(
        prefix="ferry-slot-capacity-", dir="/dev/shm"
    ) as temporary:
        scratch = Path(temporary)
        run(
            scratch,
            RUST / "rustfmt",
            "--edition",
            "2024",
            "--config",
            "skip_children=true",
            "--check",
            MODULE,
            TESTS,
        )
        run(scratch, NODE, "--check", FIXTURE)
        expected = run(scratch, NODE, FIXTURE).strip()
        assert len(expected.splitlines()) == 8
        flags = ("--edition=2024", "--test", "-D", "warnings", TESTS)
        run(
            scratch,
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
        )
        # test debug and optimized arithmetic independently
        for profile, optimization in [("debug", ()), ("optimized", ("-O",))]:
            binary = scratch / profile
            run(scratch, RUST / "rustc", *optimization, *flags, "-o", binary)
            focused = run(
                scratch,
                binary,
                "--skip",
                "forecast_capacity_blend::",
                "--skip",
                "forecast_capacity_reporting::",
            )
            assert "test result: ok. 6 passed; 0 failed" in focused
            actual = protocol(
                run(scratch, binary, "--exact", "oracle_vectors", "--nocapture")
            )
            # compare all bit patterns, source failures and weather request fields
            if actual != expected:
                raise RuntimeError(
                    f"{profile} capacity differential mismatch\n--- TypeScript ---\n{expected}\n--- Rust ---\n{actual}"
                )
    print(
        "forecast slot capacity stage: 8 exact TypeScript cases and 6+6 Rust tests passed"
    )


# run only the scoped verifier on direct execution
if __name__ == "__main__":
    main()
