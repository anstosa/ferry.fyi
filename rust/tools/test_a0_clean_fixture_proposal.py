"""Offline tests for the independent fixture proposal."""

from __future__ import annotations

import os
import stat
import tempfile
import unittest
from pathlib import Path

import a0_clean_fixture_proposal as clean


class CleanFixtureProposalTests(unittest.TestCase):
    # freeze exact receipt inputs for the offline checks
    @classmethod
    def setUpClass(cls) -> None:
        cls.receipts = clean.load_receipts()
        cls.result = clean.proposal(cls.receipts)

    # confirm that no approval or installed identity is inferred
    def test_non_authorizing(self) -> None:
        for key in (
            "fixture_provisioned",
            "physical_sources_verified",
            "whole_host_cap_verified",
            "host_alias_followed",
            "host_alias_modified",
            "authority",
            "execution_authorized",
            "a0_ready",
        ):
            self.assertIs(self.result[key], False)
        self.assertTrue(self.result["previous_v5"]["permanently_spent"])
        self.assertTrue(self.result["policy"]["cannot_attest_installed_host"])
        self.assertTrue(self.result["policy"]["fresh_host_budget_required"])
        self.assertTrue(self.result["policy"]["separate_execution_approval_required"])

    # require every frozen receipt byte to match
    def test_receipt_substitution_fails_closed(self) -> None:
        for name, raw in self.receipts.items():
            with self.subTest(name=name):
                with self.assertRaises(ValueError):
                    clean.proposal({**self.receipts, name: raw + b" "})
                without = self.receipts.copy()
                del without[name]
                with self.assertRaises(ValueError):
                    clean.proposal(without)

    # reconcile historical candidates and storage ceilings
    def test_inventory_and_footprint(self) -> None:
        result = self.result
        sources = result["historical_source_candidates"]
        self.assertEqual(len(sources), 55)
        self.assertEqual(len({row["path"] for row in sources}), 55)
        self.assertEqual(result["parent_candidate_count"], 54)
        self.assertEqual(result["parent_regular_file_copy_count"], 5)
        self.assertEqual(result["target_candidate_count"], 3)
        self.assertEqual(len(result["parent_negative_selectors"]), 278)
        self.assertFalse(
            {row["path"] for row in sources} & set(result["parent_negative_selectors"])
        )
        budget = result["bytes"]
        self.assertEqual(budget["candidate_source_max"], 171488773)
        self.assertEqual(budget["parent_fixture_max"], 50363685)
        self.assertEqual(budget["target_fixture_max"], 136663200)
        self.assertEqual(budget["proposed_peak"], 425624522)
        self.assertLess(budget["proposed_peak"], budget["proposal_peak_limit"])
        self.assertEqual(budget["whole_host_docker_containerd_cap"], 640 * 1024**3)
        self.assertEqual(budget["retained_binary_bytes"], 0)

    # reject malformed or conflicting fixture destinations
    def test_layout_conflicts(self) -> None:
        for rows, absent in (
            ([{"path": "/a"}, {"path": "/a"}], []),
            ([{"path": "/a"}, {"path": "/a/b"}], []),
            ([{"path": "/a/b"}], ["/a"]),
            ([{"path": "/a/b"}], ["/a/b"]),
            ([{"path": "/a/../b"}], []),
            ([{"path": "/a//b"}], []),
            ([{"path": "//a"}], []),
        ):
            with self.subTest(rows=rows, absent=absent), self.assertRaises(ValueError):
                clean.validate_layout(rows, absent)

    # exercise the actual proposed inventory using nonexecuting synthetic bytes
    def test_synthetic_independent_roots(self) -> None:
        with tempfile.TemporaryDirectory(dir="/dev/shm") as temporary:
            base = Path(temporary)
            inodes = set()
            sources = {
                row["path"]: row for row in self.result["historical_source_candidates"]
            }
            # model only the proposed independent roots, never the installed host
            for name in ("parent", "target"):
                root = base / name
                root.mkdir()
                dirs = self.result[f"{name}_directories"]
                rows = self.result[f"{name}_layout"]
                # create every declared directory under the new synthetic root
                for path in dirs:
                    folder = root / path.removeprefix("/")
                    folder.mkdir()
                    self.assertTrue(stat.S_ISDIR(folder.lstat().st_mode))
                # create only inert test content keyed by the pinned source identity
                for row in rows:
                    source = sources[row["source_candidate"]]
                    self.assertEqual(source["expected_sha256"], row["sha256"])
                    self.assertEqual(source["max_bytes"], row["max_bytes"])
                    self.assertEqual(row["kind"], "independent-regular-file")
                    payload = ("inert test candidate:" + row["sha256"]).encode()
                    file = root / row["path"].removeprefix("/")
                    file.write_bytes(payload)
                    metadata = file.lstat()
                    self.assertTrue(stat.S_ISREG(metadata.st_mode))
                    self.assertEqual(metadata.st_nlink, 1)
                    self.assertFalse(metadata.st_mode & 0o111)
                    inode = (metadata.st_dev, metadata.st_ino)
                    self.assertNotIn(inode, inodes)
                    inodes.add(inode)
                    self.assertEqual(file.read_bytes(), payload)
                # compare every directory and file to the validated inventory
                observed = {
                    "/" + str(path.relative_to(root)) for path in root.rglob("*")
                }
                self.assertEqual(observed, set(dirs) | {row["path"] for row in rows})
            # retain every exact negative selector in the independent parent fixture
            for absent in self.result["parent_negative_selectors"]:
                self.assertFalse(
                    os.path.lexists(base / "parent" / absent.removeprefix("/"))
                )
            self.assertFalse(os.path.samefile(base / "parent", base / "target"))
            self.assertEqual(len(inodes), 62)


# run only the local offline tests
if __name__ == "__main__":
    unittest.main()
