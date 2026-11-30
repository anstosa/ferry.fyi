"""Emit exact held packet and bootstrap identities without starting a launcher."""

import hashlib
import json
import os
import shlex
import stat
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = "/home/ubuntu/ferry.fyi"
OPERATOR = HERE / "row56_successor_operator.py"
OPERATOR_SHA = "bcaa30385115f030ef2717ee89a0a1336761ea24c3b7716b8b73ced950a72f5b"
PYTHON = "/usr/bin/python3.14"

# execute only the same buffer that was verified and never follow a source alias
_BOOTSTRAP = r"""
import hashlib, json, os, re, stat, sys

def require(value):
    # every bootstrap mismatch is an evidence-free refusal
    if not value:
        raise SystemExit(81)

def identity(node):
    # bind path and data facts without relying on the read's access time
    return (node.st_dev, node.st_ino, node.st_mode, node.st_uid, node.st_gid,
            node.st_nlink, node.st_size, node.st_mtime_ns, node.st_ctime_ns)

def read_bound(root, parents, leaf):
    # admit only current named regular files under literal same-device ancestors
    parents_fds = [root]
    for name in parents:
        current = os.open(name, os.O_PATH | os.O_NOFOLLOW | os.O_DIRECTORY | os.O_CLOEXEC,
                          dir_fd=parents_fds[-1])
        owned.append(current)
        parents_fds.append(current)
        node = os.fstat(current)
        require((node.st_uid, node.st_gid) == (1000, 1000))
        require(not node.st_mode & 0o7002 and node.st_dev == os.fstat(root).st_dev)
    directory = parents_fds[-1]
    current = os.open(leaf, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK,
                      dir_fd=directory)
    owned.append(current)
    before = os.fstat(current)
    require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1)
    require((before.st_uid, before.st_gid) == (1000, 1000))
    require(not before.st_mode & 0o7002 and before.st_dev == os.fstat(root).st_dev)
    require(0 < before.st_size <= 65536)
    raw = os.pread(current, before.st_size + 1, 0)
    named = os.stat(leaf, dir_fd=directory, follow_symlinks=False)
    require(len(raw) == before.st_size and identity(before) == identity(named) == identity(os.fstat(current)))
    return raw

require(len(sys.argv) == 4 and sys.argv[0] == '-c')
expected, mode, packet = sys.argv[1:]
require(mode in ('--verify', '--observe-approved-once'))
require(re.fullmatch('[0-9a-f]{64}', expected) and re.fullmatch('[0-9a-f]{64}', packet))
require(os.getcwd() == repository)
require(sys.executable == '/usr/bin/python3.14' and tuple(sys.version_info) == (3, 14, 4, 'final', 0))
require(sys.flags.isolated and sys.flags.no_site and sys.flags.dont_write_bytecode)
require(os.getresuid() == os.getresgid() == (1000, 1000, 1000))
require(tuple(sorted(os.getgroups())) == (4, 24, 27, 30, 46, 100, 106, 1000))
require(os.environ == {'PATH': '/usr/bin:/bin', 'LC_ALL': 'C'})
require(stat.S_ISFIFO(os.fstat(1).st_mode))
owned = []
try:
    # validate only caller privilege flags, never candidate or namespace data
    with open('/proc/self/status', 'rb') as stream:
        status = stream.read(65537)
    require(0 < len(status) <= 65536 and status.endswith(b'\n'))
    zero = b'0000000000000000'
    expected_priv = {b'CapInh': zero, b'CapPrm': zero, b'CapEff': zero, b'CapAmb': zero,
                     b'NoNewPrivs': b'1'}
    current_priv = {}
    for line in status.splitlines():
        key, delimiter, value = line.partition(b':')
        if key in expected_priv:
            require(delimiter and key not in current_priv)
            current_priv[key] = value.strip(b'\t ')
    require(current_priv == expected_priv)
    # freeze both the packet and the exact source buffer before code evaluation
    root = os.open('.', os.O_PATH | os.O_NOFOLLOW | os.O_DIRECTORY | os.O_CLOEXEC)
    owned.append(root)
    node = os.fstat(root)
    require((node.st_uid, node.st_gid) == (1000, 1000) and not node.st_mode & 0o7002)
    name = 'row56_successor_operator.py'
    raw = read_bound(root, ('rust', 'tools'), name)
    require(hashlib.sha256(raw).hexdigest() == expected)
    packet_parents = ('.omx', 'performance', 'backend', 'rust-rewrite-20261113', 'p2',
                      'row56-literal-diagnostic-v3')
    packet_data = read_bound(root, packet_parents, 'held-operator-packet-v3.json')
    require(hashlib.sha256(packet_data).hexdigest() == packet)
    label = json.loads(packet_data)
    require(label['schema'] == 'ferry-p2-row56-held-operator-packet-v3')
    require(label['sources']['routine'] == expected)
    require(label['bootstrap_sha256'] == hashlib.sha256(sys.orig_argv[5].encode()).hexdigest())
    require(label['authority'] is False and label['execution_authorized'] is False)
except Exception:
    raise SystemExit(81) from None
finally:
    # retire every metadata-only bootstrap descriptor before transferring control
    for descriptor in reversed(owned):
        os.close(descriptor)
path = repository + '/rust/tools/' + name
sys.argv = [path, mode, packet]
exec(compile(raw, path, 'exec', dont_inherit=True), {'__name__': '__main__', '__file__': path})
"""


