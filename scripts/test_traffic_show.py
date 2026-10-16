"""Planner checks; no vmctl, guests, or root access needed."""
import copy
import unittest

from traffic_show import active, plan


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


if __name__ == "__main__":
    unittest.main()
