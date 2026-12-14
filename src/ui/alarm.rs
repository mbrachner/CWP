//! Audible warning for ALARM alerts (EUROCONTROL SMAS specification: "Distinctive audible
//! warnings accompany the display of ALARM alerts ... There must be a means to allow the Actor
//! to stop the audible warning"): a two-tone chime every 1.5 s while an ALARM that has not been
//! silenced in the alert window is active.

#[cfg(not(target_arch = "wasm32"))]
use super::speaker::Speaker;
#[cfg(target_arch = "wasm32")]
use super::speaker_web::Speaker;

const RATE: u32 = 24_000;
const PERIOD: f64 = 1.5;

#[derive(Default)]
pub struct AlarmSound {
    speaker: Option<Speaker>,
    /// The audio output could not be opened; stay quiet instead of retrying every frame.
    failed: bool,
    next: f64,
}

impl AlarmSound {
    /// Call every frame: `active` = an unsilenced ALARM is showing; `now` in seconds.
    pub fn update(&mut self, active: bool, now: f64) {
        if !active || self.failed || now < self.next {
            return;
        }
        if self.speaker.is_none() {
            match Speaker::new() {
                Ok(s) => self.speaker = Some(s),
                Err(_) => {
                    self.failed = true;
                    return;
                }
            }
        }
        if let Some(s) = &mut self.speaker {
            s.play(&chime(), RATE);
        }
        self.next = now + PERIOD;
    }
}

/// High-low chime, 0.45 s.
fn chime() -> Vec<f32> {
    let tone = |f: f32, secs: f32| -> Vec<f32> {
        let n = (secs * RATE as f32) as usize;
        let fade = (0.006 * RATE as f32) as usize;
        (0..n)
            .map(|i| {
                let env = (i.min(n - 1 - i) as f32 / fade as f32).min(1.0);
                0.25 * env * (2.0 * std::f32::consts::PI * f * i as f32 / RATE as f32).sin()
            })
            .collect()
    };
    let mut s = tone(1050.0, 0.18);
    s.extend(std::iter::repeat_n(0.0, (0.06 * RATE as f32) as usize));
    s.extend(tone(780.0, 0.18));
    s
}
