"""Cover the fail-closed Cargo capture custody boundary."""

import hashlib
import json
import os
import unittest
from dataclasses import replace
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import Mock, patch

import audit_cargo_targets as audit
import cargo_capture_custody as custody

MANIFEST = (
    b'[package]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
    b"[features]\nproduction = []\n"
)
LOCK = b'version = 4\n[[package]]\nname = "ferry-fixture"\nversion = "0.0.0"\n'
VERSION = b"cargo 1.97.1 (fixture)\n"


# keep fixture fingerprints explicit and lowercase
def digest(raw):
    return hashlib.sha256(raw).hexdigest()


# record an invocation that should never occur
def record_only(seen):
    # retain the unexpected command for the assertion
    def invoke(command):
        seen.append(command)

    return invoke


# mutate one frozen input after returning the first version result
def mutate_after_call(seen, path, original):
    # record the call before introducing the selected drift
    def invoke(command):
        seen.append(command)
        path.write_bytes(original + b" drift")
        return custody.Completed(0, VERSION, b"")

    return invoke


# return one selected invalid result while recording its command
def return_completed(seen, completed):
    # retain the sole expected invocation
    def invoke(command):
        seen.append(command)
        return completed

    return invoke


# exceed only one version result stream
def oversized_version(seen, stream):
    # construct output from the command's declared independent limits
    def invoke(command):
        seen.append(command)
        stdout = VERSION
        stderr = b""
        # select exactly one stream for overflow
        if stream == "stdout":
            stdout = b"x" * (command.stdout_limit + 1)
        else:
            stderr = b"x" * (command.stderr_limit + 1)
        return custody.Completed(0, stdout, stderr)

    return invoke


# exceed only one stream on the first tree result
def oversized_tree(seen, tree, stream):
    # allow the version call before constructing the overflowing tree result
    def invoke(command):
        seen.append(command)
        # provide exact version evidence on the first call
        if len(seen) == 1:
            return custody.Completed(0, VERSION, b"")
        stdout = tree
        stderr = b""
        # select exactly one stream for overflow
        if stream == "stdout":
            stdout = b"x" * (command.stdout_limit + 1)
        else:
            stderr = b"x" * (command.stderr_limit + 1)
        return custody.Completed(0, stdout, stderr)

    return invoke


