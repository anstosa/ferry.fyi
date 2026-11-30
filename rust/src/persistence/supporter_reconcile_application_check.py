#!/usr/bin/env python3
"""Compare the actual supporter reconciliation coordinator in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_reconcile_application.rs"
TESTS = HERE / "supporter_reconcile_application_tests.rs"
ORACLE = HERE / "supporter_reconcile_application_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_reconcile_application.rs": "60ad4e8c56cebb4a8bbcf47ab0eb4686b295c9b1195775aea8fb0f0472f297e7",
    "rust/src/persistence/supporter_reconcile_application_tests.rs": "afbb8c8f9b3061ad8b6219fb670573343ae498a62bc1341be29d21f0913039c4",
    "rust/src/persistence/supporter_reconcile_application_node_oracle.cjs": "db245ce49f5fad3dc0b638144ef7481d520f0725bda62de7b3e114d43f66a6b2",
    "rust/src/persistence/supporter_reconcile_request.rs": "c4ba3a042c41e73cebe67cf5858af14246d21babde0521d31f512ad0f13c172c",
    "rust/src/persistence/supporter_reconcile_request_check.py": "f0b6491ffb92ad1d2b4623593ccea08c063d6e181b060508acdcdd5a33eaa5ba",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_reconcile_lease_check.py": "1b45e746c6d566f18edb190cdbc57a2d0001ca4e5b117bd849cc71fe82123e34",
    "rust/src/persistence/supporter_status_application_check.py": "855f6ad46c355374871b12463e325d8e183ebc53334cdd55a777bb540937fc30",
    "rust/src/persistence/supporter_status_application.rs": "68d286c118d232de6feb0a06fc089e96b42315a8fb0440d56d180be1bfdb307e",
    "rust/src/persistence/supporter_status_application_tests.rs": "3976ee5d3fc417153bd6a01805b0c2751ef6b7f8c26b43bbc354bdb815847cd1",
    "rust/src/persistence/supporter_status_application_node_oracle.cjs": "cb933cfc9e7fef96b22979812461f045d7a0654cd4c4c1b36b15d199edce95a4",
    "rust/src/persistence/supporter_runtime_read_check.py": "485b5c554d96b8a871b7e3202b59e0a8fc02fb05e640eb2f4dba397112d445de",
    "server/models/LeaderboardProfile.ts": "21e41f0bb216d81a7178f14d32a62b0fdda344fe433b774b43b7677fea6fa683",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/persistence/supporter_runtime_read_tests.rs": "8a7f41da728ccc813992b2151fe77408138f160d3e0ac7e1506f5cbff37f6e90",
    "rust/src/persistence/supporter_runtime_read_node_oracle.cjs": "7b3cc179494e32a1d73189c0148a1a1f8d98d029bf0223b47eaf5ccf8be3cf62",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "server/models/SupporterCustomer.ts": "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    "server/models/SupporterAuthorityPolicy.ts": "311cc264c8719497778bd684bdac38f343ceb0a26f29f0152215c4dfce68b97a",
    "server/models/FeatureFlagAllowlist.ts": "6af5c2e3843889fbe832a38178ec2b46e13542070d45bf881a48c28c472a792b",
    "server/models/SupporterEntitlement.ts": "a07c779b6e4598283a0c6745218bf1efd4d00c8dae6e7c068514308320186275",
    "server/models/SupporterSubscription.ts": "11c919ae551fdb178abbcd30694f4a837aff547cc59b7f3c951c8a342fb684c0",
    "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    "server/migrations/20260825000100-add-supporter-ads-enabled.js": "50d9e43969473c7dd80349cc631ee27e8d708af0098dc7116145aa64cdae846c",
    "server/migrations/20260724000400-add-feature-flag-controls.js": "b97cdde84cf37b84e987023dd4a6520c80f7bc791521629ad11494b2cfd8b43c",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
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
    assert observed == "Actual supporter reconciliation: 4 source cases\n"
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-reconcile."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
mod persistence {{
#[path = "{HERE}/supporter_runtime_read.rs"] pub mod supporter_runtime_read;
#[path = "{HERE}/supporter_status_application.rs"] pub mod supporter_status_application;
#[path = "{HERE}/supporter_reconcile_request.rs"] pub mod supporter_reconcile_request;
#[path = "{HERE}/supporter_reconcile_lease.rs"] pub mod supporter_reconcile_lease;
#[path = "{MODULE}"] pub mod supporter_reconcile_application;
}}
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
                "supporter_reconcile_application::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 4 passed; 0 failed" in output, output
    verify()
    print("Actual supporter reconciliation: 4 tests/profile and 4 actual source cases")


if __name__ == "__main__":
    check()
