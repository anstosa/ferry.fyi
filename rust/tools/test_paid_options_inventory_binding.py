"""Test the offline paid OPTIONS inventory evidence binder."""

import importlib.util
import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
MODULE_PATH = ROOT / "rust/tools/paid_options_inventory_binding.py"
SPEC = importlib.util.spec_from_file_location(
    "paid_options_inventory_binding", MODULE_PATH
)
if SPEC is None or SPEC.loader is None:
    raise RuntimeError("unable to load paid OPTIONS binder")
binding = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(binding)
REPLAY = (ROOT / "rust/src/http/paid_fallback_wire_rows.tsv").read_bytes()


def mutate_row(replay: bytes, case_id: str, column: int, value: str) -> bytes:
    """Replace one TSV field without changing any unrelated captured row."""
    text = replay.decode("utf-8")
    rows = text.splitlines()
    found = False
    # mutate exactly one stable fixture identity
    for index, row in enumerate(rows):
        fields = row.split("\t")
        if fields[0] == case_id:
            fields[column] = value
            rows[index] = "\t".join(fields)
            found = True
            break
    if not found:
        raise AssertionError(f"missing replay case {case_id}")
    return ("\n".join(rows) + "\n").encode("utf-8")


class PaidOptionsInventoryBindingTest(unittest.TestCase):
    # project only candidate evidence and preserve every operational hold
    def test_projects_three_candidate_only_registrations(self):
        result = binding.project(ROOT, REPLAY)
        self.assertFalse(result["canonicalMutation"])
        self.assertFalse(result["runtimeAuthority"])
        self.assertFalse(result["p2Complete"])
        self.assertFalse(result["executedDependencyClosureVerified"])
        self.assertTrue(result["remainingRuntimeGates"])
        candidates = result["candidateOperations"]
        self.assertEqual(len(candidates), 3)
        self.assertEqual(
            {
                (candidate["originalRegistrationId"], candidate["path"])
                for candidate in candidates
            },
            {
                ("recommendSailing", "/api/sailing-recommendations"),
                (
                    "suggestStartingAddress",
                    "/api/sailing-recommendations/address-suggestions",
                ),
                (
                    "http.api-sailing-recommendations.post.api-sailing-recommendations-v2",
                    "/api/sailing-recommendations/v2",
                ),
            },
        )
        privacy = {
            "recommendSailing": "-",
            "suggestStartingAddress": "noindex, noarchive",
            "http.api-sailing-recommendations.post.api-sailing-recommendations-v2": "-",
        }
        # every row remains a nonadopted OPTIONS-only proposal with scoped source evidence
        for candidate in candidates:
            self.assertEqual(candidate["methods"], ["OPTIONS"])
            self.assertEqual(candidate["status"], "candidate-not-adopted")
            self.assertTrue(candidate["evidenceCaseIds"])
            self.assertEqual(
                candidate["admittedRobots"],
                privacy[candidate["originalRegistrationId"]],
            )
            self.assertTrue(candidate["registrationSource"])
            self.assertRegex(candidate["registrationHandlerHash"], r"^[0-9a-f]{64}$")
            # distinguish the generated TypeScript authority from its JSON evidence
            authority = (
                binding.CANONICAL
                if candidate["originalRegistrationId"] == binding.V2_ID
                else binding.PUBLIC_CONTRACT
            )
            self.assertEqual(candidate["originalRegistrationAuthority"], authority)

    # a replay outside the exact accepted receipt cannot enter the projection
    def test_project_rejects_stale_wire_replay(self):
        with self.assertRaises(ValueError):
            binding.project(ROOT, REPLAY + b"\n")

    # replay semantics reject status, order, identity and privacy substitutions
    def test_parse_replay_rejects_semantic_tampering(self):
        cases = {
            "automatic status": mutate_row(REPLAY, "options-root-no-origin", 1, "299"),
            "missing minute": mutate_row(
                REPLAY,
                "options-root-no-origin",
                12,
                "json,cors,wrap,sensitive,paid-origin,allow:POST",
            ),
            "address privacy": mutate_row(REPLAY, "options-address-no-origin", 5, "-"),
            "duplicate identity": REPLAY
            + next(
                row + b"\n"
                for row in REPLAY.splitlines()
                if row.startswith(b"options-root-no-origin\t")
            ),
        }
        # each independent mutation must fail before candidate evidence is emitted
        for name, replay in cases.items():
            with self.subTest(name=name), self.assertRaises(ValueError):
                binding.parse_replay(replay)

    # exact source custody rejects even byte-benign-looking source drift
    def test_project_rejects_paid_source_drift(self):
        original = binding.read_input
        changed = False

        def drift(root, relative):
            """Alter only the pinned paid ingress source at its read boundary."""
            nonlocal changed
            payload = original(root, relative)
            if str(relative) == binding.SAILING:
                changed = True
                return payload + b"\n"
            return payload

        with (
            mock.patch.object(binding, "read_input", side_effect=drift),
            self.assertRaises(ValueError),
        ):
            binding.project(ROOT, REPLAY)
        self.assertTrue(changed)

    # registry lineage cannot be replaced while retaining the same replay
    def test_project_rejects_operation_registry_drift(self):
        original = binding.read_input
        changed = False

        def drift(root, relative):
            """Alter only the pinned operation registry selected by the binder."""
            nonlocal changed
            payload = original(root, relative)
            if str(relative) == binding.MANIFEST:
                changed = True
                return payload + b"\n"
            return payload

        with (
            mock.patch.object(binding, "read_input", side_effect=drift),
            self.assertRaises(ValueError),
        ):
            binding.project(ROOT, REPLAY)
        self.assertTrue(changed)

    # the reviewed route sentinel cannot be repurposed as another enum branch
    def test_project_rejects_semantic_sentinel_misuse(self):
        original = binding.read_input
        changed = False

        def misuse(root, relative):
            """Rename only the reviewed AutomaticOptions source sentinel."""
            nonlocal changed
            payload = original(root, relative)
            if str(relative) == binding.SAILING:
                needle = b"router.post("
                self.assertIn(needle, payload)
                changed = True
                return payload.replace(needle, b"router.get(", 1)
            return payload

        with (
            mock.patch.object(binding, "read_input", side_effect=misuse),
            self.assertRaises(ValueError),
        ):
            binding.project(ROOT, REPLAY)
        self.assertTrue(changed)

    # the host-side leaf cannot borrow bytes from an alias or a special file
    def test_refuses_link_and_fifo_input_leaves(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "regular").write_bytes(b"known bytes")
            (root / "alias").symlink_to("regular")
            os.mkfifo(root / "fifo")
            self.assertEqual(binding.read_input(root, "regular"), b"known bytes")
            # reject before reading unexpected leaf contents
            for name in ("alias", "fifo"):
                with self.subTest(name=name), self.assertRaises(ValueError):
                    binding.read_input(root, name)

    # the runner's staged project input does not alias a subsequently changed original
    def test_replay_stage_retains_captured_source_bytes(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            original = root / "source"
            original.write_bytes(b"before")
            destination = root / "checkout"
            with (
                mock.patch.object(binding, "PINS", {"source": ""}),
                mock.patch.object(binding, "ROUTE_SOURCES", ()),
                mock.patch.object(binding, "TOOL_SOURCES", ()),
            ):
                binding.stage_inputs(root, destination)
            original.write_bytes(b"after")
            self.assertEqual(binding.read_input(destination, "source"), b"before")

    # the receipt identifies the reviewed tool even when its behavior is unchanged
    def test_composer_source_drift_changes_receipt(self):
        baseline = binding.project(ROOT, REPLAY)
        original = binding.read_input
        tool = "rust/tools/check_paid_options_inventory.bash"

        def drift(root, relative):
            """Change only a comment in one retained composer input."""
            payload = original(root, relative)
            return payload + b"\n# fixture change\n" if relative == tool else payload

        with mock.patch.object(binding, "read_input", side_effect=drift):
            changed = binding.project(ROOT, REPLAY)
        self.assertNotEqual(
            baseline["binding"]["toolHashes"][tool],
            changed["binding"]["toolHashes"][tool],
        )

    # even a source-only receipt refuses drift in the dependency files it does sample
    def test_refuses_sampled_dependency_drift(self):
        original = binding.read_input
        dependency = "node_modules/router/index.js"

        def drift(root, relative):
            """Change only the pinned installed router file."""
            payload = original(root, relative)
            return payload + b"\n" if relative == dependency else payload

        with (
            mock.patch.object(binding, "read_input", side_effect=drift),
            self.assertRaises(ValueError),
        ):
            binding.project(ROOT, REPLAY)


if __name__ == "__main__":
    unittest.main()
