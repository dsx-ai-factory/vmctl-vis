# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

"""Reference exports must not collect ignored deployment metadata."""
from contextlib import redirect_stdout
import importlib.util
import io
import json
from pathlib import Path
import tempfile
from types import ModuleType
import unittest
from unittest.mock import patch


class ProvenanceTests(unittest.TestCase):
    def setUp(self):
        # Serialization is outside this test; the generator's dependency need not
        # be installed to exercise its selection of source provenance.
        serializer = ModuleType('yaml')
        serializer.safe_dump = lambda *args, **kwargs: 'fixture: true\n'
        spec = importlib.util.spec_from_file_location('reference_generate',
            Path(__file__).with_name('generate.py'))
        generator = importlib.util.module_from_spec(spec)
        with patch.dict('sys.modules', {'yaml': serializer}):
            spec.loader.exec_module(generator)
        self.generator = generator

    def test_service_roles_have_documented_sources(self):
        self.generator.build()
        for name, role in self.generator.inventory['service_roles'].items():
            with self.subTest(role=name):
                self.assertIn(role['source'], self.generator.SOURCES)

    def test_ignored_deployment_does_not_change_exported_provenance(self):
        generator = self.generator
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary) / 'examples/reference/dsx-gb300'
            root.mkdir(parents=True)
            private_source = root.parents[1] / 'scenarios/local-deployment/output/source.yaml'
            private_source.parent.mkdir(parents=True)
            private_source.write_text('private deployment input\n')
            with patch.object(generator, 'ROOT', root), \
                    patch.object(generator, 'build'), \
                    patch.object(generator, 'verify', return_value={}), \
                    redirect_stdout(io.StringIO()):
                generator.main()
            exported = json.loads((root / 'inventory.json').read_text())
            self.assertNotIn('local_model_source', exported)
            self.assertEqual(exported['sources'], generator.SOURCES)


if __name__ == '__main__':
    unittest.main()
