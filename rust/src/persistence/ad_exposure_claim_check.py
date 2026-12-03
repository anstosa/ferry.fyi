#!/usr/bin/env python3
"""Compare the actual ad event accounting source and prepared SQL in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "ad_exposure_claim.rs"
TESTS = HERE / "ad_exposure_claim_tests.rs"
ORACLE = HERE / "ad_exposure_claim_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    "rust/src/persistence/ad_exposure_claim.rs": "39f31a822d421762433f5f27f38010dd73f27cb8ae4507ef07a518a65beaed45",
    "rust/src/persistence/ad_exposure_claim_tests.rs": "c40436e59adc6aa468f0f188fc17d59923cc60ba15b722182ecbf2e6dda9ea39",
    "rust/src/persistence/ad_exposure_claim_node_oracle.cjs": "d8c3ad2e6d3be0aecc05c4896e095b31c9f3214db7a155292b0076566f36f339",
    "server/services/public/adTracking.ts": "889470730c366ffabc727e5d1664465ad70041cd3befaa916265e899f9079c2b",
    "server/models/AdMeasurementExposure.ts": "3459219c09aab02976432e58aa537cb6ee42aff4cd7c4b14faf83588808b875e",
    "server/models/AdCampaign.ts": "f4dc3012ccf736e991be28be25eddd17653e83e9370c253be390504c44f30799",
    "server/migrations/20260820000100-create-ad-placement-hourly-metrics.js": "b50b4837d1009da0a655d36961bcb799157866ec37c1e1eb6a34976fd247474c",
    "server/migrations/20260804000200-create-ad-tracking.js": "32e04678ed36b814fb104889dabcd0bf9ae4759f5e559ada4318826f02ee1d7d",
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


# convert installed SQL literals to typed prepared operands without changing structure
def expected_rows(output):
    import json

    rows = []
    hash_value = "0123456789abcdef" * 4
    campaign_id = "00000000-0000-4000-8000-000000000007"
    for line in output.splitlines():
        if line.startswith("AD_CLAIM_SQL\t"):
            _, label, raw_sql, raw_binds = line.split("\t")
            sql = json.loads(raw_sql)
            binds = json.loads(raw_binds)
            _, kind = label.split(":")
            if kind == "lock":
                assert binds == []
                for index, literal in enumerate(
                    ["1970-01-01 00:00:00.000 +00:00", hash_value], 1
                ):
                    assert sql.count(f"'{literal}'") == 1
                    sql = sql.replace(f"'{literal}'", f"${index}")
                binds = [0, hash_value]
            elif kind in {"placement", "campaign"}:
                keys = (
                    ["businessDate", "businessHour", "placementKey"]
                    if kind == "placement"
                    else [
                        "businessDate",
                        "campaignId",
                        "opportunity",
                        "served",
                        "viewable",
                        "click",
                    ]
                )
                assert set(binds) == set(keys)
                for index, key in enumerate(keys, 1):
                    sql = sql.replace(f":{key}", f"${index}")
                binds = [binds[key] for key in keys]
            elif kind == "update":
                assert binds[-2:] == ["1970-01-01 00:00:00.123 +00:00", hash_value]
                assert all(value is True for value in binds[:-2])
                binds[-2] = 123
            elif kind == "destination":
                assert binds == [] and sql.count(f"'{campaign_id}'") == 1
                sql = sql.replace(f"'{campaign_id}'", "$1")
                binds = [campaign_id]
            else:
                raise RuntimeError(label)
            rows.append((label, sql, binds))
    assert len(rows) == 20, len(rows)
    assert output.endswith("Actual ad event accounting: source observations passed\n")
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
        dir="/dev/shm", prefix="ferry-ad-claim."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
#[path = "{MODULE}"] mod ad_exposure_claim;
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
                "ad_exposure_claim::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 8 passed; 0 failed" in output, output
            import json

            rows = []
            for line in output.splitlines():
                if "AD_CLAIM_SQL\t" in line:
                    _, label, sql, binds = line[line.index("AD_CLAIM_SQL") :].split(
                        "\t"
                    )
                    rows.append((label, json.loads(sql), json.loads(binds)))
            assert rows == expected, (rows, expected)
    verify()
    print(
        "Actual ad event accounting: 8 tests/profile, 20 complete installed/source SQL statements and binds"
    )


if __name__ == "__main__":
    check()
