"""Stage only the native server and the independently built public renderer release."""

import hashlib
import os
import shutil
import stat
from pathlib import Path

MAX_FILES = 8_192
MAX_BYTES = 256 * 1024 * 1024
RENDERER_FILES = (
    "server/renderer-process.json",
    "server/renderer-process.mjs",
    "ssr/entry-server.mjs",
)


def regular_size(path: Path) -> int:
    """Require a real file without following symlinks or opening special files."""
    source = path.lstat()
    if not stat.S_ISREG(source.st_mode):
        raise ValueError("candidate files must be regular files")
    return source.st_size


def public_files(dist: Path) -> list[tuple[Path, Path]]:
    """Select deployed client files and the exact two renderer entries and receipt."""
    source = dist / "client"
    # require the declared renderer and static roots to be actual directories
    for directory in (dist, source, dist / "ssr", dist / "server"):
        if not stat.S_ISDIR(directory.lstat().st_mode):
            raise ValueError("candidate source roots may not be aliases")
    entries: list[tuple[Path, Path]] = []
    for directory, child_folders, names in os.walk(source):
        folder = Path(directory)
        # refuse a public path that would introduce an unrelated directory tree
        for child in child_folders:
            if not stat.S_ISDIR((folder / child).lstat().st_mode):
                raise ValueError("candidate public directories may not be aliases")
        for name in names:
            path = folder / name
            entries.append((path, Path("dist") / path.relative_to(dist)))
            # enforce a bounded package even when a supplied dist is incomplete
            if len(entries) > MAX_FILES - len(RENDERER_FILES) - 1:
                raise ValueError("candidate public file bound exceeded")
    entries.extend((dist / name, Path("dist") / name) for name in RENDERER_FILES)
    return entries


def copy_bound(source: Path, destination: Path, expected_size: int) -> str:
    """Copy one stable staged artifact and hash only the bytes actually copied."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    digest = hashlib.sha256()
    # no-follow rechecks that the validated source is still a real file
    descriptor = os.open(source, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(descriptor, "rb") as reader, destination.open("xb") as writer:
        before = os.fstat(reader.fileno())
        if not stat.S_ISREG(before.st_mode) or before.st_size != expected_size:
            raise ValueError("candidate source changed while staging")
        remaining = expected_size
        while remaining:
            block = reader.read(min(remaining, 1024 * 1024))
            if not block:
                raise ValueError("candidate source became incomplete")
            writer.write(block)
            digest.update(block)
            remaining -= len(block)
        after = os.fstat(reader.fileno())
        if after.st_size != expected_size or after.st_mtime_ns != before.st_mtime_ns:
            raise ValueError("candidate source changed while staging")
    return digest.hexdigest()


def stage(binary: Path, dist: Path, output: Path) -> dict[str, str | int]:
    """Build a bounded native package with no legacy server, migrations or dependencies."""
    files = public_files(dist)
    files.append((binary, Path("bin/ferry-server")))
    files.sort(key=lambda pair: pair[1])
    public_template = {str(relative) for _, relative in files}
    if (
        not {"dist/client/index.html", "dist/client/.vite/manifest.json"}
        <= public_template
    ):
        raise ValueError("candidate source lacks the public release entrypoints")
    sizes = [regular_size(path) for path, _ in files]
    if sum(sizes) > MAX_BYTES:
        raise ValueError("candidate package byte bound exceeded")
    output.mkdir(mode=0o700)
    receipt = hashlib.sha256()
    try:
        for (source, relative), size in zip(files, sizes, strict=True):
            destination = output / relative
            digest = copy_bound(source, destination, size)
            # include path, length and bytes without inheriting source permissions
            destination.chmod(0o755 if relative == Path("bin/ferry-server") else 0o644)
            receipt.update(f"{relative}\0{size}\0{digest}\n".encode())
    except BaseException:
        # remove only the exact destination this stage created
        shutil.rmtree(output)
        raise
    return {"files": len(files), "bytes": sum(sizes), "sha256": receipt.hexdigest()}
