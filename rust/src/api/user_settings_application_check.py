#!/usr/bin/env python3
"""Verify the request-scoped current-user application bridge and actual source order."""

from __future__ import annotations

import hashlib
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
MODULE = SRC / "api/user_settings_application.rs"
TESTS = SRC / "api/user_settings_application_tests.rs"
ORACLE = SRC / "api/user_settings_application_node_oracle.cjs"
SOURCE_PINS = {
    ROOT
    / "rust/src/contract/generated_tickets.rs": "e469d5a3f60745d32ac8103943a490a918d03948a34b023843b05031c91f0389",
    ROOT
    / "shared/contracts/supporter.ts": "f74633bfbfffec2e64157ad75c3cc71e0386e5c86d44d6cf09657cc23556469c",
    ROOT
    / "server/lib/supporter.ts": "4f337ddfc93ba4f0159dc8409a770e31ab39e44abb387e445cc9ca66bf1894ba",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    ROOT
    / "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    ROOT
    / "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    ROOT
    / "rust/src/contract/generated_supporter.rs": "d07ddd9b3c3d66075c3daac7402ade08b39dd0c20a2eec8301def261d3bfef4b",
    ROOT
    / "rust/src/contract/generated_seo.rs": "b0454c57d9724509eb0be0d96e0c5a9fc4c35d482956fc5d4cb6b04c48d738d2",
    ROOT
    / "rust/src/persistence/supporter_runtime_read_check.py": "485b5c554d96b8a871b7e3202b59e0a8fc02fb05e640eb2f4dba397112d445de",
    ROOT
    / "rust/src/persistence/supporter_runtime_read_tests.rs": "8a7f41da728ccc813992b2151fe77408138f160d3e0ac7e1506f5cbff37f6e90",
    ROOT
    / "rust/src/persistence/supporter_runtime_read.rs": "fd18557a351966ee12e79fac9ddda3557ddab216e348f35029f903c8c2862252",
    ROOT
    / "rust/src/api/user_settings_application.rs": "ab83cecff546bb25bc90021d0ea3122ac153db7203492609ff0c4f4c559d6d84",
    ROOT
    / "rust/src/api/user_settings_application_tests.rs": "7670a337dde1ae63d017531ef746092fa6bff4ca41a7a709c4c335a8fe9bd0ac",
    ROOT
    / "rust/src/api/user_settings_application_node_oracle.cjs": "0a19b81a1a0113320692db4c007e3f51c019db1539f836c5ebdcc37ffa79f8d9",
    ROOT
    / "rust/src/api/user_read.rs": "12e071cc0234b73a05b2affdb2866674e5146b66ff15ea2c25a3bb48e46043ae",
    ROOT
    / "rust/src/api/user_read_generated.rs": "fe2e8f602b41eb506e9bc1eb9660062279d60e0177ba8d40b59455538579b16c",
    ROOT
    / "rust/src/api/user_update.rs": "8ee1c291f34fee22ae930e1dda8b08cd9b24fd8b95d897230529e830eab0d0f8",
    ROOT
    / "rust/src/api/user_update_generated.rs": "33ddd39714887f7d4ce99b5a57ad735d08fccd563667e146e2db819be47ae31d",
    ROOT
    / "rust/src/api/ticket_lookup_ids.rs": "780e5049bf8c9a62af5aa2d3399ff85c1075f2a5e2ea296f37857b79e919ff6d",
    ROOT
    / "rust/src/api/tickets.rs": "71354ce9b2a942cc8e10fff164be3af47e6311e8817fd0e08d8ee0ff731b457d",
    ROOT
    / "rust/src/persistence/user_settings_sql.rs": "11b1cc0d8e525df0a02ed6bd2219cd556dae3c47cabb955ee176212eba9771a0",
    ROOT
    / "rust/src/persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    ROOT
    / "rust/src/persistence/user_ticket_cache_sql.rs": "0d44390b141366db157c7693cb10f606ae29b0964b2e33a13abb2f452a332299",
    ROOT
    / "rust/src/jobs/alert_metadata_normalization.rs": "178f40fbd4cc72d0cee4f4fdfa6db81c6d57d4551dbe2f892e737be5949223fb",
    ROOT
    / "rust/src/jobs/alert_subscription_rules.rs": "31742def17ee03a8c5d8535e936c7dbd4700285448fa3feaf23ff8ae54c18161",
    ROOT
    / "rust/src/contract/generated_alert_subscriptions.rs": "ea09f1471e05deedb1ca6d67fc412564b71c02b6279a22e476095c4b2bc47811",
    ROOT
    / "rust/src/contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    ROOT
    / "rust/src/contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    ROOT
    / "server/controllers/api/user.ts": "33714ad82ba3e17a9a6d61459a1c825370ef33c0ab7d2cfc66dbce07d45b35c9",
    ROOT
    / "server/models/UserSettings.ts": "7209240569f608e3470d13ca2d65a13586773e174d97c5a47550a80b95c7c800",
    ROOT
    / "server/lib/alertMetadata.ts": "c8279a68867946c9fce46a0d09cf30c896730d352fb24a9e221277f550328980",
    ROOT
    / "shared/lib/alertSubscriptions.ts": "e86ca26ec9c3b4f05f8e935658dcf5ee92dfc90a8c463a62cb4eb9b710cd2127",
    ROOT
    / "shared/lib/tickets.ts": "cd5c74f180d92e5b0acfbf66cab06b7bd0b90a32cfed11d75975880ef6ad8310",
    ROOT
    / "shared/lib/objects.ts": "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    ROOT
    / "shared/contracts/user.ts": "cc97070ee0ec110c0c178a996eadf98b29625a069d4168572aeca36d1913b45c",
    ROOT
    / "shared/data/wsf-core.json": "f190f291d20b10275dc82f5164d7497889f1bc84bc4214ecbf035a3d14c904c3",
    ROOT
    / "shared/data/terminals.json": "65777a87484c493560585930175c1484f5ebfbe5202a7584403030f197b2a8b7",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    Path(
        "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc"
    ): "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    Path(
        "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt"
    ): "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    Path(
        "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/clippy-driver"
    ): "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    Path(
        "/home/ubuntu/n/bin/node"
    ): "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    Path(
        "/home/linuxbrew/.linuxbrew/bin/ruff"
    ): "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    Path(
        "/usr/bin/bwrap"
    ): "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


