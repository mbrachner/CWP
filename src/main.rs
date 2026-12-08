//! Tower controller working position (CWP) with built-in traffic simulator.
//!
//! Native: `cwp [path/to/airport.json]` — without an argument the demo airport is loaded.
//! Web: built with `scripts/build-web.sh`, runs the demo airport in a browser canvas.

mod ui;

use cwp::airport::Airport;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let airport = match std::env::args().nth(1) {
        Some(path) => {
            let json = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
            Airport::from_json(&json).unwrap_or_else(|e| panic!("invalid airport file {path}: {e}"))
        }
        None => Airport::demo(),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1600.0, 950.0])
            .with_min_inner_size([1000.0, 600.0])
            .with_title(format!("CWP — {} Tower", airport.icao)),
        ..Default::default()
    };
    eframe::run_native("cwp", options, Box::new(|cc| Ok(Box::new(ui::CwpApp::new(cc, airport)))))
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast;

    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window().expect("no window").document().expect("no document");
        let canvas = document
            .get_element_by_id("cwp_canvas")
            .expect("missing #cwp_canvas")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("#cwp_canvas is not a canvas");
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(ui::CwpApp::new(cc, Airport::demo())))),
            )
            .await;
        if let Some(status) = document.get_element_by_id("status") {
            match result {
                Ok(()) => status.remove(),
                Err(e) => status.set_text_content(Some(&format!("CWP failed to start: {e:?}"))),
            }
        }
    });
}
