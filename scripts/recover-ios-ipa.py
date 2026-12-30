#!/usr/bin/env python3
"""Verify provenance and code signing for an existing TestFlight artifact."""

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


def resolve_source(run_id, version, build):
    """Check the source run and all available artifact and job evidence."""
    endpoint = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/runs/{run_id}"
    run = github_json(endpoint)
    job_pages = github_json(f"{endpoint}/jobs?filter=all", "--paginate", "--slurp")
    artifact_pages = github_json(f"{endpoint}/artifacts", "--paginate", "--slurp")
    artifact_id, source_sha = select_artifact(
        run,
        [job for page in job_pages for job in page["jobs"]],
        [artifact for page in artifact_pages for artifact in page["artifacts"]],
        int(os.environ["GITHUB_REPOSITORY_ID"]), run_id, version, build
    )
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print(f"artifact-id={artifact_id}", file=output)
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
    info = plistlib.loads(archive.read(str(bundles[0])))
    require((info.get("CFBundleIdentifier"), info.get("CFBundleShortVersionString"), info.get("CFBundleVersion"))
            == (BUNDLE_ID, version, build), "Signed IPA bundle, version or build does not match the request")
    return bundles[0].parent


def verify_signature(ipa, version, build, team):
    """Verify the app and native code signature against the release team."""
    require(re.fullmatch(r"[A-Z0-9]{10}", team), "A valid iOS development team is required")
    require(ipa.is_file() and not ipa.is_symlink(), "Signed IPA artifact is missing or invalid")
    with ZipFile(ipa) as archive:
        relative_bundle = inspect_ipa(archive, version, build)
    with TemporaryDirectory(prefix="ferry-ios-ipa-") as temporary:
        bundle = Path(temporary) / relative_bundle
        subprocess.run(["ditto", "-x", "-k", str(ipa), temporary], check=True)
        profile = plistlib.loads(subprocess.check_output(
            ["security", "cms", "-D", "-i", str(bundle / "embedded.mobileprovision")]
        ))
        entitlements = profile.get("Entitlements", {})
        require(profile.get("TeamIdentifier") == [team]
                and entitlements.get("com.apple.developer.team-identifier") == team
                and re.fullmatch(r"[A-Z0-9]{10}\.fyi\.ferry", entitlements.get("application-identifier", ""))
                and entitlements.get("aps-environment") == "production"
                and entitlements.get("get-task-allow") is False,
                "Embedded iOS profile does not match App Store distribution signing")
        # mark the requirement as inline text for codesign
        requirement = f'=anchor apple generic and certificate leaf[subject.OU] = "{team}" and identifier "{BUNDLE_ID}"'
        subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
        subprocess.run(["codesign", "--verify", "--strict", "-R", requirement, str(bundle)], check=True)
    digest = hashlib.sha256()
    with ipa.open("rb") as file:
        # hash from disk without requiring a newer python version
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    print(f"Verified signed IPA iOS {version} ({build}), SHA-256 {digest.hexdigest()}")


def main(args):
    """Run one recovery verification stage with exact inputs."""
    run_id = os.environ.get("RECOVERY_RUN_ID", "")
    version = os.environ.get("RECOVERY_VERSION", "")
    build = os.environ.get("RECOVERY_BUILD_NUMBER", "")
    require(re.fullmatch(r"[1-9][0-9]*", run_id), "An exact source run ID is required")
    require(re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", version), "An exact iOS version is required")
    require(re.fullmatch(r"[1-9][0-9]*", build), "An exact iOS build number is required")
    # select only the explicitly requested stage
    if args == ["source"]:
        resolve_source(int(run_id), version, build)
    elif len(args) == 2 and args[0] == "verify":
        verify_signature(Path(args[1]), version, build, os.environ.get("IOS_DEVELOPMENT_TEAM_ID", ""))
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
