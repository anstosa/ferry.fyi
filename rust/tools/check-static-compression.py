#!/usr/bin/env python3
"""compare the rust header plan with installed compression"""

import hashlib
import json
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
ORACLE = "rust/src/http/static_compression_oracle.rs"
NODE_ORACLE = "rust/src/http/static_compression_node_oracle.cjs"
POLICY = "rust/src/http/static_compression_policy.rs"
MIME_TABLE = "rust/src/http/generated_compressible_mime.rs"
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
}
PINNED = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    ROOT
    / "node_modules/compression/index.js": "332fbd6dca91e7a8937398dabf967df2d66e53908a1174a648860346fff40c61",
    ROOT
    / "node_modules/negotiator/index.js": "2e01e2337b17fb2036c1cd4e43832370510950f0cfdfbab63d67877879c542ae",
    ROOT
    / "node_modules/negotiator/lib/encoding.js": "b1a7d9ac13dd4441361504233bcbb2ddd2ff0545910c3d42edfb5444b5d92437",
    ROOT
    / "node_modules/compressible/index.js": "95c3bfff3e8e1719d93c7784adb4f24dc1ed3371ac2446067a58717bd9ad8bcd",
    ROOT
    / "node_modules/vary/index.js": "8e40311960636d40473c57e335bbca115036766bf150df296b941256432ab410",
    ROOT
    / "node_modules/on-headers/index.js": "76682a9fc3bbe62975176e2541f39a8168877d828d5cad8b56461fc36ac2b856",
    ROOT
    / "node_modules/bytes/index.js": "893fcbbbe962dc00e40dc2e4b20e76e92d874dd257345003c6575d940e91a37f",
    ROOT
    / "node_modules/mime-db/index.js": "2ccebf3d525708c915c6a86ffbb68e5023d34c9bc30b6b4021db9ebbc6ca9ecc",
    ROOT
    / "node_modules/mime-db/db.json": "96b8a5746867c832ab56743c05e46e73c9facb04879677df0b356f20496cb6cd",
    ROOT
    / "node_modules/safe-buffer/index.js": "184d5c4a83512e3f49d4d5b52f7073f601f933bad11f1fbb3ad364ca5e6478e1",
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
        # capture only explicit oracle output
        stdout=subprocess.PIPE if capture else None,
        check=True,
    ).stdout


def marker(value):
    """encode absent and explicit-empty headers"""
    # encode one absent header
    if value is None:
        return "-"
    # encode one explicit empty header
    if value == "":
        return "~"
    return value


