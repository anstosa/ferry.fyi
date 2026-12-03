#!/usr/bin/env python3
"""Verify actual supporter customer admission source, SQL, and retained transaction custody."""

import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_customer_admission.rs"
TESTS = HERE / "supporter_customer_admission_tests.rs"
ORACLE = HERE / "supporter_customer_admission_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_customer_admission.rs": "d876918ac5e0fb9670e0467f6187a91b9e086d48c7821f2d7f458a7a72aaae4a",
    "rust/src/persistence/supporter_customer_admission_tests.rs": "58cbfa45666c2b8aa8b6915bc132ff513839278c48ed1ab800963a4654fd83c9",
    "rust/src/persistence/supporter_customer_admission_node_oracle.cjs": "05b3183684bef9f155a7fccc902fea358868e56765ead4d1776dbad01b9c4d49",
    "rust/src/persistence/account_deletion_supporter_sql.rs": "8aec8684770889e658e1acbb6cfe801db2eedf132b2322dea2544e48dd3ef547",
    "rust/src/persistence/admin_session_revocation_sql.rs": "5752084a291bbcb7ce9f06724908cb0ed4443a5ac20e2aacbd4624dc13c9002f",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/http/application_revocation.rs": "f29343c987ddb7aeea08caafdf39cabca304c166c96a4b9dd156a2377578b2c1",
    "rust/src/http/js_safe_integer.rs": "ffd0e50ec468184373900f0169de8b2e17d3bd84c03416469765b01d09e86951",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/lib/admin/sessionRevocation.ts": "d3c50581ab3d1dac86db96469309c2519c71367896d9af8a764576e311c1a5f8",
    "server/models/SupporterCustomer.ts": "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    "server/models/AdminSessionRevocation.ts": "5137d744f838853b1b5a914ba98637ebae0abed401b4a7b41e7690bb6af0f5d8",
    "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    "server/migrations/20260724000500-create-admin-session-revocations.js": "0bdb483385531e7b77846ba3751d851776c89925b8a1a226903ff6c540b33757",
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


# map actual installed Sequelize statements to reviewed prepared Rust statements
def expected_rows(output):
    rows = {}
    # retain only complete source-statement evidence rows
    for line in output.splitlines():
        # ignore the final bounded source-case summary
        if not line.startswith("SUPPORTER_ADMISSION_SQL\t"):
            continue
        _, name, statement, raw_binds = line.split("\t")
        rows[name] = (statement, json.loads(raw_binds))
    assert list(rows) == ["lock", "revocation", "customer", "insert"]
    assert output.endswith("Actual supporter customer admission: 6 source cases\n")
    lock, lock_binds = rows["lock"]
    assert lock == "SELECT pg_advisory_xact_lock(-1350565921, -1918040788)"
    assert lock_binds == []
    revocation, revocation_binds = rows["revocation"]
    digest = "af7fffdf8dad052c68f1146ee9d02141163a9e0e82cd0c6c38a647af305d29d7"
    assert revocation_binds == []
    assert revocation == (
        'SELECT "expiresAt", "revokedAfter", "subjectHash", "createdAt", '
        '"updatedAt" FROM "AdminSessionRevocations" AS "AdminSessionRevocation" '
        'WHERE "AdminSessionRevocation"."subjectHash" = \'' + digest + "' FOR UPDATE;"
    )
    customer, customer_binds = rows["customer"]
    assert customer_binds == []
    assert customer.count("'fixture-subject'") == 1
    customer = customer.replace("'fixture-subject'", "$1")
    insert, insert_binds = rows["insert"]
    assert insert == (
        'INSERT INTO "SupporterCustomers" ("adsEnabled","id",'
        '"runtimeProjectionGeneration","subject","createdAt","updatedAt") '
        'VALUES ($1,$2,$3,$4,$5,$6) RETURNING "adsEnabled","detachedAt",'
        '"id","runtimeProjectionGeneration","subject","createdAt","updatedAt";'
    )
    assert insert_binds == [
        False,
        "00000000-0000-4000-8000-000000000009",
        "0",
        "fixture-subject",
        "2026-11-25 12:34:56.789 +00:00",
        "2026-11-25 12:34:56.789 +00:00",
    ]
    return [
        (
            "SUPPORTER_ADMISSION_SQL\tlock\tSELECT pg_advisory_xact_lock"
            "($1::integer, $2::integer);\t-1350565921,-1918040788"
        ),
        (
            'SUPPORTER_ADMISSION_SQL\trevocation\tSELECT "expiresAt", '
            '"revokedAfter" FROM "AdminSessionRevocations" WHERE '
            '"subjectHash" = $1 FOR UPDATE;\t' + digest
        ),
        ("SUPPORTER_ADMISSION_SQL\tcustomer\t" + customer + "\tfixture-subject"),
        (
            "SUPPORTER_ADMISSION_SQL\tinsert\t"
            + insert
            + "\tfalse,00000000-0000-4000-8000-000000000009,0,"
            "fixture-subject,1795610096789,1795610096789"
        ),
    ]


# compile the held Rust owner without selecting a physical runtime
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
        dir="/dev/shm", prefix="ferry-supporter-admission."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![allow(dead_code)]
#![forbid(unsafe_code)]
#![expect(clippy::duplicate_mod, reason = "pinned owners independently include the accepted JS whitespace helper")]
mod http {{
#[path = "{SRC}/http/js_safe_integer.rs"] pub mod js_safe_integer;
#[path = "{SRC}/http/application_revocation.rs"] pub mod application_revocation;
}}
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
mod persistence {{
#[path = "{HERE}/account_deletion_supporter_sql.rs"] pub mod account_deletion_supporter_sql;
#[path = "{HERE}/admin_session_revocation_sql.rs"] pub mod admin_session_revocation_sql;
#[path = "{HERE}/supporter_runtime_read.rs"] pub mod supporter_runtime_read;
#[path = "{MODULE}"] pub mod supporter_customer_admission;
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
                "supporter_customer_admission::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 9 passed; 0 failed" in output, output
            # retain only complete Rust statement evidence rows
            actual = [
                line[line.index("SUPPORTER_ADMISSION_SQL") :]
                for line in output.splitlines()
                if "SUPPORTER_ADMISSION_SQL" in line
            ]
            assert actual == expected, (actual, expected)
    verify_pins()
    print(
        "Actual supporter customer admission: 9 tests/profile, 6 actual source "
        "cases, 4 complete SQL statements/binds, retained drop/uncertainty evidence"
    )


# execute only when selected as the checker entry point
if __name__ == "__main__":
    check()
