#!/usr/bin/env python3
"""Check actual supporter recovery orchestration and both installed Sequelize queries."""

import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_pending_recovery.rs"
TESTS = HERE / "supporter_pending_recovery_tests.rs"
ORACLE = HERE / "supporter_pending_recovery_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/revenuecat_webhook_processor_check.py": "4752037b1b03ace74e58189f32c0876c06242800602e3cda17766d7c15ed03fd",
    "rust/src/persistence/revenuecat_webhook_processor_node_oracle.cjs": "62b0f84c07655358018a0f58b3194c954fb71f3d30b080fa24d1d115ecc7bde2",
    "rust/src/persistence/revenuecat_webhook_processor_tests.rs": "c44e2ff11e0049e912e803910fc91f9775b3a669e31f7ae0fd53ba2be71f40c1",
    "rust/src/persistence/revenuecat_webhook_processor.rs": "c615707cfff539967aec5cc9ed9c1094c9d5fe134fbdce8587bb6e17586b176f",
    "rust/src/persistence/supporter_pending_recovery.rs": "d8529a01feccd52903c0d49a1f7a5d8c58b2dd5b86b6ad6e3e620aa58ebb7db6",
    "rust/src/persistence/supporter_pending_recovery_tests.rs": "a119f8c6d4a6d6ff721826efc61f6d669a15f5669c6312a35f542235e10854c8",
    "rust/src/persistence/supporter_pending_recovery_node_oracle.cjs": "843427cc61bb2dc94b949f3c20b1fa6a691b5f923c2ffe4eece598e7c60b90f1",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_reconcile_lease_tests.rs": "835cb5e0457f5b72e5691b82c02d9ef93071488c6a51411a8a19f61f57ab3d74",
    "rust/src/persistence/supporter_reconcile_lease_check.py": "1b45e746c6d566f18edb190cdbc57a2d0001ca4e5b117bd849cc71fe82123e34",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/models/SupporterReconcileWork.ts": "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
    "server/models/RevenueCatWebhookEvent.ts": "f58c3f4e8c196cafc17842611b0ee0b4e03e7206432e8fa720cba36ca1bbde66",
    "server/models/RevenueCatWebhookEventTarget.ts": "08ce2a42a105c7b3deeb09e19d4534293341f16efe57ce6965432d3977b9e379",
    "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "node_modules/sequelize/lib/dialects/postgres/query-generator.js": "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
}


# reject changes to the reviewed actual inputs and isolated implementation
def verify():
    for name, digest in PINS.items():
        with (ROOT / name).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == digest, name


# capture command diagnostics without launching an application runtime
def run(*command):
    return subprocess.check_output(
        [str(value) for value in command],
        cwd=ROOT,
        text=True,
        stderr=subprocess.STDOUT,
    )


# compare complete SQL and all actual source ordering before compiling each profile
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    source = run(NODE, ORACLE)
    assert source == run(NODE, ORACLE)
    assert source.endswith("Actual pending supporter recovery: 5 source cases\n")
    sql = {}
    # both installed model queries must match completely with only timestamp binding changed
    for line in source.splitlines():
        if line.startswith("SUPPORTER_RECOVERY_SQL\t"):
            _, label, statement, binds = line.split("\t")
            expected = json.loads(statement)
            assert json.loads(binds) == []
            clock = "'1970-01-01 00:00:00.100 +00:00'"
            assert expected.count(clock) == (2 if label == "works" else 1)
            expected = expected.replace(clock, "$1", 1).replace(clock, "$2", 1)
            sql[label] = expected
    assert set(sql) == {"works", "events"}
    text = MODULE.read_text()
    # check the exact frozen statement constants independently of the Rust test fixture
    for label, constant in (
        ("works", "DUE_RECONCILE_WORK_SQL"),
        ("events", "DUE_WEBHOOK_EVENT_SQL"),
    ):
        match = re.search(rf'const {constant}: &str = r#"(.*?)"#;', text)
        assert match and match[1] == sql[label], label
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-recovery."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod persistence {{
#[path = "{HERE}/supporter_reconcile_lease.rs"] pub mod supporter_reconcile_lease;
#[path = "{HERE}/revenuecat_webhook_processor.rs"] pub mod revenuecat_webhook_processor;
#[path = "{MODULE}"] pub mod supporter_pending_recovery;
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
        # verify the identical source under unoptimized and release profiles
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
                "supporter_pending_recovery::tests::",
                "--test-threads=1",
            )
            assert "test result: ok. 6 passed; 0 failed" in output, output
    verify()
    print(
        "Actual pending supporter recovery: 6 tests/profile, 5 source cases, 2 complete installed SQL selections"
    )


if __name__ == "__main__":
    check()
