// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

// Run with: node --test scripts/test_browser_connection.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";

const source = await readFile(new URL("../crates/vis/src/browser.js", import.meta.url));
const { launcherConnection, rememberLauncherConnection, selectedStack, setSelectedStack } =
    await import(`data:text/javascript;base64,${source.toString("base64")}`);

function browser(href, { blocked = false, saved = null } = {}) {
    const storage = new Map(saved === null ? [] : [["vmctl-vis.launcher-connection", saved]]);
    globalThis.window = {
        location: { href },
        history: {
            state: { retained: true },
            replaceState(state, _, url) {
                this.state = state;
                window.location.href = String(url);
            },
        },
        get sessionStorage() {
            if (blocked) throw new Error("Storage unavailable");
            return {
                getItem: key => storage.get(key) ?? null,
                setItem: (key, value) => storage.set(key, value),
            };
        },
    };
}

// Startup and the connection dialog both go through Launcher::connect.
function connect() {
    const connection = JSON.parse(launcherConnection());
    rememberLauncherConnection(...connection);
    return connection;
}

test("authenticated refresh keeps the connection and selected stack", () => {
    browser("http://localhost:8787/?keep=one&keep=two#token=secret%2Bvalue");
    assert.deepEqual(connect(), ["http://localhost:8787", "secret+value"]);
    setSelectedStack("lab");
    assert.equal(window.location.href, "http://localhost:8787/?keep=one&keep=two&stack=lab");
    assert.deepEqual(connect(), ["http://localhost:8787", "secret+value"]);
    assert.equal(selectedStack(), "lab");
    assert.deepEqual(window.history.state, { retained: true });
});

test("custom backend survives removing the launch fragment and refreshing", () => {
    browser("http://localhost:8080/?stack=lab#backend=http%3A%2F%2Flab-host%3A9000%2F&token=remote&section=graph");
    assert.deepEqual(connect(), ["http://lab-host:9000", "remote"]);
    assert.equal(window.location.href, "http://localhost:8080/?stack=lab#section=graph");
    assert.deepEqual(connect(), ["http://lab-host:9000", "remote"]);
});

test("dialog connections and disabling authentication replace the saved connection", () => {
    browser("http://localhost:8787/?stack=lab#section");
    rememberLauncherConnection("http://lab-host:9000", "dialog-token");
    assert.deepEqual(connect(), ["http://lab-host:9000", "dialog-token"]);
    rememberLauncherConnection("http://lab-host:9000", "");
    assert.deepEqual(connect(), ["http://lab-host:9000", ""]);
    assert.equal(window.location.href, "http://localhost:8787/?stack=lab#section");
});

test("explicit launch links override saved endpoints and tokens", () => {
    browser("http://localhost:8787/?stack=lab");
    rememberLauncherConnection("http://remote:9000", "remote-token");
    window.location.href += "#token=new-local-token";
    assert.deepEqual(connect(), ["http://localhost:8787", "new-local-token"]);
    window.location.href += "#token=";
    assert.deepEqual(connect(), ["http://localhost:8787", ""]);
});

test("changing the backend never forwards another backend's saved token", () => {
    browser("http://localhost:8787/#token=local-token");
    connect();
    window.location.href += "#backend=http://other-host:9000";
    assert.deepEqual(connect(), ["http://other-host:9000", ""]);
    assert.deepEqual(connect(), ["http://other-host:9000", ""]);
});

test("a custom backend without authentication survives refresh", () => {
    browser("http://localhost:8080/#backend=http://lab-host:9000");
    assert.deepEqual(connect(), ["http://lab-host:9000", ""]);
    assert.equal(window.location.href, "http://localhost:8080/");
    assert.deepEqual(connect(), ["http://lab-host:9000", ""]);
});

test("blocked storage retains a reloadable fragment, including dialog changes", () => {
    browser("http://localhost:8787/?stack=lab#token=secret", { blocked: true });
    assert.deepEqual(connect(), ["http://localhost:8787", "secret"]);
    assert.deepEqual(connect(), ["http://localhost:8787", "secret"]);
    rememberLauncherConnection("http://lab-host:9000", "replacement");
    assert.deepEqual(connect(), ["http://lab-host:9000", "replacement"]);
    rememberLauncherConnection("http://lab-host:9000", "");
    assert.deepEqual(connect(), ["http://lab-host:9000", ""]);
    assert.equal(selectedStack(), "lab");
});

test("missing or malformed session state uses the normal launcher defaults", () => {
    for (const saved of [null, "broken", "{}", "[123,456]", '["",""]']) {
        browser("http://localhost:8080/", { saved });
        assert.deepEqual(connect(), ["http://127.0.0.1:8787", ""]);
    }
    browser("http://localhost:8787/");
    assert.deepEqual(connect(), ["http://localhost:8787", ""]);
});
