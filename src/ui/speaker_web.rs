//! Audio output for pilot voices (browser, Web Audio). Clips are scheduled
//! back to back on one AudioContext.

use wasm_bindgen::JsCast;
use web_sys::AudioContext;

pub struct Speaker {
    ctx: AudioContext,
    /// Context time at which the last scheduled clip ends.
    end: f64,
}

impl Speaker {
    pub fn new() -> Result<Self, String> {
        let ctx = AudioContext::new().map_err(|e| format!("audio output: {e:?}"))?;
        Ok(Self { ctx, end: 0.0 })
    }

    pub fn play(&mut self, samples: &[f32], rate: u32) {
        if samples.is_empty() {
            return;
        }
        // Browsers start audio suspended until the page has been interacted with.
        let _ = self.ctx.resume();
        let Ok(buf) = self.ctx.create_buffer(1, samples.len() as u32, rate as f32) else { return };
        if buf.copy_to_channel(samples, 0).is_err() {
            return;
        }
        let Ok(src) = self.ctx.create_buffer_source() else { return };
        src.set_buffer(Some(&buf));
        if src.connect_with_audio_node(&self.ctx.destination()).is_err() {
            return;
        }
        let start = self.ctx.current_time().max(self.end);
        if src.unchecked_ref::<web_sys::AudioScheduledSourceNode>().start_with_when(start).is_ok() {
            self.end = start + samples.len() as f64 / rate as f64;
        }
    }

    pub fn busy(&self) -> bool {
        self.ctx.current_time() < self.end
    }
}
