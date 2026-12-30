#!/usr/bin/env python3
"""Verify provenance and code signing for an existing TestFlight artifact."""

from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import plistlib
import re
import stat
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

BUNDLE_ID = "fyi.ferry"
PUBLISH_JOB = "publish-ios / Build and publish TestFlight release"
EXPORT_STEPS = ("Build signed iOS archive", "Export signed IPA", "Upload IPA artifact")
PUBLISH_STEP = "Publish to TestFlight"
# mirror the exact shared ota version grammar for this python entry point
OTA_VERSION_PATTERN = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
PROFILE_SIGNER = {"CN=Apple iPhone OS Provisioning Profile Signing", "O=Apple Inc.", "C=US"}
APP_ENTITLEMENTS = ("application-identifier", "com.apple.developer.team-identifier", "aps-environment")


def require(condition, message):
    """Reject incomplete release evidence."""
    # report the failed check
    if not condition:
        raise ValueError(message)


def github_json(path, *args):
    """Read authenticated Actions metadata from the current repository."""
    return json.loads(subprocess.check_output(["gh", "api", *args, path]))


def select_artifact(run, jobs, artifacts, repository_id, run_id, version, build):
    """Validate the source and select one immutable signed artifact."""
    source_sha = run.get("head_sha", "")
    require(
        run.get("id") == run_id
        and run.get("path") == ".github/workflows/publish-apps.yml"
        and run.get("name") in [f"Publish apps {version} (ios)", f"Publish apps {version} (both)"]
        and run.get("event") == "workflow_dispatch"
        and run.get("status") == "completed"
        and run.get("conclusion") == "failure"
        and run.get("repository", {}).get("id") == repository_id
        and run.get("head_repository", {}).get("id") == repository_id
        and re.fullmatch(r"[0-9a-f]{40}", source_sha),
        "Source must be the matching failed Publish apps run from this repository"
    )
    export_proved = False
    # inspect all attempts to detect a prior successful upload
    for job in jobs:
        # bind step evidence to the known reusable ios job
        if job.get("name") != PUBLISH_JOB:
            continue
        require(job.get("run_id") == run_id and job.get("head_sha") == source_sha,
                "iOS job does not match the source run and commit")
        steps = {step["name"]: step.get("conclusion") for step in job.get("steps", [])}
        require(steps.get(PUBLISH_STEP) != "success", "Source already published to TestFlight")
        # require the latest attempt to have exported and skipped upload
        if (job.get("conclusion") == "failure" and job.get("run_attempt") == run.get("run_attempt")
            and steps.get(PUBLISH_STEP) == "skipped"
            and all(steps.get(step) == "success" for step in EXPORT_STEPS)):
            export_proved = True
    require(export_proved, "Source did not prove signed export and skipped TestFlight upload")
    matches = [a for a in artifacts if a.get("name") == f"ferry-fyi-ios-{version}-{build}"]
    require(len(matches) == 1, "Source does not contain exactly one matching signed IPA artifact")
    artifact = matches[0]
    source = artifact.get("workflow_run", {})
    require(artifact.get("expired") is False and type(artifact.get("id")) is int and artifact["id"] > 0
            and source.get("id") == run_id and source.get("head_sha") == source_sha
            and source.get("repository_id") == repository_id and source.get("head_repository_id") == repository_id,
            "Signed IPA artifact provenance does not match the source run")
    return artifact["id"], source_sha


def require_no_recovery_attempt(pages):
    """Reject any earlier attempt or an incomplete Actions inventory."""
    require(pages and all(type(page.get("total_count")) is int and isinstance(page.get("artifacts"), list)
                          for page in pages), "Could not verify prior recovery attempts")
    require(all(page["total_count"] == 0 and not page["artifacts"] for page in pages),
            "This exact build already has a recovery attempt. Confirm its delivery before retrying.")


def resolve_source(run_id, version, build):
    """Check the source run and all available artifact and job evidence."""
    actions = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions"
    endpoint = f"{actions}/runs/{run_id}"
    run = github_json(endpoint)
    job_pages = github_json(f"{endpoint}/jobs?filter=all", "--paginate", "--slurp")
    artifact_pages = github_json(f"{endpoint}/artifacts", "--paginate", "--slurp")
    artifact_id, source_sha = select_artifact(
        run,
        [job for page in job_pages for job in page["jobs"]],
        [artifact for page in artifact_pages for artifact in page["artifacts"]],
        int(os.environ["GITHUB_REPOSITORY_ID"]), run_id, version, build
    )
    attempt_name = f"ferry-fyi-ios-recovery-attempt-{version}-{build}"
    attempts = github_json(f"{actions}/artifacts?name={attempt_name}", "--paginate", "--slurp")
    require_no_recovery_attempt(attempts)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"artifact-id={artifact_id}", file=output)
        print(f"source-sha={source_sha}", file=output)
        print(f"attempt-name={attempt_name}", file=output)
    print(f"Verified iOS {version} ({build}), artifact {artifact_id}, source {run_id} at {source_sha}")


