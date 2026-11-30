#!/usr/bin/env python3
"""Verify typed public-fare SQL against actual installed Sequelize owners."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
PERSISTENCE = SRC / "persistence"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = PERSISTENCE / "public_fare_sql.rs"
TESTS = PERSISTENCE / "public_fare_sql_tests.rs"
ORACLE = PERSISTENCE / "public_fare_sql_node_oracle.cjs"
SOURCE_PINS = {
    MODULE: "0267e88e466fe86c543eac780eff16734ca4ea96ea367be6c6098780b65e4869",
    TESTS: "9caef1ecc22cbb07ce6aa7fe083d8de2c566bf1d732b200e01de4c7d7fa2bb7a",
    ORACLE: "0b1880903ce6cfbbca08a50e2f9af28c2e9f597aaf532520fed7fccc7f406370",
    SRC
    / "api/fares.rs": "e37daca24ea49f482b046bb722d121695c09da88935eba7610683766579cc834",
    SRC
    / "contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    SRC
    / "contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    SRC
    / "contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    ROOT
    / "rust/spikes/js_number_text_tests.rs": "bbb4c0f6b04502010c36cdccdbf1040a0ec848d6c780bfdc4e3fcd97cded303d",
    ROOT
    / "server/lib/fares.ts": "6b21f5707904197558c335c72ec5acb53018d79b9d45aa4a0156a4c27df7f751",
    ROOT
    / "server/lib/fareCache.ts": "9fc1a57f546aaaa1073f4d822c5546c27c632a1dd6499fa4c82345d9a8547ad7",
    ROOT
    / "server/models/PersistedFareCatalog.ts": "87f9bc7e9ff109e41ec34602daf2539bb5a7c883d4d04058393e7c3ab2199e5b",
    ROOT
    / "server/models/PersistedFareQuote.ts": "e9cbf75ac79f60c7e838a1961603f443ae589a6e72dcd7c1c3e66c21a6581b0f",
    ROOT
    / "server/migrations/20260718000100-create-persisted-fare-quotes.js": "e17f5355ae84b7b38578c6b962210622d82d2211b74e9ed1fe553f4716cf4931",
    ROOT
    / "server/migrations/20260719000100-create-persisted-fare-catalogs.js": "903236dab7abc852cf141afad4cbe5a07c9462be28b3d33cab8bb8273c549932",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    ROOT
    / "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    ROOT
    / "node_modules/sequelize/lib/dialects/abstract/query-interface.js": "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c",
    ROOT
    / "node_modules/sequelize/lib/dialects/abstract/query-generator.js": "67eb525e8a6c28cc486d0c9a63e5de90fde739e7d38a7473cef678732f11cb88",
    ROOT
    / "node_modules/sequelize/lib/dialects/postgres/query-generator.js": "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    ROOT
    / "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    PRETTIER: "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}
EXPECTED_OBSERVATIONS = (
    'PUBLIC_FARE_SQL\tquote-find\t0e85ba5418a8d62f\t["21","[{\\"fareLineItemId\\":101,\\"quantity\\":3},{\\"fareLineItemId\\":201,\\"quantity\\":1}]","16","2026-11-25"]',
    'PUBLIC_FARE_SQL\tquote-upsert\tdf25409f4092cfdc\t["21","[{\\"fareLineItemId\\":101,\\"quantity\\":3},{\\"fareLineItemId\\":201,\\"quantity\\":1}]","16",1795603100,"policy-1","jsonb",true,"generation-1","2026-11-25","2026-01-01","2026-12-31","timestamp","timestamp"]',
    'PUBLIC_FARE_SQL\tcatalog-find\tc54512d17fe66fac\t["21","16","2026-11-25"]',
    'PUBLIC_FARE_SQL\tcatalog-refresh\t9ffcd99835c34756\t[1795600000,"2026-11-25",12]',
    'PUBLIC_FARE_SQL\tcatalog-upsert\t471ce52734fbb04c\t["21","16",1795603000,"jsonb","2026-11-25","timestamp","timestamp"]',
)


# hash one pinned source or tool in bounded chunks
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# reject source, schema, dependency, or tool drift
def verify_pins() -> None:
    for source, expected in SOURCE_PINS.items():
        # every reviewed byte must retain its accepted hash
        if digest(source) != expected:
            raise RuntimeError(f"changed public fare SQL authority: {source}")


# run one deterministic command and retain merged diagnostics
def run(*command: object) -> str:
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # surface the exact failed command and diagnostics
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# write the actual contract, fare policy, number, and persistence module ancestry
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod contract;',
                f'#[path = r"{ROOT / "rust/spikes/js_number_text.rs"}"] mod js_number_text;',
                "mod api {",
                f'#[path = r"{SRC / "api/fares.rs"}"] pub mod fares;',
                "}",
                "mod persistence {",
                f'#[path = r"{MODULE}"] pub mod public_fare_sql;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# exercise actual Sequelize comparison and both Rust optimization profiles
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    rows = tuple(
        line for line in observed.splitlines() if line.startswith("PUBLIC_FARE_SQL\t")
    )
    # all complete statements and logical binds must remain stable on repeat
    if rows != EXPECTED_OBSERVATIONS or observed != run(NODE, ORACLE):
        raise RuntimeError(f"public fare SQL observations drifted:\n{observed}")
    print(observed, end="")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-public-fare-sql."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        write_root(root)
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
        # identical source bytes must pass debug and optimized focused tests
        for profile in ("0", "3"):
            binary = temp / f"tests-{profile}"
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
                "persistence::public_fare_sql::tests::",
                "--test-threads=1",
            )
            # keep focused-test count explicit to catch accidental coverage loss
            if "test result: ok. 7 passed; 0 failed" not in output:
                raise RuntimeError(output)
    verify_pins()
    print("Public fare SQL: 7 focused tests/profile and 5 actual statements")


if __name__ == "__main__":
    verify_pins()
    subprocess.run(
        [
            str(BWRAP),
            "--unshare-net",
            "--unshare-pid",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/dev/shm",
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "HOME=/nonexistent",
            "PATH=/usr/bin:/bin",
            "LC_ALL=C",
            "NODE_ENV=test",
            "NODE_DISABLE_COMPILE_CACHE=1",
            "PYTHONDONTWRITEBYTECODE=1",
            "TMPDIR=/dev/shm",
            "TZ=America/Los_Angeles",
            f"REPO_ROOT={ROOT}",
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            str(Path(__file__).resolve()),
        ],
        check=True,
        env=os.environ.copy(),
    )
    verify_pins()
