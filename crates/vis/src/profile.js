// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

// A bounded collector for tracing-wasm's User Timing entries. It is only linked
// by --features profile, and only activated by ?profile in the page URL.
export function initProfile() {
    if (!new URLSearchParams(location.search).has("profile")) return false;
    const scopes = [];
    let dropped = 0;
    const collect = entries => {
        for (const entry of entries) {
            if (scopes.length < 100000) {
                scopes.push({name: entry.name, startTime: entry.startTime, duration: entry.duration});
            } else {
                dropped++;
            }
            performance.clearMeasures(entry.name);
        }
        // Observer delivery happens after the synchronous frame's scopes close.
        performance.clearMarks();
    };
    const observer = new PerformanceObserver(list => collect(list.getEntries()));
    observer.observe({entryTypes: ["measure"]});
    window.vmctlProfile = {
        take() {
            collect(observer.takeRecords());
            const result = {scopes: scopes.splice(0), dropped};
            dropped = 0;
            return result;
        },
    };
    return true;
}