def inspect_ipa(archive, version, build):
    """Verify the sole app bundle and check ZIP paths before extraction."""
    names = set()
    # accept ordinary files and directories with safe unique paths
    for entry in archive.infolist():
        path = PurePosixPath(entry.filename)
        mode = stat.S_IFMT(entry.external_attr >> 16)
        require(not path.is_absolute() and ".." not in path.parts and "\\" not in entry.filename
                and mode in (0, stat.S_IFREG, stat.S_IFDIR) and path not in names,
                "Signed IPA contains an unsafe or duplicate file entry")
        names.add(path)
    bundles = [path for path in names if len(path.parts) == 3
               and path.parts[0] == "Payload" and path.parts[1].endswith(".app")
               and path.name == "Info.plist"]
    require(len(bundles) == 1, "Signed IPA must contain exactly one application bundle")
    check_bundle_identity(plistlib.loads(archive.read(str(bundles[0]))), version, build)
    return bundles[0].parent


def check_bundle_identity(info, version, build):
    """Require the exact app, marketing version and build number."""
    require((info.get("CFBundleIdentifier"), info.get("CFBundleShortVersionString"), info.get("CFBundleVersion"))
            == (BUNDLE_ID, version, build), "Signed IPA bundle, version or build does not match the request")


def read_trusted_profile(bundle, work):
    """Verify the embedded CMS with Apple's system roots and profile signer."""
    roots = work / "apple-roots.pem"
    signer = work / "profile-signer.pem"
    roots.write_bytes(subprocess.check_output([
        "security", "find-certificate", "-a", "-c", "Apple Root CA", "-p",
        "/System/Library/Keychains/SystemRootCertificates.keychain"
    ], stderr=subprocess.DEVNULL))
    profile = subprocess.check_output([
        "openssl", "cms", "-verify", "-inform", "DER", "-binary", "-purpose", "any",
        "-CAfile", str(roots), "-CApath", str(work), "-signer", str(signer),
        "-in", str(bundle / "embedded.mobileprovision")
    ], stderr=subprocess.DEVNULL)
    require(signer.read_bytes().count(b"-----BEGIN CERTIFICATE-----") == 1,
            "Embedded iOS profile must have one trusted Apple signer")
    subject = subprocess.check_output([
        "openssl", "x509", "-in", str(signer), "-noout", "-nameopt", "RFC2253", "-subject"
    ], text=True, stderr=subprocess.DEVNULL).strip()
    subject_fields = subject.removeprefix("subject=").strip().split(",")
    require(len(subject_fields) == len(PROFILE_SIGNER) and set(subject_fields) == PROFILE_SIGNER,
            "Embedded iOS profile has an unexpected signer")
    return plistlib.loads(profile)


def check_distribution_identity(profile, signed_entitlements, certificate, team, now):
    """Bind the unexpired App Store profile to signed code and entitlements."""
    expiration = profile.get("ExpirationDate")
    # interpret property list dates as utc when no timezone is returned
    if isinstance(expiration, datetime) and expiration.tzinfo is None:
        expiration = expiration.replace(tzinfo=timezone.utc)
    entitlements = profile.get("Entitlements", {})
    app_id = entitlements.get("application-identifier", "")
    require(isinstance(expiration, datetime) and expiration > now,
            "Embedded iOS App Store profile has expired or has no expiration")
    require("iOS" in profile.get("Platform", [])
            and "ProvisionedDevices" not in profile
            and "ProvisionsAllDevices" not in profile
            and entitlements.get("beta-reports-active") is True
            and entitlements.get("get-task-allow") is False,
            "Embedded iOS profile is not an App Store distribution profile")
    require(bool(certificate) and profile.get("DeveloperCertificates") == [certificate],
            "Verified distribution certificate does not match the embedded profile")
    require(profile.get("TeamIdentifier") == [team]
            and entitlements.get("com.apple.developer.team-identifier") == team
            and re.fullmatch(r"[A-Z0-9]{10}\.fyi\.ferry", app_id)
            and app_id.split(".")[0] in profile.get("ApplicationIdentifierPrefix", [])
            and entitlements.get("aps-environment") == "production",
            "Embedded iOS profile does not match the app, team and production push entitlements")
    require(all(signed_entitlements.get(key) == entitlements[key] for key in APP_ENTITLEMENTS)
            and signed_entitlements.get("get-task-allow", False) is False,
            "Signed app, team or push entitlements do not match the embedded profile")


