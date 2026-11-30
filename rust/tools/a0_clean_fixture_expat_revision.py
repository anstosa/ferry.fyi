"""Build a held successor proposal from the reviewed Expat investigation.

Historical pins remain immutable; this does not admit a source or a fixture.
"""

from __future__ import annotations

import hashlib
import json

from a0_clean_fixture_proposal import EVIDENCE

INPUTS = {
    "a0-clean-fixture-proposal-v1.json": "cc09521e2d0a6611abf3785fedcc19c23d47633bbe13c82a8844296e51edebc1",
    "a0-clean-fixture-libexpat-investigation-v1.json": "a6fade0afaa645fe5213afbe44af4c543358acdf3e7a9076bfe5d0ffa6dac303",
    "a0-clean-fixture-read-only-source-check-v2.json": "e2dce0e78f8f38cacf7dcb493f7de395a1f3d56fbc9adc71fa74ccc3f345af14",
    "a0-clean-fixture-read-only-unread-candidates-v1.json": "68e57703c90c1304e75dc05534a2452950e6662bdc03197ba7bfffa342ed4676",
}
EXPAT = "/usr/lib/x86_64-linux-gnu/libexpat.so.1.11.2"


# authenticate the four exact receipts and derive a new, nonauthorizing candidate
def revision(receipts: dict[str, bytes]) -> dict:
    # reject any missing, substituted or expanded input
    if receipts.keys() != INPUTS.keys():
        raise ValueError("receipt inventory differs")
    # verify all frozen source evidence before decoding
    for name, digest in INPUTS.items():
        raw = receipts[name]
        # preserve the existing bounded receipt intake
        if len(raw) > 65536 or hashlib.sha256(raw).hexdigest() != digest:
            raise ValueError(f"receipt differs: {name}")
    old, investigation, initial, remainder = (
        json.loads(receipts[name]) for name in INPUTS
    )
    # reconstruct exactly which historical pins matched in the two separate observations
    sources = {row["path"]: row for row in old["historical_source_candidates"]}
    matches = initial["verified"] + remainder["verified"]
    # reject any incomplete or duplicate source correspondence
    if len(matches) != 54 or {row["path"] for row in matches} != sources.keys() - {
        EXPAT
    }:
        raise ValueError("source coverage differs")
    # verify the matched historical digests have not been substituted
    for row in matches:
        # retain each matched original digest
        if row["sha256"] != sources[row["path"]]["expected_sha256"]:
            raise ValueError("historical match differs")
    expat = sources[EXPAT]
    # require the stable local observation and exact old pin, not a package authenticity claim
    if (
        investigation["path"] != EXPAT
        or investigation["pinned_sha256"] != expat["expected_sha256"]
        or investigation["matches_pin"]
        or not investigation["matches_local_package_md5"]
        or not investigation["metadata_stable"]
        or not investigation["package_record_stable"]
        or not 0 < investigation["observed_bytes"] <= expat["max_bytes"]
        or investigation["signed_archive_body_verified"]
    ):
        raise ValueError("investigation differs")
    previous = expat["expected_sha256"]
    candidate = investigation["observed_sha256"]
    # change only the candidate digest and its derived independent fixture entries
    expat["expected_sha256"] = candidate
    updated = 0
    # keep the original fixture geometry and resource limits unchanged
    for row in old["parent_layout"]:
        # replace only the exact matching source references
        if row["source_candidate"] == EXPAT:
            # require the previous fingerprint before making a proposed replacement
            if row["sha256"] != previous:
                raise ValueError("layout pin differs")
            row["sha256"] = candidate
            updated += 1
    # do not modify the target root or any other source
    if updated != 2 or any(
        row["source_candidate"] == EXPAT for row in old["target_layout"]
    ):
        raise ValueError("replacement scope differs")
    old["schema"] = "ferry-p2-a0-independent-clean-fixture-proposal-v2-held"
    old["status"] = "held-replacement-pin-candidate"
    old["revision"] = {
        "evidence_pins": INPUTS.copy(),
        "candidate_source": EXPAT,
        "historical_sha256": previous,
        "proposed_sha256": candidate,
        "observed_bytes": investigation["observed_bytes"],
        "local_package_record_matches": True,
        "local_package_version": investigation["package_record"]["version"],
        "signed_archive_body_verified": False,
        "independent_package_notice": "https://ubuntu.com/security/notices/USN-9196-1",
        "historical_manifest_preserved": True,
        "prior_matches_separate_observations": 54,
        "joint_source_custody_verified": False,
        "physical_admission": False,
        "requires_independent_review": True,
    }
    return old


# load only the fixed repository receipts
def load_receipts() -> dict[str, bytes]:
    result = {}
    # enforce the same bound before constructing the successor
    for name in INPUTS:
        with (EVIDENCE / name).open("rb") as stream:
            result[name] = stream.read(65537)
    return result


# emit a metadata-only candidate without altering the original file
def main() -> None:
    print(json.dumps(revision(load_receipts()), sort_keys=True, indent=2))


# the command has no acquisition or execution behavior
if __name__ == "__main__":
    main()
