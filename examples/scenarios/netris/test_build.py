"""Scenario framing stays tied to the request being demonstrated."""
import json
from pathlib import Path
import unittest

from build import scenario


class RequestFocusTests(unittest.TestCase):
    def test_each_workload_has_its_own_explicit_focus_set(self):
        networks = json.loads((Path(__file__).parent / 'networks.json').read_text())
        for paused, test in [(False, False), (True, False), (False, True)]:
            with self.subTest(paused=paused, test=test):
                steps = scenario('source.yaml', networks, paused, test)['steps']
                focus = [(i, step) for i, step in enumerate(steps) if 'view.select' in step]
                self.assertEqual(len(focus), 2)
                intro = next(i for i, step in enumerate(steps) if step.get('screenshot') == '00-full-graph-ready.png')
                self.assertLess(intro, focus[0][0])
                recording = next(i for i, step in enumerate(steps) if 'recording.start' in step)
                overview = next(i for i, step in enumerate(steps)
                                if step.get('chapter', {}).get('title') == 'Storage access')
                self.assertLess(recording, overview)
                self.assertLess(overview, focus[0][0])
                self.assertFalse(any(
                    action in step for step in steps[:overview + 1]
                    for action in ('view.select', 'view.focus')
                ))
                # The overview must appear in the video, beyond the preparation screenshot.
                self.assertIn({'view.fit': {}}, steps[:intro])
                self.assertIn({'hold': '2s'}, steps[overview + 1:focus[0][0]])
                for host, (index, step) in enumerate(focus, 1):
                    self.assertEqual(step['id'], f'focus-host{host}-request')
                    self.assertEqual(step['view.select']['others'], 'hide')
                    resources = {(r['kind'], r['name']) for r in step['view.select']['resources']}
                    self.assertEqual({name for kind, name in resources if kind == 'vm'}, {
                        'nico-netris-demo-' + name
                        for name in (f'host-{host}', f'dpu-{host}', 'tor1', 'tor2', 'storage-2')
                    })
                    self.assertEqual({name for kind, name in resources if kind == 'device'}, {f'mlx5nic-{host}'})
                    self.assertEqual({name for kind, name in resources if kind == 'network'}, {
                        f'dpu{host}-a', f'dpu{host}-b', 'tor-link', 'storage-2'
                    })
                    self.assertEqual(steps[index + 1], {'view.fit': {}})
                    start = next(i for i, s in enumerate(steps)
                                 if s.get('id') == ('start-host1-stream' if host == 1 else 'start-host2-burst'))
                    self.assertLess(index, start)
                    # No intervening selection should narrow or clear the path.
                    self.assertFalse(any(
                        action in s for s in steps[index + 1:start]
                        for action in ('view.select', 'view.focus', 'view.deselect')
                    ))


if __name__ == '__main__':
    unittest.main()
