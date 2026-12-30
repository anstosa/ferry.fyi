"""Test release recovery guards without credentials or external writes."""

from copy import deepcopy
from datetime import datetime, timezone
import importlib.util
from io import BytesIO
import os
from pathlib import Path
import plistlib
import unittest
from unittest.mock import patch
from zipfile import ZipFile

SPEC = importlib.util.spec_from_file_location(
    "recover_ios_ipa", Path(__file__).resolve().parents[2] / "scripts/recover-ios-ipa.py"
)
RECOVERY = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RECOVERY)
RUN_ID = 52810867331
REPOSITORY_ID = 187942173
ARTIFACT_ID = 18266754582
SOURCE_SHA = "e7d4daad127184f60d13b8b5ec87b1af045d6d33"
VERSION = "3.8"
BUILD = "263641819"
TEAM = "TEAMID0001"
APP_ID = "LEGACY0001.fyi.ferry"
NOW = datetime(2026, 12, 30, tzinfo=timezone.utc)
CERT = b"test distribution leaf"


def source_evidence():
    """Supply the successful export and skipped upload from a failed run."""
    run = {
        "id": RUN_ID, "path": ".github/workflows/publish-apps.yml", "head_sha": SOURCE_SHA,
        "name": "Publish apps 3.8 (ios)", "event": "workflow_dispatch", "status": "completed",
        "conclusion": "failure", "run_attempt": 1, "repository": {"id": REPOSITORY_ID},
        "head_repository": {"id": REPOSITORY_ID}
    }
    job = {
        "run_id": RUN_ID, "head_sha": SOURCE_SHA, "name": RECOVERY.PUBLISH_JOB,
        "conclusion": "failure", "run_attempt": 1,
        "steps": [{"name": step, "conclusion": "success"} for step in RECOVERY.EXPORT_STEPS]
        + [{"name": RECOVERY.PUBLISH_STEP, "conclusion": "skipped"}]
    }
    artifact = {
        "id": ARTIFACT_ID, "name": f"ferry-fyi-ios-{VERSION}-{BUILD}", "expired": False,
        "workflow_run": {"id": RUN_ID, "head_sha": SOURCE_SHA, "repository_id": REPOSITORY_ID,
                         "head_repository_id": REPOSITORY_ID}
    }
    return run, [job], [artifact]


def distribution_profile():
    """Create an iOS App Store profile fixture with a legacy app ID prefix."""
    return {
        "ExpirationDate": datetime(2027, 7, 12), "Platform": ["iOS"], "TeamIdentifier": [TEAM],
        "DeveloperCertificates": [CERT], "ApplicationIdentifierPrefix": [APP_ID.split(".")[0]],
        "Entitlements": {"application-identifier": APP_ID, "com.apple.developer.team-identifier": TEAM,
                         "aps-environment": "production", "beta-reports-active": True, "get-task-allow": False}
    }


