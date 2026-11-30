#!/usr/bin/env python3
"""Verify actual authenticated user-settings source and prepared persistence."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = SRC / "persistence/user_settings_sql.rs"
TESTS = SRC / "persistence/user_settings_sql_tests.rs"
ORACLE = SRC / "persistence/user_settings_sql_node_oracle.cjs"
READ_TESTS = SRC / "api/user_read_tests.rs"
UPDATE_TESTS = SRC / "api/user_update_tests.rs"
SOURCE_PINS = {
    MODULE: "11b1cc0d8e525df0a02ed6bd2219cd556dae3c47cabb955ee176212eba9771a0",
    TESTS: "4bc16a04d4d439b800ec35ce9e80f04ae3075dffc3bc683411d6b0d353cb4231",
    ORACLE: "0729bf41a280e920d1cc31e4aef780c8a856c0029f66cab8bf59eb5530cda583",
    SRC
    / "persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    SRC
    / "jobs/alert_metadata_normalization.rs": "178f40fbd4cc72d0cee4f4fdfa6db81c6d57d4551dbe2f892e737be5949223fb",
    SRC
    / "jobs/alert_subscription_rules.rs": "31742def17ee03a8c5d8535e936c7dbd4700285448fa3feaf23ff8ae54c18161",
    SRC
    / "contract/generated_alert_subscriptions.rs": "ea09f1471e05deedb1ca6d67fc412564b71c02b6279a22e476095c4b2bc47811",
    SRC
    / "contract/generated_seo.rs": "b0454c57d9724509eb0be0d96e0c5a9fc4c35d482956fc5d4cb6b04c48d738d2",
    SRC
    / "contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    SRC
    / "api/user_read.rs": "12e071cc0234b73a05b2affdb2866674e5146b66ff15ea2c25a3bb48e46043ae",
    SRC
    / "api/user_read_tests.rs": "d23c34dd566186d56740deb53cf1252c47b9bbfcd2bead7f7c0f4006567ab99b",
    SRC
    / "api/user_read_generated.rs": "fe2e8f602b41eb506e9bc1eb9660062279d60e0177ba8d40b59455538579b16c",
    SRC
    / "api/user_update.rs": "8ee1c291f34fee22ae930e1dda8b08cd9b24fd8b95d897230529e830eab0d0f8",
    SRC
    / "api/user_update_tests.rs": "2d7f362a209494c69e1b35031fd6e0dddeaf92020a6a05478fbee8147a88bf7a",
    SRC
    / "api/user_update_generated.rs": "33ddd39714887f7d4ce99b5a57ad735d08fccd563667e146e2db819be47ae31d",
    SRC
    / "contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    SRC
    / "contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    SRC
    / "contract/generated_admin.rs": "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    SRC
    / "contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    SRC
    / "http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    ROOT
    / "server/controllers/api/user.ts": "33714ad82ba3e17a9a6d61459a1c825370ef33c0ab7d2cfc66dbce07d45b35c9",
    ROOT
    / "server/models/UserSettings.ts": "7209240569f608e3470d13ca2d65a13586773e174d97c5a47550a80b95c7c800",
    ROOT
    / "server/lib/alertMetadata.ts": "c8279a68867946c9fce46a0d09cf30c896730d352fb24a9e221277f550328980",
    ROOT
    / "shared/lib/alertSubscriptions.ts": "e86ca26ec9c3b4f05f8e935658dcf5ee92dfc90a8c463a62cb4eb9b710cd2127",
    ROOT
    / "shared/lib/objects.ts": "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    ROOT
    / "shared/data/wsf-core.json": "f190f291d20b10275dc82f5164d7497889f1bc84bc4214ecbf035a3d14c904c3",
    ROOT
    / "shared/contracts/user.ts": "cc97070ee0ec110c0c178a996eadf98b29625a069d4168572aeca36d1913b45c",
    ROOT
    / "server/migrations/20260701000100-create-user-settings.js": "a47fef577b16d1bba2beb91a94b5cf63cab2fa374fbee88e29dc709a04be4fd8",
    ROOT
    / "server/migrations/20260714000100-add-user-settings-favorite-routes.js": "4ed5b6478ebe8d8d2eafd48585f2ed7376d73909e97d8f38571490c7a6f708b3",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    ROOT
    / "node_modules/sequelize/lib/model.js": "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    ROOT
    / "node_modules/sequelize/lib/dialects/postgres/query-generator.js": "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    ROOT
    / "node_modules/lodash/lodash.js": "f5465f55566bf544aad0a31c6135889ca1ed81eea8f53ec61c6cbe86926f07cf",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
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


# Hash one authority in bounded memory.
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # bound memory independently of installed dependency size
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# Reject changed source, schema, dependency, or compiler authority.
def verify_pins() -> None:
    for source, expected in SOURCE_PINS.items():
        # every exact reviewed input must remain unchanged
        if digest(source) != expected:
            raise RuntimeError(f"changed user-settings authority: {source}")


# Run one deterministic command and retain merged diagnostics.
def run(*command: object) -> str:
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    # surface exact tool diagnostics on failure
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# Write only the actual contracts, normalization owner, and persistence ancestry.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                "mod contract {",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod core_contract;',
                "pub use core_contract::*;",
                f'#[path = r"{SRC / "contract/generated_alert_subscriptions.rs"}"] pub mod generated_alert_subscriptions;',
                f'#[path = r"{SRC / "contract/generated_seo.rs"}"] pub mod generated_seo;',
                f'#[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter;',
                "}",
                "mod http {",
                f'#[path = r"{SRC / "http/application_auth.rs"}"] pub mod application_auth;',
                "}",
                "mod api {",
                f'#[path = r"{SRC / "api/user_read.rs"}"] pub mod user_read;',
                f'#[path = r"{SRC / "api/user_update.rs"}"] pub mod user_update;',
                "}",
                "mod jobs {",
                f'#[path = r"{SRC / "jobs/alert_subscription_rules.rs"}"] pub mod alert_subscription_rules;',
                f'#[path = r"{SRC / "jobs/alert_metadata_normalization.rs"}"] pub mod alert_metadata_normalization;',
                "}",
                "mod persistence {",
                f'#[path = r"{SRC / "persistence/keyed_find_or_create.rs"}"] pub mod keyed_find_or_create;',
                f'#[path = r"{MODULE}"] pub mod user_settings_sql;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Retain complete SQL observations by exact case label.
def sql_rows(output: str) -> dict[str, str]:
    rows = {
        parts[1]: line
        for line in output.splitlines()
        if "USER_SETTINGS_SQL\t" in line
        for line in (line[line.index("USER_SETTINGS_SQL\t") :],)
        for parts in (line.split("\t"),)
    }
    if set(rows) != {"select", "create", "metadata", "favorites", "both", "noop"}:
        raise RuntimeError(f"incomplete user-settings SQL cases: {rows.keys()}")
    return rows


# Compare actual source/Sequelize behavior and both Rust optimization profiles.
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        MODULE,
        TESTS,
        SRC / "api/user_read.rs",
        READ_TESTS,
        SRC / "api/user_update.rs",
        UPDATE_TESTS,
    )
    actual = run(NODE, ORACLE)
    # repeat exact source execution to reject unstable Sequelize evidence
    if actual != run(NODE, ORACLE):
        raise RuntimeError("unstable actual user-settings source")
    source_rows = tuple(
        line
        for line in actual.splitlines()
        if line.startswith("USER_SETTINGS_SOURCE\t")
    )
    if source_rows != (
        "USER_SETTINGS_SOURCE\tfind-create-normalize-dirty-update\tclean-no-update",
    ):
        raise RuntimeError("incomplete actual user-settings source behavior")
    extension_rows = tuple(
        line
        for line in actual.splitlines()
        if line.startswith("USER_SETTINGS_EXTENSIONS\t")
    )
    if extension_rows != (
        "USER_SETTINGS_EXTENSIONS\tpersisted-order\tnickname-movement\tnested-integer-order\tpartial-merge\tsubmitted-replacement\tresponse-order",
    ):
        raise RuntimeError("incomplete actual alert-rule extension behavior")
    expected = sql_rows(actual)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-user-settings-sql."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        write_root(root)
        common = ("--edition=2024", "--test", "-Dwarnings", root)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            temp / "root.rmeta",
        )
        # compile the effect-boundary regressions independently of the persistence root
        for name, source in (("read", READ_TESTS), ("update", UPDATE_TESTS)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "--emit=metadata",
                source,
                "-o",
                temp / f"{name}.rmeta",
            )
        # identical source bytes must pass debug and optimized tests
        for profile in ("0", "3"):
            binary = temp / f"tests-{profile}"
            run(
                RUST / "rustc",
                *common,
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            output = run(
                binary,
                "persistence::user_settings_sql::tests::",
                "--test-threads=1",
            )
            # explicit count detects silent focused coverage loss
            if "test result: ok. 7 passed; 0 failed" not in output:
                raise RuntimeError(output)
            observed = run(
                binary,
                "persistence::user_settings_sql::tests::dirty_updates_match_actual_sql_and_bind_order",
                "--nocapture",
                "--test-threads=1",
            )
            if sql_rows(observed) != expected:
                raise RuntimeError(f"actual SQL/bind mismatch:\n{actual}\n{observed}")
            for name, source, count in (
                ("read", READ_TESTS, 5),
                ("update", UPDATE_TESTS, 30),
            ):
                api_binary = temp / f"{name}-{profile}"
                run(
                    RUST / "rustc",
                    "--edition=2024",
                    "--test",
                    "-Dwarnings",
                    "-C",
                    f"opt-level={profile}",
                    source,
                    "-o",
                    api_binary,
                )
                api_output = run(api_binary, "--test-threads=1")
                # keep request-scoped carrier coverage explicit
                if f"test result: ok. {count} passed; 0 failed" not in api_output:
                    raise RuntimeError(api_output)
    verify_pins()
    print(
        "User settings SQL: 7 persistence + 5 read + 30 update/normalization tests/profile, 6 exact SQL outcomes, ordered coherent metadata"
    )


if __name__ == "__main__":
    verify_pins()
    # Deny networking and persistent scratch for all source execution and compilation.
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
            "NODE_DISABLE_COMPILE_CACHE=1",
            "NODE_ENV=test",
            "PYTHONDONTWRITEBYTECODE=1",
            "TMPDIR=/dev/shm",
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