class CaptureFixture:
    # create distinct canonical custody directories and frozen inputs
    def __init__(self, root):
        self.root = root.resolve()
        self.cwd = self.root / "workspace"
        self.home = self.root / "home"
        self.cargo_home = self.root / "cargo-home"
        self.tmpdir = self.root / "temporary"
        self.tool_dir = self.root / "tools"
        # materialize every controlled path before collection
        for directory in (
            self.cwd,
            self.home,
            self.cargo_home,
            self.tmpdir,
            self.tool_dir,
        ):
            directory.mkdir(parents=True)
        self.manifest = self.cwd / "Cargo.toml"
        self.lock = self.cwd / "Cargo.lock"
        self.cargo = self.tool_dir / "cargo"
        self.rustc = self.tool_dir / "rustc"
        self.manifest.write_bytes(MANIFEST)
        self.lock.write_bytes(LOCK)
        self.cargo.write_bytes(b"reviewed cargo binary")
        self.rustc.write_bytes(b"reviewed rustc binary")

    # bind the request to the fixture's current exact bytes
    def request(self):
        return custody.CaptureRequest(
            cwd=self.cwd,
            cargo=self.cargo,
            rustc=self.rustc,
            home=self.home,
            cargo_home=self.cargo_home,
            tmpdir=self.tmpdir,
            manifest_sha256=digest(self.manifest.read_bytes()),
            lock_sha256=digest(self.lock.read_bytes()),
            cargo_sha256=digest(self.cargo.read_bytes()),
            rustc_sha256=digest(self.rustc.read_bytes()),
        )

    # identify the four production tree commands in their required order
    def expected_tree_commands(self):
        return [
            (
                str(self.cargo),
                *audit.tree_args(target, "ferry-fixture", edges),
            )
            # preserve the screen's target-major matrix order
            for target in audit.TARGETS
            for edges in audit.EDGE_SETS
        ]

    # generate a complete root row bound to the canonical capture directory
    def tree(self):
        return f"ferry-fixture v0.0.0 ({self.cwd})|production\n".encode()

    # return valid output while retaining distinct raw stderr for every call
    def valid_invoke(self, seen):
        expected = [(str(self.cargo), "--version"), *self.expected_tree_commands()]

        # validate and record each command at the callback boundary
        def invoke(command):
            position = len(seen)
            self.assert_command(command, expected[position])
            seen.append(command)
            # keep version and tree stderr distinguishable in the returned bundle
            if position == 0:
                return custody.Completed(0, VERSION, b"version warning\n")
            return custody.Completed(
                0,
                self.tree(),
                f"tree warning {position}\n".encode(),
            )

        return invoke

    # check the command's closed environment and independent byte ceilings
    def assert_command(self, command, argv):
        expected_env = {
            "PATH": "/usr/bin:/bin",
            "LC_ALL": "C",
            "TZ": "UTC",
            "HOME": str(self.home),
            "CARGO_HOME": str(self.cargo_home),
            "TMPDIR": str(self.tmpdir),
            "RUSTC": str(self.rustc),
            "CARGO_NET_OFFLINE": "true",
            "CARGO_CACHE_RUSTC_INFO": "0",
        }
        self.test_case.assertEqual(command.argv, argv)
        self.test_case.assertEqual(command.cwd, self.cwd)
        self.test_case.assertEqual(dict(command.env), expected_env)
        self.test_case.assertEqual(len(command.env), len(expected_env))
        # version metadata uses the metadata ceiling while trees use their own
        if argv[1:] == ("--version",):
            self.test_case.assertEqual(command.stdout_limit, custody.MAX_VERSION)
        else:
            self.test_case.assertEqual(command.stdout_limit, audit.MAX_TREE_INPUT)
        self.test_case.assertEqual(command.stderr_limit, custody.MAX_STDERR)


