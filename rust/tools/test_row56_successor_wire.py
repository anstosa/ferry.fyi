"""Synthetic messages exercise only the closed transport shape decoder."""

import unittest

from row56_successor_wire import (
    Category,
    DecodedShape,
    GuardianHold,
    WireRejected,
    decode_guarded_shape,
)


def record(category):
    """Spell one expected record independently of the decoder table."""
    return f"D1|row=56|category={category}|authority=0|ready=0|content=0|installed=1\n".encode()


class Row56SuccessorWireTests(unittest.TestCase):
    """Never treat process wire bytes as installed proof or approval."""

    def test_accepts_each_shape_without_authority(self):
        """Check the whole fixed category vocabulary and immutable false flags."""
        fl = (False, False, False, False)
        for category in Category:
            observed = decode_guarded_shape(
                stdout=record(category), stderr=b"", exit_code=0
            )
            self.assertEqual(observed, DecodedShape(category))
            self.assertEqual(
                (
                    observed.installed_observation,
                    observed.execution_authorized,
                    observed.a0_ready,
                    observed.historical_cause_proven,
                ),
                fl,
            )

    def test_requires_exact_one_record_in_correct_profile(self):
        """Reject synthetic, malformed, ambiguous or out-of-scope records."""
        exact = record("exact")
        for raw in (
            exact.replace(b"D1|", b"K1|"),
            exact.replace(b"row=56", b"row=57"),
            exact.replace(b"category=exact", b"category=unknown"),
            exact.replace(b"installed=1", b"installed=0"),
            exact.replace(b"authority=0", b"authority=1"),
            exact.replace(b"ready=0", b"ready=1"),
            exact.replace(b"content=0", b"content=1"),
            exact + exact,
            exact[:-1],
            exact + b"\0",
            b"x" * 193,
            b"",
        ):
            with self.subTest(raw=raw), self.assertRaises(WireRejected):
                decode_guarded_shape(stdout=raw, stderr=b"", exit_code=0)

    def test_requires_terminal_code_and_clean_output(self):
        """Known silent holds do not accept a child category or a signal name."""
        for code, hold in zip(range(71, 76), GuardianHold, strict=True):
            self.assertEqual(
                decode_guarded_shape(stdout=b"", stderr=b"", exit_code=code), hold
            )
            with self.assertRaises(WireRejected):
                decode_guarded_shape(stdout=record("exact"), stderr=b"", exit_code=code)
        for code in (-9, 33, False, 126):
            with self.assertRaises(WireRejected):
                decode_guarded_shape(stdout=b"", stderr=b"", exit_code=code)
        with self.assertRaises(WireRejected):
            decode_guarded_shape(stdout=record("exact"), stderr=b"partial", exit_code=0)
