#!/usr/bin/env python3
"""Compare the actual async RevenueCat webhook processor with its prepared Rust owner."""

import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "revenuecat_webhook_processor.rs"
TESTS = HERE / "revenuecat_webhook_processor_tests.rs"
ORACLE = HERE / "revenuecat_webhook_processor_node_oracle.cjs"
LEASE = HERE / "supporter_reconcile_lease.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/revenuecat_webhook_processor.rs": "c615707cfff539967aec5cc9ed9c1094c9d5fe134fbdce8587bb6e17586b176f",
    "rust/src/persistence/revenuecat_webhook_processor_tests.rs": "c44e2ff11e0049e912e803910fc91f9775b3a669e31f7ae0fd53ba2be71f40c1",
    "rust/src/persistence/revenuecat_webhook_processor_node_oracle.cjs": "62b0f84c07655358018a0f58b3194c954fb71f3d30b080fa24d1d115ecc7bde2",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "server/models/RevenueCatWebhookEvent.ts": "f58c3f4e8c196cafc17842611b0ee0b4e03e7206432e8fa720cba36ca1bbde66",
    "server/models/RevenueCatWebhookEventTarget.ts": "08ce2a42a105c7b3deeb09e19d4534293341f16efe57ce6965432d3977b9e379",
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


# reject drift in every actual source, dependency and tool
def verify():
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# retain deterministic command diagnostics
def run(*args):
    return subprocess.check_output(
        [str(arg) for arg in args], cwd=ROOT, text=True, stderr=subprocess.STDOUT
    )


# convert installed timestamp serialization into the exact millisecond bind
def normalized_bind(value):
    dates = {
        f"1970-01-01 00:00:00.{millis:03d} +00:00": millis
        for millis in [
            10,
            20,
            21,
            22,
            30,
            40,
            50,
            60,
            70,
            80,
            90,
            91,
            92,
            93,
            100,
            101,
            110,
            111,
        ]
    }
    dates.update(
        {
            "1970-01-01 00:00:31.000 +00:00": 31_000,
            "1970-01-01 00:00:32.000 +00:00": 32_000,
            "1970-01-01 00:00:33.000 +00:00": 33_000,
            "1970-01-01 00:00:34.000 +00:00": 34_000,
        }
    )
    return dates.get(value, value)


# prepare literal-only installed SELECT predicates in their generated order
def prepare_select(sql):
    values = []

    # replace each installed string literal with one typed prepared operand
    def replace(match):
        values.append(match.group(1))
        return f"${len(values)}"

    return re.sub(r"'([^']*)'", replace, sql), values


# derive every full SQL/bind row and exact source trace from the installed source
def actual_rows(output):
    traces = {}
    rows = []
    for line in output.splitlines():
        if line.startswith("REVENUECAT_PROCESSOR_TRACE\t"):
            _, label, raw_trace = line.split("\t")
            traces[label] = json.loads(raw_trace)
        elif line.startswith("REVENUECAT_PROCESSOR_SQL\t"):
            _, label, raw_sql, raw_binds = line.split("\t")
            sql = json.loads(raw_sql)
            binds = json.loads(raw_binds)
            # installed reads inline literals while the candidate prepares them
            if sql.startswith("SELECT"):
                assert binds == []
                sql, binds = prepare_select(sql)
            else:
                binds = [normalized_bind(value) for value in binds]
            rows.append((label, sql, binds))
    expected_traces = {
        "missing": ["event-read"],
        "succeeded": ["event-read"],
        "complete": [
            "event-read",
            "model",
            "event-update",
            "targets-read",
            "run:00000000-0000-4000-8000-000000000007",
            "work-read",
            "source-date",
            "model",
            "target-success",
            "count",
            "source-date",
            "model",
            "event-update",
        ],
        "unchanged-failure": [
            "event-read",
            "model",
            "event-update",
            "targets-read",
            "run:00000000-0000-4000-8000-000000000007",
            "model",
            "count",
            "source-now",
            "model",
            "event-update",
        ],
        "missing-work": [
            "event-read",
            "model",
            "event-update",
            "targets-read",
            "run:00000000-0000-4000-8000-000000000007",
            "work-read",
            "count",
            "source-now",
            "model",
            "event-update",
        ],
        "success-rejected": [
            "event-read",
            "model",
            "event-update",
            "targets-read",
            "run:00000000-0000-4000-8000-000000000007",
            "work-read",
            "source-date",
            "model",
            "target-success",
            "model",
            "target-failure",
            "count",
            "source-now",
            "model",
            "event-update",
        ],
        "failure-rejected": [
            "event-read",
            "model",
            "event-update",
            "targets-read",
            "run:00000000-0000-4000-8000-000000000007",
            "model",
            "target-failure",
        ],
        "target-order": [
            "event-read",
            "model",
            "event-update",
            "targets-read",
            "run:00000000-0000-4000-8000-000000000008",
            "work-read",
            "run:00000000-0000-4000-8000-000000000007",
            "work-read",
            "count",
            "source-now",
            "model",
            "event-update",
        ],
    }
    assert traces == expected_traces, traces
    assert len(rows) == 39, len(rows)
    assert output.endswith("Actual RevenueCat webhook processor: 8 source cases\n")
    return rows


# extract the candidate's full prepared SQL/bind evidence
def candidate_rows(output):
    rows = []
    for line in output.splitlines():
        if "REVENUECAT_PROCESSOR_SQL\t" in line:
            record = line[line.index("REVENUECAT_PROCESSOR_SQL") :]
            _, label, raw_sql, raw_binds = record.split("\t")
            rows.append((label, json.loads(raw_sql), json.loads(raw_binds)))
    return rows


# compile and compare the actual source without selecting any physical driver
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
        dir="/dev/shm", prefix="ferry-revenuecat-processor."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod persistence {{
#[path = "{LEASE}"] pub mod supporter_reconcile_lease;
#[path = "{MODULE}"] pub mod revenuecat_webhook_processor;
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
                "persistence::revenuecat_webhook_processor::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 4 passed; 0 failed" in output, output
            assert candidate_rows(output) == expected
    verify()
    print(
        "Actual RevenueCat webhook processor: 4 tests/profile, 8 source cases, 39 full installed SQL/bind comparisons"
    )


if __name__ == "__main__":
    check()
