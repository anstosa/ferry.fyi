#!/usr/bin/env python3
"""Check actual exposure issuance source behavior and installed SQL in isolation."""

import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "ad_exposure_issue.rs"
TESTS = HERE / "ad_exposure_issue_tests.rs"
ORACLE = HERE / "ad_exposure_issue_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PINS = {
    "rust/src/persistence/ad_exposure_issue.rs": "88bf4274ac66e2a72c967cc1245f350cec5ce980becb2b6c24a375a3928d970f",
    "rust/src/persistence/ad_exposure_issue_tests.rs": "eb6d528b28adb371a3b85e32dcff7ce3c012459249ae243789f2c78a51220ff8",
    "rust/src/persistence/ad_exposure_issue_node_oracle.cjs": "f9d28bf88114493cde442552c3b4b05a6651bc2f0117fb1e356ccb465f5a10a6",
    "server/services/public/adTracking.ts": "889470730c366ffabc727e5d1664465ad70041cd3befaa916265e899f9079c2b",
    "server/models/AdMeasurementExposure.ts": "3459219c09aab02976432e58aa537cb6ee42aff4cd7c4b14faf83588808b875e",
    "server/models/AdCampaign.ts": "f4dc3012ccf736e991be28be25eddd17653e83e9370c253be390504c44f30799",
    "server/models/AdPlacement.ts": "74cd56f2fe4292110993d5dabc82ff68db97f11cc66a7a71e8e5a9cefa9d2f96",
    "server/models/SiteControl.ts": "88c74d172e9eff25bdc77a6edcd4493cdcf451998b4395575cc3495b1e705df1",
    "server/migrations/20260804000200-create-ad-tracking.js": "32e04678ed36b814fb104889dabcd0bf9ae4759f5e559ada4318826f02ee1d7d",
    "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
    "rust/src/contract/generated_ads.rs": "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    "/usr/bin/bwrap": "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


# reject drift in the source, generated contracts, models, and toolchain
def verify():
    for name, expected in PINS.items():
        path = Path(name) if name.startswith("/") else ROOT / name
        with path.open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, name


# retain complete deterministic diagnostics
def run(*args):
    return subprocess.check_output(
        [str(arg) for arg in args], cwd=ROOT, text=True, stderr=subprocess.STDOUT
    )


# run actual javascript observations with no network or writable repository
def run_node(*args):
    return run(
        BWRAP,
        "--die-with-parent",
        "--unshare-net",
        "--ro-bind",
        "/",
        "/",
        "--dev-bind",
        "/dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--chdir",
        ROOT,
        NODE,
        *args,
    )


# replace exactly one reviewed installed literal with one prepared operand
def replace_once(sql, literal, operand):
    assert sql.count(literal) >= 1, (literal, sql)
    return sql.replace(literal, operand, 1)


# convert installed sequelize literals to the held prepared rust operands
def expected_rows(output):
    assert output.count("AD_EXPOSURE_SOURCE\t6\tfirst-rejection-and-survivors") == 1
    placement_key = "schedule--3--7"
    now_sql = "2026-08-05 06:59:00.000 +00:00"
    rows = []
    for line in output.splitlines():
        if not line.startswith("AD_EXPOSURE_SQL\t"):
            continue
        _, label, sql, raw_binds = line.split("\t")
        binds = json.loads(raw_binds)
        if label == "placement-select":
            assert binds == []
            sql = replace_once(sql, f"'{placement_key}'", "$1")
            binds = [placement_key]
        elif label == "site-select":
            assert binds == []
            sql = replace_once(sql, "'public'", "$1")
            binds = ["public"]
        elif label == "campaign":
            assert binds == [] and sql.count(f"'{now_sql}'") == 3
            sql = replace_once(sql, f"'{now_sql}'", "$1")
            sql = replace_once(sql, f"'{now_sql}'", "$2")
            sql = replace_once(sql, f"'{placement_key}'", "$3")
            sql = replace_once(sql, f"'{now_sql}'", "$4")
            binds = [1785913140000, 1785913140000, placement_key, 1785913140000]
        elif label == "exposure":
            assert binds == [
                "2026-08-04",
                23,
                "00000000-0000-4000-8000-000000000007",
                False,
                "2026-08-05 08:59:00.000 +00:00",
                False,
                placement_key,
                True,
                False,
                "15586435115bbeec0db2e5a2a8353214cef7d4e614cbeec8e8672e3ead16e86d",
                False,
                "2026-08-05 06:59:00.123 +00:00",
                "2026-08-05 06:59:00.123 +00:00",
            ]
            binds[4] = 1785920340000
            binds[9] = "ab" * 32
            binds[11] = 1785913140123
            binds[12] = 1785913140123
        else:
            raise AssertionError(label)
        rows.append((label, sql, binds))
    assert len(rows) == 4, rows
    return rows


# compile both optimization profiles against the canonical generated contracts
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run_node("--check", ORACLE)
    run_node(ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run_node("--unhandled-rejections=strict", ORACLE)
    assert observed == run_node("--unhandled-rejections=strict", ORACLE)
    expected = expected_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ad-exposure-issue."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{
    #[path = "{SRC / "contract/generated_ads.rs"}"]
    pub mod generated_ads;
}}
mod ssr {{
    #[path = "{SRC / "ssr/snapshot_scalars.rs"}"]
    pub mod snapshot_scalars;
}}
mod persistence {{
    #[path = "{MODULE}"]
    pub mod ad_exposure_issue;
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
                "persistence::ad_exposure_issue::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 8 passed; 0 failed" in output, output
            rows = []
            for line in output.splitlines():
                if "AD_EXPOSURE_SQL\t" not in line:
                    continue
                record = line[line.index("AD_EXPOSURE_SQL") :]
                _, label, sql, raw_binds = record.split("\t")
                rows.append((label, sql, json.loads(raw_binds)))
            assert rows == expected, (rows, expected)
    verify()
    print(
        "Actual ad exposure issuance: 6 source cases, 8 tests/profile, "
        "4 complete installed/prepared SQL statements and binds"
    )


if __name__ == "__main__":
    check()
