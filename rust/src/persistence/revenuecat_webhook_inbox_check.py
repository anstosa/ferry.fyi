#!/usr/bin/env python3
"""Verify the actual RevenueCat inbox source and prepared Rust owner."""

import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "revenuecat_webhook_inbox.rs"
TESTS = HERE / "revenuecat_webhook_inbox_tests.rs"
ORACLE = HERE / "revenuecat_webhook_inbox_node_oracle.cjs"
REQUEST = HERE / "supporter_reconcile_request.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
PINS = {
    "rust/src/persistence/revenuecat_webhook_inbox.rs": "544d29bf7086cf2b1b479db333d3a68f8296de47921789138ee28e14f445e764",
    "rust/src/persistence/revenuecat_webhook_inbox_tests.rs": "fee4bbcf327ffe824f18b7cee9ef1c0a92afb5c4121dd13d76cc55b31cff4f96",
    "rust/src/persistence/revenuecat_webhook_inbox_node_oracle.cjs": "22ea8bd5a8a5da0f820a7bc07a5d10e4aca33493daf0f90b78f69f7ba5c3a1b9",
    "rust/src/persistence/supporter_reconcile_request.rs": "c4ba3a042c41e73cebe67cf5858af14246d21babde0521d31f512ad0f13c172c",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/jobs/revenuecat_event_reconciliation.rs": "d286f79492338c4588d2f80e1f9efacdd53aadbf80fcfabb91d542ef0ef4bb99",
    "rust/src/jobs/revenuecat_webhook_ingest.rs": "01753e032afd9e186951017ccc3e8bd90137d4c8f4fd73a620e3c133dc43d32e",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/models/RevenueCatWebhookEvent.ts": "f58c3f4e8c196cafc17842611b0ee0b4e03e7206432e8fa720cba36ca1bbde66",
    "server/models/RevenueCatWebhookEventTarget.ts": "08ce2a42a105c7b3deeb09e19d4534293341f16efe57ce6965432d3977b9e379",
    "server/models/SupporterCustomer.ts": "9a56de4efdbd56b242e41f3e1469b7c9868f43ba098b66e20a9ce3f5dbb087c9",
    "server/models/SupporterReconcileWork.ts": "ffaeace535b941519dc9aef9207a36e149058cb4324bf3c428e75c99ececc5b4",
    "server/migrations/20260823000100-create-supporter-billing.js": "d8ce97a7f35a24be3e8ede5ba74abee885f223803483a8faf0a0028d03544f55",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    "node_modules/sequelize/lib/dialects/postgres/query-generator.js": "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    "node_modules/sequelize/lib/utils.js": "0079dfc96818efa18ac346b7909b65f41a8f17bd259a558f78acf389ae8ec4ab",
    "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "/usr/bin/bwrap": "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


# reject source, schema, dependency, or tool drift
def verify_pins():
    # every reviewed source and tool must remain byte exact
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# retain complete diagnostics for any failed deterministic command
def run(*args, env=None):
    return subprocess.check_output(
        [str(arg) for arg in args],
        cwd=ROOT,
        env=env,
        text=True,
        stderr=subprocess.STDOUT,
    )


# execute one artifact with a read-only host and no network namespace
def isolated(*args):
    return run(
        BWRAP,
        "--unshare-net",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--tmpfs",
        "/tmp",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "NODE_ENV",
        "test",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        *args,
        env={**os.environ, "NODE_DISABLE_COMPILE_CACHE": "1", "NODE_ENV": "test"},
    )


# parse and validate all actual installed sequelize evidence
def actual_rows(output):
    rows = {}
    # retain only complete oracle statement records
    for line in output.splitlines():
        if not line.startswith("REVENUECAT_WEBHOOK_INBOX_SQL\t"):
            continue
        _, name, statement, raw_binds = line.split("\t")
        rows[name] = (statement, json.loads(raw_binds))
    assert list(rows) == [
        "event-find",
        "event-insert-source",
        "event-terminal-insert-source",
        "customer-find",
        "work-lock",
        "work-update",
        "target-insert-source",
    ]
    assert output.endswith("Actual RevenueCat webhook inbox: 6 source cases\n")
    event_find, event_find_binds = rows["event-find"]
    assert event_find_binds == []
    assert event_find == (
        'SELECT "appId", "attemptCount", "bodyHash", "environment", '
        '"errorCode", "eventId", "eventTimestamp", "eventType", '
        '"nextAttemptAt", "processedAt", "providerProjectKey", "status", '
        '"createdAt", "updatedAt" FROM "RevenueCatWebhookEvents" AS '
        '"RevenueCatWebhookEvent" WHERE "RevenueCatWebhookEvent"."eventId" '
        '= $1 AND "RevenueCatWebhookEvent"."providerProjectKey" = $2;'
    )
    pending_source, pending_binds = rows["event-insert-source"]
    assert pending_binds == []
    assert pending_source == (
        'INSERT INTO "RevenueCatWebhookEvents" ("appId","attemptCount",'
        '"bodyHash","environment","eventId","eventTimestamp","eventType",'
        '"nextAttemptAt","providerProjectKey","status","createdAt",'
        "\"updatedAt\") VALUES ('fixture-app',0,"
        "'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',"
        "'production','fixture-event','2026-11-25 12:00:00.000 +00:00',"
        "'RENEWAL','2026-11-25 12:00:00.001 +00:00',"
        "'revenuecat-primary','pending','2026-11-25 12:30:00.000 +00:00',"
        "'2026-11-25 12:30:00.000 +00:00')"
    )
    terminal_source, terminal_binds = rows["event-terminal-insert-source"]
    assert terminal_binds == []
    assert terminal_source == (
        'INSERT INTO "RevenueCatWebhookEvents" ("appId","attemptCount",'
        '"bodyHash","environment","eventId","eventTimestamp","eventType",'
        '"nextAttemptAt","processedAt","providerProjectKey","status",'
        '"createdAt","updatedAt") VALUES (\'fixture-app\',0,'
        "'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',"
        "'production','fixture-event','2026-11-25 12:00:00.000 +00:00',"
        "'RENEWAL','2026-11-25 12:00:00.001 +00:00',"
        "'2026-11-25 12:00:00.002 +00:00','revenuecat-primary','succeeded',"
        "'2026-11-25 12:30:00.000 +00:00',"
        "'2026-11-25 12:30:00.000 +00:00')"
    )
    customer_find, customer_binds = rows["customer-find"]
    assert customer_binds == []
    assert customer_find == (
        'SELECT "adsEnabled", "detachedAt", "id", '
        '"runtimeProjectionGeneration", "subject", "createdAt", "updatedAt" '
        'FROM "SupporterCustomers" AS "SupporterCustomer" WHERE '
        '"SupporterCustomer"."id" = $1;'
    )
    work_lock, work_lock_binds = rows["work-lock"]
    assert work_lock_binds == []
    assert work_lock.endswith(" FOR UPDATE;")
    work_update, work_update_binds = rows["work-update"]
    assert work_update == (
        'UPDATE "SupporterReconcileWorks" SET "nextAttemptAt"=$1,'
        '"requestedAt"=$2,"requestedGeneration"=$3,"state"=$4,'
        '"updatedAt"=$5 WHERE "customerId" = $6 AND "environment" = $7 '
        'AND "providerProjectKey" = $8'
    )
    assert work_update_binds == [
        "2026-11-25 12:00:00.003 +00:00",
        "2026-11-25 12:00:00.004 +00:00",
        "9007199254740994",
        "pending",
        "2026-11-25 12:31:00.000 +00:00",
        "00000000-0000-4000-8000-000000000009",
        "production",
        "revenuecat-primary",
    ]
    target_source, target_binds = rows["target-insert-source"]
    assert target_source == (
        'INSERT INTO "RevenueCatWebhookEventTargets" ("customerId",'
        '"environment","eventId","providerProjectKey","requiredGeneration",'
        '"status","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8) '
        'RETURNING "completedAt","customerId","environment","errorCode",'
        '"eventId","providerProjectKey","requiredGeneration","status",'
        '"createdAt","updatedAt";'
    )
    assert target_binds == [
        "00000000-0000-4000-8000-000000000009",
        "production",
        "fixture-event",
        "revenuecat-primary",
        "9007199254740994",
        "pending",
        "2026-11-25 12:32:00.000 +00:00",
        "2026-11-25 12:32:00.000 +00:00",
    ]
    pending_candidate = (
        'INSERT INTO "RevenueCatWebhookEvents" ("appId","attemptCount",'
        '"bodyHash","environment","eventId","eventTimestamp","eventType",'
        '"nextAttemptAt","providerProjectKey","status","createdAt",'
        '"updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) '
        'ON CONFLICT ("providerProjectKey","eventId") DO NOTHING;'
    )
    terminal_candidate = (
        'INSERT INTO "RevenueCatWebhookEvents" ("appId","attemptCount",'
        '"bodyHash","environment","eventId","eventTimestamp","eventType",'
        '"nextAttemptAt","processedAt","providerProjectKey","status",'
        '"createdAt","updatedAt") VALUES '
        "($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT "
        '("providerProjectKey","eventId") DO NOTHING;'
    )
    return [
        (
            "event-find",
            event_find,
            "fixture-event,revenuecat-primary",
        ),
        (
            "event-insert",
            pending_candidate,
            "fixture-app,0,"
            + "a" * 64
            + ",production,fixture-event,1795608000000,RENEWAL,100,"
            "revenuecat-primary,pending,700,700",
        ),
        (
            "event-terminal-insert",
            terminal_candidate,
            "fixture-app,0,"
            + "a" * 64
            + ",production,fixture-event,1795608000000,RENEWAL,100,200,"
            "revenuecat-primary,succeeded,700,700",
        ),
        (
            "customer-find",
            customer_find,
            "00000000-0000-4000-8000-000000000009",
        ),
        (
            "target-insert",
            target_source,
            (
                "00000000-0000-4000-8000-000000000009,production,fixture-event,"
                "revenuecat-primary,9007199254740994,pending,600,600"
            ),
        ),
    ]


# extract complete prepared evidence emitted by the Rust fixture
def candidate_rows(output):
    rows = []
    # test harness prefixes the first captured line with its test name
    for line in output.splitlines():
        if "REVENUECAT_WEBHOOK_INBOX_SQL\t" not in line:
            continue
        record = line[line.index("REVENUECAT_WEBHOOK_INBOX_SQL") :]
        _, name, statement, binds = record.split("\t")
        rows.append((name, statement, binds))
    return rows


# compile the held Rust owner without selecting a physical runtime
def check():
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = isolated(NODE, ORACLE)
    assert observed == isolated(NODE, ORACLE)
    expected = actual_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-revenuecat-webhook-inbox."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod jobs {{
#[path = "{SRC}/jobs/revenuecat_event_reconciliation.rs"] pub mod revenuecat_event_reconciliation;
#[path = "{SRC}/jobs/revenuecat_webhook_ingest.rs"] pub mod revenuecat_webhook_ingest;
}}
mod persistence {{
#[path = "{REQUEST}"] pub mod supporter_reconcile_request;
#[path = "{MODULE}"] pub mod revenuecat_webhook_inbox;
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
        # prove behavior under both debug and optimized compilation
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
            output = isolated(
                binary,
                "persistence::revenuecat_webhook_inbox::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 16 passed; 0 failed" in output, output
            assert candidate_rows(output) == expected
    verify_pins()
    print(
        "Actual RevenueCat webhook inbox: 16 tests/profile, 6 actual source "
        "cases, 7 installed SQL statements/binds, 5 complete prepared "
        "comparisons, retained task/uncertainty evidence"
    )


# execute only when selected as the frozen checker
if __name__ == "__main__":
    check()