def make_cases():
    """cover mime and middleware-order combinations"""
    cases = []
    seen = set()

    def add(label, **changes):
        """add one unique static response row"""
        row = {
            "route": "middleware",
            "method": "GET",
            "content_type": "text/plain; charset=utf-8",
            "cache": None,
            "vary": None,
            "length": None,
            "encoding": None,
            "accept": "br",
            "body": "end",
            "body_length": "1024",
        }
        row.update(changes)
        fields = [
            label,
            row["route"],
            row["method"],
            marker(row["content_type"]),
            marker(row["cache"]),
            marker(row["vary"]),
            marker(row["length"]),
            marker(row["encoding"]),
            marker(row["accept"]),
            row["body"],
            row["body_length"],
        ]
        # fixture fields are deliberately header-line safe
        assert all(
            "\t" not in value and "\n" not in value and "\r" not in value
            for value in fields
        )
        line = "\t".join(fields)
        # retain each distinct input once
        if line not in seen:
            seen.add(line)
            cases.append(line)

    database = json.loads((ROOT / "node_modules/mime-db/db.json").read_text())
    # exercise every current database name, including fallback-only records
    for index, name in enumerate(sorted(database)):
        add(f"mime-{index}", content_type=name, length="1024")

    # exercise fallback and parameter parsing
    for index, content_type in enumerate(
        [
            None,
            "",
            "TEXT/X-FERRY",
            "application/problem+json",
            "model/example+xml",
            "image/jpeg",
            " text/plain ; charset=utf-8",
        ]
    ):
        add(f"type-{index}", content_type=content_type)

    accepts = [
        None,
        "",
        "br",
        "gzip",
        "deflate",
        "identity",
        "*",
        "gzip, br",
        "br, gzip",
        "gzip;q=.5, br;q=.5",
        "deflate;q=1, identity;q=1",
        "*;q=0",
        "gzip;q=0",
        "GZIP",
        "Br",
        "br;q=bogus",
        "br;q=0.5junk",
        "br;q=Infinity",
        "gzip;q=Infinity,br;q=Infinity",
        "gzip;q=2,br;q=1",
        "gzip;Q=0",
        "gzip;q=0;q=1",
        "gzip ; q = 0.4",
        " gzip ;q=.7 ",
        ",,gzip",
        "compress",
        "br;q=-1, gzip;q=.2",
        "*;q=.8, identity;q=.1",
        "*;q=.8, identity;q=0",
        "identity;q=0, *;q=.1",
        "br;q=0, gzip;q=0, deflate;q=0, identity;q=0",
        "g zip",
        "br;foo=x;q=.4",
        "br;q=1e-2",
        "br;q=1e",
        "br;q=+0.7",
    ]
    lengths = [
        None,
        "",
        "0",
        "1023",
        "1024",
        "1025",
        "bogus",
        " 1024 ",
        "1e3",
        "1e4",
        "0x400",
        "0b10000000000",
        "Infinity",
        "inf",
    ]
    encodings = [None, "", "identity", "Identity", "gzip", "br"]
    # cross the late gates so an ordering error cannot hide behind a single fixture
    for accept_index, accept in enumerate(accepts):
        # cross every published length shape
        for length_index, length in enumerate(lengths):
            # cross prior content encodings
            for encoding_index, encoding in enumerate(encodings):
                add(
                    f"cross-{accept_index}-{length_index}-{encoding_index}",
                    accept=accept,
                    length=length,
                    encoding=encoding,
                )

    # exercise transform directives
    for index, cache in enumerate(
        [
            None,
            "",
            "no-transform",
            "public,no-transform",
            "public, NO-TRANSFORM ,x",
            "xno-transform",
            "no-transform=x",
        ]
    ):
        add(f"cache-{index}", cache=cache)
    # exercise vary preservation and wildcard collapse
    for index, vary in enumerate(
        [
            None,
            "",
            "Host",
            "host, ACCEPT-ENCODING",
            "*",
            "Host ",
            "Host,Accept-Encoding",
            "Accept-Encoding, Host",
            "*, Host",
            "Host, *",
        ]
    ):
        add(f"vary-{index}", vary=vary)
    # exercise the exact head comparison
    for index, method in enumerate(["GET", "HEAD", "head", "POST"]):
        add(f"method-{index}", method=method)
    # distinguish published and inferred lengths
    for index, body_length in enumerate(["0", "1023", "1024", "1025"]):
        add(f"buffer-{index}", body_length=body_length)
        add(f"stream-{index}", body="stream", body_length=body_length)
        # cross body sizes with header values
        for length_index, length in enumerate(lengths):
            add(
                f"body-header-{index}-{length_index}",
                body_length=body_length,
                length=length,
            )
    add("redirect", route="redirect", vary="Host", length="1024")
    return cases


def assert_equal(expected, actual):
    """report the first divergent header plan"""
    # return immediately for complete parity
    if expected == actual:
        return
    # find the first divergent row
    for left, right in zip(expected.splitlines(), actual.splitlines()):
        # report the complete compact row
        if left != right:
            raise AssertionError(f"Node {left!r} / Rust {right!r}")
    raise AssertionError("static compression result count differs")


def main():
    """compile and compare in bounded temporary storage"""
    # refuse unreviewed executable or package-source replacement
    for path, expected in PINNED.items():
        with path.open("rb") as handle:
            # stop on any dependency drift
            if hashlib.file_digest(handle, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized dependency: {path}")
    run(NODE, "--check", NODE_ORACLE, isolated=True)
    run(RUST / "rustfmt", "--edition", "2024", "--check", POLICY, ORACLE, MIME_TABLE)
    fixtures = ("\n".join(make_cases()) + "\n").encode()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-compression-"
    ) as temporary:
        scratch = pathlib.Path(temporary)
        generated = scratch / "generated_compressible_mime.rs"
        generated.write_bytes(
            run(NODE, NODE_ORACLE, "--mime-table", isolated=True, capture=True)
        )
        run(RUST / "rustfmt", "--edition", "2024", generated)
        # stop when the generated table drifts
        if generated.read_bytes() != (ROOT / MIME_TABLE).read_bytes():
            raise AssertionError("generated compressibility table is stale")
        test_binary = scratch / "static-compression-tests"
        metadata = scratch / "static-compression-tests.rmeta"
        oracle_binary = scratch / "static-compression-oracle"
        oracle_metadata = scratch / "static-compression-oracle.rmeta"
        run(
            RUST / "rustc",
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            POLICY,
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
            POLICY,
            "-o",
            metadata,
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
        node = run(NODE, NODE_ORACLE, isolated=True, capture=True, data=fixtures)
        rust = run(oracle_binary, isolated=True, capture=True, data=fixtures)
        assert_equal(node, rust)
    print(f"static compression header parity: {len(fixtures.splitlines())} cases")


# run only as a direct validation command
if __name__ == "__main__":
    main()