class CargoCaptureCustodyTest(unittest.TestCase):
    # make helper assertions report through the active test case
    def fixture(self, root):
        fixture = CaptureFixture(root)
        fixture.test_case = self
        return fixture

    # capture only the exact command matrix and emit a screen-compatible receipt
    def test_exact_commands_environment_and_screen_compatible_bundle(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            seen = []
            hostile = {
                "AWS_SECRET_ACCESS_KEY": "ambient-secret",
                "CARGO_TARGET_DIR": "/ambient/target",
                "RUSTC_WRAPPER": "/ambient/wrapper",
                "HTTPS_PROXY": "http://ambient.invalid",
            }
            # prove ambient credentials, wrappers, and network settings are ignored
            with patch.dict(os.environ, hostile, clear=True):
                bundle = custody.collect(fixture.request(), fixture.valid_invoke(seen))

            self.assertEqual(len(seen), 5)
            self.assertEqual(bundle.manifest, MANIFEST)
            self.assertEqual(bundle.lock, LOCK)
            self.assertEqual(bundle.version.stdout, VERSION)
            self.assertEqual(bundle.version.stderr, b"version warning\n")
            self.assertEqual(
                [result.stderr for result in bundle.views.values()],
                [f"tree warning {index}\n".encode() for index in range(1, 5)],
            )
            recorded = json.loads(bundle.receipt)
            self.assertEqual(recorded["schema"], 1)
            self.assertEqual(recorded["cargo_version"], VERSION.rstrip(b"\n").decode())
            self.assertEqual(
                recorded["cargo_sha256"], digest(fixture.cargo.read_bytes())
            )
            self.assertEqual(recorded["cwd"], str(fixture.cwd))
            self.assertEqual(recorded["manifest_sha256"], digest(MANIFEST))
            self.assertEqual(recorded["lock_sha256"], digest(LOCK))
            # verify the audit-compatible fields plus custody's raw stream binding
            for target in audit.TARGETS:
                # inspect both edge views for each target independently
                for edges in audit.EDGE_SETS:
                    result = bundle.views[target, edges]
                    input_fingerprints = {
                        "manifest": digest(MANIFEST),
                        "lock": digest(LOCK),
                        "cargo": digest(fixture.cargo.read_bytes()),
                        "rustc": digest(fixture.rustc.read_bytes()),
                    }
                    self.assertEqual(
                        recorded["targets"][target][edges],
                        {
                            "status": 0,
                            "argv": audit.tree_args(target, "ferry-fixture", edges),
                            "stdout_sha256": digest(result.stdout),
                            "stderr_sha256": digest(result.stderr),
                            "stdout_bytes": len(result.stdout),
                            "stderr_bytes": len(result.stderr),
                            "input_sha256_before": input_fingerprints,
                            "input_sha256_after": input_fingerprints,
                        },
                    )
            self.assertEqual(recorded["custody"]["admission_authorized"], False)
            self.assertEqual(
                recorded["custody"]["rustc_sha256"],
                digest(fixture.rustc.read_bytes()),
            )
            self.assertEqual(recorded["custody"]["environment"], dict(seen[0].env))
            self.assertEqual(
                recorded["custody"]["snapshots"],
                "matched-before-and-after-every-command",
            )
            trees = {key: completed.stdout for key, completed in bundle.views.items()}
            screened = audit.screen(
                bundle.manifest,
                bundle.lock,
                bundle.receipt,
                trees,
                cargo_sha256=digest(fixture.cargo.read_bytes()),
            )
            self.assertFalse(screened["admission_authorized"])
            self.assertEqual(set(screened["targets"]), set(audit.TARGETS))

    # reject every stale caller fingerprint before invoking an external tool
    def test_initial_fingerprint_drift_invokes_nothing(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            paths = (
                fixture.manifest,
                fixture.lock,
                fixture.cargo,
                fixture.rustc,
            )
            # exercise source and executable drift independently
            for path in paths:
                with self.subTest(path=path.name):
                    request = fixture.request()
                    original = path.read_bytes()
                    path.write_bytes(original + b" drift")
                    seen = []
                    with self.assertRaisesRegex(ValueError, "fingerprint|sha256"):
                        custody.collect(request, record_only(seen))
                    self.assertEqual(seen, [])
                    path.write_bytes(original)

    # stop immediately when any frozen input changes after the first callback
    def test_mid_capture_fingerprint_drift_stops_before_another_callback(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            paths = (
                fixture.manifest,
                fixture.lock,
                fixture.cargo,
                fixture.rustc,
            )
            # mutate one custody input per independent collection attempt
            for path in paths:
                with self.subTest(path=path.name):
                    request = fixture.request()
                    original = path.read_bytes()
                    seen = []

                    with self.assertRaisesRegex(ValueError, "fingerprint|sha256"):
                        custody.collect(
                            request, mutate_after_call(seen, path, original)
                        )
                    self.assertEqual(len(seen), 1)
                    path.write_bytes(original)

    # reject both Cargo ancestor configuration spellings before invocation
    def test_ancestor_cargo_configuration_is_rejected(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch) / "capture" / "leaf")
            ancestor = fixture.root.parent / ".cargo"
            ancestor.mkdir()
            # cover the legacy extensionless and current toml filenames
            for name in ("config", "config.toml"):
                with self.subTest(name=name):
                    path = ancestor / name
                    path.write_text("[net]\noffline = true\n", encoding="utf-8")
                    seen = []
                    with self.assertRaisesRegex(ValueError, "config"):
                        custody.collect(fixture.request(), record_only(seen))
                    self.assertEqual(seen, [])
                    path.unlink()

    # reject Cargo home configuration as another source of graph substitution
    def test_cargo_home_configuration_is_rejected(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            # cover the legacy extensionless and current toml filenames
            for name in ("config", "config.toml"):
                with self.subTest(name=name):
                    path = fixture.cargo_home / name
                    path.write_text(
                        '[source.crates-io]\nreplace-with = "other"\n',
                        encoding="utf-8",
                    )
                    seen = []
                    with self.assertRaisesRegex(ValueError, "config"):
                        custody.collect(fixture.request(), record_only(seen))
                    self.assertEqual(seen, [])
                    path.unlink()

    # reject Cargo credential files without reflecting their secret contents
    def test_cargo_home_credentials_are_rejected_without_content_leakage(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            secret = "never-report-this-token"
            # cover both credential filenames recognized by Cargo
            for name in ("credentials", "credentials.toml"):
                with self.subTest(name=name):
                    path = fixture.cargo_home / name
                    path.write_text(
                        f'[registry]\ntoken = "{secret}"\n', encoding="utf-8"
                    )
                    seen = []
                    with self.assertRaises(ValueError) as raised:
                        custody.collect(fixture.request(), record_only(seen))
                    self.assertIn("credential", str(raised.exception))
                    self.assertNotIn(secret, str(raised.exception))
                    self.assertEqual(seen, [])
                    path.unlink()

    # reject both inherited manifests and explicit package workspace redirects
    def test_manifest_workspace_redirection_is_rejected(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            inherited = fixture.root / "Cargo.toml"
            inherited.write_bytes(MANIFEST)
            seen = []
            with self.assertRaisesRegex(ValueError, "ancestor Cargo manifest"):
                custody.collect(fixture.request(), record_only(seen))
            self.assertEqual(seen, [])
            inherited.unlink()

            redirected = MANIFEST.replace(
                b'version = "0.0.0"\n',
                b'version = "0.0.0"\nworkspace = ".."\n',
            )
            fixture.manifest.write_bytes(redirected)
            seen = []
            with self.assertRaisesRegex(ValueError, "workspace"):
                custody.collect(fixture.request(), record_only(seen))
            self.assertEqual(seen, [])

    # require distinct canonical directories before any invocation is exposed
    def test_capture_directories_must_be_distinct_and_canonical(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            request = fixture.request()
            nested = fixture.cwd / "cargo-state"
            nested.mkdir()
            nested_tmp = fixture.home / "tmp"
            nested_tmp.mkdir()
            cases = (
                replace(request, home=request.cargo_home),
                replace(request, cwd=request.cwd / ".." / "workspace"),
                replace(request, cargo_home=nested),
                replace(request, tmpdir=nested_tmp),
                replace(request, home=request.cwd.parent),
            )
            # exercise directory aliasing and lexical noncanonical paths separately
            for changed in cases:
                with self.subTest(changed=changed):
                    seen = []
                    with self.assertRaisesRegex(ValueError, "canonical|separate"):
                        custody.collect(changed, record_only(seen))
                    self.assertEqual(seen, [])

    # refuse dormant conventional Cargo home configuration and credentials too
    def test_conventional_cargo_home_is_also_checked(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            conventional = fixture.home / ".cargo"
            conventional.mkdir()
            # probe both roles without parsing or logging their contents
            for filename, diagnostic in (
                ("config", "Cargo config"),
                ("credentials.toml", "Cargo credentials"),
            ):
                path = conventional / filename
                path.write_bytes(b"fixture-private")
                seen = []
                with self.assertRaisesRegex(ValueError, diagnostic) as failure:
                    custody.collect(fixture.request(), record_only(seen))
                self.assertNotIn("fixture-private", str(failure.exception))
                self.assertEqual(seen, [])
                path.unlink()

    # reject malformed Cargo version evidence without starting a tree command
    def test_version_output_and_status_must_be_exact(self):
        cases = (
            custody.Completed(0, b"cargo 1.97.2 (fixture)\n", b""),
            custody.Completed(0, b"cargo 1.97.1 (fixture)", b""),
            custody.Completed(0, b"cargo 1.97.1 (fixture)\nextra\n", b""),
            custody.Completed(0, b"cargo 1.97.1 (fixture)\r\n", b""),
            custody.Completed(7, VERSION, b"failed"),
            custody.Completed(True, VERSION, b"failed"),
        )
        # exercise syntax, release, completeness, and process failure separately
        for completed in cases:
            with (
                self.subTest(completed=completed),
                TemporaryDirectory(dir="/dev/shm") as scratch,
            ):
                fixture = self.fixture(Path(scratch))
                seen = []
                with self.assertRaisesRegex(ValueError, "version|invocation failed"):
                    custody.collect(
                        fixture.request(), return_completed(seen, completed)
                    )
                self.assertEqual(len(seen), 1)

    # reject a failed tree view without invoking any later matrix entries
    def test_tree_status_failure_stops_the_matrix(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            seen = []

            # allow the version and fail the first tree capture
            def invoke(command):
                seen.append(command)
                # accept only the version result before failing the tree
                if len(seen) == 1:
                    return custody.Completed(0, VERSION, b"")
                return custody.Completed(9, fixture.tree(), b"tree failed")

            with self.assertRaisesRegex(ValueError, "invocation failed"):
                custody.collect(fixture.request(), invoke)
            self.assertEqual(len(seen), 2)

    # a successful exit is not enough to publish malformed tree evidence
    def test_incomplete_or_malformed_tree_never_returns_a_bundle(self):
        cases = (
            (b"unfinished", "incomplete Cargo tree", 2),
            (b"not-a-tree\n", "invalid Cargo tree row", 5),
        )
        # distinguish immediate partial-line rejection from the matrix shape check
        for raw, diagnostic, calls in cases:
            with self.subTest(raw=raw), TemporaryDirectory(dir="/dev/shm") as scratch:
                fixture = self.fixture(Path(scratch))
                # replace only the first tree output without reporting failure
                invoke = Mock(
                    side_effect=[
                        custody.Completed(0, VERSION, b""),
                        custody.Completed(0, raw, b""),
                        *[custody.Completed(0, fixture.tree(), b"")] * 3,
                    ]
                )
                with self.assertRaisesRegex(ValueError, diagnostic):
                    custody.collect(fixture.request(), invoke)
                self.assertEqual(invoke.call_count, calls)

    # verify configuration discovery again after a nominally successful command
    def test_added_config_after_version_withholds_the_bundle(self):
        with TemporaryDirectory(dir="/dev/shm") as scratch:
            fixture = self.fixture(Path(scratch))
            seen = []
            config = fixture.cargo_home / "config.toml"

            # add a config that was absent from the preflight snapshot
            def invoke(command):
                seen.append(command)
                config.write_bytes(b'include = ["unreviewed.toml"]\n')
                return custody.Completed(0, VERSION, b"")

            with self.assertRaisesRegex(ValueError, "Cargo config"):
                custody.collect(fixture.request(), invoke)
            self.assertEqual(len(seen), 1)

    # enforce stdout and stderr ceilings independently on version evidence
    def test_version_output_limits_stop_without_partial_bundle(self):
        for stream in ("stdout", "stderr"):
            with (
                self.subTest(stream=stream),
                TemporaryDirectory(dir="/dev/shm") as scratch,
            ):
                fixture = self.fixture(Path(scratch))
                seen = []
                with self.assertRaisesRegex(ValueError, "output"):
                    custody.collect(fixture.request(), oversized_version(seen, stream))
                self.assertEqual(len(seen), 1)

    # enforce stdout and stderr ceilings independently on tree evidence
    def test_tree_output_limits_stop_without_partial_bundle(self):
        for stream in ("stdout", "stderr"):
            with (
                self.subTest(stream=stream),
                TemporaryDirectory(dir="/dev/shm") as scratch,
            ):
                fixture = self.fixture(Path(scratch))
                seen = []
                with self.assertRaisesRegex(ValueError, "output"):
                    custody.collect(
                        fixture.request(),
                        oversized_tree(seen, fixture.tree(), stream),
                    )
                self.assertEqual(len(seen), 2)


# run only when invoked as this test module
if __name__ == "__main__":
    unittest.main()
