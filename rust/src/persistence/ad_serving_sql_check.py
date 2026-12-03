#!/usr/bin/env python3
"""Compare actual ad serving find-or-create source and installed prepared SQL."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "ad_serving_sql.rs"
TESTS = HERE / "ad_serving_sql_tests.rs"
ORACLE = HERE / "ad_serving_sql_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/ad_serving_sql.rs": "35a463c401e1b636ba0c8988536f197d6efd990952b6cc75b964574427139e95",
    "rust/src/persistence/ad_serving_sql_tests.rs": "8343daa487a8b2230b38dc8556f3d76601f17885e593402e456dfe8f79c9e329",
    "rust/src/persistence/ad_serving_sql_node_oracle.cjs": "16ecbd69872342351dfc94960f92b6b2e727f43d469a1c16ee05804fe38bf136",
    "rust/src/persistence/ad_exposure_issue.rs": "88bf4274ac66e2a72c967cc1245f350cec5ce980becb2b6c24a375a3928d970f",
    "rust/src/persistence/ad_exposure_issue_tests.rs": "eb6d528b28adb371a3b85e32dcff7ce3c012459249ae243789f2c78a51220ff8",
    "rust/src/persistence/ad_exposure_issue_check.py": "51d4d697e0ede77d9ab96c90cd8f17dbe1bcae1675d26222f60936f27c73d5dd",
    "rust/src/persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    "rust/src/contract/generated_ads.rs": "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "server/services/public/adTracking.ts": "889470730c366ffabc727e5d1664465ad70041cd3befaa916265e899f9079c2b",
    "server/models/AdPlacement.ts": "74cd56f2fe4292110993d5dabc82ff68db97f11cc66a7a71e8e5a9cefa9d2f96",
    "server/models/SiteControl.ts": "88c74d172e9eff25bdc77a6edcd4493cdcf451998b4395575cc3495b1e705df1",
    "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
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

    literal_values = {
        "placement": [
            "''",
            "'7'",
            "''",
            "''",
            "'3'",
            "false",
            "''",
            "'schedule--3--7'",
            "'schedule'",
            "''",
            "'1970-01-01 00:00:00.123 +00:00'",
            "'1970-01-01 00:00:00.123 +00:00'",
        ],
        "site": [
            "false",
            "'{}'",
            "'public'",
            "true",
            "true",
            "false",
            "''",
            "'1970-01-01 00:00:00.123 +00:00'",
            "'1970-01-01 00:00:00.123 +00:00'",
        ],
    }
    rows = []
    for line in output.splitlines():
        if line.startswith("AD_SERVING_CREATE_SQL\t"):
            _, label, raw_sql, raw_binds = line.split("\t")
            sql = json.loads(raw_sql)
            assert json.loads(raw_binds) == []
            if label.endswith("-select"):
                key = "schedule--3--7" if label == "placement-select" else "public"
                assert sql.count(f"'{key}'") == 1
                rows.append((label, sql.replace(f"'{key}'", "$1"), [key]))
                continue
            prefix, raw_values = sql.split(" VALUES ")
            values = literal_values[label]
            assert raw_values == "(" + ",".join(values) + ")"
            columns = prefix.split(" (", 1)[1][:-1]
            assert len(columns.split(",")) == len(values)
            sql = (
                prefix
                + " VALUES ("
                + ",".join(f"${index}" for index in range(1, len(values) + 1))
                + ') ON CONFLICT ("key") DO NOTHING RETURNING '
                + columns
                + ";"
            )
            binds = [
                123
                if "1970-01-01" in value
                else (value == "true" if value in {"true", "false"} else value[1:-1])
                for value in values
            ]
            rows.append((label, sql, binds))
    assert len(rows) == 4
    assert output.endswith("Actual ad serving SQL: 8 source cases\n")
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
        dir="/dev/shm", prefix="ferry-ad-serving-sql."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_ads.rs"] pub mod generated_ads; }}
mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
mod persistence {{
#[path = "{HERE}/ad_exposure_issue.rs"] pub mod ad_exposure_issue;
#[path = "{HERE}/keyed_find_or_create.rs"] pub mod keyed_find_or_create;
#[path = "{MODULE}"] pub mod ad_serving_sql;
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
                "ad_serving_sql::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 6 passed; 0 failed" in output, output
            import json

            rows = []
            for line in output.splitlines():
                if "AD_SERVING_CREATE_SQL\t" in line:
                    _, label, sql, binds = line[
                        line.index("AD_SERVING_CREATE_SQL") :
                    ].split("\t")
                    rows.append((label, json.loads(sql), json.loads(binds)))
            assert rows == expected, (rows, expected)
    verify()
    print(
        "Actual ad serving SQL: 6 tests/profile, 8 actual source cases, 4 full prepared SQL/bind comparisons"
    )


if __name__ == "__main__":
    check()
