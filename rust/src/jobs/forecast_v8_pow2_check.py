#!/usr/bin/env python3
"""check exact pinned-node binary exponentiation in isolated scalar rust."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
LIBM = Path("/usr/lib/x86_64-linux-gnu/libm.so.6")
JOBS = ROOT / "rust/src/jobs"
PINNED_FILES = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    LIBM: "37b9e6c977b2a0b02a110d93eb8f01b643c9848653f18bd51682c5279ac88f54",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    JOBS
    / "forecast_demand_shock_signal.rs": "ac86ff87112e7d362ff86ab766087f72e59fe80532b966d9f7bc29ad87f030fb",
    JOBS
    / "forecast_v8_pow2.rs": "0493a18b361c95e8aba4a41093499f1abd3e2ab4a213bd979b697f6d8310c674",
    JOBS
    / "forecast_v8_pow2_tests.rs": "cf4d1d5484464befa126a06c1ce44e01308a1323533ae3676819f4fc489c2c79",
    JOBS
    / "forecast_v8_pow2_node_fixture.cjs": "1282dad64babafa5e57ae86e0ff43c58072e1b01cf63c4b5e6ceb509ba677dc8",
}
EXPECTED_NODE = "v24.16.0"
EXPECTED_V8 = "13.6.233.17-node.49"
EXPECTED_CASES = 8305


def run(scratch: Path, *command: object, standard_input: str | None = None) -> str:
    """run one pinned command with read-only mounts and no network."""
    arguments = [str(value) for value in command]
    isolated = [
        str(BWRAP),
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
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
        "--bind",
        str(scratch),
        str(scratch),
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
        "HOME=/nonexistent",
        "LC_ALL=C",
        "NODE_DISABLE_COMPILE_CACHE=1",
        f"PATH={RUST}:/usr/bin:/bin",
        "PYTHONDONTWRITEBYTECODE=1",
        "RUST_BACKTRACE=0",
        f"TMPDIR={scratch}",
        *arguments,
    ]
    completed = subprocess.run(
        isolated,
        check=False,
        cwd=ROOT,
        env={"PATH": "/usr/bin:/bin"},
        input=standard_input,
        capture_output=True,
        text=True,
    )
    # preserve complete diagnostics from the first failed isolated command
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def passed_tests(output: str, profile: str) -> int:
    """return the exact nonzero passing count from one rust test profile."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # an absent or empty summary is not test evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"{profile} test summary missing:\n{output}")
    return int(match.group(1))


def verify_source_shape(source: Path) -> None:
    """reject runtime delegation, native approximations and ungrounded branches."""
    text = source.read_text(encoding="utf-8")
    compact = "".join(text.split())
    obligations = {
        "concrete port": "implForecastDemandShockPow2PortforForecastV8Pow2",
        "canonical nan": "f64::from_bits(0x7ff8_0000_0000_0000)",
        "fused source operation": ".mul_add(",
        "subnormal reconstruction": "fnexp_special_case(",
        "v8 routing": "V813.6.233.17-node.49routes`Float64Pow`through`std::pow`",
        "glibc attribution": "underGNULGPL-2.1-or-later",
        "audited node source": "0582ca75d4d3e8c58b784734ef7ddf891e5154bf8e35c4d550ea2263265859fc",
        "audited glibc source": "b20f5c7a2ce3890ac2fdb8b6fcf7ae1c42ad3daef6f4eb418b6a80211ab21a1d",
    }
    # every anchor keeps the reviewed fixed-base implementation explicit
    for label, obligation in obligations.items():
        # one missing anchor invalidates the reviewed implementation shape
        if obligation not in compact:
            raise RuntimeError(f"forecast V8 pow2 source drifted: {label}")
    forbidden = [
        ".powf(",
        ".exp2(",
        "unsafe",
        'extern"',
        "std::process",
        "Command::",
        "libc::",
        "fallback",
        "approximation",
    ]
    # no host call or alternate approximation may replace the scalar implementation
    for token in forbidden:
        # one forbidden token invalidates the dependency-free boundary
        if token in compact:
            raise RuntimeError(f"forbidden forecast V8 pow2 token: {token}")
    table_match = re.search(
        r"const EXP_TABLE: \[u64; 256\] = \[(.*?)\];", text, re.DOTALL
    )
    # the complete glibc exp table is required for every reduction bucket
    if (
        table_match is None
        or len(re.findall(r"0x[0-9a-f]+", table_match.group(1))) != 256
    ):
        raise RuntimeError("forecast V8 pow2 exp table is incomplete")


