"""Offline .gzl tests. CI also verifies the real musl executable and Debian image."""

import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from scripts import pack


SPEC = '''
id = "io.gizlet.xfce"
name = "Gizlet Desktop"
version = "0.1.0-dev.31"
kind = "app"
desktop_session = "container"
category = "app"
runtime = 1
icon = "store/icon.png"
permissions = ["fs.external"]
screenshots = ["store/desktop.png"]
[names]
zh-CN = "质子桌面"
[[packages]]
target = "aarch64-unknown-linux-gnu"
tier = "lite"
entry = "bin/launch"
rootfs = "desktop.sqfs"
runtimes = ["github.com/gizlet/runtime-westonpack"]
'''


def elf(machine=183, segment=1):
    header = bytearray(64)
    header[:7] = b"\x7fELF\x02\x01\x01"
    struct.pack_into("<HH", header, 16, 2, machine)
    struct.pack_into("<Q", header, 32, len(header))
    struct.pack_into("<HH", header, 54, 56, 1)
    return header + struct.pack("<II48x", segment, 5)


class PackageTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.spec = self.root / "gizlet.toml"
        self.spec.write_text(SPEC)
        (self.root / "Cargo.toml").write_text('[package]\nversion = "0.1.0"\n')
        self.launcher = self.root / "launch"
        self.launcher.write_bytes(elf())
        (self.root / "store").mkdir()
        for name in ("store/icon.png", *pack.NOTICES):
            (self.root / name).write_bytes(name.encode())
        image_dir = self.root / "bazel-bin/debian"
        image_dir.mkdir(parents=True)
        self.image = image_dir / "desktop.sqfs"
        self.image.write_bytes(b"hsqs" + bytes(1024 * 1024))
        (image_dir / "desktop-meta.json").write_text(json.dumps({
            "architecture": "arm64", "image_sha256": hashlib.sha256(self.image.read_bytes()).hexdigest(),
        }))
        self.manifest = pack.load_manifest(self.root)
        self.output = self.root / "dist/test.gzl"

    def build(self):
        pack.build(self.root, self.launcher, self.output, self.manifest)
        pack.verify(self.output, self.manifest)

    def test_handheld_contract_and_full_checksums(self):
        self.build()
        with zipfile.ZipFile(self.output) as archive:
            manifest = json.loads(archive.read("manifest.json"))
            self.assertEqual((manifest["schema"], manifest["kind"], manifest["memory_tier"]), (3, "app", "heavy"))
            self.assertEqual(manifest["desktop_session"], "container")
            self.assertEqual(manifest["names"]["zh-CN"], "质子桌面")
            self.assertEqual(manifest["permissions"], ["fs.external"])
            self.assertEqual(manifest["runtimes"], ["github.com/gizlet/runtime-westonpack"])
            self.assertNotIn("runner", manifest)
            self.assertNotIn("screenshots", manifest)
            self.assertEqual(archive.getinfo("bin/launch").external_attr >> 16, 0o100755)
            self.assertEqual(archive.read("desktop.sqfs"), self.image.read_bytes())
            checksums = archive.read("CHECKSUMS").decode().splitlines()
            self.assertEqual(checksums, [
                f"{hashlib.sha256(archive.read(name)).hexdigest()}  {name}"
                for name in sorted(archive.namelist()) if name != "CHECKSUMS"
            ])

    def test_cli_preserves_stable_and_dev_versions_in_package_and_name(self):
        for version in ("0.1.0", "0.1.0-dev.31"):
            self.spec.write_text(SPEC.replace("0.1.0-dev.31", version))
            destination = self.root / "release packages"
            command = [sys.executable, pack.__file__, "--output", destination]
            env = dict(os.environ, GIZLET_EXPECTED_VERSION=version)
            for args in (["--launcher", self.launcher], ["--verify"]):
                subprocess.run(command + args, cwd=self.root, env=env, stdout=subprocess.PIPE, check=True)
            path = destination / f"io.gizlet.xfce-{version}-aarch64-unknown-linux-gnu-lite.gzl"
            with zipfile.ZipFile(path) as archive:
                self.assertEqual(json.loads(archive.read("manifest.json"))["version"], version)

    def test_inconsistent_versions_fail(self):
        with self.assertRaisesRegex(ValueError, "version action"):
            pack.load_manifest(self.root, "0.1.0-dev.32")
        for version in ("0.2.0", "0.1.0-dev.X", "0.1.0-dev.1-dev.2", "0.1.0+build"):
            self.spec.write_text(SPEC.replace("0.1.0-dev.31", version))
            with self.subTest(version=version), self.assertRaisesRegex(ValueError, "Cargo.toml"):
                pack.load_manifest(self.root)

    def test_refuse_wrong_runtime_or_entry(self):
        for spec in (
            SPEC.replace("bin/launch", "bin/other"),
            SPEC.replace("runtime-westonpack", "other"),
            SPEC.replace('desktop_session = "container"\n', ""),
            SPEC.replace('desktop_session = "container"', 'desktop_session = "guarded"'),
        ):
            self.spec.write_text(spec)
            with self.assertRaises(ValueError):
                pack.load_manifest(self.root)

    def test_reject_duplicate_permissions(self):
        self.spec.write_text(SPEC.replace('["fs.external"]', '["fs.external", "fs.external"]'))
        with self.assertRaisesRegex(ValueError, "permissions"):
            pack.load_manifest(self.root)

    def test_refuse_wrong_architecture_or_dynamic_entry(self):
        for entry in (b"not an elf", elf(machine=62), elf(segment=3), elf()[:-1]):
            self.launcher.write_bytes(entry)
            with self.assertRaises(ValueError):
                self.build()
            self.assertFalse(self.output.exists())

    def test_failed_build_preserves_previous_package(self):
        self.build()
        original = self.output.read_bytes()
        for data, message in ((b"hsqsaltered", "image_sha256"), (b"broken", "SquashFS")):
            self.image.write_bytes(data)
            with self.assertRaisesRegex(ValueError, message):
                self.build()
            self.assertEqual(self.output.read_bytes(), original)

    def test_deterministic_despite_mtimes_and_mode(self):
        self.build()
        first = self.output.read_bytes()
        os.utime(self.image, (0, 0))
        self.launcher.chmod(0o755)
        self.build()
        self.assertEqual(first, self.output.read_bytes())

    def test_reject_wrong_manifest_and_unexpected_files_on_readback(self):
        self.build()
        with self.assertRaisesRegex(ValueError, "manifest.json"):
            pack.verify(self.output, dict(self.manifest, version="0.1.0"))
        with zipfile.ZipFile(self.output, "a") as archive:
            archive.writestr("extra", b"unexpected")
        with self.assertRaisesRegex(ValueError, "unexpected"):
            pack.verify(self.output, self.manifest)


if __name__ == "__main__":
    unittest.main()
