// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

// Only intercept terminal-specific shortcuts. Ordinary paste uses the browser's
// trusted paste event, including on HTTP pages without the Clipboard API.
let terminalFocused = false;
let selection = "";
export function setTerminalFocus(focused, text) {
    terminalFocused = focused;
    selection = text;
}
document.addEventListener("copy", event => {
    if (!terminalFocused || !selection || event.target.id !== "vmctl-canvas") return;
    event.clipboardData.setData("text/plain", selection);
    event.preventDefault();
    event.stopImmediatePropagation();
}, true);
document.addEventListener("keydown", event => {
    if (!terminalFocused || event.target.id !== "vmctl-canvas") return;
    const key = event.key.toLowerCase();
    if ((event.ctrlKey && event.shiftKey && !event.altKey && (key === "c" || key === "v")) ||
        (event.shiftKey && key === "insert")) {
        // Keep eframe's key event, suppress DevTools/paste-without-formatting so
        // Rust can request exactly one clipboard operation for this terminal.
        event.preventDefault();
    }
}, true);

export function copyText(text) {
    // execCommand also works on non-secure origins and is synchronous, so copying
    // remains in the user's gesture on browsers with stricter clipboard rules.
    const focused = document.activeElement;
    const input = document.createElement("textarea");
    input.value = text;
    input.style.cssText = "position:fixed;left:-10000px;top:0;opacity:0";
    document.body.append(input);
    // Do not let eframe reenter its UI in response to our own copy command.
    const onCopy = event => {
        event.clipboardData.setData("text/plain", text);
        event.preventDefault();
        event.stopImmediatePropagation();
    };
    document.addEventListener("copy", onCopy, true);
    try {
        input.select();
        if (!document.execCommand("copy")) throw new Error("Copy failed");
    } finally {
        document.removeEventListener("copy", onCopy, true);
        input.remove();
        focused?.focus({ preventScroll: true });
    }
}

export async function readText() {
    if (!navigator.clipboard?.readText) throw new Error("Clipboard API unavailable");
    return navigator.clipboard.readText();
}
