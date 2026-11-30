#!/usr/bin/env python3
"""Verify actual reconcile-request source, SQL, and retained transaction custody."""

import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_reconcile_request.rs"
TESTS = HERE / "supporter_reconcile_request_tests.rs"
ORACLE = HERE / "supporter_reconcile_request_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_reconcile_request.rs": "c4ba3a042c41e73cebe67cf5858af14246d21babde0521d31f512ad0f13c172c",
    "rust/src/persistence/supporter_reconcile_request_tests.rs": "07d3b0acf8da29bd19a824a252039dabb5a78d9bcf35d309f35cc686d45e44b9",
    "rust/src/persistence/supporter_reconcile_request_node_oracle.cjs": "2f460577ee44eebaee607287108c58fe796a81fd867d85046ac7a41ae98da45d",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/models/SupporterReconcileWork.ts": "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
    "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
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


# reject source, schema, dependency, or tool drift
def verify_pins():
    # every reviewed source and tool must remain byte exact
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# retain complete diagnostics for any failed deterministic command
def run(*args):
    return subprocess.check_output(
        [str(arg) for arg in args],
        cwd=ROOT,
        text=True,
        stderr=subprocess.STDOUT,
    )


# validate actual installed sequelize evidence and return candidate statement rows
def expected_rows(output):
    rows = {}
    # retain only complete source-statement evidence rows
    for line in output.splitlines():
        # ignore the bounded source-case summary
        if not line.startswith("SUPPORTER_RECONCILE_REQUEST_SQL\t"):
            continue
        _, name, statement, raw_binds = line.split("\t")
        rows[name] = (statement, json.loads(raw_binds))
    assert list(rows) == ["find", "insert-source", "lock", "update"]
    assert output.endswith("Actual supporter reconcile request: 11 source cases\n")
    find, find_binds = rows["find"]
    assert find_binds == []
    lock, lock_binds = rows["lock"]
    assert lock_binds == []
    assert lock == find[:-1] + " FOR UPDATE;"
    insert, insert_binds = rows["insert-source"]
    assert insert_binds == []
    assert insert == (
        'INSERT INTO "SupporterReconcileWorks" ("attemptCount",'
        '"claimedGeneration","completedGeneration","customerId",'
        '"environment","nextAttemptAt","providerProjectKey",'
        '"requestedGeneration","state","createdAt","updatedAt") VALUES '
        "(0,'0','0','00000000-0000-4000-8000-000000000007','production',"
        "'2026-11-25 12:00:00.000 +00:00','fixture-project','0','idle',"
        "'2026-11-25 12:30:00.000 +00:00','2026-11-25 12:30:00.000 +00:00')"
    )
    update, update_binds = rows["update"]
    assert update == (
        'UPDATE "SupporterReconcileWorks" SET "errorCode"=$1,'
        '"nextAttemptAt"=$2,"requestedAt"=$3,"requestedGeneration"=$4,'
        '"state"=$5,"updatedAt"=$6 WHERE "customerId" = $7 AND '
        '"environment" = $8 AND "providerProjectKey" = $9'
    )
    assert update_binds == [
        None,
        "2026-11-25 12:00:00.002 +00:00",
        "2026-11-25 12:00:00.003 +00:00",
        "9007199254740994",
        "pending",
        "2026-11-25 12:34:56.789 +00:00",
        "00000000-0000-4000-8000-000000000007",
        "production",
        "fixture-project",
    ]
    candidate_insert = (
        'INSERT INTO "SupporterReconcileWorks" ("attemptCount",'
        '"claimedGeneration","completedGeneration","customerId",'
        '"environment","nextAttemptAt","providerProjectKey",'
        '"requestedGeneration","state","createdAt","updatedAt") VALUES '
        "($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT "
        '("customerId","providerProjectKey","environment") DO NOTHING;'
    )
    return [
        (
            "SUPPORTER_RECONCILE_REQUEST_SQL\tfind\t"
            + find
            + "\t00000000-0000-4000-8000-000000000007,production,fixture-project"
        ),
        (
            "SUPPORTER_RECONCILE_REQUEST_SQL\tinsert\t"
            + candidate_insert
            + "\t0,0,0,00000000-0000-4000-8000-000000000007,production,100,"
            "fixture-project,0,idle,500,500"
        ),
        (
            "SUPPORTER_RECONCILE_REQUEST_SQL\tlock\t"
            + lock
            + "\t00000000-0000-4000-8000-000000000007,production,fixture-project"
        ),
        (
            "SUPPORTER_RECONCILE_REQUEST_SQL\tupdate\t"
            + update
            + "\tnull,200,300,9007199254740994,pending,400,"
            "00000000-0000-4000-8000-000000000007,production,fixture-project"
        ),
    ]


# compile the held rust owner without selecting a physical runtime
def check():
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    assert observed == run(NODE, ORACLE)
    expected = expected_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-reconcile-request."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod persistence {{
#[path = "{MODULE}"] pub mod supporter_reconcile_request;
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
        # prove both debug and optimized candidate behavior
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
                "supporter_reconcile_request::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 14 passed; 0 failed" in output, output
            # retain only complete rust statement evidence rows
            actual = [
                line[line.index("SUPPORTER_RECONCILE_REQUEST_SQL") :]
                for line in output.splitlines()
                if "SUPPORTER_RECONCILE_REQUEST_SQL" in line
            ]
            assert actual == expected, (actual, expected)
    verify_pins()
    print(
        "Actual supporter reconcile request: 14 tests/profile, 11 actual source "
        "cases, 4 complete SQL statements/binds, retained drop/uncertainty evidence"
    )


# execute only when selected as the checker entry point
if __name__ == "__main__":
    check()
