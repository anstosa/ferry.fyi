"""Synthetic checks for the nonauthorizing pre-A0 capacity model."""

from __future__ import annotations

import copy
import hashlib
import json
import unittest

import a0_pre_capacity_model as model

HOST = "1" * 64
BOOT = "2" * 64
GUEST = "3" * 64
WINDOWS = "4" * 64
EXTRA = "5" * 64
GUEST_REF = "6" * 64
WINDOWS_REF = "7" * 64
EXTRA_REF = "8" * 64
SECOND = 1_000_000_000
NOW_NS = 200 * SECOND


# build one exact synthetic volume observation
def volume(
    identity: str,
    kind: str,
    used: int,
    available: int = 8 * 1024**3,
    total: int = 512 * 1024**3,
    allocation_unit: int = 4096,
) -> dict:
    return {
        "identity_sha256": identity,
        "kind": kind,
        "total_bytes": total,
        "used_bytes": used,
        "available_bytes": available,
        "allocation_unit": allocation_unit,
    }


# build one exact synthetic storage reference
def reference(identity: str, role: str, target: str) -> dict:
    return {
        "identity_sha256": identity,
        "role": role,
        "volume_sha256": target,
    }


# build two valid bookended samples with an optional third volume
def samples(*, include_extra: bool = False) -> list[dict]:
    first_volumes = [
        volume(GUEST, "guest-filesystem", 100 * 1024**3),
        volume(WINDOWS, "windows-volume", 200 * 1024**3),
    ]
    second_volumes = [
        volume(GUEST, "guest-filesystem", 101 * 1024**3),
        volume(WINDOWS, "windows-volume", 201 * 1024**3),
    ]
    refs = [
        reference(GUEST_REF, "guest-root", GUEST),
        reference(WINDOWS_REF, "windows-backing", WINDOWS),
    ]
    # add one separately charged local storage universe
    if include_extra:
        first_volumes.append(volume(EXTRA, "windows-volume", 10 * 1024**3))
        second_volumes.append(volume(EXTRA, "windows-volume", 11 * 1024**3))
        refs.append(reference(EXTRA_REF, "volume", EXTRA))
    return [
        {
            "host_sha256": HOST,
            "boot_sha256": BOOT,
            "captured_ns": 150 * SECOND,
            "volumes": first_volumes,
            "references": copy.deepcopy(refs),
            "mem_total": 16 * 1024**3,
            "mem_available": 8 * 1024**3,
            "swap_total": 4 * 1024**3,
            "swap_free": 3 * 1024**3,
            "tmpfs_available": 8 * 1024**3,
            "tmpfs_unit": 4096,
        },
        {
            "host_sha256": HOST,
            "boot_sha256": BOOT,
            "captured_ns": 160 * SECOND,
            "volumes": second_volumes,
            "references": copy.deepcopy(refs),
            "mem_total": 16 * 1024**3,
            "mem_available": 8 * 1024**3,
            "swap_total": 4 * 1024**3,
            "swap_free": 3 * 1024**3,
            "tmpfs_available": 8 * 1024**3,
            "tmpfs_unit": 4096,
        },
    ]


