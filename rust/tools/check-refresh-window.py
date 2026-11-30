#!/usr/bin/env python3
"""compare bounded rust Pacific refresh windows with canonical Luxon output"""

import datetime
import hashlib
import pathlib
import struct
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
TZIF = pathlib.Path("/usr/share/zoneinfo/America/Los_Angeles")
POLICY = "rust/src/ssr/refresh_window.rs"
TRANSITIONS = "rust/src/ssr/refresh_window_transitions.rs"
TESTS = "rust/src/ssr/refresh_window_tests.rs"
ORACLE = "rust/src/ssr/refresh_window_oracle.rs"
NODE_ORACLE = "rust/src/ssr/refresh_window_node_oracle.cjs"
START_SECONDS = 946_684_800
END_SECONDS = 2_145_916_800
CONTEXT_END_SECONDS = 2_146_003_200
OFFSETS = (-28_800, -25_200)
ISOLATE = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
CLEAN_ENV = {
    "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "TS_NODE_PROJECT": "server/tsconfig.json",
}
PINNED = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    TZIF: "68977bb9ad6d186fefc6c7abd36010a66e30008dcb2d376087a41c49861e7268",
    ROOT
    / "scripts/register-esbuild.js": "61e92b4b1cd1349db354ab296bbd09ecd284087a8e65c95cd3c4ff0cc21ab2b2",
    ROOT
    / "server/tsconfig.json": "7953867a760c7e0444329b30acdfca245dc19732be958a46004a8f7204392ca2",
    ROOT
    / "shared/lib/ssrRefreshWindow.ts": "3fc876411d13996c7452c0db93bc375b0e7b942b8c674e350320eccc4c605f0a",
    ROOT
    / "node_modules/esbuild/lib/main.js": "61ec0ba144ff93f4bf0e96ad6fab6f430ede0aa13e27ace8063ed63ba416b3cd",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/tsconfig-paths/register.js": "fff6c32d217c6147376561b0a8afe6ae6d1389baba1de410fca0c365bc3f9686",
    ROOT
    / "node_modules/tsconfig-paths/lib/index.js": "4aecdb675769825d39657bfd6d4f76390ae3943d8db3df44fb15b5a5377cf285",
}


def run(*arguments, isolated=False, capture=False, data=None):
    """run one pinned command without inherited configuration"""
    command = [str(argument) for argument in arguments]
    # select the requested namespace boundary
    executed = [*ISOLATE, *command] if isolated else command
    return subprocess.run(
        executed,
        cwd=ROOT,
        env=CLEAN_ENV,
        input=data,
        stdout=subprocess.PIPE if capture else None,
        check=True,
    ).stdout


def tzif_header(data, position):
    """decode one TZif header and return its count tuple and data position"""
    if data[position : position + 4] != b"TZif":
        raise AssertionError("invalid TZif magic")
    counts = struct.unpack(">6I", data[position + 20 : position + 44])
    return counts, position + 44


def tzif_block_end(position, counts, time_size):
    """skip one TZif data block from its validated counts"""
    gmt_count, standard_count, leap_count, time_count, type_count, char_count = counts
    return (
        position
        + time_count * time_size
        + time_count
        + type_count * 6
        + char_count
        + leap_count * (time_size + 4)
        + standard_count
        + gmt_count
    )


def parse_tzif():
    """decode the pinned TZif v2 64-bit transition block"""
    data = TZIF.read_bytes()
    first_counts, first_data = tzif_header(data, 0)
    second_header = tzif_block_end(first_data, first_counts, 4)
    counts, position = tzif_header(data, second_header)
    _, _, _, time_count, type_count, _ = counts
    times = struct.unpack(f">{time_count}q", data[position : position + time_count * 8])
    position += time_count * 8
    indices = data[position : position + time_count]
    position += time_count
    types = []
    # retain only offset and DST metadata from each transition type
    for index in range(type_count):
        offset, is_dst, _ = struct.unpack(
            ">iBB", data[position + index * 6 : position + (index + 1) * 6]
        )
        types.append((offset, is_dst))
    return [(epoch, *types[type_index]) for epoch, type_index in zip(times, indices)]


def projected_rows(rows):
    """return the reviewed baseline and bounded transition rows"""
    before = [row for row in rows if row[0] < START_SECONDS]
    if not before:
        raise AssertionError("TZif has no reviewed baseline transition")
    baseline = before[-1][1]
    selected = [
        (epoch, offset)
        for epoch, offset, _ in rows
        if START_SECONDS <= epoch < CONTEXT_END_SECONDS
    ]
    if len(selected) != 76:
        raise AssertionError(f"unexpected bounded transition count: {len(selected)}")
    # reject any historical or otherwise unsupported offset type in the range
    if baseline not in OFFSETS or any(offset not in OFFSETS for _, offset in selected):
        raise AssertionError("unexpected bounded Pacific offset")
    return baseline, selected


def generated_projection(baseline, transitions):
    """render the deterministic Rust transition projection"""
    lines = [
        "// @generated from the pinned America/Los_Angeles TZif transition block.",
        "// checked by rust/tools/check-refresh-window.py; do not edit manually.",
        "",
        f"pub(super) const BASE_OFFSET_SECONDS: i32 = {baseline};",
        f"pub const REVIEWED_START_MILLIS: i64 = {START_SECONDS * 1000};",
        f"pub const REVIEWED_END_MILLIS: i64 = {END_SECONDS * 1000};",
        "",
        "pub(super) const TRANSITIONS: &[(i64, i32)] = &[",
    ]
    # retain every explicit TZif transition in chronological order
    for epoch, offset in transitions:
        lines.append(f"    ({epoch}, {offset}),")
    lines.extend(["];", ""])
    return "\n".join(lines)


