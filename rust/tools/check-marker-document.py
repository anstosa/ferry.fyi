#!/usr/bin/env python3
"""compare warmed rust marker documents with the canonical typescript source"""

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
POLICY = "rust/src/ssr/marker_document.rs"
ORACLE = "rust/src/ssr/marker_document_oracle.rs"
NODE_ORACLE = "rust/src/ssr/marker_document_node_oracle.cjs"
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
    / "shared/lib/ssrDocumentTemplate.ts": "46503d1ae6910183faaedff397a41987d1da124252692e76e0aab80ce427ecdb",
    ROOT
    / "shared/contracts/ssrDocument.ts": "6c6a4f282d12417a004e6d24cb4f01a67cd54bc3ebb88847e037c0b354478b7b",
    ROOT
    / "client/index.html": "6d4bb8a18c2ee083e1ca356a04d2a1dd7f8c381bbdd7d6f111274cec37773577",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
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


def frame(payload):
    """encode one opaque big-endian frame"""
    return len(payload).to_bytes(4, "big") + payload


def decode_frames(payload):
    """decode complete big-endian output frames"""
    frames = []
    cursor = 0
    # consume every complete output frame
    while cursor < len(payload):
        # require a complete length prefix
        if cursor + 4 > len(payload):
            raise AssertionError("truncated output frame length")
        length = int.from_bytes(payload[cursor : cursor + 4], "big")
        cursor += 4
        # require the declared frame body
        if cursor + length > len(payload):
            raise AssertionError("truncated output frame body")
        frames.append(payload[cursor : cursor + length])
        cursor += length
    return frames


def templates():
    """return the checked-in client template and adversarial synthetic cases"""
    cases = [("client-index", (ROOT / "client/index.html").read_text())]

    def add(name, template):
        """add one named template fixture"""
        cases.append((name, template))

    add(
        "simple",
        '<html><head><title data-seo-seed="true">old</title></head><body><div id="root">secret</div></body></html>',
    )
    add(
        "single-uppercase",
        "<html><head></head><body><DIV class='x' ID='ROOT'><div>secret</div></DIV></body></html>",
    )
    add(
        "data-id-quirk",
        '<html><head></head><body><div data-id="root">secret</div><p>after</p></body></html>',
    )
    add(
        "nested",
        '<html><head></head><body><div id="root"><div><div/></div>secret</div><footer>after</footer></body></html>',
    )
    add(
        "self-closing-root",
        '<html><head></head><body><div id="root"/><p>after</p></body></html>',
    )
    add(
        "seed-pairs",
        '<html><head><script data-seo-seed>drop()</script><title DATA-SEO-SEED="x">drop</title><meta data-seo-seed content="drop"><link data-seo-seed href="drop"></head><body><div id="root">secret</div></body></html>',
    )
    add(
        "seed-boundaries",
        '<html><head><meta xdata-seo-seed="true" content="keep"><link data-seo-seed-x="true" href="drop"><title data-seo-seedx>keep</title></head><body><div id="root">secret</div></body></html>',
    )
    add(
        "two-head-closes",
        '<html><head></head><template></head></template><body><div id="root">secret</div></body></html>',
    )
    add(
        "two-roots",
        '<html><head></head><body><div id="root">first</div><div id="root">second</div></body></html>',
    )
    add(
        "irrelevant-div",
        '<html><head></head><body><div id="other">keep</div><div id="root">secret</div></body></html>',
    )
    add(
        "unicode-boundary",
        '<html><head></head><body><divé id="root">secret</div><p>after</p></body></html>',
    )
    add(
        "uppercase-close",
        '<html><head></head><body><div id="root"><div>secret</div></DIV><p>after</p></body></html>',
    )
    add(
        "slash-nested",
        '<html><head></head><body><div id="root"><div/><div /></div><p>after</p></body></html>',
    )
    add(
        "script-div-text",
        '<html><head></head><body><div id="root"><script>"<div>"</script>secret</div><p>after</p></body></html>',
    )
    add(
        "seed-crosses-head",
        '<html><head><script data-seo-seed>drop</head><body><div id="root">secret</div></body></html></script>',
    )
    add(
        "unmatched-seed-title",
        '<html><head><title data-seo-seed>keep</head><body><div id="root">secret</div></body></html>',
    )
    add(
        "greater-in-attribute",
        '<html><head><meta data-seo-seed="x>y" content="keep"></head><body><div id="root" data-x=">">secret</div></body></html>',
    )
    add(
        "duplicate-mode-attribute",
        '<html><head></head><body><div id="root" data-ferry-fyi-render-mode="old">secret</div></body></html>',
    )
    add("missing-root", "<html><head></head><body><main>none</main></body></html>")
    add(
        "spaced-id",
        '<html><head></head><body><div id = "root">none</div></body></html>',
    )
    add(
        "unquoted-id",
        "<html><head></head><body><div id=root>none</div></body></html>",
    )
    add(
        "missing-head-close",
        '<html><head><body><div id="root">none</div></body></html>',
    )
    add(
        "uppercase-head-close",
        '<html><head></HEAD><body><div id="root">none</div></body></html>',
    )
    add(
        "missing-body-close",
        '<html><head></head><body><div id="root">none</div></html>',
    )
    add(
        "missing-root-close",
        '<html><head></head><body><div id="root">none</body></html>',
    )
    add(
        "unclosed-nested-div",
        '<html><head></head><body><div id="root"><div>none</div></body></html>',
    )
    add(
        "spaced-self-close",
        '<html><head></head><body><div id="root"/ ></body></html>',
    )
    return cases


