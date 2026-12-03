#!/usr/bin/env python3
"""Verify actual layered ticket lookup source against actual installed Sequelize owners."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = API / "ticket_lookup_service.rs"
TESTS = API / "ticket_lookup_service_tests.rs"
ORACLE = API / "ticket_lookup_service_node_oracle.cjs"
SOURCE_PINS = {
    ROOT
    / "rust/spikes/js_whitespace.rs": "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    ROOT
    / "rust/src/api/ticket_lookup_ids_tests.rs": "5d154b94ebe02302fa5875d7dfa423b8dbaf9ccc49398a2276db09fe287f4075",
    ROOT
    / "rust/src/api/ticket_lookup_ids.rs": "780e5049bf8c9a62af5aa2d3399ff85c1075f2a5e2ea296f37857b79e919ff6d",
    ROOT
    / "rust/src/api/ticket_lookup_service.rs": "2ea97ccf5df1d07fb4d0015359ec800c42368e13f8e96564faae4715a5013afd",
    ROOT
    / "rust/src/api/ticket_lookup_service_tests.rs": "4090b693a4e73ca6e7999ab32e93dc799f92c5833e8eba19e27d614815d2cbfb",
    ROOT
    / "rust/src/api/ticket_lookup_service_node_oracle.cjs": "5aa19b114346f200963f732d8be12cd80a173a116e32a97b002977d1995b76a2",
    ROOT
    / "rust/src/api/tickets.rs": "71354ce9b2a942cc8e10fff164be3af47e6311e8817fd0e08d8ee0ff731b457d",
    ROOT
    / "rust/src/api/admin_ticket_settings.rs": "c6d24f29702be74f24b731ead3a2bd74c9bce5e0b1aed0ac719ae4eccec53d92",
    ROOT
    / "rust/src/api/generated_ticket.rs": "4469be85e8ab91d2b9953669c47749476c37387be306334e445b2541df6b2f6d",
    ROOT
    / "rust/src/contract/generated_tickets.rs": "e469d5a3f60745d32ac8103943a490a918d03948a34b023843b05031c91f0389",
    ROOT
    / "rust/src/contract/mod.rs": "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    ROOT
    / "rust/src/contract/generated.rs": "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    ROOT
    / "rust/src/contract/generated_schedule.rs": "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "rust/src/contract/generated_admin.rs": "170d56f6af4f63c65a117ed8cd86334c24310b7fda53501187db4eca760fdd98",
    ROOT
    / "rust/src/http/application_auth.rs": "1ff38db684d6fdd1d494c038dad85b64948605f31568df33260157cddef2386a",
    ROOT
    / "rust/src/http/application_owner.rs": "98c52a8e55f9d8cbc2cf336953528fec6d7d4baae6436a487865da7f747e1f40",
    ROOT
    / "rust/src/http/admin_typed_confirmation.rs": "8e3e6ebaa94129143ba10a94627ab41c2497541f21f4ef181b0532e1a74d3d13",
    ROOT
    / "rust/src/http/admin_confirmation_normalization.rs": "172744c38fa85d6f6185caba1269ea6d5ee47b4a676639e28680e057c86f36f2",
    ROOT
    / "rust/src/http/generated_confirmation_normalization.rs": "86917e2a87cf8d632535ab0dd0e6ea6a666e7fa4c7f855fb64226c435034e599",
    ROOT
    / "rust/src/persistence/keyed_find_or_create.rs": "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    ROOT
    / "rust/src/persistence/admin_ticket_settings_sql.rs": "255e5fef04972a7cfef949f1f9c16c276d422550f8732dd18f7ffe9fb1906bc1",
    ROOT
    / "rust/src/persistence/admin_ticket_settings_sql_tests.rs": "b428dad845220858369e415b8a078f4c9d066672e57f40b2abc905d99ee22ed9",
    ROOT
    / "rust/src/persistence/user_ticket_cache_sql.rs": "0d44390b141366db157c7693cb10f606ae29b0964b2e33a13abb2f452a332299",
    ROOT
    / "rust/src/persistence/user_ticket_cache_sql_tests.rs": "1cd745c330525af8bab45288247befa2b47864075678f20cad95ba0c3872dc24",
    ROOT
    / "server/lib/wsf/ticketLookup.ts": "eae13674cb4347ae2fa40c41820d54bf48b5ca70ff99873bc012980a6adaae1e",
    ROOT
    / "server/lib/wsf/ticketSettings.ts": "628f8358f47394d4183cb2ea81c342ad6dfb1ef9ad26c697bae71791a7821600",
    ROOT
    / "server/lib/wsf/userTicketCache.ts": "071c48547ca4be669c8c52d0d047ee2ed9629ea39f7761ccd7f4e16d77c38bdd",
    ROOT
    / "shared/lib/tickets.ts": "cd5c74f180d92e5b0acfbf66cab06b7bd0b90a32cfed11d75975880ef6ad8310",
    ROOT
    / "shared/contracts/tickets.ts": "f246df2341cead39534589f1b9e44572c069d414bfcd5b5fc059753a0617b563",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
}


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
            raise RuntimeError(f"changed ticket lookup source authority: {source}")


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


# Compile the actual combined API and SQL graph, without a parallel fixture contract.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/mod.rs"}"] mod core_contract;',
                f'#[path = r"{SRC / "contract/generated_tickets.rs"}"] pub mod generated_tickets;',
                f'#[path = r"{SRC / "contract/generated_admin.rs"}"] pub mod generated_admin;',
                "mod contract { pub use crate::core_contract::*; pub use crate::generated_admin; pub use crate::generated_tickets; }",
                "mod http {",
                *(
                    f'#[path = r"{SRC / f"http/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "application_auth",
                        "application_owner",
                        "admin_typed_confirmation",
                    )
                ),
                "}",
                "mod api {",
                *(
                    f'#[path = r"{SRC / f"api/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "tickets",
                        "admin_ticket_settings",
                        "ticket_lookup_ids",
                        "ticket_lookup_service",
                    )
                ),
                "}",
                "mod persistence {",
                *(
                    f'#[path = r"{SRC / f"persistence/{module}.rs"}"] pub mod {module};'
                    for module in (
                        "keyed_find_or_create",
                        "admin_ticket_settings_sql",
                        "user_ticket_cache_sql",
                    )
                ),
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Extract a complete labeled case from actual Node or Rust test stdout.
def observations(output: str, prefix: str = "TICKET_LOOKUP\t") -> list[str]:
    rows = []
    for line in output.splitlines():
        start = line.find(prefix)
        if start != -1:
            rows.append(line[start:])
    return sorted(rows)


# Verify source behavior and combined Rust graph under both build profiles.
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
        API / "ticket_lookup_ids.rs",
        API / "ticket_lookup_ids_tests.rs",
    )
    node = run(NODE, ORACLE)
    observed = observations(node)
    ids = observations(node, "TICKET_ID\t")
    if len(ids) != 17:
        raise RuntimeError("missing canonical source lookup-ID cases")
    if len(observed) != 9 or node != run(NODE, ORACLE):
        raise RuntimeError("unstable or missing actual ticket lookup source cases")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-ticket-lookup."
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
                "api::ticket_lookup_service::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            if (
                "test result: ok. 8 passed; 0 failed" not in output
                or observations(output) != observed
            ):
                raise RuntimeError(
                    f"ticket lookup test or source trace mismatch:\n{output}\n{observed}"
                )
            output = run(
                binary,
                "api::ticket_lookup_ids::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            if (
                "test result: ok. 2 passed; 0 failed" not in output
                or observations(output, "TICKET_ID\t") != ids
            ):
                raise RuntimeError(
                    f"ticket lookup ID source trace mismatch:\n{output}\n{ids}"
                )
            for owner, count in (
                ("admin_ticket_settings_sql", 4),
                ("user_ticket_cache_sql", 5),
            ):
                output = run(
                    binary, f"persistence::{owner}::tests::", "--test-threads=1"
                )
                if f"test result: ok. {count} passed; 0 failed" not in output:
                    raise RuntimeError(output)
    verify_pins()
    print(
        "Actual layered ticket lookup: 8 service + 2 ID + 9 persistence tests/profile, 26 exact TypeScript source cases"
    )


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
