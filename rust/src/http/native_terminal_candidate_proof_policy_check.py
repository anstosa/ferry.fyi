#!/usr/bin/env python3
"""Compare exact terminal proof policy source with isolated Rust."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HTTP = ROOT / "rust/src/http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "native terminal candidate proof policy oracle begin"
ORACLE_END = "native terminal candidate proof policy oracle end"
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
    "HOME": "/tmp/native-terminal-proof-policy-home",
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
    """Run one closed checker process and return its standard output."""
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
    # duplicate or missing markers indicate a changed test harness
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"Rust terminal proof markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def harness_source(
    policy: Path,
    candidate_semantics: Path,
    configuration: Path,
    config_loader: Path,
    proof_policy: Path,
) -> str:
    """Build one actual-module crate root without runtime dependencies."""
    return (
        f'#[path = r"{policy}"]\n'
        "pub mod native_checkin_policy;\n"
        "pub mod body_policy {\n"
        "    pub mod native_checkin_policy {\n"
        "        pub use crate::native_checkin_policy::*;\n"
        "    }\n"
        "}\n"
        f'#[path = r"{candidate_semantics}"]\n'
        "pub mod native_candidate_semantics;\n"
        f'#[path = r"{configuration}"]\n'
        "pub mod native_configuration;\n"
        f'#[path = r"{config_loader}"]\n'
        "pub mod native_terminal_config_loader;\n"
        f'#[path = r"{proof_policy}"]\n'
        "pub mod native_terminal_candidate_proof_policy;\n"
    )


def main() -> None:
    """Format, lint, compile and compare exact terminal proof semantics."""
    # reject unreviewed tool replacement before source-backed execution
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop before running an unexpected compiler or runtime
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    source = HTTP / "native_terminal_candidate_proof_policy.rs"
    tests = HTTP / "native_terminal_candidate_proof_policy_tests.rs"
    oracle = HTTP / "native_terminal_candidate_proof_policy_oracle.cjs"
    policy = ROOT / "rust/src/contract/generated_native_checkin_policy.rs"
    candidate_semantics = HTTP / "native_candidate_semantics.rs"
    configuration = HTTP / "native_configuration.rs"
    config_loader = HTTP / "native_terminal_config_loader.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    run(NODE, "--check", oracle, isolated=True)
    node_protocol = run(NODE, oracle, isolated=True).strip()

    # compile actual reused types and the pure policy without Cargo or effects
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-terminal-proof-policy-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "native_terminal_proof_policy_harness.rs"
        integration = scratch / "native_terminal_proof_policy_integration.rs"
        binary = scratch / "native-terminal-proof-policy-tests"
        crate_root = harness_source(
            policy,
            candidate_semantics,
            configuration,
            config_loader,
            source,
        )
        harness.write_text(crate_root, encoding="utf-8")
        integration.write_text(crate_root, encoding="utf-8")
        integration_flags = [
            "--edition=2024",
            "--crate-type=lib",
            "-D",
            "warnings",
            integration,
        ]
        run(
            RUST / "clippy-driver",
            *integration_flags,
            "--emit=metadata",
            "-o",
            scratch / "native-terminal-proof-policy-integration.rmeta",
        )
        run(
            RUST / "rustc",
            *integration_flags,
            "-o",
            scratch / "libnative_terminal_proof_policy.rlib",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "native-terminal-proof-policy.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        focused_output = run(
            binary,
            "native_terminal_candidate_proof_policy::tests::",
            isolated=True,
        )
        rust_environment = ENVIRONMENT | {"NATIVE_TERMINAL_PROOF_EMIT_ORACLE": "1"}
        rust_output = run(
            binary,
            "native_terminal_candidate_proof_policy::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            isolated=True,
            environment=rust_environment,
        )

    # require all focused tests rather than accepting an empty filter
    if "6 passed; 0 failed" not in focused_output:
        raise RuntimeError(f"terminal proof tests incomplete:\n{focused_output}")
    rust_protocol = extract_rust_protocol(rust_output)
    # compare the complete source-derived protocol without exceptions
    if rust_protocol != node_protocol:
        raise RuntimeError(
            "native terminal proof differential mismatch\n"
            f"--- TypeScript ---\n{node_protocol}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    observations = len(node_protocol.splitlines())
    print(
        "native terminal candidate proof differential: "
        f"{observations} exact-source observations passed"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
