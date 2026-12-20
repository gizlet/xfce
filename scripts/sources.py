#!/usr/bin/env python3
"""Produce the Debian notice and corresponding-source release for desktop.sqfs.

Requires Python >= 3.11. An optional --cache DIR keeps verified Debian source
files under DIR/pool/main for later offline runs. With no cache, only a bounded
window of downloads is staged while writing the deterministic tar archive.
"""

import argparse
from collections import deque
from concurrent.futures import ThreadPoolExecutor
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import tomllib
from urllib.error import HTTPError, URLError
from urllib.request import urlopen


PROJECT = Path(__file__).resolve().parents[1]


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_index(meta):
    if set(meta["sources"]) != {p["source"] for p in meta["packages"]}:
        raise ValueError("Desktop binary and source package sets differ")
    files = {}
    for name, items in meta["sources"].items():
        if not any(f["path"].endswith(".dsc") for f in items):
            raise ValueError(f"Missing Debian source control file for {name}")
        for item in items:
            path = item["path"]
            if not re.fullmatch(r"pool/main/[A-Za-z0-9_.+~/-]+", path) or ".." in path.split("/"):
                raise ValueError(f"Invalid Debian source path {path!r}")
            if files.setdefault(path, item) != item:
                raise ValueError(f"Conflicting source file digests for {path}")
    return [files[p] for p in sorted(files)]


def get_source(item, snapshot, directory, offline):
    relative = item["path"]
    dest = directory / relative
    if dest.is_file():
        if dest.stat().st_size != item["size"] or sha256(dest) != item["sha256"]:
            raise ValueError(f"Invalid cache entry {dest}")
        return dest
    if offline:
        raise FileNotFoundError(dest)
    dest.parent.mkdir(exist_ok=True, parents=True)
    urls = ["https://deb.debian.org/debian/" + relative,
            f"https://snapshot.debian.org/archive/debian/{snapshot}/" + relative]
    for url in urls:
        temp = None
        try:
            with tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as partial:
                temp = Path(partial.name)
                digest = hashlib.sha256()
                with urlopen(url, timeout=240) as response:
                    while chunk := response.read(1024 * 1024):
                        if partial.tell() + len(chunk) > item["size"]:
                            raise ValueError(f"Source exceeds locked size: {url}")
                        digest.update(chunk)
                        partial.write(chunk)
                if partial.tell() != item["size"] or digest.hexdigest() != item["sha256"]:
                    raise ValueError(f"Invalid source file: {url}")
            temp.replace(dest)
            return dest
        except (URLError, TimeoutError) as error:
            if url == urls[-1] or isinstance(error, HTTPError) and error.code not in (404, 500, 502, 503, 504):
                raise
        finally:
            if temp is not None:
                temp.unlink(missing_ok=True)


def notice(stem, meta):
    lines = [
        f"# {stem} · Debian desktop notices", "",
        f"This desktop contains {len(meta['packages'])} Debian trixie ARM64 packages from "
        f"[snapshot {meta['snapshot']}](https://snapshot.debian.org/archive/debian/{meta['snapshot']}/).",
        f"The SHA-256 of `desktop.sqfs` is `{meta['image_sha256']}`.", "",
        "Each package retains its copyright and licensing terms in `/usr/share/doc/PACKAGE/copyright`. "
        "Common license texts are in `/usr/share/common-licenses/`. The signed Debian release and the "
        "binary and source checksums are in `/usr/share/doc/gizlet-xfce/`.", "",
        f"The `{stem}-source.tar` release asset includes the complete Debian source files under "
        "`debian/pool/main/` and the image build scripts in `packaging/`. To unpack a package, "
        "run `dpkg-source -x` on its `.dsc` file with the accompanying tarballs in the same folder. "
        "To build the image, run `bazel build //:desktop` in `packaging/` on an ARM64 build host.", "",
        "| Binary package | Version | Corresponding source |", "|---|---|---|",
    ]
    lines.extend(f"| {p['name']} | {p['version']} | {p['source']} |" for p in meta["packages"])
    return "\n".join(lines) + "\n"


def add(archive, name, epoch, data):
    info = tarfile.TarInfo(name)
    info.mtime = epoch
    if isinstance(data, bytes):
        info.size = len(data)
        archive.addfile(info, io.BytesIO(data))
    else:
        if data.is_symlink() or not data.is_file():
            raise ValueError(f"Expected a regular source file: {data}")
        info.mode = 0o755 if data.stat().st_mode & 0o111 else 0o644
        info.size = data.stat().st_size
        with data.open("rb") as stream:
            archive.addfile(info, stream)


def downloads(files, snapshot, directory, offline):
    # A bounded, ordered queue limits temporary storage on the CI disk.
    with ThreadPoolExecutor(max_workers=4) as pool:
        pending = deque()
        for item in files:
            pending.append(pool.submit(get_source, item, snapshot, directory, offline))
            if len(pending) == 5:
                yield pending.popleft().result()
        for job in pending:
            yield job.result()


def write_sources(output, meta, files, notice_path, cache, offline):
    epoch = meta["source_date_epoch"]
    tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=PROJECT).decode().split("\0")
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        directory = cache or Path(tmp)
        staged = Path(tmp) / output.name
        with tarfile.open(staged, mode="w") as archive:
            add(archive, "NOTICE.md", epoch, notice_path)
            add(archive, "desktop-meta.json", epoch, (json.dumps(meta, sort_keys=True, indent=1) + "\n").encode())
            for path in sorted(filter(None, tracked)):
                add(archive, "packaging/" + path, epoch, PROJECT / path)
            for path in downloads(files, meta["snapshot"], directory, offline):
                add(archive, "debian/" + path.relative_to(directory).as_posix(), epoch, path)
                if not cache:
                    path.unlink()
        staged.replace(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=Path(os.environ.get("GIZLET_DIST", PROJECT / "dist")) / "sources")
    parser.add_argument("--meta", type=Path, default=PROJECT / "bazel-bin/debian/desktop-meta.json")
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--notice-only", action="store_true")
    args = parser.parse_args()
    if args.offline and not args.cache and not args.notice_only:
        parser.error("--offline source packaging requires --cache DIR")
    manifest = tomllib.loads((PROJECT / "gizlet.toml").read_text())
    stem = f"{manifest['id']}-{manifest['version']}"
    if not re.fullmatch(r"[A-Za-z0-9_.+-]+", stem):
        raise ValueError("Invalid Gizlet ID or version")
    meta = json.loads(args.meta.read_text())
    lock = json.loads((PROJECT / "debian/packages.lock.json").read_text())
    if any(meta.get(key) != value for key, value in lock.items()):
        raise ValueError("Desktop metadata does not match the Debian lock. Rebuild //:desktop.")
    files = source_index(meta)
    args.output.mkdir(parents=True, exist_ok=True)
    notes = args.output / f"{stem}-NOTICE.md"
    notes.write_text(notice(stem, meta))
    print(notes, flush=True)
    if not args.notice_only:
        archive = args.output / f"{stem}-source.tar"
        write_sources(archive, meta, files, notes, args.cache, args.offline)
        (args.output / "SHA256SUMS").write_text("".join(f"{sha256(p)}  {p.name}\n" for p in (notes, archive)))
        print(f"{archive} ({len(meta['sources'])} Debian source packages, {len(files)} files)")


if __name__ == "__main__":
    main()