def parse_node_protocol(output: str) -> tuple[list[str], list[str]]:
    """return exact input and result payloads from the pinned node fixture."""
    lines = output.splitlines()
    expected_header = [
        f"node={EXPECTED_NODE}",
        f"v8={EXPECTED_V8}",
        f"cases={EXPECTED_CASES}",
    ]
    # changed runtime identity or vector count invalidates the differential
    if lines[:3] != expected_header or len(lines) != EXPECTED_CASES + 3:
        raise RuntimeError(f"forecast V8 pow2 protocol header drifted:\n{output[:500]}")
    inputs: list[str] = []
    outputs: list[str] = []
    labels: list[str] = []
    # require every ordered row to carry one exact binary64 input and result
    for line in lines[3:]:
        fields = line.split("\t")
        # malformed rows cannot provide exact bit evidence
        if len(fields) != 3 or not all(
            re.fullmatch(r"[0-9a-f]{16}", value) for value in fields[1:]
        ):
            raise RuntimeError(f"malformed forecast V8 pow2 row: {line}")
        labels.append(fields[0])
        inputs.append(fields[1])
        outputs.append(fields[2])
    required_labels = {
        "negative-infinity",
        "payload-nan",
        "negative-min-subnormal-exponent",
        "subnormal-output",
        "underflow-tie",
        "observed-ulp-1179-5400",
        "observed-ulp-82-604800",
        "observed-ulp-7373-15552000",
        "dense-8280",
    }
    # named hostile and historical cases cannot be displaced by dense rows
    if not required_labels.issubset(labels):
        raise RuntimeError("forecast V8 pow2 named boundary coverage drifted")
    return inputs, outputs


def oracle_source(source: Path, signal: Path) -> str:
    """return one standalone rust binary that emits output payloads from stdin."""
    return (
        "#[allow(dead_code)]\n"
        "mod jobs {\n"
        f'    #[path = r"{signal}"] pub mod forecast_demand_shock_signal;\n'
        f'    #[path = r"{source}"] pub mod forecast_v8_pow2;\n'
        "}\n"
        "use std::io::{self, BufRead};\n"
        "fn main() {\n"
        "    // evaluate every exact fixture payload without parsing decimal numbers\n"
        "    for line in io::stdin().lock().lines() {\n"
        '        let line = line.expect("read exponent payload");\n'
        '        let bits = u64::from_str_radix(&line, 16).expect("hex exponent payload");\n'
        "        let result = jobs::forecast_v8_pow2::pow2(f64::from_bits(bits));\n"
        '        println!("{:016x}", result.to_bits());\n'
        "    }\n"
        "}\n"
    )


