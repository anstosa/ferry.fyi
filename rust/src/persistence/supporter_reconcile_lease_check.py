#!/usr/bin/env python3
"""Compare the actual supporter reconcile lease, failure and run sequencing in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_reconcile_lease.rs"
TESTS = HERE / "supporter_reconcile_lease_tests.rs"
ORACLE = HERE / "supporter_reconcile_lease_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_reconcile_lease_tests.rs": "835cb5e0457f5b72e5691b82c02d9ef93071488c6a51411a8a19f61f57ab3d74",
    "rust/src/persistence/supporter_reconcile_lease_node_oracle.cjs": "db01f652374c756e3b2ec10d3477749943801c6d0f956470552ae2be42f38ae6",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/models/SupporterReconcileWork.ts": "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
    "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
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


# convert installed SQL literals to typed prepared operands without changing structure
def expected_rows(output):
    import json

    rows = []
    scope = ["00000000-0000-4000-8000-000000000007", "production", "project"]
    dates = {
        "1970-01-01 00:00:00.000 +00:00": 0,
        "1970-01-01 00:00:00.123 +00:00": 123,
        "1970-01-01 00:01:00.000 +00:00": 60000,
        "1970-01-01 00:00:31.000 +00:00": 31000,
    }
    for line in output.splitlines():
        if line.startswith("SUPPORTER_LEASE_SQL\t"):
            _, label, raw_sql, raw_binds = line.split("\t")
            sql = json.loads(raw_sql)
            binds = json.loads(raw_binds)
            _, kind = label.split(":")
            if kind == "lock":
                assert binds == []
                for index, literal in enumerate(scope, 1):
                    assert sql.count(f"'{literal}'") == 1
                    sql = sql.replace(f"'{literal}'", f"${index}")
                binds = scope
            else:
                assert kind in {"update", "failure"}
                binds = [dates.get(value, value) for value in binds]
            rows.append((label, sql, binds))
    assert len(rows) == 5
    assert output.endswith("Actual supporter reconcile lease: 9 source cases\n")
    return rows


# compile real sources without selecting a physical driver
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    assert observed == run(NODE, ORACLE)
    expected = expected_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-lease."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
#[path = "{MODULE}"] mod supporter_reconcile_lease;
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
                "supporter_reconcile_lease::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 7 passed; 0 failed" in output, output
            import json

            rows = []
            for line in output.splitlines():
                if "SUPPORTER_LEASE_SQL\t" in line:
                    _, label, sql, binds = line[
                        line.index("SUPPORTER_LEASE_SQL") :
                    ].split("\t")
                    rows.append((label, json.loads(sql), json.loads(binds)))
            assert rows == expected, (rows, expected)
    verify()
    print(
        "Actual supporter reconcile lease: 7 tests/profile, 9 actual source cases, 5 full installed SQL/bind comparisons"
    )


if __name__ == "__main__":
    check()
