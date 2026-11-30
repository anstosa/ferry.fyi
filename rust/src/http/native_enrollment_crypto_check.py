#!/usr/bin/env python3
"""Compare exact Node enrollment HMAC behavior with the injected Rust adapter."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HTTP = ROOT / "rust/src/http"
RUST_ORACLE = HTTP / "native_ingress_gate_oracle.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "native enrollment crypto oracle begin"
ORACLE_END = "native enrollment crypto oracle end"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
ENVIRONMENT = {
    "HOME": "/tmp/native-enrollment-crypto-home",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": f"{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
}


def run(
    *command: object,
    isolated: bool = False,
    environment: dict[str, str] | None = None,
) -> str:
    """Run one pinned checker process and return its standard output."""
    arguments = [str(value) for value in command]
    completed = subprocess.run(
        [*ISOLATION, *arguments] if isolated else arguments,
        check=True,
        cwd=ROOT,
        env=environment or ENVIRONMENT,
        capture_output=True,
        text=True,
    )
    return completed.stdout


def extract_rust_protocol(output: str) -> str:
    """Extract the single marker-delimited Rust fixture protocol."""
    # reject missing or duplicate markers instead of accepting partial output
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"Rust enrollment crypto markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def main() -> None:
    """Format, lint, compile and compare exact HMAC adapter inputs and outputs."""
    # reject unreviewed tool replacement before executing crypto fixtures
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first pinned tool mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    adapter = HTTP / "native_enrollment_crypto.rs"
    tests = HTTP / "native_enrollment_crypto_tests.rs"
    oracle = HTTP / "native_enrollment_crypto_oracle.cjs"
    run(RUST / "rustfmt", "--edition=2024", "--check", adapter, tests)
    run(NODE, "--check", oracle, isolated=True)
    node_protocol = run(NODE, oracle, "--emit", isolated=True).strip()

    # compile against the actual registered native service and admission types
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-enrollment-crypto-"
    ) as directory:
        scratch = Path(directory)
        binary = scratch / "native-enrollment-crypto-tests"
        flags = ["--edition=2024", "--test", "-D", "warnings", RUST_ORACLE]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "native-enrollment-crypto.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        focused_output = run(
            binary,
            "native_enrollment_crypto::tests::",
            isolated=True,
        )
        rust_environment = ENVIRONMENT | {"NATIVE_ENROLLMENT_CRYPTO_EMIT_ORACLE": "1"}
        rust_output = run(
            binary,
            "native_enrollment_crypto::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            isolated=True,
            environment=rust_environment,
        )

    # require every adapter-specific unit test to execute
    if "6 passed; 0 failed" not in focused_output:
        raise RuntimeError(
            f"native enrollment crypto tests incomplete:\n{focused_output}"
        )
    rust_protocol = extract_rust_protocol(rust_output)
    # compare every exact-source observation without a compatibility exception
    if rust_protocol != node_protocol:
        raise RuntimeError(
            "native enrollment crypto differential mismatch\n"
            f"--- Node ---\n{node_protocol}\n"
            f"--- Rust adapter ---\n{rust_protocol}\n"
        )
    observations = len(node_protocol.splitlines())
    print(
        "native enrollment crypto differential: "
        f"{observations} exact Node-crypto observations passed"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