# hash one reviewed input in bounded chunks
def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # bound memory independently of installed source size
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# reject source, dependency, or tool drift
def verify_pins() -> None:
    for source, expected in SOURCE_PINS.items():
        # every reviewed authority must retain its frozen bytes
        if digest(source) != expected:
            raise RuntimeError(f"changed user-settings application authority: {source}")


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
    # surface exact diagnostics for the failed command
    if result.returncode:
        raise RuntimeError(f"{command}:\n{result.stdout}")
    return result.stdout


# run the actual TypeScript oracle without any network namespace
def run_oracle() -> str:
    return run(
        BWRAP,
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
        "--chdir",
        ROOT,
        "--",
        NODE,
        ORACLE,
    )


# compose only the accepted contracts and persistence owners
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                '#![expect(clippy::duplicate_mod, reason = "held source owners independently import the same accepted scalar helpers until integration")]',
                "#![forbid(unsafe_code)]",
                "mod contract {",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod core_contract;',
                "pub use core_contract::*;",
                f'#[path = r"{SRC / "contract/generated_alert_subscriptions.rs"}"] pub mod generated_alert_subscriptions;',
                f'#[path = r"{SRC / "contract/generated_seo.rs"}"] pub mod generated_seo;',
                f'#[path = r"{SRC / "contract/generated_tickets.rs"}"] pub mod generated_tickets;',
                f'#[path = r"{SRC / "contract/generated_supporter.rs"}"] pub mod generated_supporter;',
                "}",
                "mod ssr {",
                f'#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;',
                "}",
                "mod http {",
                f'#[path = r"{SRC / "http/application_auth.rs"}"] pub mod application_auth;',
                "}",
                "mod api {",
                f'#[path = r"{SRC / "api/tickets.rs"}"] pub mod tickets;',
                f'#[path = r"{SRC / "api/ticket_lookup_ids.rs"}"] pub mod ticket_lookup_ids;',
                f'#[path = r"{SRC / "api/user_read.rs"}"] pub mod user_read;',
                f'#[path = r"{SRC / "api/user_update.rs"}"] pub mod user_update;',
                f'#[path = r"{MODULE}"] pub mod user_settings_application;',
                "}",
                "mod jobs {",
                f'#[path = r"{SRC / "jobs/alert_subscription_rules.rs"}"] pub mod alert_subscription_rules;',
                f'#[path = r"{SRC / "jobs/alert_metadata_normalization.rs"}"] pub mod alert_metadata_normalization;',
                "}",
                "mod persistence {",
                f'#[path = r"{SRC / "persistence/supporter_runtime_read.rs"}"] pub mod supporter_runtime_read;',
                f'#[path = r"{SRC / "persistence/keyed_find_or_create.rs"}"] pub mod keyed_find_or_create;',
                f'#[path = r"{SRC / "persistence/user_settings_sql.rs"}"] pub mod user_settings_sql;',
                f'#[path = r"{SRC / "persistence/user_ticket_cache_sql.rs"}"] pub mod user_ticket_cache_sql;',
                "}",
                "fn main() {}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# verify actual source parity and both Rust optimization profiles
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    actual = run_oracle()
    # repeated source execution rejects unstable locale or effect evidence
    if actual != run_oracle():
        raise RuntimeError("unstable user-settings application source oracle")
    rows = tuple(
        line
        for line in actual.splitlines()
        if line.startswith("USER_SETTINGS_APPLICATION\t")
    )
    # require both canonical source-order observations
    if rows != (
        "USER_SETTINGS_APPLICATION\tread\tfind-update-supporter\tsame-row",
        "USER_SETTINGS_APPLICATION\tupdate\tfind-update-prune-supporter\tcanonical-ticket-id",
    ):
        raise RuntimeError(f"incomplete user-settings application parity:\n{actual}")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-user-settings-application."
    ) as directory:
        temporary = Path(directory)
        root = temporary / "root.rs"
        write_root(root)
        common = ("--edition=2024", "--test", "-Dwarnings", root)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            temporary / "root.rmeta",
        )
        # identical source bytes must pass debug and optimized execution
        for profile in ("0", "3"):
            binary = temporary / f"tests-{profile}"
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
                "api::user_settings_application::tests::",
                "--test-threads=1",
            )
            # require the complete focused suite in each profile
            if "test result: ok. 7 passed; 0 failed" not in output:
                raise RuntimeError(output)
    verify_pins()
    print(
        "User settings application: 7 retained request-scope tests/profile, actual GET/POST source order and direct supporter SQL projection"
    )


if __name__ == "__main__":
    check()
