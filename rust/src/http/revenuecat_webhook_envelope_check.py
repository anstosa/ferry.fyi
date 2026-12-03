#!/usr/bin/env python3
"""Compare the actual decoded RevenueCat webhook envelope in isolated profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "http"
MODULE = HERE / "revenuecat_webhook_envelope.rs"
TESTS = HERE / "revenuecat_webhook_envelope_tests.rs"
ORACLE = HERE / "revenuecat_webhook_envelope_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/http/revenuecat_webhook_envelope.rs": "cd4fd573c7e73727f8b6730b4c5747fe2a7b119b3470213bb0d92926b876e4eb",
    "rust/src/http/revenuecat_webhook_envelope_tests.rs": "0c60772a6def93d6f9cbaca0e689478bdecf4c90601d56c127efe44ae762887c",
    "rust/src/http/revenuecat_webhook_envelope_node_oracle.cjs": "ef7775409b54d7d74afe1c554e4feb46013d4a95422fe43cb04b7b638c5ccc12",
    "rust/src/http/revenue_cat_webhook.rs": "42c0355d8eb42037d01ef637bf2b0df3fcd36da10badf64d33d3d21cb28d98a2",
    "rust/src/http/body_policy.rs": "a2361c8eed47f9681353cd62f0b4c782f51f66d8e560a3b8783f8c337b83b8dd",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "server/lib/revenueCat.ts": "42dc6745d26572594d8a98fbd5678749270d748f32d6cbb8241d1f1087f61bdc",
    "shared/lib/objects.ts": "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "/home/linuxbrew/.linuxbrew/bin/ruff": "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
}


# reject drift in the actual source, dependencies and selected toolchain
def verify():
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# preserve complete diagnostics while avoiding an application runtime
def run(*args):
    return subprocess.check_output(
        [str(arg) for arg in args], cwd=ROOT, text=True, stderr=subprocess.STDOUT
    )


# compare exact current TypeScript branches before both Rust build profiles
def check():
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    assert observed == run(NODE, ORACLE)
    assert observed == "Actual RevenueCat webhook envelope: 14 source cases\n"
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-webhook-envelope."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(f"""#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; #[path = "{SRC}/contract/generated_native_checkin_policy.rs"] pub mod generated_native_checkin_policy; }}
mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
mod persistence {{ #[path = "{SRC}/persistence/supporter_runtime_read.rs"] pub mod supporter_runtime_read; }}
mod http {{
#[path = "{HERE}/body_policy.rs"] pub mod body_policy;
#[path = "{HERE}/revenue_cat_webhook.rs"] pub mod revenue_cat_webhook;
#[path = "{MODULE}"] pub mod revenuecat_webhook_envelope;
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
        # execute the same source unoptimized and optimized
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
                "revenuecat_webhook_envelope::tests::",
                "--test-threads=1",
            )
            assert "test result: ok. 6 passed; 0 failed" in output, output
    verify()
    print(
        "Actual RevenueCat webhook envelope: 6 tests/profile and 14 actual source cases"
    )


if __name__ == "__main__":
    check()
