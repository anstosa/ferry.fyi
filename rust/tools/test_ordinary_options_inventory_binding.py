#!/usr/bin/env python3
"""Verify detached ordinary OPTIONS inventory evidence and its fail-closed cases."""

import copy
import runpy
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TOOL = runpy.run_path(str(ROOT / "rust/tools/ordinary_options_inventory_binding.py"))


class OrdinaryOptionsBindingTest(unittest.TestCase):
    """Prove the registry binding never invents an executed route."""

    @classmethod
    def setUpClass(cls) -> None:
        """Load current sealed declarations and both retained oracle observations."""
        cls.manifest, cls.canonical, _ = TOOL["load_inputs"](ROOT)
        cls.replays = [
            (ROOT / TOOL["fixture_path"](spec[0], "tsv")).read_bytes()
            for spec in TOOL["FIXTURES"]
        ]
        cls.rows = {}
        # use the same pinned fixture declarations the detached composer reads
        for data, spec in zip(cls.replays, TOOL["FIXTURES"], strict=True):
            rows = TOOL["parse_replay"](data, *spec)
            source = (ROOT / TOOL["fixture_path"](spec[0], "cjs")).read_bytes()
            TOOL["bind_fixture_targets"](source, rows)
            cls.rows.update(rows)

    def test_exact_route_and_control_count(self) -> None:
        """Separate all real automatic responses from earlier and fallback terminals."""
        receipt = TOOL["project"](ROOT, *self.replays)
        self.assertEqual(receipt["caseCount"], 48)
        self.assertEqual(receipt["automaticCaseCount"], 15)
        routes = {row["path"]: row for row in receipt["automaticMethodListings"]}
        self.assertEqual(len(routes), 11)
        self.assertEqual(
            sum(len(row["associatedExistingRegistrations"]) for row in routes.values()),
            13,
        )
        # multi-method options list both contributors without entering their effects
        for path, methods in (
            ("/api/leaderboards/preferences", ["GET", "HEAD", "PUT"]),
            ("/api/admin/camera-detection/capture-runs", ["GET", "HEAD", "POST"]),
        ):
            row = routes[path]
            self.assertEqual(row["allow"], methods)
            self.assertEqual(len(row["associatedExistingRegistrations"]), 2)
            self.assertFalse(row["associatedRegistrationEffectsEntered"])
        controls = receipt["earlierOrFallbackControls"]
        self.assertEqual(len(controls), 33)
        self.assertNotIn(
            "associatedExistingRegistrations", controls["account-missing-jwt"]
        )
        self.assertEqual(controls["dev-debugger-rate-exhausted"]["status"], 429)
        self.assertEqual(
            controls["automatic-disable-originless-cors"]["trace"], ["cors"]
        )
        # the detached receipt cannot assert any release or physical execution authority
        for key in (
            "canonicalMutation",
            "executedDependencyClosureVerified",
            "executionAuthorized",
            "operationalAdmission",
            "runtimeAuthority",
            "p2Complete",
        ):
            self.assertIs(receipt[key], False)

    def test_modified_fresh_replay_refused(self) -> None:
        """Do not accept a partial or altered output despite a valid held fixture."""
        with self.assertRaisesRegex(
            ValueError, "late_routes: fresh oracle replay differs"
        ):
            TOOL["project"](ROOT, self.replays[0][:-1], self.replays[1])

    def test_unknown_success_cannot_join_the_inventory(self) -> None:
        """Reject a successful row that has no explicit method provenance."""
        rows = self.rows.copy()
        rows["unowned"] = rows["account-enabled"]
        with self.assertRaisesRegex(ValueError, "unattributed automatic result"):
            TOOL["bind_routes"](self.manifest, self.canonical, rows)

    def test_allow_cannot_inherit_a_new_method(self) -> None:
        """Refuse one more method even when it belongs to a familiar path."""
        rows = self.rows | {
            "account-enabled": self.rows["account-enabled"]
            | {"allow": ["DELETE", "POST"]}
        }
        with self.assertRaisesRegex(
            ValueError, "automatic method attribution mismatch"
        ):
            TOOL["bind_routes"](self.manifest, self.canonical, rows)

    def test_same_methods_cannot_borrow_a_different_target(self) -> None:
        """A valid Allow list cannot be attributed to a different fixture path."""
        rows = self.rows | {
            "features-me-no-origin": self.rows["features-me-no-origin"]
            | {"target": "/api/leaderboards/checkins/terminals/123/status"}
        }
        with self.assertRaisesRegex(ValueError, "fixture target mismatch"):
            TOOL["bind_routes"](self.manifest, self.canonical, rows)

    def test_development_mount_cannot_be_promoted(self) -> None:
        """Keep the public development router out of the all-environment inventory."""
        manifest = copy.deepcopy(self.manifest)
        # leave the declaration verb and path alone while mutating installation scope
        for row in manifest["sourceDiscovery"]["expressRegistrations"]:
            if row["source"] == TOOL["API_INDEX"] and row["paths"] == ["/debug"]:
                row["environment"] = "all"
        with self.assertRaisesRegex(ValueError, "debug: exact mounted router drift"):
            TOOL["mount_evidence"](manifest)

    def test_coverage_must_match_the_registered_handler_chain(self) -> None:
        """Reject a generated coverage copy that points to a different method handler."""
        manifest = copy.deepcopy(self.manifest)
        key = "http.api-features.get.api-features-me"
        manifest["operationCoverage"]["operations"][key]["currentImplementation"][
            "handlerChain"
        ] = []
        with self.assertRaisesRegex(ValueError, "canonical coverage drift"):
            TOOL["bind_routes"](manifest, self.canonical, self.rows)

    def test_registration_requires_actual_typescript_authority(self) -> None:
        """Reject a registry that omits the route even if generated rows agree."""
        modified = self.canonical.replace(
            b'id: "http.api-features.get.api-features-me",',
            b'id: "fixture-missing-features-me",',
        )
        with self.assertRaisesRegex(ValueError, "canonical registry mismatch"):
            TOOL["bind_routes"](self.manifest, modified, self.rows)

    def test_declaration_receiver_must_match(self) -> None:
        """A canonical endpoint cannot borrow a different router's declaration."""
        manifest = copy.deepcopy(self.manifest)
        # change only the router attached to this registration
        for row in manifest["sourceDiscovery"]["expressRegistrations"]:
            if row["source"] == "server/controllers/api/features.ts" and row[
                "paths"
            ] == ["/me"]:
                row["receiver"] = "fixtureWrongRouter"
        with self.assertRaisesRegex(ValueError, "missing exact express declaration"):
            TOOL["bind_routes"](manifest, self.canonical, self.rows)


if __name__ == "__main__":
    unittest.main()
