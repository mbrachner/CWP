//! Core of the tower controller working position: airport model, traffic simulation
//! and command parsing. The GUI lives in the binary (`src/main.rs`, `src/ui`).

pub mod airport;
pub mod command;
pub mod geo;
pub mod scenario;
pub mod sim;
pub mod stt;
pub mod tts;
pub mod voice;