class RecoveryVerification(unittest.TestCase):
    """Check exact provider evidence and signing identity boundaries."""

    def test_source_must_prove_the_exact_original_artifact_and_skipped_upload(self):
        """Reject untrusted runs and artifacts before downloading."""
        source = source_evidence()
        identity = [REPOSITORY_ID, RUN_ID, VERSION, BUILD]
        self.assertEqual(RECOVERY.select_artifact(*source, *identity), (ARTIFACT_ID, SOURCE_SHA))
        cases = {
            "another head repository": (0, "head_repository", {"id": 1}),
            "pull request": (0, "event", "pull_request"),
            "wrong version": (0, "name", "Publish apps 3.7 (ios)"),
            "wrong build": (2, "name", "ferry-fyi-ios-3.8-263641820"),
            "expired artifact": (2, "expired", True)
        }
        # preserve a valid fixture for each independent rejection
        for label, (index, key, value) in cases.items():
            with self.subTest(label=label):
                bad = deepcopy(source)
                target = bad[0] if index == 0 else bad[index][0]
                target[key] = value
                with self.assertRaises(ValueError):
                    RECOVERY.select_artifact(*bad, *identity)
        bad_run, bad_jobs, bad_artifacts = deepcopy(source)
        bad_jobs[0]["steps"][0]["conclusion"] = "failure"
        with self.assertRaisesRegex(ValueError, "did not prove signed export"):
            RECOVERY.select_artifact(bad_run, bad_jobs, bad_artifacts, *identity)
        prior = deepcopy(source[1][0])
        prior["steps"][-1]["conclusion"] = "success"
        with self.assertRaisesRegex(ValueError, "already published"):
            RECOVERY.select_artifact(source[0], source[1] + [prior], source[2], *identity)

    def test_recovery_refuses_a_prior_attempt_or_ambiguous_history(self):
        """Cover complete empty, prior successful and unclear upload evidence."""
        RECOVERY.require_no_recovery_attempt([{"total_count": 0, "artifacts": []}])
        for page in ({"total_count": 1, "artifacts": [{"id": ARTIFACT_ID}]},
                     {"total_count": 1, "artifacts": []}, {"artifacts": []}):
            with self.subTest(page=page), self.assertRaises(ValueError):
                RECOVERY.require_no_recovery_attempt([page])

    def test_cli_validates_inputs_before_contacting_github(self):
        """Reject noncanonical versions or missing pairs before source resolution."""
        bad_inputs = [
            {"RECOVERY_RUN_ID": ""}, {"RECOVERY_BUILD_NUMBER": ""},
            {"RECOVERY_VERSION": "3"}, {"RECOVERY_VERSION": "03.8"},
            {"RECOVERY_VERSION": "3.08"}, {"RECOVERY_VERSION": "3.8.0"}
        ]
        environment = {"RECOVERY_RUN_ID": str(RUN_ID), "RECOVERY_VERSION": VERSION,
                       "RECOVERY_BUILD_NUMBER": BUILD}
        # exercise the real cli gate rather than only its pattern
        for change in bad_inputs:
            with self.subTest(change=change), patch.dict(os.environ, environment | change), \
                    patch.object(RECOVERY, "resolve_source") as request:
                with self.assertRaises(ValueError):
                    RECOVERY.main(["source"])
                request.assert_not_called()
        with patch.dict(os.environ, environment), patch.object(RECOVERY, "resolve_source") as request:
            RECOVERY.main(["source"])
            request.assert_called_once_with(RUN_ID, VERSION, BUILD)

    def test_profile_matches_expiry_type_leaf_and_signed_entitlements(self):
        """Accept an exact profile with a prefix separate from its team."""
        profile = distribution_profile()
        signed = {key: profile["Entitlements"][key] for key in RECOVERY.APP_ENTITLEMENTS}
        RECOVERY.check_distribution_identity(profile, signed, CERT, TEAM, NOW)
        for override, expected in (
            ({"ExpirationDate": NOW}, "expired"),
            ({"ProvisionedDevices": []}, "not an App Store"),
            ({"ProvisionsAllDevices": True}, "not an App Store"),
            ({"DeveloperCertificates": [b"another leaf"]}, "certificate does not match")
        ):
            with self.subTest(override=override), self.assertRaisesRegex(ValueError, expected):
                RECOVERY.check_distribution_identity(profile | override, signed, CERT, TEAM, NOW)
        for key, value in (("application-identifier", "TEAMID0001.fyi.ferry"),
                           ("com.apple.developer.team-identifier", "OTHERT0001"),
                           ("aps-environment", "development")):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "Signed app, team or push"):
                RECOVERY.check_distribution_identity(profile, signed | {key: value}, CERT, TEAM, NOW)

    def test_bundle_identity_must_match_the_requested_version_and_build(self):
        """Exercise the shared ZIP and extracted bundle identity verification."""
        info = {"CFBundleIdentifier": "fyi.ferry", "CFBundleShortVersionString": VERSION,
                "CFBundleVersion": BUILD}
        data = BytesIO()
        with ZipFile(data, "w") as archive:
            archive.writestr("Payload/Ferry FYI.app/Info.plist", plistlib.dumps(info))
        with ZipFile(data) as archive:
            self.assertEqual(str(RECOVERY.inspect_ipa(archive, VERSION, BUILD)), "Payload/Ferry FYI.app")
            with self.assertRaisesRegex(ValueError, "does not match"):
                RECOVERY.inspect_ipa(archive, VERSION, "263641820")
        with self.assertRaisesRegex(ValueError, "does not match"):
            RECOVERY.check_bundle_identity(info | {"CFBundleShortVersionString": "3.7"}, VERSION, BUILD)


# allow this suite to run without pytest
if __name__ == "__main__":
    unittest.main()
