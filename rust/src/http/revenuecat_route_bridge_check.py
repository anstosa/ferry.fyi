#!/usr/bin/env python3
"""Check the actual RevenueCat raw route bridge in isolated Rust profiles."""

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
HERE = SRC / "http"
PERSISTENCE = SRC / "persistence"
JOBS = SRC / "jobs"
MODULE = HERE / "revenuecat_route_bridge.rs"
TESTS = HERE / "revenuecat_route_bridge_tests.rs"
ORACLE = HERE / "revenuecat_route_bridge_node_oracle.cjs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
PINS = {
    "rust/src/http/revenuecat_route_bridge.rs": "9abd8c7b1778b6d694ebec8086790617c0d22163d41902e1bc04d2d5f4a88f3a",
    "rust/src/http/revenuecat_route_bridge_tests.rs": "da48ca05ac2d6a4fbbfda59b4ba55f27a79a2c6dbe554c3fe13acdaec5e363ae",
    "rust/src/http/revenuecat_route_bridge_node_oracle.cjs": "da253357184994d519a033021bf623b7f8a83c78dcda93b024b8267fa3d92bd0",
    "rust/src/http/revenue_cat_webhook.rs": "42c0355d8eb42037d01ef637bf2b0df3fcd36da10badf64d33d3d21cb28d98a2",
    "rust/src/http/revenue_cat_webhook_tests.rs": "de33274ca204a1932b68629f2d5d1c23bd8e10a21001d7d9f95e23429e9bbc32",
    "rust/src/http/revenuecat_webhook_envelope.rs": "cd4fd573c7e73727f8b6730b4c5747fe2a7b119b3470213bb0d92926b876e4eb",
    "rust/src/http/revenuecat_webhook_envelope_tests.rs": "0c60772a6def93d6f9cbaca0e689478bdecf4c90601d56c127efe44ae762887c",
    "rust/src/http/revenuecat_webhook_envelope_check.py": "f804a2ea914572e40cc43f872ed0e2ba9034a7ee0d06ad335cc60c808c53b390",
    "rust/src/http/body_policy.rs": "a2361c8eed47f9681353cd62f0b4c782f51f66d8e560a3b8783f8c337b83b8dd",
    "rust/src/jobs/revenuecat_webhook_ingest.rs": "01753e032afd9e186951017ccc3e8bd90137d4c8f4fd73a620e3c133dc43d32e",
    "rust/src/jobs/revenuecat_event_reconciliation.rs": "d286f79492338c4588d2f80e1f9efacdd53aadbf80fcfabb91d542ef0ef4bb99",
    "rust/src/persistence/revenuecat_webhook_inbox.rs": "544d29bf7086cf2b1b479db333d3a68f8296de47921789138ee28e14f445e764",
    "rust/src/persistence/revenuecat_webhook_inbox_check.py": "426245b17c32226858e5774168974f478866d73175daebed4186fdd7e6aea1f1",
    "rust/src/persistence/revenuecat_webhook_processor.rs": "c615707cfff539967aec5cc9ed9c1094c9d5fe134fbdce8587bb6e17586b176f",
    "rust/src/persistence/revenuecat_webhook_processor_check.py": "4752037b1b03ace74e58189f32c0876c06242800602e3cda17766d7c15ed03fd",
    "rust/src/persistence/supporter_reconcile_request.rs": "c4ba3a042c41e73cebe67cf5858af14246d21babde0521d31f512ad0f13c172c",
    "rust/src/persistence/supporter_reconcile_lease.rs": "be6e0b3e76efc6931a13af86c9b9c3bba67b3ee543d562d8dfcac7751f5fc028",
    "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "server/controllers/revenueCatWebhook.ts": "a1e269d5dd08e9e975952e521bf350e1f6da88bdeeb2432154d6ce85e1875800",
    "server/lib/revenueCat.ts": "42dc6745d26572594d8a98fbd5678749270d748f32d6cbb8241d1f1087f61bdc",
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


# reject drift in every accepted owner composed by this route bridge
def verify() -> None:
    for path, expected in PINS.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# retain deterministic diagnostics without launching an application service
def run(*command: object) -> str:
    return subprocess.check_output(
        [str(value) for value in command],
        cwd=ROOT,
        text=True,
        stderr=subprocess.STDOUT,
    )


# prove source ordering and direct actual-owner composition in both Rust profiles
def check() -> None:
    verify()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    assert observed == run(NODE, ORACLE)
    assert observed == "Actual RevenueCat route bridge: 9 source cases\n"
    source = MODULE.read_text()
    # direct accepted owners are mandatory; an opaque replacement cannot satisfy this check
    assert "parse_revenuecat_webhook_envelope(&mut self.boundary" in source
    assert "start_revenuecat_webhook_ingest(&self.inbox" in source
    assert "start_revenuecat_webhook_processor(&processor" in source
    assert source.index(".acknowledge(RevenueCatWebhookAcknowledgement") < source.index(
        "start_revenuecat_webhook_processor(&processor"
    )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-revenuecat-route-bridge."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        root.write_text(
            f'''#![allow(dead_code)]
#![forbid(unsafe_code)]
mod contract {{ #[path = "{SRC}/contract/generated_supporter.rs"] pub mod generated_supporter; #[path = "{SRC}/contract/generated_native_checkin_policy.rs"] pub mod generated_native_checkin_policy; }}
mod ssr {{ #[path = "{SRC}/ssr/snapshot_scalars.rs"] pub mod snapshot_scalars; }}
mod jobs {{
#[path = "{JOBS}/revenuecat_event_reconciliation.rs"] pub mod revenuecat_event_reconciliation;
#[path = "{JOBS}/revenuecat_webhook_ingest.rs"] pub mod revenuecat_webhook_ingest;
}}
mod persistence {{
#[path = "{PERSISTENCE}/supporter_runtime_read.rs"] pub mod supporter_runtime_read;
#[path = "{PERSISTENCE}/supporter_reconcile_request.rs"] pub mod supporter_reconcile_request;
#[path = "{PERSISTENCE}/supporter_reconcile_lease.rs"] pub mod supporter_reconcile_lease;
#[path = "{PERSISTENCE}/revenuecat_webhook_inbox.rs"] pub mod revenuecat_webhook_inbox;
#[path = "{PERSISTENCE}/revenuecat_webhook_processor.rs"] pub mod revenuecat_webhook_processor;
}}
mod http {{
#[path = "{HERE}/body_policy.rs"] pub mod body_policy;
#[path = "{HERE}/revenue_cat_webhook.rs"] pub mod revenue_cat_webhook;
#[path = "{HERE}/revenuecat_webhook_envelope.rs"] pub mod revenuecat_webhook_envelope;
#[path = "{MODULE}"] pub mod revenuecat_route_bridge;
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
        # compare identical behavior with debug and optimized code generation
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
                "http::revenuecat_route_bridge::tests::",
                "--test-threads=1",
            )
            assert "test result: ok. 8 passed; 0 failed" in output, output
    verify()
    print("Actual RevenueCat route bridge: 8 tests/profile and 9 source cases")


if __name__ == "__main__":
    check()
