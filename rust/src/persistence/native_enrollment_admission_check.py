#!/usr/bin/env python3
"""Compare exact TypeScript locked enrollment admission with isolated Rust."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "native enrollment admission oracle begin"
ORACLE_END = "native enrollment admission oracle end"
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
    "HOME": "/tmp/native-enrollment-admission-home",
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
    # surface a failing pinned fixture without accepting partial stdout
    try:
        completed = subprocess.run(
            [*ISOLATION, *arguments] if isolated else arguments,
            check=True,
            cwd=ROOT,
            env=environment or ENVIRONMENT,
            capture_output=True,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(error.stderr) from error
    return completed.stdout


def extract_rust_protocol(output: str) -> str:
    """Extract the single marker-delimited Rust fixture protocol."""
    # reject missing or duplicated markers instead of accepting partial output
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"Rust admission oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def main() -> None:
    """Compile, lint and compare exact locked credential admission."""
    # reject unreviewed tool replacement before executing source fixtures
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop on the first pinned tool mismatch
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    policy_source = ROOT / "rust/src/contract/generated_native_checkin_policy.rs"
    cleanup_source = ROOT / "rust/src/persistence/automatic_enrollment_cleanup.rs"
    revocation_source = ROOT / "rust/src/persistence/native_enrollment_revocation.rs"
    admission_source = ROOT / "rust/src/persistence/native_enrollment_admission.rs"
    admission_tests = ROOT / "rust/src/persistence/native_enrollment_admission_tests.rs"
    oracle = ROOT / "rust/src/persistence/native_enrollment_admission_node_oracle.cjs"
    generator = ROOT / "rust/tools/generate-native-checkin-policy.mjs"
    run(
        RUST / "rustfmt", "--edition=2024", "--check", admission_source, admission_tests
    )
    run(NODE, generator, "--check", isolated=True)
    run(NODE, "--check", oracle, isolated=True)
    typescript_output = run(NODE, oracle, "--emit", isolated=True).strip()

    # create only one bounded temporary crate root for the isolated modules
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-enrollment-admission-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "native_enrollment_admission_harness.rs"
        binary = scratch / "native-enrollment-admission-tests"
        harness.write_text(
            f'#[path = r"{policy_source}"]\n'
            "pub mod native_checkin_policy;\n"
            f'#[path = r"{cleanup_source}"]\n'
            "pub mod automatic_enrollment_cleanup;\n"
            f'#[path = r"{revocation_source}"]\n'
            "pub mod native_enrollment_revocation;\n"
            f'#[path = r"{admission_source}"]\n'
            "pub mod native_enrollment_admission;\n",
            encoding="utf-8",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "native-enrollment-admission.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        run(binary, "native_enrollment_admission::tests::", isolated=True)
        rust_environment = ENVIRONMENT | {
            "NATIVE_ENROLLMENT_ADMISSION_EMIT_ORACLE": "1"
        }
        rust_output = run(
            binary,
            "native_enrollment_admission::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            isolated=True,
            environment=rust_environment,
        )

    rust_protocol = extract_rust_protocol(rust_output)
    # compare the complete protocol without a compatibility allowlist
    if rust_protocol != typescript_output:
        raise RuntimeError(
            "native enrollment admission differential mismatch\n"
            f"--- TypeScript ---\n{typescript_output}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    observations = len(typescript_output.splitlines())
    print(
        "native enrollment admission differential: "
        f"{observations} exact-source observations passed"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
