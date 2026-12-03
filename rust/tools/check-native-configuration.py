#!/usr/bin/env python3
"""Compare native configuration validation with the exact TypeScript parser closure."""

import hashlib
import pathlib
import subprocess
import tempfile


ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
SOURCE = "rust/src/http/native_configuration.rs"
TESTS = "rust/src/http/native_configuration_tests.rs"
NODE_ORACLE = "rust/src/http/native_configuration_node_oracle.cjs"
POLICY = "rust/src/contract/generated_native_checkin_policy.rs"
BEGIN = b"native configuration oracle begin\n"
END = b"native configuration oracle end\n"
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
ENV = {
    "PATH": f"{RUST}:/usr/bin:/bin",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
}


def run(*command, isolated=False, capture=False, environment=None):
    """Run one pinned local command with no inherited runtime configuration."""
    arguments = [str(value) for value in command]
    # isolate only executable fixtures that do not need the compiler environment
    selected = [*ISOLATION, *arguments] if isolated else arguments
    # capture only protocol-bearing subprocesses
    stdout = subprocess.PIPE if capture else None
    return subprocess.run(
        selected,
        cwd=ROOT,
        env=environment or ENV,
        stdout=stdout,
        check=True,
    ).stdout


def main():
    """Compile the narrow Rust module and compare its complete closed protocol."""
    # reject unreviewed tool replacement before compiling or executing fixtures
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            if hashlib.file_digest(tool, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized {path.name}")
    run(NODE, "rust/tools/generate-native-checkin-policy.mjs", "--check", isolated=True)
    run(RUST / "rustfmt", "--edition=2024", "--check", SOURCE, TESTS)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-configuration-"
    ) as directory:
        scratch = pathlib.Path(directory)
        harness = scratch / "native_configuration_harness.rs"
        harness.write_text(
            "pub mod body_policy {\n"
            f'    #[path = r"{ROOT / POLICY}"]\n'
            "    pub mod native_checkin_policy;\n"
            "}\n"
            f'#[path = r"{ROOT / SOURCE}"]\n'
            "mod native_configuration;\n",
            encoding="utf-8",
        )
        run(
            RUST / "clippy-driver",
            "--test",
            "--edition=2024",
            "-D",
            "warnings",
            "--emit=metadata",
            harness,
            "-o",
            scratch / "configuration.rmeta",
        )
        run(
            RUST / "rustc",
            "--test",
            "--edition=2024",
            "-D",
            "warnings",
            harness,
            "-o",
            scratch / "tests",
        )
        run(scratch / "tests", isolated=True)
        emitted_environment = {
            **ENV,
            "NATIVE_CONFIGURATION_EMIT_ORACLE": "1",
        }
        rust_output = run(
            scratch / "tests",
            "native_configuration::tests::closed_oracle_vectors",
            "--exact",
            "--nocapture",
            isolated=True,
            capture=True,
            environment=emitted_environment,
        )
        # accept only one complete marker-framed Rust protocol
        if rust_output.count(BEGIN) != 1 or rust_output.count(END) != 1:
            raise AssertionError("native configuration fixture markers drifted")
        rust = rust_output.split(BEGIN, 1)[1].split(END, 1)[0]
        node = run(NODE, NODE_ORACLE, "--emit", isolated=True, capture=True)
        # compare every actual TypeScript decision and projected typed value
        if rust != node:
            raise AssertionError(
                f"Rust and Node native configuration differ\n{rust!r}\n{node!r}"
            )
    print(
        f"native configuration matched: {len(rust.splitlines())} exact TypeScript cases"
    )


# run only as an executable checker
if __name__ == "__main__":
    main()
