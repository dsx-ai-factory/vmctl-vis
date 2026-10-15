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
    let Some(path) = std::env::var_os("VMCTL_VIZ_TRACE") else {
        return Ok(None);
    };
    let file = std::fs::File::create(path)?;
    let (layer, guard) = tracing_chrome::ChromeLayerBuilder::new()
        .writer(file)
        .include_args(true)
        .build();
    tracing_subscriber::registry()
        .with(layer.with_filter(filter_fn(spans_only)))
        .try_init()?;
    Ok(Some(guard))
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
