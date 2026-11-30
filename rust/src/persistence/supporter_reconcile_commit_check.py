#!/usr/bin/env python3
"""Compare the actual fenced supporter commit and its prepared Rust owner."""

import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_reconcile_commit.rs"
TESTS = HERE / "supporter_reconcile_commit_tests.rs"
ORACLE = HERE / "supporter_reconcile_commit_node_oracle.cjs"
PROJECTION = HERE / "supporter_reconcile_projection.rs"
LEASE = HERE / "supporter_reconcile_lease.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_reconcile_commit.rs": "57a7ca0005d001fe18855627a7b6d61e042ca1d1709685820a2157358ba389fa",
    "rust/src/persistence/supporter_reconcile_commit_tests.rs": "78532a8ce528f75e3177612b1ec80d70126ad603f68f41f7a297d3a12764acb2",
    "rust/src/persistence/supporter_reconcile_commit_node_oracle.cjs": "368f60f36cf32261a7e5dd3928c4d3dc93110ae07517779f2b2a371a40c4ab43",
    "rust/src/persistence/supporter_reconcile_projection.rs": "170b913eb169540d4aa532da579520917c439e7e07deb7d72ffd378c93d54c32",
    "rust/src/persistence/supporter_reconcile_projection_tests.rs": "74f21698ca22707924c9d848829673021a5991f4929eed5cb7f6990fdec91288",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/models/SupporterCustomer.ts": "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    "server/models/SupporterReconcileWork.ts": "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
    "server/models/SupporterSubscription.ts": "11c919ae551fdb178abbcd30694f4a837aff547cc59b7f3c951c8a342fb684c0",
    "server/models/SupporterEntitlement.ts": "a07c779b6e4598283a0c6745218bf1efd4d00c8dae6e7c068514308320186275",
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


# reject drift in the actual source, helpers and toolchain
def verify():
    # hash every frozen dependency
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# retain deterministic command diagnostics
def run(*args):
    return subprocess.check_output(
        [str(arg) for arg in args], cwd=ROOT, text=True, stderr=subprocess.STDOUT
    )


# convert one installed timestamp into its exact millisecond bind
def normalized_bind(value):
    dates = {
        "1970-01-01 00:00:00.000 +00:00": 0,
        "1970-01-01 00:00:00.042 +00:00": 42,
        "1970-01-01 00:00:00.100 +00:00": 100,
        "1970-01-01 00:00:00.123 +00:00": 123,
        "1970-01-01 00:00:00.300 +00:00": 300,
    }
    return dates.get(value, value)


# replace installed predicate literals with the candidate's prepared operands
def normalized_scope(sql, values):
    binds = []
    # preserve predicate and bind order exactly
    for index, value in enumerate(values, 1):
        literal = f"'{value}'"
        assert sql.count(literal) == 1, (sql, literal)
        sql = sql.replace(literal, f"${index}")
        binds.append(value)
    return sql, binds


# convert the installed one-row bulk literal into the exact prepared tuple
def normalized_bulk(sql):
    prefix, remainder = sql.split(" VALUES (", 1)
    values, suffix = remainder.split(") RETURNING ", 1)
    tokens = values.split(",")
    binds = []
    # fixture literals contain no commas or SQL escape sequences
    for token in tokens:
        # retain SQL null identity
        if token == "NULL":
            value = None
        # retain the fixture boolean
        elif token == "true":
            value = True
        # decode one installed quoted literal
        else:
            assert token.startswith("'") and token.endswith("'"), token
            value = normalized_bind(token[1:-1])
        binds.append(value)
    placeholders = ",".join(f"${index}" for index in range(1, len(binds) + 1))
    return f"{prefix} VALUES ({placeholders}) RETURNING {suffix}", binds


# derive complete prepared rows and traces from the actual installed source
def actual_rows(output):
    customer = "00000000-0000-4000-8000-000000000007"
    scopes = {
        "customer": [customer],
        "work": [customer, "production", "project"],
        "sources": [customer, "production", "project"],
        "delete": [customer, "production", "project"],
        "entitlement": [
            customer,
            "ferry_fyi_supporter",
            "production",
            "project",
        ],
    }
    expected_traces = {
        "changed": [
            "begin",
            "customer",
            "work",
            "sources",
            "delete",
            "model",
            "bulk",
            "clock",
            "entitlement",
            "model",
            "upsert",
            "model",
            "revision",
            "model",
            "complete",
            "commit",
        ],
        "unchanged": [
            "begin",
            "customer",
            "work",
            "sources",
            "delete",
            "model",
            "bulk",
            "clock",
            "entitlement",
            "model",
            "upsert",
            "model",
            "complete",
            "commit",
        ],
        "empty": [
            "begin",
            "customer",
            "work",
            "sources",
            "delete",
            "clock",
            "entitlement",
            "model",
            "upsert",
            "model",
            "revision",
            "model",
            "complete",
            "commit",
        ],
    }
    rows = []
    traces = {}
    # parse only the oracle's explicit evidence records
    for line in output.splitlines():
        # retain trace evidence separately
        if line.startswith("SUPPORTER_COMMIT_TRACE\t"):
            _, label, raw_trace = line.split("\t")
            traces[label] = json.loads(raw_trace)
        elif line.startswith("SUPPORTER_COMMIT_SQL\t"):
            _, label, raw_sql, raw_binds = line.split("\t")
            sql = json.loads(raw_sql)
            binds = json.loads(raw_binds)
            _, kind = label.split(":")
            # prepare installed predicate literals
            if kind in scopes:
                assert binds == []
                sql, binds = normalized_scope(sql, scopes[kind])
            # prepare the installed bulk tuple
            elif kind == "bulk":
                assert binds == []
                sql, binds = normalized_bulk(sql)
            # normalize already prepared mutation binds
            else:
                assert kind in {"upsert", "revision", "complete"}
                binds = [normalized_bind(value) for value in binds]
            rows.append((label, sql, binds))
    assert traces == expected_traces, traces
    assert len(rows) == 25, len(rows)
    assert output.endswith("Actual supporter reconcile commit: 4 source cases\n")
    return rows


# extract prepared evidence emitted by the Rust fixture
def candidate_rows(output):
    rows = []
    # test harness prefixes the first captured line with its test name
    for line in output.splitlines():
        # retain only explicit candidate evidence
        if "SUPPORTER_COMMIT_SQL\t" in line:
            record = line[line.index("SUPPORTER_COMMIT_SQL") :]
            _, label, raw_sql, raw_binds = record.split("\t")
            rows.append((label, json.loads(raw_sql), json.loads(raw_binds)))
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
    expected = actual_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-commit."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod persistence {{
#[path = "{PROJECTION}"] pub mod supporter_reconcile_projection;
#[path = "{LEASE}"] pub mod supporter_reconcile_lease;
#[path = "{MODULE}"] pub mod supporter_reconcile_commit;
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
        # verify both behavior-sensitive compiler profiles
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
                "persistence::supporter_reconcile_commit::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 13 passed; 0 failed" in output, output
            assert candidate_rows(output) == expected
    verify()
    print(
        "Actual supporter reconcile commit: 13 tests/profile, 4 actual source cases, 25 full installed SQL/bind comparisons"
    )


# run only as the standalone frozen checker
if __name__ == "__main__":
    check()
