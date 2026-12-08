//! Core of the tower controller working position: airport model, traffic simulation
//! and command parsing. The GUI lives in the binary (`src/main.rs`, `src/ui`).

pub mod airport;
pub mod command;
pub mod geo;
pub mod sim;
#[cfg(not(target_arch = "wasm32"))]
pub mod stt;
pub mod voice;
