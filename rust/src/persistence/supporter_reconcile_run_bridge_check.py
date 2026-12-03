#!/usr/bin/env python3
"""Verify the actual lease, provider list and fenced projection composition in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "persistence"
MODULE = HERE / "supporter_reconcile_run_bridge.rs"
TESTS = HERE / "supporter_reconcile_run_bridge_tests.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/persistence/supporter_runtime_read_tests.rs": "8a7f41da728ccc813992b2151fe77408138f160d3e0ac7e1506f5cbff37f6e90",
    "rust/src/persistence/supporter_runtime_read_check.py": "485b5c554d96b8a871b7e3202b59e0a8fc02fb05e640eb2f4dba397112d445de",
    "rust/src/persistence/supporter_runtime_read_node_oracle.cjs": "7b3cc179494e32a1d73189c0148a1a1f8d98d029bf0223b47eaf5ccf8be3cf62",
    "rust/src/persistence/supporter_reconcile_projection.rs": "170b913eb169540d4aa532da579520917c439e7e07deb7d72ffd378c93d54c32",
    "rust/src/persistence/supporter_reconcile_projection_tests.rs": "74f21698ca22707924c9d848829673021a5991f4929eed5cb7f6990fdec91288",
    "rust/src/persistence/supporter_reconcile_projection_check.py": "02914ea47589d702dcca6afcc7c00ea9eee8aad337a4e36b157ce5a22dc5f466",
    "rust/src/persistence/supporter_reconcile_projection_node_oracle.cjs": "085b4ace4ef652dc2b382d6733e6e0dc49dcaabd897927d8e4e9bc3be596ad5e",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_reconcile_lease_tests.rs": "835cb5e0457f5b72e5691b82c02d9ef93071488c6a51411a8a19f61f57ab3d74",
    "rust/src/persistence/supporter_reconcile_lease_check.py": "1b45e746c6d566f18edb190cdbc57a2d0001ca4e5b117bd849cc71fe82123e34",
    "rust/src/persistence/supporter_reconcile_lease_node_oracle.cjs": "db01f652374c756e3b2ec10d3477749943801c6d0f956470552ae2be42f38ae6",
    "rust/src/persistence/supporter_reconcile_commit.rs": "57a7ca0005d001fe18855627a7b6d61e042ca1d1709685820a2157358ba389fa",
    "rust/src/persistence/supporter_reconcile_commit_tests.rs": "78532a8ce528f75e3177612b1ec80d70126ad603f68f41f7a297d3a12764acb2",
    "rust/src/persistence/supporter_reconcile_commit_check.py": "f2342430ce69838fb73d3c56de3e1d5989028893f80cf34bec440469512b42b9",
    "rust/src/persistence/supporter_reconcile_commit_node_oracle.cjs": "368f60f36cf32261a7e5dd3928c4d3dc93110ae07517779f2b2a371a40c4ab43",
    "rust/src/persistence/revenuecat_subscription_normalization.rs": "1f405973451a1359b8832c992212bbac4f3ebf4b7b15a39f4680a8090f7afd85",
    "rust/src/persistence/revenuecat_subscription_normalization_tests.rs": "6bb06c0b27b9567a8e88797793a2ed693da562b2eca422e5e49ca9a99d761552",
    "rust/src/persistence/revenuecat_subscription_normalization_check.py": "9e6dbd0d35a2657d7173ac13e283a513a7f928dceea8670354637722525158d4",
    "rust/src/persistence/revenuecat_subscription_normalization_node_oracle.cjs": "87983035b20e64c96553ff0d91d897c5812a5d3126ddd9c04b4473be673948b7",
    "rust/src/persistence/revenuecat_subscriptions_source.rs": "e3e6f5d6aea45cd268d4e71b2ec58ab46a66bb2e7b5f391daaebc7b69300fa35",
    "rust/src/persistence/revenuecat_subscriptions_source_tests.rs": "29af5f64ca233376ae74d70e717c206572179b50a17ac45c1dcac1db2f7525e4",
    "rust/src/persistence/revenuecat_subscriptions_source_check.py": "9f8df36a248f98c7227c923110f0b493ba2c6576e19238452f485f004e37ec8b",
    "rust/src/persistence/revenuecat_subscriptions_source_node_oracle.cjs": "ebed1e7e60271455383edefbbd090c55d4bb29282418ee6016cf9f8b6967e575",
    "rust/src/persistence/supporter_reconcile_run_bridge.rs": "4e1d678639aa539b530f25776ec3dcff79298bcb4114d70e3ee81709f432b9b4",
    "rust/src/persistence/supporter_reconcile_run_bridge_tests.rs": "b94da8411a5a7e2aca7b5a45c5e668d4de35a741dee952bf5961fe75ef476baf",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "server/lib/revenueCat.ts": "42dc6745d26572594d8a98fbd5678749270d748f32d6cbb8241d1f1087f61bdc",
    "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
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
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-supporter-run-bridge."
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
#[path = "{HERE}/supporter_reconcile_lease.rs"] pub mod supporter_reconcile_lease;
#[path = "{HERE}/supporter_reconcile_commit.rs"] pub mod supporter_reconcile_commit;
#[path = "{HERE}/revenuecat_subscription_normalization.rs"] pub mod revenuecat_subscription_normalization;
#[path = "{HERE}/revenuecat_subscriptions_source.rs"] pub mod revenuecat_subscriptions_source;
#[path = "{MODULE}"] pub mod supporter_reconcile_run_bridge;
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
                "supporter_reconcile_run_bridge::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            assert "test result: ok. 4 passed; 0 failed" in output, output
    verify()
    print("Actual supporter reconciliation source bridge: 4 composition tests/profile")


if __name__ == "__main__":
    check()
