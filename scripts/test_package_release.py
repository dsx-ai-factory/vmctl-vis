import hashlib
from pathlib import Path
import plistlib
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import package_release as release


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="release test ")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.binaries = self.root / "binaries"
        self.binaries.mkdir()
        for name in ("vmctl-viz", "vmctl-viz-server", "vmctl-viz.exe", "vmctl-viz-server.exe"):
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
                desktop = "vmctl-viz"
                server = "vmctl-viz-server"
                launcher = "launch-web.sh"
                if platform.startswith("windows"):
                    desktop += ".exe"
                    server += ".exe"
                    launcher = "launch-web.cmd"
                elif platform.startswith("macos"):
                    desktop = "vmctl-viz.app/Contents/MacOS/vmctl-viz"
                    launcher = "launch-web.command"
                    info = plistlib.loads(archive.read(prefix + "vmctl-viz.app/Contents/Info.plist"))
                    self.assertEqual(info["CFBundleExecutable"], "vmctl-viz")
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
        (self.binaries / "vmctl-viz").unlink()
        with self.assertRaises(FileNotFoundError):
            self.build("linux-x64")
        self.assertFalse(list(self.output.glob("*.zip")))

    def test_tag_must_match_workspace_version(self):
        release.check_tag(f"v{release.version()}")
        for tag in (release.version(), "v9.9.9", "v0.1.0/other", "v0.1.0;bad"):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release.check_tag(tag)
        with patch.object(release, "version", return_value="1.2.3-rc.1"):
            release.check_tag("v1.2.3-rc.1")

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
