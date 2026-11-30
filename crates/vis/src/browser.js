// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

// Small browser I/O boundary. Parsing, editing, layout, and exports live in Rust.
export function chooseYaml() {
    return new Promise((resolve, reject) => {
        const input = document.createElement("input");
        input.type = "file";
        input.accept = ".yaml,.yml,application/yaml,text/yaml";
        input.hidden = true;
        document.body.append(input);
        input.addEventListener("cancel", () => { input.remove(); resolve(null); }, { once: true });
        input.addEventListener("change", async () => {
            const file = input.files[0];
            input.remove();
            if (!file) { resolve(null); return; }
            try {
                if (file.size > 16 * 1024 * 1024) throw new Error("YAML files must be 16 MiB or smaller");
                resolve([file.name, new Uint8Array(await file.arrayBuffer())]);
            } catch (error) { reject(error); }
        }, { once: true });
        input.click();
    });
}

export function downloadFile(name, bytes, mime) {
    const url = URL.createObjectURL(new Blob([bytes], { type: mime }));
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = name;
    anchor.hidden = true;
    document.body.append(anchor);
    try { anchor.click(); }
    finally {
        anchor.remove();
        // Allow the browser to start reading the Blob before releasing it.
        setTimeout(() => URL.revokeObjectURL(url), 60_000);
    }
}

let dirty = false;
const beforeUnload = event => { event.preventDefault(); event.returnValue = ""; };
export function setDirty(value) {
    if (dirty === value) return;
    dirty = value;
    if (dirty) window.addEventListener("beforeunload", beforeUnload);
    else window.removeEventListener("beforeunload", beforeUnload);
}
const connectionStorageKey = "vmctl-vis.launcher-connection";

function savedLauncherConnection() {
    try {
        const saved = JSON.parse(window.sessionStorage.getItem(connectionStorageKey));
        if (Array.isArray(saved) && saved.length === 2
            && saved.every(value => typeof value === "string") && saved[0]) {
            return saved;
        }
    } catch { /* Storage may be unavailable or contain an older value. */ }
    return null;
}

export function rememberLauncherConnection(endpoint, token) {
    const url = new URL(window.location.href);
    const connection = new URLSearchParams(url.hash.slice(1));
    try {
        // Keep credentials for this tab's reloads, not in persistent preferences.
        window.sessionStorage.setItem(connectionStorageKey, JSON.stringify([endpoint, token]));
        if (!connection.has("token") && !connection.has("backend")) return;
        connection.delete("token");
        connection.delete("backend");
    } catch {
        // If session storage is blocked, retain the launch information in the
        // fragment so a refresh can still reconnect, including after dialog edits.
        connection.set("backend", endpoint);
        if (token) connection.set("token", token);
        else connection.delete("token");
    }
    url.hash = connection.toString();
    if (url.href !== window.location.href) {
        window.history.replaceState(window.history.state, "", url);
    }
}

export function launcherConnection() {
    const url = new URL(window.location.href);
    const connection = new URLSearchParams(url.hash.slice(1));
    const saved = savedLauncherConnection();
    const defaultEndpoint = url.port === "8080" ? "http://127.0.0.1:8787" : url.origin;
    const explicit = connection.has("backend") || connection.has("token");
    const endpoint = (explicit ? connection.get("backend") || defaultEndpoint
        : saved?.[0] || defaultEndpoint).trim().replace(/\/+$/, "");
    const token = connection.has("token") ? connection.get("token")
        : saved?.[0] === endpoint ? saved[1] : "";
    return JSON.stringify([endpoint, token]);
}

export function selectedStack() {
    return new URL(window.location.href).searchParams.get("stack");
}

export function setSelectedStack(id) {
    const url = new URL(window.location.href);
    if (id) url.searchParams.set("stack", id);
    else url.searchParams.delete("stack");
    if (url.href !== window.location.href) {
        window.history.replaceState(window.history.state, "", url);
    }
}
