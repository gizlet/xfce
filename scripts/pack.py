#!/usr/bin/env python3
"""Build or verify the handheld .gzl without buffering the desktop image."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import struct
import tempfile
import tomllib
import zipfile


PACKAGE = {
    "target": "aarch64-unknown-linux-gnu",
    "tier": "lite",
    "entry": "bin/launch",
    "rootfs": "desktop.sqfs",
}
META = "desktop-meta.json"
NOTICES = ("LICENSE", "NOTICE.md", "THIRD_PARTY.txt")


def load_manifest(project, expected_version=None):
    spec = tomllib.loads((project / "gizlet.toml").read_text(encoding="utf-8"))
    cargo = tomllib.loads((project / "Cargo.toml").read_text(encoding="utf-8"))
    # The official version action rewrites only gizlet.toml for a dev build.
    version = spec["version"]
    match = re.fullmatch(r"([0-9]+\.[0-9]+\.[0-9]+)(?:-dev\.[0-9]+)?", version)
    if not match or match[1] != cargo["package"]["version"]:
        raise ValueError(f"gizlet.toml version {version!r} must match the Cargo.toml base version")
    if expected_version is not None and version != expected_version:
        raise ValueError(f"version action resolved {expected_version!r}, got {version!r}")
    if spec["id"] != "io.gizlet.xfce" or spec["kind"] != "app" or spec["runtime"] != 1:
        raise ValueError("expected io.gizlet.xfce, kind app, runtime 1")
    if spec.get("desktop_session") != "container":
        raise ValueError("expected desktop_session = 'container'")
    if spec["icon"] != "store/icon.png":
        raise ValueError("expected store/icon.png")
    package, = spec["packages"]
    runtimes = package.pop("runtimes", [])
    if package != PACKAGE:
        raise ValueError("expected one native handheld package with bin/launch and desktop.sqfs")
    for values in (runtimes, spec.get("permissions", [])):
        if (not isinstance(values, list) or not all(isinstance(v, str) for v in values)
                or len(set(values)) != len(values)):
            raise ValueError("runtimes and permissions must be lists of unique strings")
    if "github.com/gizlet/runtime-westonpack" not in runtimes:
        raise ValueError("the desktop requires runtime-westonpack")
    fields = ("id", "name", "names", "version", "kind", "desktop_session", "category", "description",
              "descriptions", "runtime", "platform", "color", "icon", "permissions")
    manifest = {key: spec[key] for key in fields if key in spec}
    return dict(manifest, **package, runtimes=runtimes, schema=3, memory_tier="heavy")


def check_launcher(path):
    # ELF64 little endian, ET_EXEC or PIE, EM_AARCH64, no dynamic interpreter.
    with path.open("rb") as entry:
        header = entry.read(64)
        if (len(header) != 64 or header[:7] != b"\x7fELF\x02\x01\x01"
                or struct.unpack_from("<HH", header, 16) not in ((2, 183), (3, 183))):
            raise ValueError(f"{path} is not an AArch64 Linux executable")
        offset, = struct.unpack_from("<Q", header, 32)
        size, count = struct.unpack_from("<HH", header, 54)
        if size != 56 or offset + size * count > path.stat().st_size:
            raise ValueError("invalid ELF program headers")
        entry.seek(offset)
        segments = [struct.unpack_from("<II", entry.read(size)) for _ in range(count)]
        if any(kind == 3 for kind, _ in segments):  # PT_INTERP
            raise ValueError("bin/launch must be statically linked")
        if not any(kind == 1 and flags & 1 for kind, flags in segments):  # PT_LOAD, PF_X
            raise ValueError("bin/launch has no executable segment")


def member(name):
    # ZipInfo defaults to 1980-01-01 and ZIP_STORED. Ignore host mtimes and umask.
    info = zipfile.ZipInfo(name)
    info.create_system = 3
    info.external_attr = (0o100755 if name == PACKAGE["entry"] else 0o100644) << 16
    return info


def checksums(digests):
    return "".join(f"{digests[name]}  {name}\n" for name in sorted(digests)).encode()


def build(project, launcher, output, manifest):
    check_launcher(launcher)
    image_dir = project / "bazel-bin/debian"
    image = image_dir / manifest["rootfs"]
    with image.open("rb") as source:
        if source.read(4) != b"hsqs":
            raise ValueError(f"{image} is not a SquashFS image")
    metadata = (image_dir / META).read_bytes()
    meta = json.loads(metadata)
    if meta["architecture"] != "arm64":
        raise ValueError("desktop-meta.json must describe an arm64 image")
    files = {
        "manifest.json": (json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode(),
        manifest["entry"]: launcher,
        manifest["rootfs"]: image,
        META: metadata,
        manifest["icon"]: project / manifest["icon"],
        **{name: project / name for name in NOTICES},
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as staging:
        temporary = Path(staging) / output.name
        digests = {}
        with zipfile.ZipFile(temporary, "w", allowZip64=False) as archive:
            for name, data in sorted(files.items()):
                stream = io.BytesIO(data) if isinstance(data, bytes) else data.open("rb")
                digest = hashlib.sha256()
                with stream, archive.open(member(name), "w") as entry:
                    while chunk := stream.read(1024 * 1024):
                        digest.update(chunk)
                        entry.write(chunk)
                digests[name] = digest.hexdigest()
            if digests[manifest["rootfs"]] != meta["image_sha256"]:
                raise ValueError("desktop.sqfs does not match desktop-meta.json image_sha256")
            archive.writestr(member("CHECKSUMS"), checksums(digests))
        temporary.replace(output)


def verify(output, manifest):
    names = {"manifest.json", manifest["entry"], manifest["rootfs"], manifest["icon"], META, *NOTICES}
    with zipfile.ZipFile(output) as archive:
        if sorted(archive.namelist()) != sorted(names | {"CHECKSUMS"}):
            raise ValueError("unexpected or missing package files")
        if json.loads(archive.read("manifest.json")) != manifest:
            raise ValueError("manifest.json disagrees with gizlet.toml")
        digests = {}
        for name in names:
            if archive.getinfo(name).external_attr != member(name).external_attr:
                raise ValueError(f"unexpected mode on {name}")
            with archive.open(name) as entry:
                digests[name] = hashlib.file_digest(entry, "sha256").hexdigest()
        if checksums(digests) != archive.read("CHECKSUMS"):
            raise ValueError("invalid CHECKSUMS")
        if digests[manifest["rootfs"]] != json.loads(archive.read(META))["image_sha256"]:
            raise ValueError("invalid packaged desktop image digest")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--launcher", type=Path)
    action.add_argument("--verify", action="store_true")
    parser.add_argument("--output", type=Path, default=Path("dist"))
    args = parser.parse_args()
    project = Path.cwd()
    manifest = load_manifest(project, os.environ.get("GIZLET_EXPECTED_VERSION"))
    output = args.output / "{id}-{version}-{target}-{tier}.gzl".format(**manifest)
    if args.verify:
        verify(output, manifest)
    else:
        build(project, args.launcher, output, manifest)
    print(output)


if __name__ == "__main__":
    main()
