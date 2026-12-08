//! Tower controller working position (CWP) with built-in traffic simulator.
//!
//! Usage: `cwp [path/to/airport.json]` — without an argument the demo airport is loaded.

mod ui;

use cwp::airport::Airport;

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
