# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

import csv
import io
import json
from pathlib import Path
import tempfile
import unittest

import dependency_inventory as inventory


class InventoryTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.crate = self.root / "cache/widget-1.0.0"
        self.crate.mkdir(parents=True)
        (self.crate / "LICENSE").write_text("Copyright Widget contributors\nLicense text\n")
        (self.root / "Cargo.lock").write_text(
            'version = 4\n[[package]]\nname = "app"\nversion = "0.1.0"\n'
            '[[package]]\nname = "widget"\nversion = "1.0.0"\n'
            f'source = "{inventory.REGISTRY}"\nchecksum = "' + "a" * 64 + '"\n'
        )
        self.app = {"id": "app", "name": "app", "version": "0.1.0", "source": None, "targets": [{"kind": ["lib"]}]}
        self.widget = {
            "id": "widget", "name": "widget", "version": "1.0.0",
            "source": inventory.REGISTRY, "license": "MIT OR Apache-2.0",
            "license_file": None, "manifest_path": str(self.crate / "Cargo.toml"),
            "repository": "https://example.com/widget", "targets": [{"kind": ["lib"]}],
        }
        self.metadata = {
            "packages": [self.app, self.widget], "workspace_members": ["app"],
            "resolve": {"nodes": [
                {"id": "app", "features": [], "deps": [{"pkg": "widget", "dep_kinds": [
                    {"kind": "build", "target": 'cfg(unix)'},
                    {"kind": "dev", "target": None},
                ]}]},
                {"id": "widget", "features": ["default"], "deps": []},
            ]},
        }

    def test_source_distribution_and_target_scope_are_explicit(self):
        outputs, missing = inventory.generate(self.root, self.metadata)
        self.assertEqual(missing, [])
        record = json.loads(outputs["dependencies.json"])["packages"][0]
        self.assertEqual(record["usage_scopes"], ["build", "dev"])
        self.assertEqual(record["dependency_edges"][0]["target"], 'cfg(unix)')
        self.assertEqual(record["license_expression"], "MIT OR Apache-2.0")
        rows = list(csv.reader(io.StringIO(outputs["dependencies.csv"])))
        self.assertEqual(rows[0], inventory.HEADERS)
        self.assertTrue(all(len(row) == 10 for row in rows))
        self.assertEqual(rows[1][4], "Component downloaded by customer from non-Nvidia location")
        self.assertNotIn(str(self.root), "".join(outputs.values()))

    def test_missing_metadata_or_checksum_cannot_look_complete(self):
        self.metadata["packages"].remove(self.widget)
        with self.assertRaisesRegex(ValueError, "Metadata differs from Cargo.lock"):
            inventory.generate(self.root, self.metadata)
        self.metadata["packages"].append(self.widget)
        lock = self.root / "Cargo.lock"
        lock.write_text(lock.read_text().replace("a" * 64, "not-a-hash"))
        with self.assertRaisesRegex(ValueError, "checksum"):
            inventory.generate(self.root, self.metadata)

    def test_proc_macros_are_classified_as_compiler_dependencies(self):
        self.widget["targets"] = [{"kind": ["proc-macro"]}]
        self.metadata["resolve"]["nodes"][0]["deps"][0]["dep_kinds"] = [{"kind": None, "target": None}]
        outputs, _ = inventory.generate(self.root, self.metadata)
        record = json.loads(outputs["dependencies.json"])["packages"][0]
        self.assertEqual(record["usage_scopes"], ["build"])

    def test_license_reference_is_not_a_substitute_for_missing_upstream_notice(self):
        (self.crate / "LICENSE").unlink()
        data = b"Standard license template\n"
        (self.root / "MIT.txt").write_bytes(data)
        references = {"MIT": {"path": "MIT.txt", "url": "https://example.com/commit/MIT.txt", "sha256": inventory.sha256(data)}}
        outputs, missing = inventory.generate(self.root, self.metadata, references=references)
        self.assertEqual(missing, ["widget@1.0.0"])
        self.assertIn(data.decode(), outputs["dependency-notices.txt"])

    def test_missing_license_metadata_is_an_error(self):
        self.widget["license"] = None
        with self.assertRaisesRegex(ValueError, "Missing license metadata for widget@1.0.0"):
            inventory.generate(self.root, self.metadata)

    def test_missing_text_is_visible_without_discarding_package(self):
        (self.crate / "LICENSE").unlink()
        outputs, missing = inventory.generate(self.root, self.metadata)
        self.assertEqual(missing, ["widget@1.0.0"])
        self.assertIn("missing-license-text", outputs["dependency-notices.txt"])
        self.assertEqual(len(json.loads(outputs["dependencies.json"])["packages"]), 1)

    def test_nested_font_licenses_and_copyrights_are_preserved(self):
        fonts = self.crate / "fonts"
        fonts.mkdir()
        (fonts / "Hack-Regular.ttf").write_bytes(b"font")
        for name in ["Hack-Regular.txt", "OFL.txt", "UFL.txt", "emoji-mit-license.txt"]:
            (fonts / name).write_text(f"{name}: Copyright Étienne\nActual license terms\n")
        outputs, _ = inventory.generate(self.root, self.metadata)
        record = json.loads(outputs["dependencies.json"])["packages"][0]
        self.assertEqual(len(record["notice_files"]), 5)
        for name in ["Hack-Regular.txt", "OFL.txt", "UFL.txt", "emoji-mit-license.txt"]:
            self.assertIn(f"{name}: Copyright Étienne\nActual license terms\n", outputs["dependency-notices.txt"])

    def test_source_module_named_copying_does_not_count_as_a_license(self):
        (self.crate / "LICENSE").unlink()
        (self.crate / "copying.rs").write_text("pub fn copy() {}")
        _, missing = inventory.generate(self.root, self.metadata)
        self.assertEqual(missing, ["widget@1.0.0"])

    def test_authors_file_can_contain_license_terms(self):
        (self.crate / "LICENSE").unlink()
        (self.crate / "AUTHORS").write_text("Copyright contributors\nPermission is hereby granted...")
        outputs, missing = inventory.generate(self.root, self.metadata)
        self.assertEqual(missing, [])
        self.assertIn("Permission is hereby granted...", outputs["dependency-notices.txt"])

    def test_license_path_cannot_escape_crate(self):
        (self.root / "outside-license").write_text("outside")
        self.widget["license_file"] = "../../outside-license"
        with self.assertRaisesRegex(ValueError, "escapes its source directory"):
            inventory.generate(self.root, self.metadata)

    def test_upstream_supplements_are_checksum_verified(self):
        (self.crate / "LICENSE").unlink()
        data = b"Exact upstream license text\n"
        (self.root / "upstream.txt").write_bytes(data)
        supplement = {"path": "upstream.txt", "url": "https://example.com/commit/LICENSE", "sha256": inventory.sha256(data)}
        outputs, missing = inventory.generate(self.root, self.metadata, {"widget@1.0.0": [supplement]})
        self.assertEqual(missing, [])
        self.assertIn(data.decode(), outputs["dependency-notices.txt"])
        (self.root / "upstream.txt").write_text("tampered")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            inventory.generate(self.root, self.metadata, {"widget@1.0.0": [supplement]})

    def test_duplicate_license_text_is_preserved_once_with_all_origins(self):
        (self.crate / "NOTICE").write_bytes((self.crate / "LICENSE").read_bytes())
        outputs, _ = inventory.generate(self.root, self.metadata)
        notices = outputs["dependency-notices.txt"]
        self.assertEqual(notices.count("Copyright Widget contributors"), 1)
        self.assertIn("widget@1.0.0: LICENSE", notices)
        self.assertIn("widget@1.0.0: NOTICE", notices)


if __name__ == "__main__":
    unittest.main()
