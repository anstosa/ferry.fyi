#!/usr/bin/env python3
"""Verify the held WSF JSON provider against the actual TypeScript source."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
SOURCE = JOBS / "wsf_json_provider.rs"
TESTS = JOBS / "wsf_json_provider_tests.rs"
ORACLE = JOBS / "wsf_json_provider_node_oracle.cjs"
NODE_SOURCE = ROOT / "server/lib/wsf/api.ts"
NODE = Path("/home/ubuntu/n/bin/node")
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
BEGIN = "WSF JSON provider oracle begin\n"
END = "\nWSF JSON provider oracle end"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE_SOURCE: "f40000c50906a1e70a027c58e23987defd25a9336bf5ef9fd5e3eab630c4da6f",
}


def verify_pins() -> None:
    """Reject changed compilers, isolation, or the TypeScript behavior owner."""
    # bind every executable and source input before use
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized WSF JSON input: {path}")


def run(*command: object, environment: dict[str, str] | None = None) -> str:
    """Run one bounded check and retain its complete diagnostics."""
    try:
        return subprocess.check_output(
            [str(part) for part in command],
            cwd=ROOT,
            env=environment
            or {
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
        # retain compiler output across the isolated wrapper
        raise RuntimeError(error.output) from error


def marked_protocol(output: str) -> list[str]:
    """Extract exactly one Rust differential protocol block."""
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(output)
    return output.split(BEGIN, 1)[1].split(END, 1)[0].splitlines()


def check() -> None:
    """Run source-exact Node evidence and both isolated Rust profiles."""
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    run(NODE, "--check", ORACLE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    node_lines = run(NODE, ORACLE).splitlines()
    request_lines = [line for line in node_lines if line.startswith("request\t")]
    invalid_lines = [line for line in node_lines if line.startswith("invalid\t")]
    lifecycle_lines = [line for line in node_lines if line.startswith("lifecycle\t")]
    if (len(request_lines), len(invalid_lines), len(lifecycle_lines)) != (26, 6, 7):
        raise RuntimeError(f"unexpected Node oracle shape: {node_lines!r}")
    expected = request_lines + invalid_lines
    # keep state ordering anchored to the actual source rather than Rust-only assertions
    lifecycle = "\n".join(lifecycle_lines)
    for observation in (
        "lifecycle\tsuccess\toffline=false\tcore=true\twarming=false\ttimeout:10000\tjson:offline=false\tcleared\tvalue",
        "lifecycle\tdecode-error\toffline=true\tcore=true\twarming=false\ttimeout:10000\tjson:offline=false\tcleared\tunavailable",
        "lifecycle\tjson-timeout\toffline=true\tcore=true\twarming=false\ttimeout:10000\tjson:offline=false\tcleared\tunavailable",
        "lifecycle\thttp\toffline=true\tcore=true\twarming=false\ttimeout:5000\ttext:offline=true\tcleared\tunavailable",
        "lifecycle\ttext-timeout\toffline=true\tcore=true\twarming=false\ttimeout:5000\ttext:offline=true\tcleared\tunavailable",
        "lifecycle\ttimeout\toffline=true\tcore=true\twarming=false\ttimeout:1250.5\tbody:none\tcleared\tunavailable",
        "lifecycle\ttransport\toffline=true\tcore=true\twarming=false\ttimeout:5000\tbody:none\tcleared\tunavailable",
    ):
        if observation not in lifecycle:
            raise RuntimeError(f"Node lifecycle drifted: {observation}")

    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-json-provider-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "wsf_json_provider_harness.rs"
        harness.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SOURCE}"]\n'
            "pub mod wsf_json_provider;\n"
            f'#[cfg(test)] #[path = r"{TESTS}"]\n'
            "mod wsf_json_provider_tests;\n",
            encoding="utf-8",
        )
        common = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "provider.rmeta",
        )
        # require the same source evidence under independent code generation
        for profile in ("0", "3"):
            binary = scratch / f"provider-{profile}"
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
                "wsf_json_provider_tests::",
                "--nocapture",
                "--test-threads=1",
            )
            if "0 failed" not in output:
                raise RuntimeError(output)
            actual = marked_protocol(output)
            if actual != expected:
                raise RuntimeError(
                    f"WSF JSON differential mismatch at opt={profile}\n"
                    f"Node: {expected!r}\nRust: {actual!r}"
                )
    print(
        "WSF JSON provider: 26 actual caller/normalization + 6 refusal vectors "
        "and 7 lifecycle paths passed in debug and optimized Rust"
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