def require(condition):
    """Hold on changed inputs without sharing paths or partially generated commands."""
    # there is no fallback to an unverified operator
    if not condition:
        raise ValueError("held packet preparation refused")


def digest(raw):
    """Hash bounded code or a canonical packet only."""
    return hashlib.sha256(raw).hexdigest()


def read_local(path):
    """Read one named repo source with a content and named-identity bookend."""
    require(path.resolve(strict=True) == path)
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK)
    try:
        opening = os.fstat(fd)
        require(stat.S_ISREG(opening.st_mode) and opening.st_nlink == 1)
        require(0 < opening.st_size <= 65_536 and not opening.st_mode & 0o7002)
        raw = os.pread(fd, opening.st_size + 1, 0)
        require(len(raw) == opening.st_size)
        require(
            named_identity(os.fstat(fd))
            == named_identity(path.lstat())
            == named_identity(opening)
        )
        return raw
    finally:
        os.close(fd)


def named_identity(node):
    """Exclude access time while comparing filesystem identity and bytes."""
    return (
        node.st_dev,
        node.st_ino,
        node.st_mode,
        node.st_uid,
        node.st_gid,
        node.st_nlink,
        node.st_size,
        node.st_mtime_ns,
        node.st_ctime_ns,
    )


def bootstrap_source(repository):
    """Construct the inline operator pin check; tests can supply private roots."""
    return f"repository = {repository!r}\n" + _BOOTSTRAP


def command(mode, packet_sha, operator_sha, repository=REPO):
    """Render one fixed shell literal without invoking it."""
    require(mode in ("--verify", "--observe-approved-once"))
    argv = (
        "/usr/bin/env",
        "-i",
        "PATH=/usr/bin:/bin",
        "LC_ALL=C",
        "/usr/bin/setpriv",
        "--no-new-privs",
        "--inh-caps=-all",
        PYTHON,
        "-I",
        "-S",
        "-B",
        "-c",
        bootstrap_source(repository),
        operator_sha,
        mode,
        packet_sha,
    )
    # keep stdout a dedicated evidence pipe and propagate the operator's result
    return (
        "set -o pipefail; cd -- "
        + shlex.quote(repository)
        + " && "
        + shlex.join(argv)
        + " | /usr/bin/cat"
    )


def prepare():
    """Compile source only as Python definitions; don't run the image or CLI."""
    require(HERE == Path(REPO, "rust", "tools"))
    before = read_local(OPERATOR)
    require(digest(before) == OPERATOR_SHA)
    compile(
        bootstrap_source(REPO), "<held-launcher-bootstrap>", "exec", dont_inherit=True
    )
    namespace = {"__name__": "_ferry_held_row56_recipe", "__file__": str(OPERATOR)}
    # this module's public builder doesn't run its main function on import
    exec(compile(before, str(OPERATOR), "exec", dont_inherit=True), namespace)  # noqa: S102
    roles = namespace["SOURCE_FILES"]
    require(namespace["BOOTSTRAP_SHA"] == digest(bootstrap_source(REPO).encode()))
    pins = {
        role: digest(read_local(Path(REPO, *parts))) for role, parts in roles.items()
    }
    require(pins["routine"] == digest(before))
    packet = namespace["frozen_packet"](pins)
    packet_sha = digest(packet)
    verify_command = command("--verify", packet_sha, pins["routine"])
    one_shot_command = command("--observe-approved-once", packet_sha, pins["routine"])
    return {
        "schema": "ferry-p2-row56-unapproved-command-preview-v1",
        "authority": False,
        "execution_authorized": False,
        "installed_observation": False,
        "packet_created": False,
        "packet_sha256": packet_sha,
        "packet_text": packet.decode("ascii"),
        "bootstrap_sha256": digest(bootstrap_source(REPO).encode()),
        "verify_command": verify_command,
        "verify_command_sha256": digest(verify_command.encode()),
        "one_shot_command": one_shot_command,
        "one_shot_command_sha256": digest(one_shot_command.encode()),
    }


def main():
    """Return the immutable candidate bytes and literal command as data only."""
    require(
        len(sys.argv) == 1
        and sys.flags.isolated
        and sys.flags.no_site
        and sys.flags.dont_write_bytecode
    )
    print(
        json.dumps(prepare(), sort_keys=True, separators=(",", ":"), ensure_ascii=True)
    )


# no operational invocation is available through the packet preparer
if __name__ == "__main__":
    main()
