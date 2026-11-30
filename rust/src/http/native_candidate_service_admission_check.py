#!/usr/bin/env python3
"""Compare exact candidate pre-proof admission with isolated Rust."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HTTP = ROOT / "rust/src/http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
ORACLE_BEGIN = "native candidate service admission oracle begin"
ORACLE_END = "native candidate service admission oracle end"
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
    "HOME": "/tmp/native-candidate-service-admission-home",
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
        raise RuntimeError(f"Rust candidate admission markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def main() -> None:
    """Format, lint, compile and compare candidate admission semantics."""
    # reject unreviewed tool replacement before executing exact-source fixtures
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        # stop before executing an unexpected compiler or runtime
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    source = HTTP / "native_candidate_service_admission.rs"
    tests = HTTP / "native_candidate_service_admission_tests.rs"
    oracle = HTTP / "native_candidate_service_admission_oracle.cjs"
    policy = ROOT / "rust/src/contract/generated_native_checkin_policy.rs"
    shared_time = ROOT / "rust/src/persistence/automatic_enrollment_cleanup.rs"
    run(RUST / "rustfmt", "--edition=2024", "--check", source, tests)
    run(NODE, "--check", oracle, isolated=True)
    node_protocol = run(NODE, oracle, "--emit", isolated=True).strip()

    # compile one temporary crate root with the actual generated policy declarations
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-candidate-service-admission-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "native_candidate_service_admission_harness.rs"
        integration = scratch / "native_candidate_service_admission_integration.rs"
        binary = scratch / "native-candidate-service-admission-tests"
        integration.write_text(
            f'#[path = r"{policy}"]\n'
            "pub mod native_checkin_policy;\n"
            "pub mod persistence {\n"
            f'    #[path = r"{shared_time}"]\n'
            "    pub mod automatic_enrollment_cleanup;\n"
            "}\n"
            f'#[path = r"{source}"]\n'
            "pub mod native_candidate_service_admission;\n",
            encoding="utf-8",
        )
        harness.write_text(
            f'#[path = r"{policy}"]\n'
            "pub mod native_checkin_policy;\n"
            "pub mod persistence {\n"
            "    pub mod automatic_enrollment_cleanup {\n"
            "        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]\n"
            "        pub struct EnrollmentCleanupDateMilliseconds(i64);\n"
            "        impl EnrollmentCleanupDateMilliseconds {\n"
            "            pub const fn new(value: i64) -> Option<Self> {\n"
            "                // match the shared TimeClip endpoints in the isolated test root\n"
            "                if value < -8_640_000_000_000_000 || value > 8_640_000_000_000_000 {\n"
            "                    return None;\n"
            "                }\n"
            "                Some(Self(value))\n"
            "            }\n"
            "            pub const fn get(self) -> i64 { self.0 }\n"
            "        }\n"
            "    }\n"
            "}\n"
            f'#[path = r"{source}"]\n'
            "mod native_candidate_service_admission;\n",
            encoding="utf-8",
        )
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
            scratch / "native-candidate-service-admission-integration.rmeta",
        )
        run(
            RUST / "rustc",
            *integration_flags,
            "-o",
            scratch / "libnative_candidate_service_admission.rlib",
        )
        flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "native-candidate-service-admission.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        focused_output = run(
            binary,
            "native_candidate_service_admission::tests::",
            isolated=True,
        )
        rust_environment = ENVIRONMENT | {
            "NATIVE_CANDIDATE_SERVICE_ADMISSION_EMIT_ORACLE": "1"
        }
        rust_output = run(
            binary,
            "native_candidate_service_admission::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            isolated=True,
            environment=rust_environment,
        )

    # require all focused tests rather than accepting a filtered empty run
    if "5 passed; 0 failed" not in focused_output:
        raise RuntimeError(f"candidate admission tests incomplete:\n{focused_output}")
    rust_protocol = extract_rust_protocol(rust_output)
    # compare the complete protocol without compatibility exceptions
    if rust_protocol != node_protocol:
        raise RuntimeError(
            "native candidate service admission differential mismatch\n"
            f"--- TypeScript ---\n{node_protocol}\n"
            f"--- Rust ---\n{rust_protocol}\n"
        )
    observations = len(node_protocol.splitlines())
    print(
        "native candidate service admission differential: "
        f"{observations} exact-source observations passed"
    )


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
