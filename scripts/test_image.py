#!/usr/bin/env python3
"""Offline image-build tests. No guest, networking or permissions required."""

import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch


sys.dont_write_bytecode = True
PROJECT = Path(__file__).resolve().parents[1]


def load(path):
    spec = importlib.util.spec_from_file_location(Path(path).stem, PROJECT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


owners = load("debian/owners.py")
overlay = load("debian/install_overlay.py")
sources = load("scripts/sources.py")


class ImageTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.tmp = Path(scratch.name)

    def test_owner_table_round_trip_and_bounds(self):
        ids = list(range(2050)) + [65535]
        data = bytearray(96)
        data[:4] = b"hsqs"
        struct.pack_into("<HHH", data, 26, len(ids), 4, 0)
        offsets = []
        for n in range(0, len(ids), 2048):
            block = ids[n:n + 2048]
            offsets.append(len(data))
            data.extend(struct.pack(f"<H{len(block)}I", 0x8000 + 4 * len(block), *block))
        struct.pack_into("<QQ", data, 40, len(data) + 16, len(data))
        data.extend(struct.pack("<QQ", *offsets))
        image = self.tmp / "test.sqfs"
        image.write_bytes(data)
        owners.translate(image)
        shifted = image.read_bytes()
        self.assertEqual(struct.unpack_from("<I", shifted, 98)[0], 1048576)
        self.assertEqual(struct.unpack_from("<I", shifted, offsets[1] + 10)[0], 1048576 + 65535)
        with self.assertRaises(ValueError):
            owners.translate(image)
        self.assertEqual(image.read_bytes(), shifted)
        owners.translate(image, restore=True)
        self.assertEqual(image.read_bytes(), data)
        for pos, fmt, value in [(0, "I", 0), (28, "H", 3), (48, "Q", len(data)),
                                (offsets[1], "H", 12), (offsets[1] + 10, "I", 65536)]:
            invalid = bytearray(data)
            struct.pack_into("<" + fmt, invalid, pos, value)
            image.write_bytes(invalid)
            with self.assertRaises(ValueError):
                owners.translate(image)
            self.assertEqual(image.read_bytes(), invalid)

    @unittest.skipUnless(shutil.which("mksquashfs") and shutil.which("unsquashfs"), "requires squashfs-tools")
    def test_real_image_keeps_user_and_group(self):
        tree = self.tmp / "tree"
        tree.mkdir()
        (tree / "link").symlink_to("/usr/bin/example")
        image = self.tmp / "sample.sqfs"
        subprocess.run(["mksquashfs", tree, image, "-noId", "-noappend", "-no-xattrs", "-processors", "1", "-quiet",
                        "-no-progress", "-root-uid", "42", "-root-gid", "1000"], check=True)
        original = image.read_bytes()
        owners.translate(image)
        listing = subprocess.check_output(["unsquashfs", "-lln", image], text=True)
        self.assertIn("1048618/1049576", listing)
        self.assertIn("link -> /usr/bin/example", listing)
        owners.translate(image, restore=True)
        self.assertEqual(image.read_bytes(), original)

    def test_overlay_modes_and_symlink_boundaries(self):
        root = self.tmp / "root"
        root.mkdir()
        source = self.tmp / "overlay"
        overlay.install(source, root)
        program = Path("usr/local/bin/session")
        (source / program.parent).mkdir(parents=True)
        (source / program).write_text("#!/bin/sh\n")
        (source / program).chmod(0o755)
        overlay.install(source, root)
        self.assertEqual(stat.S_IMODE((root / program).stat().st_mode), 0o755)
        outside = self.tmp / "outside"
        outside.mkdir()
        (root / "etc").symlink_to(outside)
        (source / "etc").mkdir()
        (source / "etc/config").touch()
        with self.assertRaises(ValueError):
            overlay.install(source, root)
        self.assertFalse((outside / "config").exists())
        (root / "etc").unlink()
        (source / "etc/config").unlink()
        (source / "etc/config").symlink_to(outside / "config")
        with self.assertRaises(ValueError):
            overlay.install(source, root)

    def test_locked_closure_and_sources(self):
        for directory in (PROJECT / "debian", PROJECT / "debian/bookworm"):
            spec = json.loads((directory / "packages.json").read_text())
            lock = json.loads((directory / "packages.lock.json").read_text())
            for key in ("snapshot", "suite", "architecture"):
                self.assertEqual(lock[key], spec[key])
            self.assertEqual(lock["indexes"]["InRelease"], spec["inrelease_sha256"])
            names = {p["name"] for p in lock["packages"]}
            self.assertEqual(len(names), len(lock["packages"]))
            self.assertTrue(set(spec["packages"]) <= names)
            self.assertTrue(names.isdisjoint(spec["exclude"]))
            files = list(lock["packages"])
            if spec["suite"] == "trixie":
                files.extend(sources.source_index(lock))
            for item in files:
                self.assertRegex(item["sha256"], "^[a-f0-9]{64}$")
                self.assertGreater(item["size"], 0)
                self.assertTrue(item["path"].startswith("pool/main/"))

    def test_offline_archive_is_complete_and_repeatable(self):
        cache = self.tmp / "cache"
        payload = b"example\n"
        item = dict(path="pool/main/a/app/app_1.dsc", size=len(payload), sha256=hashlib.sha256(payload).hexdigest())
        meta = dict(packages=[{"source": "app=1"}], sources={"app=1": [item]},
                    snapshot="20261208T000000Z", source_date_epoch=100)
        files = sources.source_index(meta)
        cached = cache / item["path"]
        cached.parent.mkdir(parents=True)
        cached.write_bytes(payload)
        notes = self.tmp / "NOTICE.md"
        notes.write_text("Test notice")
        with patch.object(sources.subprocess, "check_output", return_value=b"debian/owners.py\0"):
            archives = [self.tmp / "first.tar", self.tmp / "second.tar"]
            for path in archives:
                sources.write_sources(path, meta, files, notes, cache, True)
            self.assertEqual(archives[0].read_bytes(), archives[1].read_bytes())
            with tarfile.open(archives[0]) as archive:
                self.assertIn("packaging/debian/owners.py", archive.getnames())
                self.assertEqual(archive.extractfile("debian/" + item["path"]).read(), payload)
            cached.write_bytes(b"corrupt\n")
            with self.assertRaises(ValueError):
                sources.write_sources(self.tmp / "bad.tar", meta, files, notes, cache, True)
            self.assertFalse((self.tmp / "bad.tar").exists())
        item["path"] = "pool/main/../../secret.dsc"
        with self.assertRaises(ValueError):
            sources.source_index(meta)


if __name__ == "__main__":
    unittest.main()