class PreA0CapacityModelTests(unittest.TestCase):
    """Prove conservative arithmetic and fail-closed synthetic validation."""

    # verify multiple storage universes use per-identity high-water values
    def test_multiple_volumes_are_charged_conservatively(self) -> None:
        result = model.evaluate(samples(include_extra=True), NOW_NS)
        persistent = (101 + 201 + 11) * 1024**3
        volatile = 20 * 1024**3
        self.assertEqual(result["persistent_high_bytes"], persistent)
        self.assertEqual(result["volatile_high_bytes"], volatile)
        self.assertEqual(
            result["upper_bound_bytes"],
            persistent + volatile + model.K + model.F,
        )
        self.assertTrue(result["arithmetic_below_cap"])
        self.assertTrue(result["observed_free_space_sufficient"])
        self.assertFalse(result["complete_coverage_verified"])
        self.assertFalse(result["authority"])

    # prove exact duplicate observations neither inflate nor hide a universe
    def test_exact_duplicate_volume_rows_are_deduplicated(self) -> None:
        observed = samples()
        observed[0]["volumes"].append(copy.deepcopy(observed[0]["volumes"][0]))
        observed[1]["volumes"].append(copy.deepcopy(observed[1]["volumes"][0]))
        result = model.evaluate(observed, NOW_NS)
        self.assertEqual(result["persistent_high_bytes"], 302 * 1024**3)

    # keep every structurally valid result held and nonauthorizing
    def test_valid_observation_is_always_held(self) -> None:
        result = model.evaluate(samples(), NOW_NS)
        self.assertEqual(result["status"], "pre-a0-supplied-model-held")
        self.assertFalse(result["complete_coverage_verified"])
        self.assertFalse(result["authority"])
        self.assertFalse(result["operational_admission"])
        self.assertFalse(result["a0_ready"])
        self.assertFalse(result["profile_verified"])

    # reject host, boot, catalog, and static-volume drift
    def test_static_drift_is_rejected(self) -> None:
        mutations = (
            ("host", ("host_sha256", "9" * 64)),
            ("boot", ("boot_sha256", "9" * 64)),
            ("memory", ("mem_total", 17 * 1024**3)),
            ("tmpfs-unit", ("tmpfs_unit", 8192)),
        )
        # apply each top-level static mutation independently
        for label, (key, value) in mutations:
            observed = samples()
            observed[1][key] = value
            with self.subTest(label=label), self.assertRaises(ValueError):
                model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[1]["volumes"][0]["total_bytes"] += 4096
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[1]["references"][0]["volume_sha256"] = WINDOWS
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)

    # reject incomplete and unresolved catalog relations
    def test_missing_or_unresolved_relations_are_rejected(self) -> None:
        observed = samples(include_extra=True)
        observed[0]["references"].pop()
        observed[1]["references"].pop()
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["references"][0]["volume_sha256"] = EXTRA
        observed[1]["references"][0]["volume_sha256"] = EXTRA
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["references"].pop()
        observed[1]["references"].pop()
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)

    # reject conflicting observations for one physical identity
    def test_conflicting_duplicate_identity_is_rejected(self) -> None:
        observed = samples()
        conflict = copy.deepcopy(observed[0]["volumes"][0])
        conflict["used_bytes"] += 1
        observed[0]["volumes"].append(conflict)
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)

    # reject unknown roles and wrong required target kinds
    def test_reference_roles_and_required_kinds_are_exact(self) -> None:
        observed = samples()
        observed[0]["references"][0]["role"] = "unknown"
        observed[1]["references"][0]["role"] = "unknown"
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["volumes"][0]["kind"] = "windows-volume"
        observed[1]["volumes"][0]["kind"] = "windows-volume"
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["references"].append(reference(EXTRA_REF, "guest-root", GUEST))
        observed[1]["references"].append(reference(EXTRA_REF, "guest-root", GUEST))
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)

    # require the strict cap inequality rather than accepting equality
    def test_cap_equality_is_not_below_cap(self) -> None:
        observed = samples()
        target = model.C - model.K - model.F - 1
        floor = model.F + model.H + 4096
        # place the exact remaining charge on the guest universe
        for sample in observed:
            sample["volumes"][0].update(
                total_bytes=target + floor,
                used_bytes=target,
                available_bytes=floor,
            )
            sample["volumes"][1].update(
                total_bytes=floor,
                used_bytes=0,
                available_bytes=floor,
            )
            sample["mem_total"] = 1
            sample["mem_available"] = 1
            sample["swap_total"] = 0
            sample["swap_free"] = 0
        result = model.evaluate(observed, NOW_NS)
        self.assertEqual(result["upper_bound_bytes"], model.C)
        self.assertFalse(result["arithmetic_below_cap"])

    # require free-space floors on guest, Windows backing, and tmpfs
    def test_all_three_free_space_floors_are_required(self) -> None:
        base = samples()
        q = 4096
        floor = model.F + model.H + q
        # prove equality is sufficient for all three destinations
        for sample in base:
            sample["volumes"][0]["available_bytes"] = floor
            sample["volumes"][1]["available_bytes"] = floor
            sample["tmpfs_available"] = floor
        self.assertTrue(model.evaluate(base, NOW_NS)["observed_free_space_sufficient"])
        # lower each required free-space observation independently
        locations = ("guest", "windows", "tmpfs")
        for location in locations:
            observed = copy.deepcopy(base)
            for sample in observed:
                # mutate only the selected required destination
                if location == "guest":
                    sample["volumes"][0]["available_bytes"] = floor - 1
                elif location == "windows":
                    sample["volumes"][1]["available_bytes"] = floor - 1
                else:
                    sample["tmpfs_available"] = floor - 1
            with self.subTest(location=location):
                self.assertFalse(
                    model.evaluate(observed, NOW_NS)["observed_free_space_sufficient"]
                )

    # require actual page-backing free bytes in addition to filesystem floors
    def test_page_backing_free_floor_is_required(self) -> None:
        observed = samples()
        floor = model.F + model.H + 4096
        # leave every filesystem and tmpfs observation comfortably sufficient
        for sample in observed:
            sample["volumes"][0]["available_bytes"] = floor * 2
            sample["volumes"][1]["available_bytes"] = floor * 2
            sample["tmpfs_available"] = floor * 2
            sample["mem_available"] = floor - 1
            sample["swap_free"] = 0
        result = model.evaluate(observed, NOW_NS)
        self.assertFalse(result["observed_free_space_sufficient"])

    # accept a bounded large supplied catalog without using receipt size as raw-input cap
    def test_thousand_process_storage_references_are_accepted(self) -> None:
        observed = samples()
        # generate exact opaque identities without adding storage universes
        process_rows = [
            reference(
                hashlib.sha256(f"process-{ordinal}".encode()).hexdigest(),
                "process-storage",
                GUEST,
            )
            for ordinal in range(1000)
        ]
        # preserve the same complete reference map in both bookends
        for sample in observed:
            sample["references"].extend(copy.deepcopy(process_rows))
        supplied_bytes = len(json.dumps(observed, separators=(",", ":")).encode())
        self.assertGreater(supplied_bytes, model.RECEIPT_MAX)
        self.assertLess(supplied_bytes, model.OBSERVATION_MAX)
        result = model.evaluate(observed, NOW_NS)
        receipt_bytes = len(
            json.dumps(result, sort_keys=True, separators=(",", ":")).encode()
        )
        self.assertLessEqual(receipt_bytes, model.RECEIPT_MAX)
        self.assertEqual(result["status"], "pre-a0-supplied-model-held")
        self.assertFalse(result["complete_coverage_verified"])

    # reject impossible page-backing measurements and strict integer failures
    def test_page_backing_measurements_are_bounded(self) -> None:
        observed = samples()
        observed[0]["mem_available"] = observed[0]["mem_total"] + 1
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["swap_free"] = observed[0]["swap_total"] + 1
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["mem_available"] = True
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["swap_free"] = 2**64
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)

    # reject stale, over-span, reordered, or future observations
    def test_time_window_is_bounded(self) -> None:
        observed = samples()
        observed[1]["captured_ns"] = observed[0]["captured_ns"] + 90 * SECOND + 1
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS + 100 * SECOND)
        observed = samples()
        with self.assertRaises(ValueError):
            model.evaluate(observed, observed[1]["captured_ns"] + 120 * SECOND + 1)
        observed = samples()
        observed.reverse()
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        with self.assertRaises(ValueError):
            model.evaluate(observed, observed[1]["captured_ns"] - 1)

    # reject booleans, negative values, u64 overflow, and aggregate overflow
    def test_integer_domain_and_overflow_are_rejected(self) -> None:
        invalid = (True, -1, 2**64)
        # reject each invalid scalar rather than coercing it
        for value in invalid:
            observed = samples()
            observed[0]["volumes"][0]["used_bytes"] = value
            with self.subTest(value=value), self.assertRaises(ValueError):
                model.evaluate(observed, NOW_NS)
        observed = samples()
        # individually valid values must still reject overflowing aggregation
        for sample in observed:
            sample["volumes"][0].update(
                total_bytes=2**64 - 1,
                used_bytes=2**64 - 1,
                available_bytes=0,
            )
            sample["volumes"][1].update(
                total_bytes=2**64 - 1,
                used_bytes=2**64 - 1,
                available_bytes=0,
            )
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)

    # reject forged fields at every catalog boundary
    def test_extra_and_missing_fields_are_rejected(self) -> None:
        observed = samples()
        observed[0]["authority"] = True
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["volumes"][0]["complete"] = True
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        observed[0]["references"][0]["authority"] = True
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)
        observed = samples()
        del observed[0]["tmpfs_unit"]
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)

    # require exactly two samples and strict SHA-256 identity text
    def test_sample_count_and_identity_format_are_exact(self) -> None:
        with self.assertRaises(ValueError):
            model.evaluate(samples()[:1], NOW_NS)
        with self.assertRaises(ValueError):
            model.evaluate(samples() + [copy.deepcopy(samples()[1])], NOW_NS)
        observed = samples()
        observed[0]["host_sha256"] = "not-a-hash"
        with self.assertRaises(ValueError):
            model.evaluate(observed, NOW_NS)


# run only deterministic synthetic model checks
if __name__ == "__main__":
    unittest.main()
