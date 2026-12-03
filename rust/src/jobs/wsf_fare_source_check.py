#!/usr/bin/env python3
"""Verify held WSF fare projections against the actual TypeScript helpers."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
SOURCE = JOBS / "wsf_fare_source.rs"
TESTS = JOBS / "wsf_fare_source_tests.rs"
ORACLE = JOBS / "wsf_fare_source_node_oracle.cjs"
ADAPTER_SOURCE = ROOT / "server/lib/wsf/fares.ts"
VALIDATION_SOURCE = ROOT / "shared/lib/fares.ts"
NUMBER_SOURCE = ROOT / "rust/spikes/js_number_text.rs"
JSON_SOURCE = ROOT / "rust/spikes/js_json_text.rs"
CONTRACT = ROOT / "rust/src/contract/mod.rs"
GENERATED_CONTRACT = ROOT / "rust/src/contract/generated_schedule.rs"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
BEGIN = "WSF fare source oracle begin\n"
END = "\nWSF fare source oracle end"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    ADAPTER_SOURCE: "613447e77d1a81b2ad67155ea8dece0da7fee4e07d0bf3d2436b89a5d75e13ca",
    VALIDATION_SOURCE: "453ab024dcbf7ce1f4c98f51186fb28d620d0006660d30df41bd9cf27a8d9ba2",
    NUMBER_SOURCE: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    JSON_SOURCE: "c896a105f179fcec270fad076dec3fdaa5e15c6a6642860dc4c5a06d81af7b3a",
    CONTRACT: "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    GENERATED_CONTRACT: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    SOURCE: "e109f0b4c2351d6a6dbe3e699861142f7084d6da35cc4d996aceee5bebcfd4f8",
    TESTS: "4770053678a628da7aaa2c5adac5ae8c4105f970813cdf18b838846f59f5b980",
    ORACLE: "bbbbca8b3ebba20cfd7170d03663a9df13bdf2886672e8f36ff65babb3a4e1c4",
}


def verify_pins() -> None:
    """Reject changed behavior owners, compilers, formatters, or isolation."""
    # bind every executable and source authority before use
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized WSF fare source input: {path}")


def run(*command: object) -> str:
    """Run one bounded command with deterministic diagnostics."""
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
        # preserve the complete compiler or oracle output on failure
        raise RuntimeError(error.output) from error


def marked_protocol(output: str) -> list[str]:
    """Extract exactly one differential observation block."""
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(output)
    return output.split(BEGIN, 1)[1].split(END, 1)[0].splitlines()


def check() -> None:
    """Run the actual-source oracle and warning-denied Rust checks twice."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    expected = run(NODE, ORACLE).splitlines()
    prefixes = (
        "generation\t",
        "date\t",
        "range\t",
        "ids\t",
        "normalize\t",
        "lineitems\t",
        "totals\t",
    )
    if len(expected) != len(prefixes) or any(
        not line.startswith(prefix)
        for line, prefix in zip(expected, prefixes, strict=True)
    ):
        raise RuntimeError(f"unexpected fare oracle shape: {expected!r}")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-fare-source-"
    ) as directory:
        scratch = Path(directory)
        number_library = scratch / "libjs_number_text.rlib"
        json_library = scratch / "libjs_json_text.rlib"
        harness = scratch / "wsf_fare_source_harness.rs"
        run(
            RUST / "rustc",
            "--edition=2024",
            "--crate-name=js_number_text",
            "--crate-type=rlib",
            "-Dwarnings",
            NUMBER_SOURCE,
            "-o",
            number_library,
        )
        run(
            RUST / "rustc",
            "--edition=2024",
            "--crate-name=js_json_text",
            "--crate-type=rlib",
            "-Dwarnings",
            JSON_SOURCE,
            "--extern",
            f"js_number_text={number_library}",
            "-L",
            f"dependency={scratch}",
            "-o",
            json_library,
        )
        harness.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{GENERATED_CONTRACT}"]\n'
            "pub mod generated_schedule;\n"
            "pub mod contract {\n"
            "    pub use crate::generated_schedule::{\n"
            "        FareLineItem, FareLineItemSelection, FareTotal, FareTotalType,\n"
            "    };\n"
            "}\n"
            "pub mod jobs {\n"
            f'    #[path = r"{SOURCE}"]\n'
            "    pub mod wsf_fare_source;\n"
            "}\n",
            encoding="utf-8",
        )
        common = (
            "--edition=2024",
            "--test",
            "-Dwarnings",
            harness,
            "--extern",
            f"js_number_text={number_library}",
            "--extern",
            f"js_json_text={json_library}",
            "-L",
            f"dependency={scratch}",
        )
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "fare-source.rmeta",
        )
        # require identical behavior under debug and optimized code generation
        for profile in ("0", "3"):
            binary = scratch / f"fare-source-{profile}"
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
                    f"WSF fare source mismatch at opt={profile}\n"
                    f"Node: {expected!r}\nRust: {actual!r}"
                )
    print(
        "WSF fare source: 7 actual-source differential groups and 7 direct tests "
        "passed in debug and optimized Rust"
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
