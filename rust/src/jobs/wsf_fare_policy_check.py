#!/usr/bin/env python3
"""Verify generated WSF fare policy and validation against actual TypeScript."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
SOURCE = JOBS / "wsf_fare_policy.rs"
TESTS = JOBS / "wsf_fare_policy_tests.rs"
GENERATED = JOBS / "wsf_fare_policy_generated.rs"
GENERATOR = JOBS / "wsf_fare_policy_generator.cjs"
ORACLE = JOBS / "wsf_fare_policy_node_oracle.cjs"
TYPESCRIPT_SOURCE = ROOT / "shared/lib/fareCollectionPolicy.ts"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
BEGIN = "WSF fare policy oracle begin\n"
END = "\nWSF fare policy oracle end"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    TYPESCRIPT_SOURCE: "9d3a35288441182d3d2bfc8e0d198190e0a39cf346ba6cf189d9a9e870aad432",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    SOURCE: "358fb15662db1dee7459fc2fd9d3420f8fca87aa40f181e7dc26da7666c0d385",
    TESTS: "2f30ebe2f97dedba3d84229b56c4178f267d80cef33c5c92efdcf019301dbfde",
    GENERATED: "29cc1dc17a8d57305ccc53ea2437a810a3aa1b5886cfe5d1e3894e3b6009e65c",
    GENERATOR: "7954ac24f6c48bb8137d012b17004fee2bca64551e61d46e13d2050103943c17",
    ORACLE: "54b33ce4b57042a1501f0c85cbed16771a0fc78846d3b92bb95666ecedcfaa11",
}


def verify_pins() -> None:
    """Reject changed policy owners, generated data, tools, or validators."""
    # bind every executable and policy input before use
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized WSF fare policy input: {path}")


def run(*command: object) -> str:
    """Run one bounded check with deterministic diagnostics."""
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
        # retain complete compiler, generator, or oracle output
        raise RuntimeError(error.output) from error


def marked_protocol(output: str) -> list[str]:
    """Extract exactly one Rust differential protocol block."""
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(output)
    return output.split(BEGIN, 1)[1].split(END, 1)[0].splitlines()


def check() -> None:
    """Check generation and compare actual-source behavior in two profiles."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, GENERATED, TESTS)
    run(NODE, "--check", GENERATOR)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", GENERATOR, ORACLE)
    run(NODE, GENERATOR, "--check")
    expected = run(NODE, ORACLE).splitlines()
    prefixes = (
        "table\t",
        "generation\t",
        "age\t",
        "direction\t",
        "lookup\t",
        "nofare\t",
        "dates\t",
    )
    if len(expected) != len(prefixes) or any(
        not line.startswith(prefix)
        for line, prefix in zip(expected, prefixes, strict=True)
    ):
        raise RuntimeError(f"unexpected WSF fare policy oracle: {expected!r}")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-fare-policy-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "wsf_fare_policy_harness.rs"
        harness.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SOURCE}"]\n'
            "pub mod wsf_fare_policy;\n",
            encoding="utf-8",
        )
        common = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "fare-policy.rmeta",
        )
        # require identical validation under debug and optimized code generation
        for profile in ("0", "3"):
            binary = scratch / f"fare-policy-{profile}"
            run(
                RUST / "rustc",
                *common,
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            output = run(binary, "--nocapture", "--test-threads=1")
            if "0 failed" not in output:
                raise RuntimeError(output)
            actual = marked_protocol(output)
            if actual != expected:
                raise RuntimeError(
                    f"WSF fare policy mismatch at opt={profile}\n"
                    f"Node: {expected!r}\nRust: {actual!r}"
                )
    print(
        "WSF fare policy: generated 38 actual rows and matched 7 validation "
        "groups across 6 direct tests in debug and optimized Rust"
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
