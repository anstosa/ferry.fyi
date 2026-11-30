#!/usr/bin/env python3
"""Compare the actual supporter reconciliation projection in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_reconcile_projection.rs"
TESTS = HERE / "supporter_reconcile_projection_tests.rs"
ORACLE = HERE / "supporter_reconcile_projection_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_reconcile_projection.rs": "170b913eb169540d4aa532da579520917c439e7e07deb7d72ffd378c93d54c32",
    "rust/src/persistence/supporter_reconcile_projection_tests.rs": "74f21698ca22707924c9d848829673021a5991f4929eed5cb7f6990fdec91288",
    "rust/src/persistence/supporter_reconcile_projection_node_oracle.cjs": "085b4ace4ef652dc2b382d6733e6e0dc49dcaabd897927d8e4e9bc3be596ad5e",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/lib/revenueCat.ts": "42dc6745d26572594d8a98fbd5678749270d748f32d6cbb8241d1f1087f61bdc",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
}


# reject drift in the actual source and toolchain
def verify():
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# retain deterministic command diagnostics
def run(*args):
    return subprocess.check_output(
        [str(arg) for arg in args], cwd=ROOT, text=True, stderr=subprocess.STDOUT
    )


# compile real sources without selecting a physical driver
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    assert observed == run(NODE, ORACLE)
    assert observed == "Actual supporter reconcile projection: 8 source cases\n"
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-projection."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
#[path = "{MODULE}"] mod supporter_reconcile_projection;
""")
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            root,
            "-o",
            temp / "root.rmeta",
        )
        for profile in ("0", "3"):
            binary = temp / f"test-{profile}"
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                root,
                "-o",
                binary,
            )
            output = run(
                binary,
                "supporter_reconcile_projection::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 5 passed; 0 failed" in output, output
    verify()
    print(
        "Actual supporter reconcile projection: 5 tests/profile and 8 actual source cases"
    )


if __name__ == "__main__":
    check()
