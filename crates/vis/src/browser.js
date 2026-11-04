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
export function launcherConnection() {
    const url = new URL(window.location.href);
    const connection = new URLSearchParams(url.hash.slice(1));
    const token = connection.get("token") || "";
    if (token) {
        url.hash = "";
        window.history.replaceState(null, "", url);
    }
    const endpoint = connection.get("backend") || (url.port === "8080" ? "http://127.0.0.1:8787" : url.origin);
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
