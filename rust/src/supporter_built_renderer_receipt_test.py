"""Test exact adoption of the isolated AppRoot build artifact."""

import hashlib
import json
import os
import runpy
import stat
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

CHECKER = runpy.run_path(
    str(Path(__file__).with_name("supporter_source_library_check.py"))
)
ADOPT = CHECKER["adopt_built_renderer"]
RUN_CASES = CHECKER["check_built_renderer_cases"]
ABOUT_CASE, HOME_CASE, STATIC_CASE = CHECKER["BUILT_APPLICATION_RENDERER_CASES"]
ENTRY = "entry-server.mjs"
CODE = b"export const marker = 'fixture';\n"
RECEIPT = {
    "artifact": ENTRY,
    "bytes": len(CODE),
    "sha256": hashlib.sha256(CODE).hexdigest(),
    "sources": {"bundler": 1, "client": 3, "shared": 2, "node_modules": 4},
}


class BuiltRendererReceiptTest(unittest.TestCase):
    """Verify both exact adoption and rejection before any executable copy."""

    def setUp(self) -> None:
        """Prepare one regular candidate and an unused staging path."""
        workspace = tempfile.TemporaryDirectory(dir="/dev/shm")
        self.addCleanup(workspace.cleanup)
        self.scratch = Path(workspace.name)
        self.candidate = self.scratch / "candidate"
        self.candidate.mkdir()
        self.file = self.candidate / ENTRY
        self.file.write_bytes(CODE)
        self.destination = self.scratch / "adopted" / ENTRY

    def test_copies_exact_reported_bytes_to_new_artifact(self) -> None:
        """Bind the fresh read-only copy to the producer's byte identity."""
        ADOPT(json.dumps(RECEIPT), self.candidate, self.destination)
        self.assertEqual(self.destination.read_bytes(), CODE)
        self.assertEqual(stat.S_IMODE(self.destination.stat().st_mode), 0o400)
        self.assertNotEqual(self.file.stat().st_ino, self.destination.stat().st_ino)

    def test_rejects_invalid_or_ambiguous_receipt(self) -> None:
        """Reject a malformed, duplicate, excessive or conflicting identity."""
        receipt = json.dumps(RECEIPT)
        # check each ambiguous producer result against the same inert candidate
        for output in (
            receipt[:-1] + ', "artifact": "entry-server.mjs"}',
            receipt + "\n" + receipt,
            " " * 4096 + receipt,
            json.dumps(RECEIPT | {"bytes": True}),
            json.dumps(RECEIPT | {"sha256": "f" * 64}),
            json.dumps(RECEIPT | {"sources": {"bundler": 1}}),
        ):
            with self.subTest(output=output[:96]), self.assertRaises(ValueError):
                ADOPT(output, self.candidate, self.destination)
            self.assertFalse(self.destination.parent.exists())

    def test_rejects_same_size_substitution(self) -> None:
        """Reject a different file even when the reported length is unchanged."""
        self.file.write_bytes(CODE.replace(b"fixture", b"altered"))
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            ADOPT(json.dumps(RECEIPT), self.candidate, self.destination)
        self.assertFalse(self.destination.parent.exists())

    def test_rejects_linked_directory_and_file(self) -> None:
        """Reject a symlink even if its target exactly matches the receipt."""
        link = self.scratch / "link"
        link.symlink_to(self.candidate, target_is_directory=True)
        with self.assertRaises(OSError):
            ADOPT(json.dumps(RECEIPT), link, self.destination)
        self.file.unlink()
        target = self.scratch / "source"
        target.write_bytes(CODE)
        self.file.symlink_to(target)
        with self.assertRaises(OSError):
            ADOPT(json.dumps(RECEIPT), self.candidate, self.destination)
        self.assertFalse(self.destination.parent.exists())

    def test_rejects_special_file_without_waiting_for_writer(self) -> None:
        """Do not wait on or accept a pipe in place of the entry."""
        self.file.unlink()
        os.mkfifo(self.file)
        with self.assertRaisesRegex(ValueError, "invalid built renderer file"):
            ADOPT(json.dumps(RECEIPT), self.candidate, self.destination)
        self.assertFalse(self.destination.parent.exists())


class BuiltRendererCasesTest(unittest.TestCase):
    """Check exact route selection without building the artifact or starting Node."""

    def test_requires_three_exact_route_cases_using_the_same_artifact(self) -> None:
        """Count and identify every route case before accepting the fixture."""
        selected = []

        def fake_run(*command: object, **options: object) -> str:
            """Retain the exact requested fixture and its artifact argument."""
            self.assertEqual(command[0], "isolated-executor")
            self.assertEqual(
                command[2], "FERRY_ISOLATED_APP_RENDERER_ARTIFACT=artifact"
            )
            self.assertEqual(command[-2], "--exact")
            self.assertEqual(options["timeout"], 30)
            case = command[-1]
            selected.append(case)
            return (
                f"test {case} ... ok\n"
                "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;\n"
            )

        with patch.dict(RUN_CASES.__globals__, run=fake_run):
            report = RUN_CASES(("isolated-executor",), Path("artifact"), Path("tests"))
        self.assertEqual(selected, [ABOUT_CASE, HOME_CASE, STATIC_CASE])
        self.assertIn("application_navigation_uses_built_app_renderer ... ok", report)
        self.assertIn("application_navigation_uses_built_home_renderer ... ok", report)
        self.assertIn(
            "application_web_document_handoff_preserves_static_precedence ... ok",
            report,
        )

    def test_refuses_zero_selected_home_tests_or_an_about_replay(self) -> None:
        """Reject a green About when Home is missing or reports the wrong name."""
        about_pass = (
            f"test {ABOUT_CASE} ... ok\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;\n"
        )
        # a weak selector could otherwise accept either of these Home receipts
        for home in (
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured;\n",
            about_pass,
        ):
            with (
                self.subTest(),
                patch.dict(
                    RUN_CASES.__globals__, run=Mock(side_effect=(about_pass, home))
                ),
                self.assertRaises(RuntimeError),
            ):
                RUN_CASES(("isolated-executor",), Path("artifact"), Path("tests"))

    def test_refuses_a_missing_static_precedence_case(self) -> None:
        """Do not report success when both documents pass but static is absent."""
        summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;\n"
        about_pass = f"test {ABOUT_CASE} ... ok\n{summary}"
        home_pass = f"test {HOME_CASE} ... ok\n{summary}"
        no_static = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured;\n"
        with (
            patch.dict(
                RUN_CASES.__globals__,
                run=Mock(side_effect=(about_pass, home_pass, no_static)),
            ),
            self.assertRaises(RuntimeError),
        ):
            RUN_CASES(("isolated-executor",), Path("artifact"), Path("tests"))


# run the receipt checks directly
if __name__ == "__main__":
    unittest.main()
