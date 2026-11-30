#!/usr/bin/env python3
"""Verify actual scheduled normal-vessel assignment SQL against actual installed Sequelize owners."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
PERSISTENCE = SRC / "persistence"
JS_NUMBER_TEXT = ROOT / "rust/spikes/js_number_text.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
MODULE = PERSISTENCE / "normal_route_vessel_sql.rs"
TESTS = PERSISTENCE / "normal_route_vessel_sql_tests.rs"
ORACLE = PERSISTENCE / "normal_route_vessel_sql_node_oracle.cjs"
SOURCE_PINS = {
    ROOT
    / "rust/src/persistence/normal_route_vessel_sql.rs": "28fc68f068cfd17255d728c4194563cff42ff6014950cfc46763be6a2a85b742",
    ROOT
    / "rust/src/persistence/normal_route_vessel_sql_tests.rs": "b2cb9bbd9f2fe31b3a98fb1faa51e4c3a47c9f4cf2e14d37a61d23d1dd95118d",
    ROOT
    / "rust/src/persistence/normal_route_vessel_sql_node_oracle.cjs": "a751c2f27560088dee0d3bd93c98adc294e662d02bde7d02f28091594f279c14",
    ROOT
    / "rust/src/jobs/wsf_normal_route_vessels.rs": "7fa2b4dde21fd9e79739ead840f0c18536b705fe34c28d44006550faf9d7ea5f",
    ROOT
    / "server/lib/wsf/updateNormalRouteVessels.ts": "c282903387095ed26a9a97b8ca146e7d19339574b36fde69be41237c395eb5bf",
    ROOT
    / "server/models/NormalRouteVessel.ts": "2d66cef45a1c3cd119aa78dfbfd7382323c4ad17cc9dd02c0eeb92b03d5b28e6",
    ROOT
    / "server/migrations/20260624000100-create-normal-route-vessels.js": "916c6473c20c9a173c44ae4a3ecf36c180d50fa6c0cc2ee4106b99a3ce97b7f3",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/sequelize/package.json": "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    ROOT
    / "yarn.lock": "7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1",
    JS_NUMBER_TEXT: "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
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
            raise RuntimeError(f"changed normal route vessel SQL authority: {source}")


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


# Compile the actual normal-route job type and persistence owner in one graph.
def write_root(path: Path) -> None:
    path.write_text(
        "\n".join(
            (
                "#![allow(dead_code, unused_imports)]",
                "#![forbid(unsafe_code)]",
                "mod jobs {",
                f'#[path = r"{SRC / "jobs/wsf_normal_route_vessels.rs"}"] pub mod wsf_normal_route_vessels;',
                "}",
                "mod persistence {",
                f'#[path = r"{MODULE}"] pub mod normal_route_vessel_sql;',
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


# Encode exact inert source values in Rust's typed bind observation representation.
def expected_rows(observed: str) -> list[str]:
    import json

    def text(value: str) -> str:
        return f"Text({json.dumps(value, ensure_ascii=False)})"

    def integer(value: int) -> str:
        return f"Integer({value})"

    def array(kind: str, values: list) -> str:
        return f"{kind}({json.dumps(values, ensure_ascii=False)})"

    def timestamp(value: str, expected: str, millis: int) -> str:
        if value != expected:
            raise RuntimeError("actual model timestamp drift")
        return f"TimestampMillis({millis})"

    names = (
        "delete-all",
        "delete-stale",
        "find-existing",
        "detached-update",
        "awaited-save",
        "find-unchanged",
        "find-new",
        "create",
    )
    result = []
    found = []
    for raw in observed.splitlines():
        row = raw.split("\t")
        if row[0] == "NORMAL_VESSEL_SQL":
            _, label, sql, raw_binds = row
            binds = json.loads(raw_binds)
            found.append(label)
            if label == "delete-all":
                assert not binds
                sql = sql.replace("'fixture-route'", "$1")
                rendered = [text("fixture-route")]
            elif label == "delete-stale":
                assert not binds
                sql = sql.replace("'fixture-route'", "$1").replace(
                    "NOT IN ('fixture-existing', 'fixture-unchanged', 'fixture-new')",
                    "<> ALL($2::text[])",
                )
                rendered = [
                    text("fixture-route"),
                    array(
                        "TextArray",
                        ["fixture-existing", "fixture-unchanged", "fixture-new"],
                    ),
                ]
            elif label.startswith("find-"):
                assert not binds
                vessel = label.replace("find-", "fixture-")
                sql = sql.replace("'fixture-route'", "$1").replace(f"'{vessel}'", "$2")
                rendered = [text("fixture-route"), text(vessel)]
            elif label in {"detached-update", "awaited-save"}:
                assert len(binds) == 4
                rendered = [
                    integer(binds[0]),
                    text(binds[1]),
                    timestamp(
                        binds[2], "2026-11-25 12:34:56.790 +00:00", 1795610096790
                    ),
                    integer(binds[3]),
                ]
            elif label == "create":
                assert len(binds) == 15
                rendered = [text(value) for value in binds[:3]]
                assert isinstance(binds[3], bool)
                rendered.append("Boolean(" + str(binds[3]).lower() + ")")
                rendered.extend(text(value) for value in binds[4:6])
                rendered.extend(integer(value) for value in binds[6:9])
                rendered.extend(
                    [
                        array(
                            "JsonPositions",
                            [float(value) for value in json.loads(binds[9])],
                        ),
                        array("JsonDates", json.loads(binds[10])),
                    ]
                )
                rendered.extend([integer(binds[11]), text(binds[12])])
                rendered.extend(
                    timestamp(value, "2026-11-25 12:34:56.793 +00:00", 1795610096793)
                    for value in binds[13:]
                )
            else:
                raise RuntimeError(f"unexpected actual source query: {label}")
            result.append(f"NORMAL_VESSEL_SQL\t{label}\t{sql}\t[{', '.join(rendered)}]")
        elif row[0] == "NORMAL_VESSEL_SOURCE":
            if row[1:] != ["5", "2-updates-first-outlives-second"]:
                raise RuntimeError("actual overlapping write source changed")
            result.append(raw)
        elif row[0] == "NORMAL_VESSEL_RUNTIME":
            if row[1:] != [
                "342",
                "b98b6d4335bb07b333b38a25fc289720e8b4354d8fbaf7651ac46d524371290d",
            ]:
                raise RuntimeError("installed runtime closure drift")
        else:
            raise RuntimeError(f"unexpected source observation: {row}")
    if tuple(found) != names or len(result) != 9:
        raise RuntimeError("missing complete actual source evidence")
    return result


# Compare actual source observations and focused debug/optimized candidate executions.
def check() -> None:
    verify_pins()
    run(RUFF, "check", "--no-cache", __file__)
    run(RUFF, "format", "--no-cache", "--check", __file__)
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    observed = run(NODE, ORACLE)
    if observed != run(NODE, ORACLE):
        raise RuntimeError("unstable actual normal-vessel source observations")
    expected = expected_rows(observed)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-normal-vessel-sql."
    ) as directory:
        temp = Path(directory)
        root = temp / "root.rs"
        number_text = temp / "libjs_number_text.rlib"
        write_root(root)
        run(
            RUST / "rustc",
            "--edition=2024",
            "--crate-type=rlib",
            "--crate-name=js_number_text",
            JS_NUMBER_TEXT,
            "-o",
            number_text,
        )
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            root,
            "--extern",
            f"js_number_text={number_text}",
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
                "--extern",
                f"js_number_text={number_text}",
                "-o",
                binary,
            )
            output = run(
                binary,
                "persistence::normal_route_vessel_sql::tests::",
                "--nocapture",
                "--test-threads=1",
            )
            rows = []
            for line in output.splitlines():
                start = line.find("NORMAL_VESSEL_")
                if start != -1:
                    rows.append(line[start:])
            if "test result: ok. 4 passed; 0 failed" not in output or rows != expected:
                raise RuntimeError(
                    f"candidate normal-vessel SQL or test changed:\n{output}\n{expected}"
                )
    verify_pins()
    print(
        "Actual normal route vessel SQL: 4 tests/profile, 8 complete installed statements/binds, 1 overlapping-source custody observation"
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
