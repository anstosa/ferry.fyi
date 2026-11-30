#!/usr/bin/env python3
"""Verify actual boot registration binding against generated TS and source roster observations."""

import hashlib
import json
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
from current_scheduler_job_sink_check import (
    ROOT,
    RUST,
    TOOL_HASHES,
    extract_admin_operation_contract,
    passed_tests,
    run,
)

SRC = ROOT / "rust/src"
JOBS = SRC / "jobs"
MODULE = JOBS / "backend_boot_registrations.rs"
TESTS = JOBS / "backend_boot_registrations_tests.rs"
NODE = Path("/home/ubuntu/n/bin/node")
PINS = {
    "rust/src/jobs/backend_boot_registrations.rs": "fa4b8add7244ebd75b8d34e7e98932674117788f6e26a0573c8f99450a55a956",
    "rust/src/jobs/backend_boot_registrations_tests.rs": "00825cfbce42be8abd590790a576e72319320d7f89ef7d76ae86bdfd70afb65d",
    "rust/src/jobs/current_scheduler_registrations.rs": "cb94052717ad549f7618a0c5c547ec3e1d6f8a571f2f09b5dd2595131e9facd9",
    "rust/src/jobs/current_scheduler_registrations_tests.rs": "9da7c7f1b17576408440fc322cffe118bde46619e6a1c152b9f6cfbddf2ad267",
    "rust/src/jobs/current_scheduler_registrations_node_oracle.cjs": "23a63a18c81c73c7e68efbdfde409cb4800fccd127a745351292b11c406e77d2",
    "rust/src/jobs/schedule.rs": "6ee2f29d45eadc9ea3c0dadfecfb22301ae9ab1eb237d767f8ff58c886c9b63b",
    "rust/src/jobs/current_scheduler_job_sink_check.py": "b88bc16eb6b890e8ab25a7eee3485b4a3b26ff28af9d540dd31b8ec6c9dbb0c8",
    "rust/src/api/admin_operations_route.rs": "e26c1b2082c6f634148695ea802d98f9f2cf5c701f8780420aeba1adbc37ba6c",
    "rust/src/contract/generated_backend_operations.rs": "6b7ebe4cdd3d433bd6317099594a95fad9f71e2d2bec153f38ce0a0421be1af8",
    "rust/tools/generate-backend-operations-contract.mjs": "f9ce012f6ebed8774694acac95d429df3eb26011a5deed6b3ca38b8c554fdc58",
    "shared/contracts/backendOperations.ts": "b3b06dbf21c32f9528fee06ee7e978de40d648e93772feb7c2418787e9d9cd45",
    "tests/scripts/backend-job-eligibility.check.mjs": "37a56a8e856a5b7d8805a6096cc55e6a0e06b5c7c0c4f5b52dc4f61bba7a08db",
    "server/server.ts": "2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7",
    "server/development.ts": "896824d9af005f6004bf006030a21e914b2ba4bd6c396dd99c3fe7be1b15de0b",
    "server/lib/serverRuntime.ts": "ceb21bfaa08eb8c01ab474f4fd8b9c3360571c19c77f5553a8ec1ac65923ab5f",
    "server/lib/openaiCameraSchedule.ts": "1bbec9021298392a6da86877aa63cee665088faa9f66b0eea057b9e2d1828046",
    "server/main.ts": "f55b67b17e0b97cf5117e74b37f21dbfe6754a76c8b58a3416c952316f81159e",
    "server/devServer.ts": "14cf245af80c35697c9e2bcec6d75239a73a7ec985670664e4684144c82d63af",
    "server/vite.config.ts": "d2022813c679cc441db3632b92856025ceff057967beaee8b84385ee898555d0",
    "package.json": "920f65116db4c9327a09bdf6b24c723ae34bdb5a85b73d641601d3294f1796f0",
    "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "/home/ubuntu/n/bin/node": "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
}


# fail on drift in the actual generated data, scheduler roster and their source authorities
def verify():
    for path, expected in {**TOOL_HASHES, **PINS}.items():
        with (ROOT / path).open("rb") as source:
            assert hashlib.file_digest(source, "sha256").hexdigest() == expected, path


# compare real source entrypoint observations and compile the actual joined source graph
def check():
    verify()
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    receipt = json.loads(
        run(NODE, ROOT / "tests/scripts/backend-job-eligibility.check.mjs")
    )
    assert receipt["no_effects"] is True
    assert receipt["bootRows"] == 29 and receipt["excludedRows"] == 30
    assert receipt["profiles"] == 32 and receipt["productionOnlyRows"] == 8
    assert receipt["allEntrypointRows"] == 21 and receipt["googleGuardRows"] == 2
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-boot-bind."
    ) as directory:
        temp = Path(directory)
        admin = temp / "admin_operation_name.rs"
        admin.write_text(
            extract_admin_operation_contract(
                (SRC / "api/admin_operations_route.rs").read_text()
            )
        )
        root = temp / "root.rs"
        root.write_text(f'''#![forbid(unsafe_code)]
pub mod contract {{
#[path = "{SRC}/contract/generated_backend_operations.rs"] pub mod generated_backend_operations;
}}
pub mod api {{ #[path = "{admin}"] pub mod admin_operations_route; }}
pub mod jobs {{
#[path = "{JOBS}/schedule.rs"] pub mod schedule;
#[path = "{JOBS}/current_scheduler_registrations.rs"] pub mod current_scheduler_registrations;
#[path = "{MODULE}"] pub mod backend_boot_registrations;
}}
''')
        flags = ["--edition=2024", "--test", "-Dwarnings", root]
        run(
            RUST / "clippy-driver", *flags, "--emit=metadata", "-o", temp / "root.rmeta"
        )
        # run the canonical binding and the already-existing actual roster tests in both profiles
        for profile in ("0", "3"):
            binary = temp / f"test-{profile}"
            run(RUST / "rustc", *flags, "-C", f"opt-level={profile}", "-o", binary)
            assert (
                passed_tests(
                    run(binary, "backend_boot_registrations::tests::"),
                    "generated boot binding",
                )
                == 4
            )
            existing = run(binary, "current_scheduler_registrations::tests::")
            assert passed_tests(existing, "existing scheduler registration") == 5
    verify()
    print(
        "Actual generated boot registration binding: 4 new + 5 existing tests/profile, 32 actual source profiles, all29 boot/30 request exclusions"
    )


if __name__ == "__main__":
    check()
