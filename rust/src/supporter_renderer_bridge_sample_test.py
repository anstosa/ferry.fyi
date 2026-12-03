"""Check the bridge diagnostic only publishes validated aggregate measurements."""

import json
import runpy
import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

SAMPLE = runpy.run_path(
    str(Path(__file__).with_name("supporter_source_library_check.py"))
)["sample_built_renderer"]
PRIVATE_INPUT = '{"fixture_payload":"not-for-the-receipt"}'
FRAMED = {
    "ready_ns": 100,
    "first_exchange_ns": 60,
    "exchange_ns": list(range(1001, 1065)),
    "input_bytes": len(PRIVATE_INPUT),
    "reply_json_bytes": 40,
    "html_bytes": 20,
    "html_sha1": "f" * 40,
}
DIRECT = {
    "artifact_import_ns": 110,
    "first_render_ns": 35,
    "render_ns": list(range(101, 165)),
    "html_bytes": 20,
    "html_sha1": "f" * 40,
}


# build one libtest record containing the fixture-only input
def framed_result(report: dict, *, payload: str = PRIVATE_INPUT) -> str:
    return (
        f"FERRY_RENDERER_BRIDGE_INPUT {payload}\n"
        f"FERRY_RENDERER_BRIDGE_SAMPLE {json.dumps(report)}\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;\n"
    )


class BridgeSampleTest(unittest.TestCase):
    """Exercise report validation without starting either child."""

    def sample(self, framed: str, direct: dict) -> str:
        """Feed the raw fixture to a private control and a sanitized report."""
        records = iter((framed, json.dumps(direct) + "\n"))

        def fake_run(*command: object, **options: object) -> str:
            """Require raw input to stay inside the request pipe."""
            del command
            self.assertIs(options["private_output"], True)
            if "input_text" in options:
                self.assertEqual(options["input_text"], PRIVATE_INPUT)
            return next(records)

        with patch.dict(SAMPLE.__globals__, run=fake_run):
            return SAMPLE((), Path("artifact"), Path("test"))

    def test_output_has_only_aggregates_and_explicit_scope(self) -> None:
        """Keep raw input, samples and checksum out of the printed receipt."""
        output = self.sample(framed_result(FRAMED), DIRECT)
        receipt = json.loads(output)
        self.assertEqual(receipt["scope"], "isolated_debug_fixture_not_tier_c_or_f")
        self.assertEqual(receipt["measured_per_process"], 64)
        self.assertEqual(
            receipt["exchange_including_node_render"],
            {"min_ns": 1001, "p50_ns": 1032, "p95_ns": 1061, "max_ns": 1064},
        )
        self.assertNotIn("not-for-the-receipt", output)
        self.assertNotIn("exchange_ns", receipt)
        self.assertNotIn("html_sha1", receipt)

    def test_rejects_noncomparable_or_incomplete_replies(self) -> None:
        """Reject wrong output parity, count, times or repeated privacy records."""
        examples = (
            (framed_result(FRAMED), DIRECT | {"html_sha1": "a" * 40}),
            (framed_result(FRAMED | {"exchange_ns": [10]}), DIRECT),
            (framed_result(FRAMED | {"ready_ns": True}), DIRECT),
            (framed_result(FRAMED | {"input_bytes": 1}), DIRECT),
            (f"FERRY_RENDERER_BRIDGE_INPUT x\n{framed_result(FRAMED)}", DIRECT),
        )
        # none of these reports may print any part of the fixture payload
        for framed, direct in examples:
            with self.subTest(), self.assertRaises(ValueError) as rejected:
                self.sample(framed, direct)
            self.assertNotIn("not-for-the-receipt", str(rejected.exception))

    def test_failed_process_does_not_retain_fixture_output(self) -> None:
        """Suppress a captured input echo even when the private control fails."""
        with self.assertRaises(subprocess.CalledProcessError) as rejected:
            SAMPLE.__globals__["run"](
                "/usr/bin/python3",
                "-Ic",
                "import sys; print(sys.stdin.read()); sys.exit(1)",
                input_text=PRIVATE_INPUT,
                private_output=True,
            )
        self.assertIsNone(rejected.exception.output)
        self.assertNotIn("not-for-the-receipt", str(rejected.exception))


# run the sampling checks directly
if __name__ == "__main__":
    unittest.main()
