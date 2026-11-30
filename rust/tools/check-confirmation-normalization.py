#!/usr/bin/env python3
"""Check the generated confirmation projection against pinned Node offline."""

import hashlib
import pathlib
import subprocess
import tempfile


ROOT = pathlib.Path(__file__).resolve().parents[2]
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
TOOL_HASHES = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
GENERATOR = "rust/tools/generate-confirmation-normalization.mjs"
ORACLE = "rust/tools/confirmation_normalization_oracle.rs"
GUARD = "rust/src/http/admin_typed_confirmation_tests.rs"
FILES = [
    "rust/src/http/admin_confirmation_normalization.rs",
    "rust/src/http/admin_typed_confirmation.rs",
    "rust/src/http/generated_confirmation_normalization.rs",
    GUARD,
    ORACLE,
]
ISOLATE = ["/usr/bin/unshare", "--user", "--map-current-user", "--net", "--pid", "--fork"]
CLEAN_ENV = {
    "PATH": f"{RUST}:/usr/bin:/bin",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
}


def run(*arguments, isolate=False, data=None, capture=False):
    """Run local verification without inherited configuration or provider inputs."""
    command = [str(value) for value in arguments]
    return subprocess.run(
        [*ISOLATE, *command] if isolate else command,
        cwd=ROOT,
        env=CLEAN_ENV,
        input=data,
        stdout=subprocess.PIPE if capture else None,
        check=True,
    ).stdout


def require_exact(expected, actual, label):
    """Report the first mismatched row without printing the reference corpus."""
    if expected != actual:
        for index, (reference, candidate) in enumerate(
            zip(expected.splitlines(), actual.splitlines())
        ):
            if reference != candidate:
                raise AssertionError(f"{label}: mismatch at {index + 1}")
        raise AssertionError(f"{label}: output length or terminator differs")


def main():
    """Compare independently normalized scalar and multi-scalar fixture streams."""
    # use exactly the already admitted local binaries, including Node's ICU data
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as handle:
            actual = hashlib.file_digest(handle, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name} binary")
    run(NODE, GENERATOR, "--check", isolate=True)
    run(RUST / "rustfmt", "--edition", "2024", "--check", *FILES)
    with tempfile.TemporaryDirectory(dir="/dev/shm", prefix="ferry-admin-confirmation-") as tmp:
        scratch = pathlib.Path(tmp)
        oracle = scratch / "oracle"
        guard = scratch / "guard"
        run(RUST / "clippy-driver", "--edition=2024", "-D", "warnings", "--emit=metadata", ORACLE, "-o", scratch / "oracle.rmeta")
        run(RUST / "clippy-driver", "--edition=2024", "--test", "-D", "warnings", "--emit=metadata", GUARD, "-o", scratch / "guard.rmeta")
        run(RUST / "rustc", "--edition=2024", "-D", "warnings", ORACLE, "-o", oracle)
        run(RUST / "rustc", "--edition=2024", "--test", "-D", "warnings", GUARD, "-o", guard)
        run(guard, isolate=True)
        scalar_reference = run(NODE, GENERATOR, "--oracle", isolate=True, capture=True)
        scalar_rust = run(oracle, "--scalars", isolate=True, capture=True)
        require_exact(scalar_reference, scalar_rust, "all Unicode scalar projections")
        # pass Rust only the input column and compare the complete output afterward
        reference = run(NODE, GENERATOR, "--corpus", isolate=True, capture=True)
        inputs = b"".join(row.split(b"\t", 1)[0] + b"\n" for row in reference.splitlines())
        actual = run(oracle, "--corpus", isolate=True, data=inputs, capture=True)
        require_exact(reference, actual, "multi-scalar projections")
        print(
            f"confirmation parity: 1112064 Unicode scalars ({len(scalar_reference.splitlines())} printable), "
            f"{len(reference.splitlines())} multi-scalar fixtures"
        )


if __name__ == "__main__":
    main()