def main() -> None:
    """pin authority, lint, test and differentially verify both rust profiles."""
    # reject any replaced tool, runtime authority or reviewed implementation input
    for path, expected in PINNED_FILES.items():
        with path.open("rb") as artifact:
            actual = hashlib.file_digest(artifact, "sha256").hexdigest()
        # stop before executing an unreviewed artifact
        if actual != expected:
            raise RuntimeError(f"unrecognized pinned artifact: {path}")

    source = JOBS / "forecast_v8_pow2.rs"
    tests = JOBS / "forecast_v8_pow2_tests.rs"
    fixture = JOBS / "forecast_v8_pow2_node_fixture.cjs"
    signal = JOBS / "forecast_demand_shock_signal.rs"
    verify_source_shape(source)

    # retain all generated compiler artifacts only on bounded memory-backed scratch
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-v8-pow2-"
    ) as directory:
        scratch = Path(directory)
        run(scratch, RUST / "rustfmt", "--edition=2024", "--check", source, tests)
        run(scratch, NODE, "--check", fixture)
        node_output = run(scratch, NODE, fixture)
        inputs, expected_outputs = parse_node_protocol(node_output)
        standard_input = "\n".join(inputs) + "\n"

        harness = scratch / "forecast_v8_pow2_tests_harness.rs"
        harness.write_text(
            "mod jobs {\n"
            f'    #[path = r"{signal}"] pub mod forecast_demand_shock_signal;\n'
            f'    #[path = r"{source}"] pub mod forecast_v8_pow2;\n'
            "}\n"
            "#[cfg(test)]\n"
            f'#[path = r"{tests}"] mod forecast_v8_pow2_tests;\n',
            encoding="utf-8",
        )
        flags = [
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            "-A",
            "dead-code",
            harness,
        ]
        run(
            scratch,
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "forecast_v8_pow2.rmeta",
        )
        test_counts: list[int] = []
        # both compiler profiles must retain the same exact boundary tests
        for profile, slug, optimization in (
            ("debug", "debug", []),
            ("opt-level=3", "optimized", ["-O"]),
        ):
            test_binary = scratch / f"forecast_v8_pow2_tests_{slug}"
            run(scratch, RUST / "rustc", *optimization, *flags, "-o", test_binary)
            test_counts.append(passed_tests(run(scratch, test_binary), profile))

        oracle = scratch / "forecast_v8_pow2_oracle.rs"
        oracle.write_text(oracle_source(source, signal), encoding="utf-8")
        differential_counts: list[int] = []
        # compare every result bit in both compiler profiles with pinned node
        for profile, slug, optimization in (
            ("debug", "debug", []),
            ("opt-level=3", "optimized", ["-O"]),
        ):
            oracle_binary = scratch / f"forecast_v8_pow2_oracle_{slug}"
            run(
                scratch,
                RUST / "rustc",
                *optimization,
                "--edition=2024",
                "-D",
                "warnings",
                oracle,
                "-o",
                oracle_binary,
            )
            actual_outputs = run(
                scratch, oracle_binary, standard_input=standard_input
            ).splitlines()
            # a single payload difference rejects the candidate implementation
            if actual_outputs != expected_outputs:
                mismatch = next(
                    (
                        index
                        for index, (actual, expected) in enumerate(
                            zip(actual_outputs, expected_outputs, strict=False)
                        )
                        if actual != expected
                    ),
                    min(len(actual_outputs), len(expected_outputs)),
                )
                raise RuntimeError(
                    f"forecast V8 pow2 {profile} mismatch at row {mismatch}: "
                    f"input={inputs[mismatch] if mismatch < len(inputs) else 'missing'} "
                    f"actual={actual_outputs[mismatch] if mismatch < len(actual_outputs) else 'missing'} "
                    f"expected={expected_outputs[mismatch] if mismatch < len(expected_outputs) else 'missing'}"
                )
            differential_counts.append(len(actual_outputs))

    # both profiles must execute the identical closed evidence set
    if test_counts[0] != test_counts[1] or differential_counts != [EXPECTED_CASES] * 2:
        raise RuntimeError("forecast V8 pow2 profile evidence count drifted")
    print(
        f"forecast V8 pow2: {test_counts[0]} tests passed in debug and opt-level=3; "
        f"{EXPECTED_CASES} exact pinned Node/V8 vectors matched per profile "
        "under read-only no-network isolation (no packages, process dependency, ffi, "
        "unsafe or native pow approximation)"
    )


# execute only through the direct checker entry point
if __name__ == "__main__":
    main()
