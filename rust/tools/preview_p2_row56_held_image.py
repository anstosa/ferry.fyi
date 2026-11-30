"""Compile a one-row diagnostic candidate without exporting or executing it."""

import hashlib
import importlib.util
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURE_RUNNER = HERE / "check_p2_row56_guarded_fixture.py"
FIXTURE_RUNNER_SHA = "06a4200112369a2c53fd60f86c3b0465b65ce2dd87f7d461963a62a6cd03876b"
FIXTURE_RECEIPT_SHA = "0a47c6ed78dba0c9a3c5bbde6c6a1b9a29ef63811da6973372ad8218b018addd"
EXPECTED_OLD_PREFIX = b"K1|row=56|category="
EXPECTED_OLD_SUFFIX = b"|authority=0|ready=0|content=0|installed=0\\n"
HELD_PREFIX = b"D1|row=56|category="
HELD_SUFFIX = b"|authority=0|ready=0|content=0|installed=1\\n"
HELD_SOURCE_SHA = "4d7e2427b69d46a98eeca7606b66d47ef952035762fabb451152a6d28559aead"
HELD_IMAGE_SHA = "0298fcb43b91d9af036fb5928ea3ac13e5b0ba1b838db4e104ec96c432e23f4f"
HELD_IMAGE_BYTES = 15_808


def require(ok, reason):
    """Hold on any unexpected invocation, source, digest, or file shape."""
    # no alternative runtime path follows a failed build
    if not ok:
        raise ValueError(reason)


def load_fixture_runner():
    """Import only an exact checked byte buffer from the known fixture tool."""
    require(
        FIXTURE_RUNNER.resolve(strict=True) == FIXTURE_RUNNER, "fixture runner link"
    )
    with FIXTURE_RUNNER.open("rb") as stream:
        raw = stream.read(32_769)
    require(
        0 < len(raw) <= 32_768
        and hashlib.sha256(raw).hexdigest() == FIXTURE_RUNNER_SHA,
        "fixture runner digest",
    )
    spec = importlib.util.spec_from_file_location("_held_row56_fixture", FIXTURE_RUNNER)
    require(spec is not None, "fixture module specification")
    module = importlib.util.module_from_spec(spec)
    # avoid filesystem reload after digest validation
    exec(compile(raw, str(FIXTURE_RUNNER), "exec"), vars(module))  # noqa: S102
    return module


def held_source(fixture, source):
    """Change profile selection and wire discriminator but not the named walk."""
    require(fixture.sha(source) == fixture.GUARDED_SOURCE, "guarded source lineage")
    fixture_prelude = (
        b"#if !defined(FERRY_PROFILE_FIXTURE) || defined(FERRY_PROFILE_INSTALLED)\n"
        b'#error "row56 kernel witness has no installed profile"\n'
        b"#endif\n"
    )
    require(source.startswith(fixture_prelude), "fixture profile prelude drift")
    # only this immutable held translation unit may select the stored ext4 profile
    held_prelude = (
        b"#if !defined(FERRY_PROFILE_INSTALLED) || defined(FERRY_PROFILE_FIXTURE)\n"
        b'#error "select only the held row56 installed translation unit"\n'
        b"#endif\n"
    )
    projected = held_prelude + source[len(fixture_prelude) :]
    # the worker formatter has one spelling and each guard case uses two
    expected_count = 1 + 2 * len(fixture.WIRE_CATEGORIES)
    require(
        projected.count(EXPECTED_OLD_PREFIX) == expected_count
        and projected.count(EXPECTED_OLD_SUFFIX) == expected_count,
        "one-row wire discriminators drifted",
    )
    projected = projected.replace(EXPECTED_OLD_PREFIX, HELD_PREFIX)
    projected = projected.replace(EXPECTED_OLD_SUFFIX, HELD_SUFFIX)
    require(
        b'parts[] = {"usr", "lib64", "ld-linux-x86-64.so.2"}' in projected,
        "held worker's fixed name changed",
    )
    require(
        b'#define FERRY_ROOT "/"' in projected and b"FERRY_EXT4_MAGIC" in projected,
        "held root profile markers changed",
    )
    return projected


def main():
    """Build from pinned source into memory; stdout contains identities only."""
    require(
        len(sys.argv) == 1
        and sys.flags.isolated
        and sys.flags.no_site
        and sys.flags.dont_write_bytecode,
        "isolated compile-only command required",
    )
    fixture = load_fixture_runner()
    receipt = json.loads(
        fixture.read_exact(
            fixture.P2 / "row56-guarded-synthetic-receipt-v1.json", FIXTURE_RECEIPT_SHA
        )
    )
    require(
        receipt["result_gated_on_exact_child_reap"] is True
        and receipt["installed_observation"] is False,
        "not the synthetic guarded proof",
    )
    helpers = fixture.module_bytes("synthetic_guard_helpers")
    sandbox = helpers.load_pinned(helpers.KERNEL)
    renderer = fixture.module_bytes("kernel_renderer")
    guarded = fixture.guarded_source(
        renderer.fixture_source(), fixture.read_exact(*fixture.FILES["guardian_source"])
    )
    source = held_source(fixture, guarded)
    require(fixture.sha(source) == HELD_SOURCE_SHA, "held source digest")
    # compile inside the fixed no-network compiler namespace; never mount a candidate tree
    result = sandbox.build(source, "FERRY_PROFILE_INSTALLED")
    require(result.returncode == 0 and not result.stderr, "held compiler refusal")
    sandbox.verify_image(result.stdout)
    require(
        len(result.stdout) == HELD_IMAGE_BYTES
        and fixture.sha(result.stdout) == HELD_IMAGE_SHA,
        "held image digest",
    )
    print(
        json.dumps(
            {
                "schema": "ferry-p2-row56-held-image-identities-v1",
                "scope": "row-56-no-follow-raw-free",
                "source_sha256": fixture.sha(source),
                "image_sha256": fixture.sha(result.stdout),
                "image_bytes": len(result.stdout),
                "parent_fixture_receipt_sha256": FIXTURE_RECEIPT_SHA,
                "authority": False,
                "execution_authorized": False,
                "installed_observation": False,
                "image_exported": False,
                "image_executed": False,
                "historical_code33_cause_attribution": False,
            },
            sort_keys=True,
            separators=(",", ":"),
        )
    )


# this preview is not the one-shot operator or an authorized host command
if __name__ == "__main__":
    main()
