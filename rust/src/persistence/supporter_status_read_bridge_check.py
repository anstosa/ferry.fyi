#!/usr/bin/env python3
"""Verify retained customer admission composes directly into full status reads."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_status_read_bridge.rs"
TESTS = HERE / "supporter_status_read_bridge_tests.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_status_read_bridge.rs": "41d3379c19c2cd3e565ffb1fdfbd7bfa6a9f90921be2413538234dbe4cbd588d",
    "rust/src/persistence/supporter_status_read_bridge_tests.rs": "db9d536e225ee0684647b6f5d8c32bbbb21b437f15dc301bd335c1ca226d29cf",
    "rust/src/persistence/supporter_customer_admission.rs": "d876918ac5e0fb9670e0467f6187a91b9e086d48c7821f2d7f458a7a72aaae4a",
    "rust/src/persistence/supporter_customer_admission_tests.rs": "58cbfa45666c2b8aa8b6915bc132ff513839278c48ed1ab800963a4654fd83c9",
    "rust/src/persistence/supporter_customer_admission_check.py": "2a91f1500fcb2babc5cf8bb34d9ad4b8bce86ef537b2be14dc15b99d0252688a",
    "rust/src/persistence/supporter_customer_admission_node_oracle.cjs": "05b3183684bef9f155a7fccc902fea358868e56765ead4d1776dbad01b9c4d49",
    "rust/src/persistence/supporter_status_application.rs": "68d286c118d232de6feb0a06fc089e96b42315a8fb0440d56d180be1bfdb307e",
    "rust/src/persistence/supporter_status_application_tests.rs": "3976ee5d3fc417153bd6a01805b0c2751ef6b7f8c26b43bbc354bdb815847cd1",
    "rust/src/persistence/supporter_status_application_check.py": "855f6ad46c355374871b12463e325d8e183ebc53334cdd55a777bb540937fc30",
    "rust/src/persistence/supporter_status_application_node_oracle.cjs": "cb933cfc9e7fef96b22979812461f045d7a0654cd4c4c1b36b15d199edce95a4",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/persistence/supporter_runtime_read_tests.rs": "8a7f41da728ccc813992b2151fe77408138f160d3e0ac7e1506f5cbff37f6e90",
    "rust/src/persistence/supporter_runtime_read_check.py": "485b5c554d96b8a871b7e3202b59e0a8fc02fb05e640eb2f4dba397112d445de",
    "rust/src/persistence/supporter_runtime_read_node_oracle.cjs": "7b3cc179494e32a1d73189c0148a1a1f8d98d029bf0223b47eaf5ccf8be3cf62",
    "rust/src/persistence/account_deletion_supporter_sql.rs": "8aec8684770889e658e1acbb6cfe801db2eedf132b2322dea2544e48dd3ef547",
    "rust/src/persistence/admin_session_revocation_sql.rs": "5752084a291bbcb7ce9f06724908cb0ed4443a5ac20e2aacbd4624dc13c9002f",
    "rust/src/http/application_revocation.rs": "f29343c987ddb7aeea08caafdf39cabca304c166c96a4b9dd156a2377578b2c1",
    "rust/src/http/js_safe_integer.rs": "ffd0e50ec468184373900f0169de8b2e17d3bd84c03416469765b01d09e86951",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
}


# reject drift from the accepted admission, status, runtime, and source evidence
def verify_pins():
    # verify every reviewed artifact and tool byte for byte
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# retain complete diagnostics for a failed deterministic command
def run(*args):
    return subprocess.check_output(
        [str(arg) for arg in args],
        cwd=ROOT,
        text=True,
        stderr=subprocess.STDOUT,
    )


# compile and execute only the direct bridge closure in memory-backed temporary storage
def check():
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-status-bridge."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![forbid(unsafe_code)]
#![expect(clippy::duplicate_mod, reason = "pinned owners independently include the accepted JS whitespace helper")]
pub mod http {{
#[path = "{SRC}/http/js_safe_integer.rs"] pub mod js_safe_integer;
#[path = "{SRC}/http/application_revocation.rs"] pub mod application_revocation;
}}
pub mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
pub mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
pub mod persistence {{
#[path = "{HERE}/account_deletion_supporter_sql.rs"] pub mod account_deletion_supporter_sql;
#[path = "{HERE}/admin_session_revocation_sql.rs"] pub mod admin_session_revocation_sql;
#[path = "{HERE}/supporter_runtime_read.rs"] pub mod supporter_runtime_read;
#[path = "{HERE}/supporter_customer_admission.rs"] pub mod supporter_customer_admission;
#[path = "{HERE}/supporter_status_application.rs"] pub mod supporter_status_application;
#[path = "{MODULE}"] pub mod supporter_status_read_bridge;
}}
'''
        )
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
        # prove identical composition behavior in debug and optimized profiles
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
                "supporter_status_read_bridge::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 4 passed; 0 failed" in output, output
    verify_pins()
    print(
        "Actual supporter status bridge: 4 tests/profile, fresh retained admission, "
        "certain Unauthorized narrowing, full uncertain terminal, canonical status reads"
    )


# execute only when selected as the checker entry point
if __name__ == "__main__":
    check()
