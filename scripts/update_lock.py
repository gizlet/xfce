#!/usr/bin/env python3
"""Lock the ARM64 Debian closure and every corresponding source from one snapshot.

    python3 -I scripts/update_lock.py [debian/packages.json] [--cache DIR]

Pin InRelease in the spec first. The build guest also verifies its Debian
signature and regenerates the lock offline from these exact indices before APT
uses them. APT and dpkg enforce version relations during the install.
"""

import argparse
import collections
import hashlib
import json
import lzma
from pathlib import Path
import re
import tempfile
from urllib.request import urlopen


BINARY = "main/binary-arm64/Packages.xz"
SOURCE = "main/source/Sources.xz"


def read_index(base, directory, path, checksum, offline):
    target = directory / path
    if target.is_file():
        data = target.read_bytes()
    else:
        if offline:
            raise FileNotFoundError(target)
        with urlopen(base + path, timeout=180) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != checksum:
        raise ValueError(f"Unexpected SHA256 for {target} (check the pinned release and cache)")
    if not target.exists():
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    return data


def records(index):
    for paragraph in lzma.decompress(index).decode().split("\n\n"):
        if not paragraph.strip():
            continue
        fields = {}
        for line in paragraph.splitlines():
            if line.startswith((" ", "\t")):
                fields[key] += "\n" + line.strip()
            else:
                key, value = line.split(":", 1)
                fields[key] = value.strip()
        yield fields


def relations(field):
    for group in field.split(","):
        if group.strip():
            yield [alt.split()[0].split(":")[0] for alt in group.split("|")]


def resolve(spec, index):
    packages = {}
    providers = collections.defaultdict(list)
    required = set(spec["packages"])
    for fields in records(index):
        name = fields["Package"]
        if fields["Architecture"] not in (spec["architecture"], "all") or name in spec["exclude"]:
            continue
        if fields.get("Priority") == "required" or fields.get("Essential") == "yes":
            required.add(name)
        if name in packages:
            continue
        packages[name] = fields
        for virtual, in relations(fields.get("Provides", "")):
            providers[virtual].append(name)

    selected = set()

    def choose(alternatives):
        candidates = []
        for alt in alternatives:
            if alt in spec["prefer"]:
                candidates.append(spec["prefer"][alt])
            if alt in packages:
                candidates.append(alt)
            candidates.extend(providers[alt])
        if not candidates:
            raise ValueError(f"No provider for {' | '.join(alternatives)}")
        return next((p for p in candidates if p in selected or p in required), candidates[0])

    pending = collections.deque(sorted(required))
    while pending:
        name = pending.popleft()
        if name in selected:
            continue
        selected.add(name)
        for key in ("Pre-Depends", "Depends"):
            for alternatives in relations(packages[name].get(key, "")):
                pending.append(choose(alternatives))

    for name in sorted(selected):
        entry = packages[name]
        binary = dict(name=name, version=entry["Version"], path=entry["Filename"],
                      sha256=entry["SHA256"], size=int(entry["Size"]))
        if spec["suite"] == "trixie":
            source, _, version = entry.get("Source", name).partition(" ")
            binary["source"] = source + "=" + (version.strip("()") or entry["Version"])
        yield binary


def source_files(packages, index):
    wanted = {p["source"] for p in packages}
    result = {}
    for fields in records(index):
        key = fields["Package"] + "=" + fields["Version"]
        if key not in wanted:
            continue
        files = []
        for line in fields["Checksums-Sha256"].strip().splitlines():
            sha, size, filename = line.split()
            files.append(dict(path=fields["Directory"] + "/" + filename, size=int(size), sha256=sha))
        if not any(f["path"].endswith(".dsc") for f in files):
            raise ValueError(f"No .dsc for {key}")
        result[key] = sorted(files, key=lambda f: f["path"])
    missing = wanted.difference(result)
    if missing:
        raise ValueError(f"Missing source packages: {sorted(missing)}")
    return result


def lock(spec, cache, offline):
    if spec["suite"] not in ("bookworm", "trixie") or spec["architecture"] != "arm64":
        raise ValueError("Expected an ARM64 bookworm or trixie spec")
    suite = spec["suite"]
    base = f"https://snapshot.debian.org/archive/debian/{spec['snapshot']}/dists/{suite}/"
    directory = cache / suite
    hashes = {"InRelease": spec["inrelease_sha256"]}
    release = read_index(base, directory, "InRelease", hashes["InRelease"], offline).decode()
    if f"\nCodename: {suite}\n" not in release:
        raise ValueError("Unexpected release codename")
    sums = dict((path, sha) for sha, path in re.findall(r"^ ([0-9a-f]{64}) +\d+ (\S+)$", release, re.M))

    def get(path):
        hashes[path] = sums[path]
        return read_index(base, directory, path, sums[path], offline)

    result = {key: spec[key] for key in ("suite", "architecture", "snapshot")}
    result["indexes"] = hashes
    result["packages"] = list(resolve(spec, get(BINARY)))
    if suite == "trixie":
        result["sources"] = source_files(result["packages"], get(SOURCE))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("spec", type=Path, nargs="?", default=Path("debian/packages.json"))
    parser.add_argument("--cache", type=Path, help="directory containing SUITE/InRelease and SUITE/main")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--check", action="store_true", help="check the existing lock without modifying it")
    args = parser.parse_args()
    spec = json.loads(args.spec.read_text())
    with tempfile.TemporaryDirectory() as tmp:
        data = lock(spec, args.cache or Path(tmp), args.offline)
    out = args.spec.with_name("packages.lock.json")
    text = json.dumps(data, sort_keys=True, indent=1) + "\n"
    if args.check:
        if out.read_text() != text:
            raise SystemExit(f"{out} does not match {args.spec} and the pinned Debian indices")
    else:
        out.write_text(text)
    packages = data["packages"]
    sources = data.get("sources", {})
    print(f"{out}: {len(packages)} packages ({sum(p['size'] for p in packages)/1e6:.1f} MB), "
          f"{len(sources)} source packages ({sum(f['size'] for files in sources.values() for f in files)/1e6:.1f} MB)")


if __name__ == "__main__":
    main()