def assert_equal(cases, node, rust):
    """report the first divergent template or warmed mode"""
    node_frames = decode_frames(node)
    rust_frames = decode_frames(rust)
    # require one result per named template
    if len(node_frames) != len(cases) or len(rust_frames) != len(cases):
        raise AssertionError("marker result count differs")
    # compare one template observation at a time
    for index, ((name, _), expected, actual) in enumerate(
        zip(cases, node_frames, rust_frames, strict=True)
    ):
        # report the first differing byte window
        if expected != actual:
            difference = next(
                (
                    offset
                    for offset, (left, right) in enumerate(zip(expected, actual))
                    if left != right
                ),
                min(len(expected), len(actual)),
            )
            start = max(0, difference - 80)
            end = difference + 160
            raise AssertionError(
                f"{index}:{name} byte {difference}: Node {expected[start:end]!r} / Rust {actual[start:end]!r}"
            )
    return sum(frame[:1] != b"S" for frame in node_frames)


def main():
    """compile and compare in bounded temporary storage"""
    # refuse unreviewed executable or source replacement
    for path, expected in PINNED.items():
        with path.open("rb") as handle:
            # stop on any pinned input drift
            if hashlib.file_digest(handle, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized dependency: {path}")
    run(NODE, "--check", NODE_ORACLE, isolated=True)
    run(RUST / "rustfmt", "--edition", "2024", "--check", POLICY, ORACLE)
    cases = templates()
    fixture = b"".join(frame(template.encode()) for _, template in cases)
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-marker-document-"
    ) as temporary:
        scratch = pathlib.Path(temporary)
        test_binary = scratch / "marker-document-tests"
        test_metadata = scratch / "marker-document-tests.rmeta"
        oracle_binary = scratch / "marker-document-oracle"
        oracle_metadata = scratch / "marker-document-oracle.rmeta"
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
        node = run(NODE, NODE_ORACLE, isolated=True, capture=True, data=fixture)
        rust = run(oracle_binary, isolated=True, capture=True, data=fixture)
        failures = assert_equal(cases, node, rust)
    print(
        f"SSR marker document parity: {len(cases)} templates, {(len(cases) - failures) * 4} successful mode documents, {failures} controlled failures"
    )


# run only as a direct validation command
if __name__ == "__main__":
    main()
