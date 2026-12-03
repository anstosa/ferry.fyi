#!/usr/bin/env python3
"""Compare actual RevenueCat subscription list source and request construction in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "revenuecat_subscriptions_source.rs"
TESTS = HERE / "revenuecat_subscriptions_source_tests.rs"
ORACLE = HERE / "revenuecat_subscriptions_source_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/revenuecat_subscriptions_source.rs": "e3e6f5d6aea45cd268d4e71b2ec58ab46a66bb2e7b5f391daaebc7b69300fa35",
    "rust/src/persistence/revenuecat_subscriptions_source_tests.rs": "29af5f64ca233376ae74d70e717c206572179b50a17ac45c1dcac1db2f7525e4",
    "rust/src/persistence/revenuecat_subscriptions_source_node_oracle.cjs": "ebed1e7e60271455383edefbbd090c55d4bb29282418ee6016cf9f8b6967e575",
    "rust/src/persistence/revenuecat_subscription_normalization.rs": "1f405973451a1359b8832c992212bbac4f3ebf4b7b15a39f4680a8090f7afd85",
    "rust/src/persistence/revenuecat_subscription_normalization_tests.rs": "6bb06c0b27b9567a8e88797793a2ed693da562b2eca422e5e49ca9a99d761552",
    "rust/src/persistence/revenuecat_subscription_normalization_check.py": "9e6dbd0d35a2657d7173ac13e283a513a7f928dceea8670354637722525158d4",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/persistence/supporter_runtime_read_tests.rs": "8a7f41da728ccc813992b2151fe77408138f160d3e0ac7e1506f5cbff37f6e90",
    "rust/src/persistence/supporter_reconcile_projection.rs": "170b913eb169540d4aa532da579520917c439e7e07deb7d72ffd378c93d54c32",
    "rust/src/persistence/supporter_reconcile_projection_tests.rs": "74f21698ca22707924c9d848829673021a5991f4929eed5cb7f6990fdec91288",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "shared/lib/objects.ts": "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "server/lib/revenueCat.ts": "42dc6745d26572594d8a98fbd5678749270d748f32d6cbb8241d1f1087f61bdc",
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


# compile real sources without selecting a physical driver
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    assert observed == run(NODE, ORACLE)
    assert observed.endswith("Actual RevenueCat subscription list: 11 source cases\n")
    expected = [
        line
        for line in observed.splitlines()
        if line.startswith("REVENUECAT_LIST_URL\t")
    ]
    assert len(expected) == 3
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-revenuecat-list."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![expect(clippy::duplicate_mod,reason="held source owners reuse standalone JS scalar helpers")]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; }}
mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
mod persistence {{
#[path = "{HERE}/supporter_runtime_read.rs"] pub mod supporter_runtime_read;
#[path = "{HERE}/supporter_reconcile_projection.rs"] pub mod supporter_reconcile_projection;
#[path = "{HERE}/revenuecat_subscription_normalization.rs"] pub mod revenuecat_subscription_normalization;
#[path = "{MODULE}"] pub mod revenuecat_subscriptions_source;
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
                "revenuecat_subscriptions_source::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 6 passed; 0 failed" in output, output
            actual = [
                line[line.index("REVENUECAT_LIST_URL") :]
                for line in output.splitlines()
                if "REVENUECAT_LIST_URL\t" in line
            ]
            assert actual == expected, (actual, expected)
    verify()
    print(
        "Actual RevenueCat subscription list: 6 tests/profile, 11 actual source cases, 3 exact source request URLs"
    )


if __name__ == "__main__":
    check()
