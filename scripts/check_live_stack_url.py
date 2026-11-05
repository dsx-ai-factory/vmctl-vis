#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
# SPDX-License-Identifier: MIT

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright>=1.64.1,<2"]
# ///
"""Verify live-stack links through the packaged browser editor.

Build the backend and browser first. No real VMs or host manifests are changed.
Run with `uv run scripts/check_live_stack_url.py`.
"""

import argparse
import json
import shutil
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import Request, urlopen

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "artifacts/live-stack-url-check"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--browser")
parser.add_argument("--dist", type=Path, default=ROOT / "dist")
args = parser.parse_args()
OUT.mkdir(parents=True, exist_ok=True)

with tempfile.TemporaryDirectory(prefix="vmctl-stack-url-") as directory:
    fixture = Path(directory)
    vm = fixture / "vm"
    shutil.copy(ROOT / "crates/server/tests/fake_vm.py", vm)
    vm.chmod(0o755)
    manifest = fixture / "vm.yaml"
    manifest.write_text(
        "version: '0.6'\nname: lab\nnetworks:\n  lan: {}\n"
        "vms:\n  app:\n    image: fixture/app:latest\n"
        "    nics:\n      - network: lan\n"
    )
    (fixture / "manifest").write_text(str(manifest))
    (fixture / "state").write_text("running")
    server = subprocess.Popen(
        [
            str(ROOT / "target/debug/vmctl-vis-server"),
            "--listen", "127.0.0.1:0",
            "--vm-bin", str(vm),
            "--dist", str(args.dist.resolve()),
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        line = server.stdout.readline().strip()
        assert line.startswith("Launcher: "), line
        launcher = urlsplit(line.removeprefix("Launcher: "))
        origin = launcher.scheme + "://" + launcher.netloc
        token = parse_qs(launcher.fragment).get("token", [""])[0]
        auth_fragment = "#token=" + token if token else ""
        headers = {"Authorization": "Bearer " + token} if token else {}
        deadline = time.monotonic() + 15
        while True:
            with urlopen(
                Request(origin + "/api/snapshot", headers=headers),
                timeout=5,
            ) as response:
                snapshot = json.load(response)
            if snapshot["stacks"]:
                break
            assert time.monotonic() < deadline, snapshot
            time.sleep(0.1)
        stack_id = snapshot["stacks"][0]["id"]
        manifest_url = origin + "/api/stacks/" + stack_id + "/manifest"
        query = "keep=one&keep=two&empty="

        with sync_playwright() as p:
            browser = p.chromium.launch(
                executable_path=args.browser,
                args=["--enable-unsafe-swiftshader"],
            )
            page = browser.new_page(viewport={"width": 1500, "height": 960})
            errors, manifests, mutations = [], [], []
            page.on("pageerror", lambda error: errors.append(str(error)))
            page.on(
                "request",
                lambda request: (
                    manifests.append(request.url)
                    if request.url.endswith("/manifest")
                    else mutations.append(request.url) if request.method == "POST" else None
                ),
            )

            def loaded():
                page.wait_for_selector("#loading", state="detached")
                page.wait_for_timeout(600)

            def click(x, y):
                page.mouse.click(x, y)
                page.wait_for_timeout(250)

            def assert_url(selection, fragment=""):
                current = urlsplit(page.url)
                params = parse_qs(current.query, keep_blank_values=True)
                expected = {"keep": ["one", "two"], "empty": [""]}
                if selection is not None:
                    expected["stack"] = [selection]
                assert params == expected, page.url
                assert current.fragment == fragment, page.url

            def drop(name, text):
                data = page.evaluate_handle(
                    """([name, text]) => {
                        const data = new DataTransfer();
                        data.items.add(new File([text], name, {type: 'application/yaml'}));
                        return data;
                    }""",
                    [name, text],
                )
                page.dispatch_event("#vmctl-canvas", "drop", {"dataTransfer": data})
                page.wait_for_timeout(500)

            # Choosing a live stack updates the URL without reloading or losing
            # unrelated parameters. Authentication consumes its own fragment.
            with page.expect_response(lambda response: response.url.endswith("/api/snapshot") and response.ok):
                page.goto(origin + "/?" + query + auth_fragment)
            loaded()
            assert not manifests, manifests
            page.evaluate("history.replaceState(null, '', location.href + '#section')")
            with page.expect_response(lambda response: response.url == manifest_url and response.ok):
                for point in [(80, 20), (140, 78), (323, 78)]:
                    click(*point)
            page.wait_for_function(
                "id => new URL(location.href).searchParams.get('stack') === id", arg=stack_id
            )
            assert_url(stack_id, "section")
            page.screenshot(path=str(OUT / "selected.png"))

            # A rejected import retains the selection; a successful local file
            # import removes it while preserving the rest of the address.
            drop("broken.yaml", "vms: [")
            assert_url(stack_id, "section")
            drop("local.yaml", (ROOT / "tests/fixtures/editor.yaml").read_text())
            page.wait_for_function("!new URL(location.href).searchParams.has('stack')")
            assert_url(None, "section")

            # A fresh page opens the requested live manifest without a picker,
            # waiting until the backend has completed its first inventory poll.
            linked = origin + "/?" + query + "&" + urlencode({"stack": stack_id})
            page.goto("about:blank")
            delayed_snapshots = []
            previous = len(manifests)

            def delayed_snapshot(route):
                delayed_snapshots.append(route.request.url)
                if len(delayed_snapshots) == 1:
                    starting = dict(snapshot, observed_at=0, stacks=[])
                    route.fulfill(json=starting)
                else:
                    if len(delayed_snapshots) == 2:
                        assert len(manifests) == previous, manifests
                    route.continue_()

            # Inventory can retain the old name while a host file is renamed.
            # The selected API ID must survive opening that newer manifest.
            renamed_yaml = manifest.read_text().replace("name: lab", "name: renamed")

            def renamed_manifest(route):
                response = route.fetch()
                value = response.json()
                value["yaml"] = renamed_yaml
                route.fulfill(response=response, json=value)

            page.route("**/api/snapshot", delayed_snapshot)
            page.route(manifest_url, renamed_manifest)
            with page.expect_response(lambda response: response.url == manifest_url and response.ok) as reply:
                page.goto(linked + auth_fragment)
                loaded()
            assert len(delayed_snapshots) >= 2, delayed_snapshots
            page.unroute("**/api/snapshot", delayed_snapshot)
            assert reply.value.json()["path"] == str(manifest)
            assert reply.value.json()["yaml"] == renamed_yaml
            page.wait_for_timeout(500)
            click(80, 20)
            page.screenshot(path=str(OUT / "renamed-menu.png"))
            with page.expect_download() as result:
                click(130, 170)  # Topology JSON, below the Live connect row.
            result.value.save_as(OUT / "deep-link.json")
            assert json.loads((OUT / "deep-link.json").read_text())["name"] == "renamed"
            assert_url(stack_id)
            page.screenshot(path=str(OUT / "deep-link.png"))
            page.unroute(manifest_url, renamed_manifest)

            # Reload keeps the selection. Authenticated deployments consume
            # their token fragment, so supply it again before reloading.
            if token:
                page.evaluate("token => history.replaceState(null, '', location.href + '#token=' + token)", token)
            with page.expect_response(lambda response: response.url == manifest_url and response.ok):
                page.reload()
                loaded()
            assert_url(stack_id)

            # An unknown selection remains in the URL without issuing requests
            # to API paths constructed from unrecognized query values.
            missing_id = "missing-stack"
            missing_url = origin + "/?" + query + "&stack=" + missing_id
            missing_manifest = origin + "/api/stacks/" + missing_id + "/manifest"
            with page.expect_response(lambda response: response.url.endswith("/api/snapshot") and response.ok):
                page.goto(missing_url + auth_fragment)
                loaded()
            page.wait_for_timeout(2500)
            assert missing_manifest not in manifests, manifests
            assert_url(missing_id)
            page.screenshot(path=str(OUT / "missing.png"))
            assert not errors, errors
            assert not mutations, mutations
            assert not (fixture / "actions").exists()
            browser.close()
        print("PASS: live stack selection, direct links, delayed inventory, reload, missing stack, local import, and preserved URL parameters")
    finally:
        server.terminate()
        server.communicate(timeout=8)
