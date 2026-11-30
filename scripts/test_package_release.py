# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

import hashlib
import os
from pathlib import Path
import plistlib
import shutil
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import package_release as release
import smoke_release


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="release test ")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.repository = self.root / "repository"
        self.repository.mkdir()
        (self.repository / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.0"\n')
        (self.repository / "packaging").mkdir()
        for name in ("README.md", "launch-web.sh", "launch-web.cmd"):
            (self.repository / "packaging" / name).write_text("packaging fixture\n")
        self.notices = {
            "LICENSE": b"First-party license\n",
            "NOTICE": b"Inherited attribution\n",
            "THIRD_PARTY_NOTICE": b"Third-party notice\n",
            "LICENSES/Apache-2.0.txt": b"Inherited Apache license\n",
            "LICENSES/nested/MIT.txt": b"Additional MIT license\n",
        }
        for name, contents in self.notices.items():
            path = self.repository / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(contents)
        root_patch = patch.object(release, "ROOT", self.repository)
        root_patch.start()
        self.addCleanup(root_patch.stop)
        self.binaries = self.root / "binaries"
        self.binaries.mkdir()
        for name in ("vmctl-vis", "vmctl-vis-server", "vmctl-vis.exe", "vmctl-vis-server.exe"):
            (self.binaries / name).write_bytes(b"test executable")
        self.dist = self.root / "dist"
        self.dist.mkdir()
        (self.dist / "index.html").write_text('<canvas id="vmctl-canvas"></canvas>')
        (self.dist / "app.wasm").write_bytes(b"\0asm")
        (self.dist / "snippets").mkdir()
        (self.dist / "snippets/clipboard.js").write_text("export const ready = true;")
        self.output = self.root / "output"

    def build(self, platform):
        with patch.object(release.subprocess, "run") as run:
            archive = release.build(platform, self.binaries, self.dist, self.output)
            self.assertEqual(run.call_count, 2 if platform.startswith("macos") else 0)
        return archive

    def test_all_archives_include_executables_assets_and_launchers(self):
        for platform in release.PLATFORMS:
            with self.subTest(platform=platform), zipfile.ZipFile(self.build(platform)) as archive:
                prefix = release.archive_name(platform) + "/"
                names = {n.removeprefix(prefix) for n in archive.namelist()}
                self.assertTrue(all(n.startswith(prefix) for n in archive.namelist()))
                self.assertTrue({"dist/index.html", "dist/app.wasm", "dist/snippets/clipboard.js", "README.md"} <= names)
                desktop = "vmctl-vis"
                server = "vmctl-vis-server"
                launcher = "launch-web.sh"
                if platform.startswith("windows"):
                    desktop += ".exe"
                    server += ".exe"
                    launcher = "launch-web.cmd"
                elif platform.startswith("macos"):
                    desktop = "vmctl-vis.app/Contents/MacOS/vmctl-vis"
                    launcher = "launch-web.command"
                    info = plistlib.loads(archive.read(prefix + "vmctl-vis.app/Contents/Info.plist"))
                    self.assertEqual(info["CFBundleExecutable"], "vmctl-vis")
                    self.assertEqual(info["CFBundleShortVersionString"], release.version().split("-")[0])
                self.assertTrue({desktop, server, launcher} <= names)
                for executable in (desktop, server):
                    self.assertEqual(archive.read(prefix + executable), b"test executable")
                    self.assertEqual(archive.getinfo(prefix + executable).external_attr >> 16 & 0o777, 0o755)

    def test_missing_frontend_or_binary_fails_packaging(self):
        (self.dist / "app.wasm").unlink()
        with self.assertRaisesRegex(ValueError, "Missing browser build"):
            self.build("linux-x64")
        (self.dist / "app.wasm").write_bytes(b"\0asm")
        (self.binaries / "vmctl-vis").unlink()
        with self.assertRaises(FileNotFoundError):
            self.build("linux-x64")
        self.assertFalse(list(self.output.glob("*.zip")))

    def test_all_platform_archives_preserve_complete_legal_notices(self):
        for platform in release.PLATFORMS:
            with self.subTest(platform=platform), zipfile.ZipFile(self.build(platform)) as archive:
                prefix = release.archive_name(platform) + "/"
                for name, contents in self.notices.items():
                    self.assertIn(prefix + name, archive.namelist())
                    self.assertEqual(archive.read(prefix + name), contents)

    def test_missing_required_legal_files_fail_before_creating_an_archive(self):
        for name in ("LICENSE", "NOTICE", "THIRD_PARTY_NOTICE", "LICENSES"):
            with self.subTest(name=name):
                source = self.repository / name
                hidden = self.repository / (name + ".hidden")
                source.rename(hidden)
                try:
                    with self.assertRaises(ValueError) as error:
                        self.build("linux-x64")
                    kind = "license directory" if name == "LICENSES" else "legal file"
                    self.assertEqual(str(error.exception), f"Missing required release {kind}: {source}")
                    self.assertFalse(list(self.output.glob("*.zip")))
                finally:
                    hidden.rename(source)

    def test_empty_legal_files_and_empty_license_directory_are_rejected(self):
        for name in self.notices:
            with self.subTest(name=name):
                path = self.repository / name
                contents = path.read_bytes()
                path.write_bytes(b"")
                try:
                    with self.assertRaises(ValueError) as error:
                        self.build("linux-x64")
                    self.assertEqual(str(error.exception), f"Empty required release legal file: {path}")
                finally:
                    path.write_bytes(contents)
        shutil.rmtree(self.repository / "LICENSES")
        (self.repository / "LICENSES").mkdir()
        with self.assertRaises(ValueError) as error:
            self.build("linux-x64")
        self.assertEqual(str(error.exception), f"Release license directory contains no files: {self.repository / 'LICENSES'}")
        self.assertFalse(list(self.output.glob("*.zip")))

    @unittest.skipIf(os.name == "nt", "symlink creation requires Windows privileges")
    def test_legal_symlinks_are_rejected(self):
        for name in ("LICENSE", "LICENSES", "LICENSES/Apache-2.0.txt"):
            with self.subTest(name=name):
                path = self.repository / name
                original = path.with_name(path.name + ".original")
                path.rename(original)
                path.symlink_to(original, target_is_directory=original.is_dir())
                try:
                    with self.assertRaises(ValueError) as error:
                        self.build("linux-x64")
                    self.assertEqual(str(error.exception), f"Release legal paths must not be symlinks: {path}")
                finally:
                    path.unlink()
                    original.rename(path)
        self.assertFalse(list(self.output.glob("*.zip")))

    def test_smoke_checks_complete_legal_bundle_before_running_executables(self):
        archive = self.build("linux-x64")
        with tempfile.TemporaryDirectory() as directory:
            with zipfile.ZipFile(archive) as source:
                source.extractall(directory)
            package, = Path(directory).iterdir()
            smoke_release.verify_legal_notices(package)
            inherited = package / "LICENSES/Apache-2.0.txt"
            inherited.unlink()
            with self.assertRaises(ValueError) as error:
                smoke_release.verify_legal_notices(package)
            self.assertEqual(str(error.exception), "Missing packaged legal file: LICENSES/Apache-2.0.txt")
            inherited.write_bytes(self.notices["LICENSES/Apache-2.0.txt"])
            (package / "NOTICE").write_bytes(b"wrong notice")
            with self.assertRaises(ValueError) as error:
                smoke_release.verify_legal_notices(package)
            self.assertEqual(str(error.exception), "Packaged legal file differs from source: NOTICE")
        broken = self.output / "missing-notices.zip"
        with zipfile.ZipFile(archive) as source, zipfile.ZipFile(broken, "w") as destination:
            for entry in source.infolist():
                if not entry.filename.endswith("/THIRD_PARTY_NOTICE"):
                    destination.writestr(entry, source.read(entry.filename))
        with patch.object(smoke_release.subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "Missing required release legal file"):
                smoke_release.smoke(broken)
            run.assert_not_called()

    def test_tag_must_match_workspace_version(self):
        release.check_tag(f"v{release.version()}")
        for tag in (release.version(), "v9.9.9", "v0.1.0/other", "v0.1.0;bad"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release.check_tag(tag)
        with patch.object(release, "version", return_value="1.2.3-rc.1"):
            release.check_tag("v1.2.3-rc.1")

    def test_checksums_require_exactly_selected_platforms(self):
        platforms = ("linux-x64", "linux-arm64")
        self.build("linux-x64")
        with self.assertRaisesRegex(ValueError, "missing="):
            release.checksums(self.output, platforms)
        self.build("linux-arm64")
        manifest = release.checksums(self.output, platforms)
        lines = manifest.read_text().splitlines()
        self.assertEqual(len(lines), 2)
        self.assertEqual(
            {line.split("  ")[1] for line in lines},
            {f"{release.archive_name(platform)}.zip" for platform in platforms},
        )
        for line in lines:
            digest, name = line.split("  ")
            self.assertEqual(digest, hashlib.sha256((self.output / name).read_bytes()).hexdigest())
        self.build("windows-x64")
        with self.assertRaisesRegex(ValueError, "extra="):
            release.checksums(self.output, platforms)

    def test_checksums_require_exactly_six_platforms(self):
        self.build("linux-x64")
        with self.assertRaisesRegex(ValueError, "missing="):
            release.checksums(self.output)
        for platform in release.PLATFORMS[1:]:
            self.build(platform)
        manifest = release.checksums(self.output)
        lines = manifest.read_text().splitlines()
        self.assertEqual(len(lines), 6)
        for line in lines:
            digest, name = line.split("  ")
            self.assertEqual(digest, hashlib.sha256((self.output / name).read_bytes()).hexdigest())
        (self.output / "unexpected.zip").write_bytes(b"unexpected")
        with self.assertRaisesRegex(ValueError, "extra="):
            release.checksums(self.output)


if __name__ == "__main__":
    unittest.main()
