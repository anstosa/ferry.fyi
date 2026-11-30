"""Bind the actual retired fixture receipt without upgrading it into A0 evidence."""

from __future__ import annotations

import hashlib
import json

from a0_clean_fixture_proposal import EVIDENCE

CANDIDATE_SHA256 = "dff6028d0e05dcc24425a6ee8329bc95e9765e1da5a61b8f26826ac859c6de64"
RECEIPT_SHA256 = "cb530c35ba486f8af16e8987bc2bc9f7a0c733f798ac0354c89bf93bb1c823d8"

INPUTS = {
    "a0-ram-private-fixture-provisioned-retired-v1.json": "23f7df200104490568084adc286ef0e3de2758f7c1636ee8dcbb35ee6f7d3748",
    "a0-clean-fixture-proposal-v2-held.json": CANDIDATE_SHA256,
    "a0-clean-fixture-revised-joint-source-check-v1.json": RECEIPT_SHA256,
    "compiled-default-a0-runtime-closure-v1/runtime-model-v1.json": "3a0c354296e91ddcf21700724c3049aecb66dc74b36f74768480e7d290af97eb",
}


# bind the actual prior preparation while preserving the old installed scope
def reconcile(receipts: dict[str, bytes]) -> dict:
    # reject missing or substituted records before decoding any claims
    if receipts.keys() != INPUTS.keys():
        raise ValueError("fixture receipt inventory differs")
    # require exact reviewed historical bytes
    for name, digest in INPUTS.items():
        raw = receipts[name]
        # retain bounded fixed evidence intake
        if len(raw) > 65536 or hashlib.sha256(raw).hexdigest() != digest:
            raise ValueError("fixture evidence differs")
    fixture, candidate, sources, runtime = (
        json.loads(receipts[name]) for name in INPUTS
    )
    # bind the actual transient staging and retirement facts only
    if (
        fixture["status"] != "temporary-fixture-verified-and-retired"
        or fixture["candidate_manifest_sha256"] != CANDIDATE_SHA256
        or fixture["source_check_sha256"] != RECEIPT_SHA256
        or fixture["retained_runtime_bytes"] != 0
        or not fixture["fixture_retired"]
        or not fixture["parent_canonical_source_bookends_verified"]
        or not fixture["private_namespace_lifetime_verified"]
        or fixture["target_executed"]
        or fixture["installed_host_attestation"]
        or fixture["source_body_authenticity_independently_signed"]
        or fixture["authority"]
        or fixture["a0_ready"]
    ):
        raise ValueError("fixture scope differs")
    # compare the actual verified source inventory to the immutable target model
    observed = {
        row["path"]: (row["sha256"], row["bytes"]) for row in sources["verified"]
    }
    main = runtime["main"]
    model = {main["path"]: (main["path"], main["sha256"], None)}
    model.update(
        {
            item["source"]: (item["sandbox_path"], item["sha256"], item["size"])
            for item in runtime["exact_candidate_objects"]
        }
    )
    target = candidate["target_layout"]
    # require the exact three destination/object/digest bindings from the historical model
    if (
        len(target) != 3
        or {
            row["source_candidate"]: (row["path"], row["sha256"], row["exact_bytes"])
            for row in target
        }
        != model
    ):
        raise ValueError("target candidate model differs")
    # reject any missing or substituted content pin or exact dependency extent
    for source, (_, digest, size) in model.items():
        actual_digest, actual_size = observed.get(source, ("", 0))
        if (
            actual_digest != digest
            or not actual_size
            or (size is not None and actual_size != size)
        ):
            raise ValueError("target source evidence differs")
    return {
        "schema": "ferry-p2-a0-retired-fixture-scope-evidence-v1",
        "status": "prior-preparation-verified-actual-a0-held",
        "input_pins": INPUTS.copy(),
        "verified_source_count": fixture["verified_source_count"],
        "verified_target_content_objects": len(target),
        "verified_previous_fixture_layout": True,
        "retired_fixture_reusable": False,
        "fresh_same_run_source_and_runtime_custody_required": True,
        "compiled_default_output_observed": False,
        "installed_host_attestation": False,
        "signed_source_authenticity_verified": False,
        "requires_reviewed_independent_fingerprint_attribution": True,
        "requires_separate_target_execution_authorization": True,
        "whole_host_cap_verified": False,
        "authority": False,
        "a0_ready": False,
    }


# read only the exact local evidence receipts
def load_receipts() -> dict[str, bytes]:
    result = {}
    # cap reads without resolving any installed path
    for name in INPUTS:
        with (EVIDENCE / name).open("rb") as stream:
            result[name] = stream.read(65537)
    return result


# emit only a nonauthorizing historical-scope projection
def main() -> None:
    print(json.dumps(reconcile(load_receipts()), sort_keys=True, indent=2))


# no target or fixture provisioning operation exists
if __name__ == "__main__":
    main()
