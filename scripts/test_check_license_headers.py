#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT
"""Regression coverage for source files omitted from earlier header checks."""

from pathlib import Path
import tempfile
import unittest

from check_license_headers import check

COPYRIGHT = "SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved."


class HeaderTests(unittest.TestCase):
    def test_repository_headers(self):
        self.assertEqual(check(Path(__file__).resolve().parent.parent), [])

    def test_missing_headers_and_copyright(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ["docs.toml", "view.html", "test.go", "README.md", "library/build/run.sh"]:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("")
                self.assertIn(name, check(root))
                path.write_text("# SPDX-License-Identifier: MIT\n")
                self.assertIn(name, check(root))
                path.write_text(f"# {COPYRIGHT}\n# SPDX-License-Identifier: MIT\n")
                self.assertNotIn(name, check(root))

    def test_generated_files_and_sidecars(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ["deps/upstream/a.go", "build/output.rs", "target/output.rs"]:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("")
            config = root / "loopback.conf"
            config.write_text('{}\n')
            self.assertEqual(check(root), ["loopback.conf"])
            Path(str(config) + ".license").write_text(f"{COPYRIGHT}\nSPDX-License-Identifier: MIT\n")
            self.assertEqual(check(root), [])


    def test_reuse_annotations_require_complete_metadata(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "generated.yaml").write_text("generated: true\n")
            reuse = root / "REUSE.toml"
            metadata = (f'# {COPYRIGHT}\n# SPDX-License-Identifier: MIT\n'
                        'version = 1\n[[annotations]]\npath = ["generated.yaml"]\n'
                        'SPDX-License-Identifier = "MIT"\n')
            reuse.write_text(metadata)
            self.assertIn("generated.yaml", check(root))
            reuse.write_text(metadata + f'SPDX-FileCopyrightText = "{COPYRIGHT}"\n')
            self.assertEqual(check(root), [])

    def test_wrong_license_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "source.py").write_text(f"# {COPYRIGHT}\n# SPDX-License-Identifier: Apache-2.0\n")
            self.assertEqual(check(root), ["source.py"])

    def test_documented_inherited_license_is_preserved(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "NOTICE").write_text("Inherited Apache-2.0 files\n")
            inherited = root / "tests/fixtures/controllers.yaml"
            inherited.parent.mkdir(parents=True)
            inherited.write_text(f"# {COPYRIGHT}\n# SPDX-License-Identifier: Apache-2.0\n")
            self.assertEqual(check(root), [])
            inherited.write_text(f"# {COPYRIGHT}\n# SPDX-License-Identifier: MIT\n")
            self.assertEqual(check(root), ["tests/fixtures/controllers.yaml"])


if __name__ == "__main__":
    unittest.main()