def verify_signature(ipa, version, build, team):
    """Verify the app and native code signature against the release team."""
    require(re.fullmatch(r"[A-Z0-9]{10}", team), "A valid iOS development team is required")
    require(ipa.is_file() and not ipa.is_symlink(), "Signed IPA artifact is missing or invalid")
    with ZipFile(ipa) as archive:
        relative_bundle = inspect_ipa(archive, version, build)
    with TemporaryDirectory(prefix="ferry-ios-ipa-") as temporary:
        work = Path(temporary)
        # isolate extracted files from signer certificates and trust inputs
        extracted = work / "extracted"
        bundle = extracted / relative_bundle
        subprocess.run(["ditto", "-x", "-k", str(ipa), str(extracted)], check=True)
        # require an apple distribution leaf in addition to the release team
        requirement = (f'=anchor apple generic and certificate leaf[subject.OU] = "{team}" '
                       f'and identifier "{BUNDLE_ID}" and certificate leaf[field.1.2.840.113635.100.6.1.4] exists')
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
        subprocess.run(["codesign", "--verify", "--strict", "-R", requirement, str(bundle)], check=True)
        check_bundle_identity(plistlib.loads((bundle / "Info.plist").read_bytes()), version, build)
        subprocess.run(["codesign", "-d", f"--extract-certificates={work / 'signer'}", str(bundle)],
                       stderr=subprocess.DEVNULL, check=True)
        signed_entitlements = plistlib.loads(subprocess.check_output([
            "codesign", "-d", "--entitlements", "-", "--xml", str(bundle)
        ], stderr=subprocess.DEVNULL))
        check_distribution_identity(read_trusted_profile(bundle, work), signed_entitlements,
                                    (work / "signer0").read_bytes(), team, datetime.now(timezone.utc))
    digest = hashlib.sha256()
    with ipa.open("rb") as file:
        # hash from disk without requiring a newer python version
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    fingerprint = digest.hexdigest()
    print(f"Verified signed IPA iOS {version} ({build}), SHA-256 {fingerprint}")
    return fingerprint


def main(args):
    """Run one recovery verification stage with exact inputs."""
    run_id = os.environ.get("RECOVERY_RUN_ID", "")
    version = os.environ.get("RECOVERY_VERSION", "")
    build = os.environ.get("RECOVERY_BUILD_NUMBER", "")
    require(re.fullmatch(r"[1-9][0-9]*", run_id), "An exact source run ID is required")
    require(re.fullmatch(OTA_VERSION_PATTERN, version), "An exact canonical iOS version is required")
    require(re.fullmatch(r"[1-9][0-9]*", build), "An exact iOS build number is required")
    # select only the explicitly requested stage
    if args == ["source"]:
        resolve_source(int(run_id), version, build)
    elif len(args) == 2 and args[0] == "verify":
        fingerprint = verify_signature(Path(args[1]), version, build, os.environ.get("IOS_DEVELOPMENT_TEAM_ID", ""))
        attempt_path = os.environ.get("RECOVERY_ATTEMPT_PATH")
        # prepare the receipt for the workflow to retain before upload
        if attempt_path:
            source_sha = os.environ["RECOVERY_SOURCE_SHA"]
            require(re.fullmatch(r"[0-9a-f]{40}", source_sha), "A verified source commit is required")
            Path(attempt_path).write_text(json.dumps({
                "sourceRunId": int(run_id), "sourceCommit": source_sha,
                "recoveryRunId": int(os.environ["GITHUB_RUN_ID"]), "version": version,
                "buildNumber": build, "ipaSha256": fingerprint
            }) + "\n", encoding="utf-8")
    else:
        raise ValueError("Use source or verify IPA_PATH")


# expose failures without dumping credentials or binary payloads
if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (KeyError, OSError, ValueError) as error:
        sys.exit(str(error))
    except subprocess.CalledProcessError:
        sys.exit("iOS recovery could not verify the source or the native signature")
