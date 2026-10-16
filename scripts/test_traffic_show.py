"""Discovery and planner checks; no vmctl, guests, or root access needed."""
import copy
import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

from traffic_show import active, plan, resolve_inventory


def machine(name, networks, **extra):
    return dict(name=name, stack="unrelated-name", state="running",
                nics=[dict(network_name=n, mac=f"02:00:00:00:{name}:{i}")
                      for i, n in enumerate(networks)], **extra)


class TrafficPlanTest(unittest.TestCase):
    def setUp(self):
        self.nodes = [machine("a", ["shared", "private"]),
                      machine("b", ["private", "shared"], volumes=[{}]),
                      machine("c", ["shared"])]
        self.manifest = dict(name="unrelated-name", vms={n["name"]: {} for n in self.nodes})

    def test_discovers_actual_links_and_does_not_enroll_orphans(self):
        plans = plan(self.nodes + [machine("orphan", ["shared"])], self.manifest)
        self.assertEqual(set(plans), {"a", "b", "c"})
        addresses = {l["ip"] for links in plans.values() for l in links}
        for name, links in plans.items():
            for link in links:
                expected = next(n for n in self.nodes if n["name"] == name)
                self.assertIn(dict(network_name=link["network"], mac=link["mac"]), expected["nics"])
                self.assertIn(link["peer"], addresses)
                self.assertNotEqual(link["peer"], link["ip"])
                self.assertEqual(len(link["peers"]), 2 if link["network"] == "shared" else 1)
        self.assertEqual(plans, plan(list(reversed(self.nodes)), self.manifest))

    def test_overlay_pair_on_shared_segment_is_reciprocal(self):
        nodes = [machine(n, ["only-network"]) for n in "abc"]
        plans = plan(nodes, self.manifest)
        tunnels = [l for links in plans.values() for l in links if "overlay" in l]
        self.assertEqual(len(tunnels), 2)
        a, b = tunnels
        self.assertEqual(a["overlay"]["vni"], b["overlay"]["vni"])
        self.assertEqual(a["overlay"]["peer"], b["overlay"]["ip"])
        self.assertEqual(a["overlay"]["remote"], b["ip"])
        self.assertEqual(b["overlay"]["remote"], a["ip"])

    def test_no_vxlan_still_has_pulse_and_full_coverage(self):
        plans = plan(self.nodes, self.manifest, vxlan=False)
        for links in plans.values():
            for link in links:
                self.assertNotIn("overlay", link)
                self.assertTrue(active(link, 4, 32, 8))
                self.assertTrue(active(link, 5, 40, 8))
                self.assertTrue(any(active(link, 2, t, 8) for t in (16, 18, 20, 22)))

    def test_duplicate_nic_on_same_segment_uses_one_interface(self):
        self.nodes[0]["nics"].append(dict(network_name="shared", mac="another-mac"))
        self.assertEqual(len(plan(self.nodes, self.manifest)["a"]), 2)

    def test_missing_stopped_wrong_owner_or_isolated_vm_refused(self):
        for issue in ("missing", "stopped", "owner", "isolated"):
            with self.subTest(issue=issue):
                nodes = copy.deepcopy(self.nodes)
                if issue == "missing":
                    nodes.pop()
                elif issue == "stopped":
                    nodes[0]["state"] = "stopped"
                elif issue == "owner":
                    nodes[0]["stack"] = "another-stack"
                else:
                    nodes[0]["nics"] = []
                with self.assertRaises(ValueError):
                    plan(nodes, self.manifest)


class StateDiscoveryTest(unittest.TestCase):
    def setUp(self):
        reader = patch("traffic_show.subprocess.check_output")
        self.read = reader.start()
        self.addCleanup(reader.stop)
        self.nodes = [machine("a", ["shared"]), machine("b", ["shared"])]
        self.data = json.dumps(dict(machines=self.nodes))
        self.empty = json.dumps(dict(machines=[]))
        self.registry = ("ID     NAME  DEFAULT  PATH\n"
                         "one    old            /tmp/old\n"
                         "two    lab   *        /tmp/lab with spaces\n")

    def test_selected_catalog_is_used_without_registry_lookup(self):
        self.read.return_value = self.data
        cli, nodes = resolve_inventory("vm", None, "unrelated-name")
        self.assertEqual(cli, ["vm"])
        self.assertEqual(nodes, self.nodes)
        self.assertEqual(self.read.call_count, 1)

    def test_explicit_catalog_is_never_overridden_even_when_empty(self):
        self.read.return_value = self.empty
        cli, nodes = resolve_inventory("/tmp/vm tool", Path("/tmp/chosen"), "unrelated-name")
        self.assertEqual(cli, ["/tmp/vm tool", "--state-dir", "/tmp/chosen"])
        self.assertEqual(nodes, [])
        self.assertEqual(self.read.call_args.args[0], cli + ["ps", "--format", "json"])
        self.assertEqual(self.read.call_count, 1)

    def test_discovers_catalog_with_spaces_and_keeps_stopped_nodes(self):
        self.nodes[0]["state"] = "stopped"
        data = json.dumps(dict(machines=self.nodes))
        self.read.side_effect = [self.empty, self.registry, self.empty, data]
        cli, nodes = resolve_inventory("vm", None, "unrelated-name")
        self.assertEqual(cli, ["vm", "--state-dir", "/tmp/lab with spaces"])
        self.assertEqual(nodes, self.nodes)
        self.assertEqual(self.read.call_args_list[1].args[0], ["vm", "state", "list"])
        self.assertEqual(self.read.call_args.args[0], cli + ["ps", "--format", "json"])

    def test_multiple_matches_require_explicit_selection(self):
        self.read.side_effect = [self.empty, self.registry, self.data, self.data]
        with self.assertRaisesRegex(ValueError, "multiple catalogs.*--state-dir"):
            resolve_inventory("vm", None, "unrelated-name")

    def test_same_vm_names_in_other_stack_are_not_a_match(self):
        self.read.side_effect = [self.empty, self.registry, self.data, self.data]
        with self.assertRaisesRegex(ValueError, "not found"):
            resolve_inventory("vm", None, "another-stack")

    def test_unreadable_catalog_is_reported_instead_of_silently_choosing(self):
        error = subprocess.CalledProcessError(1, ["vm"], output="catalog unavailable")
        self.read.side_effect = [self.empty, self.registry, self.data, error]
        with self.assertRaisesRegex(RuntimeError, "catalog unavailable"):
            resolve_inventory("vm", None, "unrelated-name")

    def test_unrecognized_registry_output_is_not_guessed(self):
        self.read.side_effect = [self.empty, "unexpected output\n"]
        with self.assertRaisesRegex(RuntimeError, "--state-dir"):
            resolve_inventory("vm", None, "unrelated-name")


if __name__ == "__main__":
    unittest.main()
