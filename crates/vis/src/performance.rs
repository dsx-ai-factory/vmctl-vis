// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

//! Opt-in backends for the `profiling` scopes shared with egui/eframe.
use tracing_subscriber::{Layer, filter::filter_fn, prelude::*};

fn spans_only(meta: &profiling::tracing::Metadata<'_>) -> bool {
    // Capture timings, not application/network logs or their payloads.
    meta.is_span()
        && ["vmctl_viz", "eframe", "egui", "epaint"]
            .iter()
            .any(|prefix| meta.target().starts_with(prefix))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn native_capture() -> anyhow::Result<Option<tracing_chrome::FlushGuard>> {
    let path = std::env::var_os("VMCTL_VIZ_TRACE");
    #[cfg(feature = "profile-tracy")]
    let tracy = std::env::var_os("VMCTL_VIZ_TRACY").is_some();
    #[cfg(not(feature = "profile-tracy"))]
    let tracy = false;
    if path.is_none() && !tracy {
        return Ok(None);
    }
    let (chrome, guard) = if let Some(path) = path {
        let (layer, guard) = tracing_chrome::ChromeLayerBuilder::new()
            .writer(std::fs::File::create(path)?)
            .include_args(true)
            .build();
        (Some(layer.with_filter(filter_fn(spans_only))), Some(guard))
    } else {
        (None, None)
    };
    let registry = tracing_subscriber::registry().with(chrome);
    #[cfg(feature = "profile-tracy")]
    let registry = registry.with(tracy.then(|| {
        tracing_tracy::TracyLayer::default().with_filter(filter_fn(|meta| {
            spans_only(meta) || meta.fields().field("tracy.frame_mark").is_some()
        }))
    }));
    registry.try_init()?;
    #[cfg(feature = "profile-tracy")]
    if tracy {
        use tracing_tracy::client::Client;
        if let Some(client) = Client::running() {
            client.set_thread_name("vmctl-viz main");
        }
        // Optional bounded wait lets a collector attach before parsing/layout.
        if let Some(ms) = std::env::var("VMCTL_VIZ_TRACY_WAIT_MS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
        {
            let deadline =
                std::time::Instant::now() + std::time::Duration::from_millis(ms.min(60_000));
            while !Client::is_connected() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    Ok(guard)
}

#[cfg(target_arch = "wasm32")]
pub fn browser_capture() {
    use tracing_wasm::{ConsoleConfig, WASMLayer, WASMLayerConfigBuilder};
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen(module = "/src/profile.js")]
    extern "C" {
        #[wasm_bindgen(js_name = initProfile)]
        fn init_profile() -> bool;
    }
    if !init_profile() {
        return;
    }
    let config = WASMLayerConfigBuilder::new()
        .set_report_logs_in_timings(false)
        .set_console_config(ConsoleConfig::NoReporting)
        .build();
    let _ = tracing_subscriber::registry()
        .with(WASMLayer::new(config).with_filter(filter_fn(spans_only)))
        .try_init();
}
