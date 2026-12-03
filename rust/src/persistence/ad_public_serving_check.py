#!/usr/bin/env python3
"""Compare actual public ad serving and exact effective fingerprint inputs in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "ad_public_serving.rs"
TESTS = HERE / "ad_public_serving_tests.rs"
ORACLE = HERE / "ad_public_serving_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/ad_public_serving.rs": "6c4be322dc0eb8e26dab4de2c6823bbde8591d097af59280900a6186381fab46",
    "rust/src/persistence/ad_public_serving_tests.rs": "3da8b3ed0119a68321dc28f70b3c101fc9aa37cf5a34fb26ef7f8fceaf8ee982",
    "rust/src/persistence/ad_public_serving_node_oracle.cjs": "709adcf8f3acf0bb327d243ff461c33b57947c55a5b5ed1089a6845d5a6f45b4",
    "rust/src/persistence/ad_exposure_issue.rs": "88bf4274ac66e2a72c967cc1245f350cec5ce980becb2b6c24a375a3928d970f",
    "rust/src/persistence/ad_exposure_issue_tests.rs": "eb6d528b28adb371a3b85e32dcff7ce3c012459249ae243789f2c78a51220ff8",
    "rust/src/persistence/ad_exposure_issue_check.py": "51d4d697e0ede77d9ab96c90cd8f17dbe1bcae1675d26222f60936f27c73d5dd",
    "rust/src/contract/generated_ads.rs": "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "server/services/public/adTracking.ts": "889470730c366ffabc727e5d1664465ad70041cd3befaa916265e899f9079c2b",
    "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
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
    for line in output.splitlines():
        if line.startswith("AD_SERVING_HASH\t"):
            _, raw_input, digest = line.split("\t")
            rows.append((json.loads(raw_input), digest))
    assert len(rows) == 4
    assert output.endswith("Actual public ad serving: 5 source cases\n")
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
        dir="/dev/shm", prefix="ferry-ad-public-serving."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_ads.rs"] pub mod generated_ads; }}
mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
mod persistence {{
#[path = "{HERE}/ad_exposure_issue.rs"] pub mod ad_exposure_issue;
#[path = "{MODULE}"] pub mod ad_public_serving;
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
                "ad_public_serving::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 5 passed; 0 failed" in output, output
            import json

            rows = []
            for line in output.splitlines():
                if "AD_SERVING_HASH\t" in line:
                    _, raw_input, digest = line[line.index("AD_SERVING_HASH") :].split(
                        "\t"
                    )
                    rows.append((json.loads(raw_input), digest))
            assert rows == expected, (rows, expected)
    verify()
    print(
        "Actual public ad serving: 5 tests/profile, 5 actual source cases and 4 exact SHA-256 inputs/digests"
    )


if __name__ == "__main__":
    check()