def offset_at(transitions, baseline, utc_seconds):
    """return the pinned offset active at one UTC second"""
    offset = baseline
    # advance only through transitions at or before the instant
    for transition, next_offset in transitions:
        if transition > utc_seconds:
            break
        offset = next_offset
    return offset


def local_boundary(transitions, baseline, local_seconds):
    """resolve one 03:00 or 15:00 local boundary through pinned offsets"""
    matches = []
    # accept only candidates that round-trip through the TZif projection
    for offset in OFFSETS:
        candidate = local_seconds - offset
        if offset_at(transitions, baseline, candidate) == offset:
            matches.append(candidate)
    if len(matches) != 1:
        raise AssertionError(
            f"local boundary did not resolve uniquely: {local_seconds}"
        )
    return matches[0]


def fixtures(transitions, baseline):
    """cover every local boundary, TZif transition and range edge"""
    values = {START_SECONDS * 1_000, END_SECONDS * 1_000 - 1}
    local_epoch = datetime.date(1970, 1, 1)
    day = datetime.date(1999, 12, 31)
    final_day = datetime.date(2037, 12, 31)
    # exercise both sides and the exact instant of every local cache boundary
    while day <= final_day:
        local_day = (day - local_epoch).days * 86_400
        for hour in (3, 15):
            boundary = local_boundary(transitions, baseline, local_day + hour * 3_600)
            for delta in (-1, 0, 1):
                candidate = boundary * 1_000 + delta
                if START_SECONDS * 1_000 <= candidate < END_SECONDS * 1_000:
                    values.add(candidate)
        day += datetime.timedelta(days=1)
    # exercise both sides and the exact instant of every bounded DST transition
    for transition, _ in transitions:
        for delta in (-1, 0, 1):
            candidate = transition * 1_000 + delta
            if START_SECONDS * 1_000 <= candidate < END_SECONDS * 1_000:
                values.add(candidate)
    return sorted(values)


def compare(cases, node, rust):
    """report the first divergent epoch and window projection"""
    node_lines = node.decode().splitlines()
    rust_lines = rust.decode().splitlines()
    # require one observation for every bounded epoch
    if len(node_lines) != len(cases) or len(rust_lines) != len(cases):
        raise AssertionError(
            f"refresh result count differs: {len(cases)} / {len(node_lines)} / {len(rust_lines)}"
        )
    # compare one canonical projection at a time
    for index, (epoch, expected, actual) in enumerate(
        zip(cases, node_lines, rust_lines, strict=True)
    ):
        # stop on the first actionable mismatch
        if expected != actual:
            raise AssertionError(
                f"{index}:{epoch}: Node {expected!r} / Rust {actual!r}"
            )


def main():
    """compile and compare in bounded temporary storage"""
    # refuse unreviewed executable, zone or source replacement
    for path, expected in PINNED.items():
        with path.open("rb") as handle:
            # stop on any pinned input drift
            if hashlib.file_digest(handle, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized dependency: {path}")
    rows = parse_tzif()
    baseline, transitions = projected_rows(rows)
    cases = fixtures(transitions, baseline)
    fixture = ("\n".join(map(str, cases)) + "\n").encode()
    run(NODE, "--check", NODE_ORACLE, isolated=True)
    run(
        RUST / "rustfmt",
        "--edition",
        "2024",
        "--check",
        POLICY,
        TRANSITIONS,
        TESTS,
        ORACLE,
    )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-refresh-window-"
    ) as temporary:
        scratch = pathlib.Path(temporary)
        expected_projection = scratch / "refresh_window_transitions.rs"
        expected_projection.write_text(generated_projection(baseline, transitions))
        run(RUST / "rustfmt", "--edition", "2024", expected_projection)
        # reject hand-edited or stale transition projections
        if expected_projection.read_bytes() != (ROOT / TRANSITIONS).read_bytes():
            raise AssertionError("Pacific transition projection differs")
        test_binary = scratch / "refresh-window-tests"
        test_metadata = scratch / "refresh-window-tests.rmeta"
        oracle_binary = scratch / "refresh-window-oracle"
        oracle_metadata = scratch / "refresh-window-oracle.rmeta"
        run(
            RUST / "rustc",
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            TESTS,
            "-o",
            test_binary,
        )
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            "--emit=metadata",
            TESTS,
            "-o",
            test_metadata,
        )
        run(test_binary, isolated=True)
        run(
            RUST / "rustc",
            "--edition=2024",
            "-D",
            "warnings",
            ORACLE,
            "-o",
            oracle_binary,
        )
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "-D",
            "warnings",
            "--emit=metadata",
            ORACLE,
            "-o",
            oracle_metadata,
        )
        node = run(
            NODE,
            "scripts/register-esbuild.js",
            NODE_ORACLE,
            isolated=True,
            capture=True,
            data=fixture,
        )
        rust = run(oracle_binary, isolated=True, capture=True, data=fixture)
        compare(cases, node, rust)
    print(
        f"Pacific refresh window parity: {len(cases)} boundary and transition instants, "
        f"{len(transitions)} pinned TZif transitions"
    )


# run only as a direct validation command
if __name__ == "__main__":
    main()
