//! Tower controller working position (CWP) with built-in traffic simulator.
//!
//! Native: `cwp [path/to/airport.json]` — without an argument the first built-in airport is loaded.
//! Web: built with `scripts/build-web.sh`; built-in airports are chosen in the top bar.

mod ui;

use cwp::airport::Airport;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let (airport, builtin) = match std::env::args().nth(1) {
        Some(path) => {
            let json = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
            (Airport::from_json(&json).unwrap_or_else(|e| panic!("invalid airport file {path}: {e}")), None)
        }
        None => (Airport::from_json(Airport::BUILTIN[0].1).expect("built-in airport is valid"), Some(0)),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1600.0, 950.0])
            .with_min_inner_size([1000.0, 600.0])
            .with_title(format!("CWP — {} Tower", airport.icao)),
        ..Default::default()
    };
    eframe::run_native(
        "cwp",
        options,
        Box::new(move |cc| {
            let app = ui::CwpApp::new(cc, airport);
            Ok(Box::new(match builtin {
                Some(i) => app.with_builtin(i),
                None => app,
            }))
        }),
    )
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
                Box::new(|cc| {
                    let ap = Airport::from_json(Airport::BUILTIN[0].1).expect("built-in airport is valid");
                    Ok(Box::new(ui::CwpApp::new(cc, ap).with_builtin(0)))
                }),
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
