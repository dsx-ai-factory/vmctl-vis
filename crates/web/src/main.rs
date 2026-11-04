// SPDX-FileCopyrightText: Copyright (c) 2026 NVIDIA CORPORATION & AFFILIATES. All rights reserved.
// SPDX-License-Identifier: MIT

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("Use `trunk serve` to run vmctl-viz-web in a browser.");
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;
    console_error_panic_hook::set_once();
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window().unwrap().document().unwrap();
        let canvas = document
            .get_element_by_id("vmctl-canvas")
            .unwrap()
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .unwrap();
        match vmctl_viz_vis::web::start(canvas).await {
            Ok(()) => {
                document.get_element_by_id("loading").unwrap().remove();
            }
            Err(error) => {
                web_sys::console::error_1(&error);
                document.get_element_by_id("loading").unwrap().set_text_content(Some(
                    "Could not start the editor. Enable WebGL in your browser and reload. See the browser console for details.",
                ));
            }
        }
    });
}
