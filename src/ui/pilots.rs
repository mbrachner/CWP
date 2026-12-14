//! Pilot voices: every pilot transmission in the radio log is synthesised with
//! ElevenLabs and played in order, one voice per aircraft (with the accent of the
//! airline's country where `tts::ACCENTS` lists one). Controller instructions
//! given by clicking (strip buttons, radar menu, F-keys) are spoken too, in the
//! controller voice (`tts::CONTROLLER_VOICES`); spoken (PTT) and typed ones are not.

#[cfg(not(target_arch = "wasm32"))]
use super::speaker::Speaker;
#[cfg(target_arch = "wasm32")]
use super::speaker_web::Speaker;
use cwp::sim::{Sim, Who};
use cwp::{tts, voice};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

type Slot<T> = Arc<Mutex<Option<Result<T, String>>>>;
/// Voices ElevenLabs refused (e.g. a library voice without a free voice slot): not tried again.
type Refused = Arc<Mutex<HashSet<String>>>;

/// At most this many transmissions waiting to be spoken; later ones are skipped.
const MAX_QUEUE: usize = 4;

/// Where requests go: ElevenLabs directly (desktop) or the relay (browser).
pub struct Conn {
    #[cfg(target_arch = "wasm32")]
    pub url: String,
    #[cfg(target_arch = "wasm32")]
    pub password: String,
}

impl Conn {
    #[cfg(not(target_arch = "wasm32"))]
    fn check(&self) -> Result<(), String> {
        tts::api_key().map(|_| ())
    }

    #[cfg(target_arch = "wasm32")]
    fn check(&self) -> Result<(), String> {
        if self.url.trim().is_empty() || self.password.is_empty() {
            Err("set the voice relay (⚙ next to PTT) for pilot voices".into())
        } else {
            Ok(())
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn voices(&self, slot: Slot<Vec<String>>) {
        std::thread::spawn(move || fill(&slot, tts::voices()));
    }

    /// Speak `text` in the first of `voices` that works.
    #[cfg(not(target_arch = "wasm32"))]
    fn speak(&self, text: String, lang: Option<String>, voices: Vec<String>, refused: Refused, slot: Slot<Vec<f32>>) {
        std::thread::spawn(move || {
            let mut last = Err("no voice".to_string());
            for (i, v) in voices.iter().enumerate() {
                last = tts::synthesize(&text, v, lang.as_deref());
                if !retry_with_next(&last, i, &voices, &refused) {
                    break;
                }
            }
            fill(&slot, last)
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn voices(&self, slot: Slot<Vec<String>>) {
        let (url, pw) = (self.url.clone(), self.password.clone());
        wasm_bindgen_futures::spawn_local(async move { fill(&slot, tts::voices_via_relay(&url, &pw).await) });
    }

    #[cfg(target_arch = "wasm32")]
    fn speak(&self, text: String, lang: Option<String>, voices: Vec<String>, refused: Refused, slot: Slot<Vec<f32>>) {
        let (url, pw) = (self.url.clone(), self.password.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let mut last = Err("no voice".to_string());
            for (i, v) in voices.iter().enumerate() {
                last = tts::synthesize_via_relay(&url, &pw, &text, v, lang.as_deref()).await;
                if !retry_with_next(&last, i, &voices, &refused) {
                    break;
                }
            }
            fill(&slot, last)
        });
    }
}

/// After a failed request: remember the voice and say whether to try the next one.
fn retry_with_next<T>(result: &Result<T, String>, i: usize, voices: &[String], refused: &Refused) -> bool {
    match result {
        Ok(_) => false,
        Err(e) if is_auth_error(e) || i + 1 >= voices.len() => false,
        Err(_) => {
            if let Ok(mut r) = refused.lock() {
                r.insert(voices[i].clone());
            }
            true
        }
    }
}

fn fill<T>(slot: &Slot<T>, value: Result<T, String>) {
    if let Ok(mut s) = slot.lock() {
        *s = Some(value);
    }
}

fn take<T>(slot: &Slot<T>) -> Option<Result<T, String>> {
    slot.lock().ok()?.take()
}

fn done<T>(slot: &Slot<T>) -> bool {
    slot.lock().map(|s| s.is_some()).unwrap_or(true)
}

#[derive(Default)]
pub struct PilotVoices {
    pub enabled: bool,
    /// Last problem, shown under the command line.
    pub status: Option<String>,
    voices: Option<Vec<String>>,
    voices_slot: Option<Slot<Vec<String>>>,
    /// Log entries already handled.
    seen: usize,
    /// Log indices of controller transmissions to speak (clicked instructions).
    atc: Vec<usize>,
    refused: Refused,
    queue: VecDeque<Slot<Vec<f32>>>,
    speaker: Option<Speaker>,
    clips: u64,
}

impl PilotVoices {
    pub fn new(enabled: bool, sim: &Sim) -> Self {
        Self { enabled, seen: sim.log.len(), ..Default::default() }
    }

    /// Start or stop speaking; nothing said before this is spoken.
    pub fn set_enabled(&mut self, on: bool, sim: &Sim) {
        self.enabled = on;
        self.status = None;
        self.seen = sim.log.len();
        self.queue.clear();
        self.atc.clear();
    }

    /// Speak the controller transmissions logged at `from..` (an instruction given by clicking).
    pub fn speak_atc_from(&mut self, from: usize, sim: &Sim) {
        if self.enabled {
            self.atc.extend((from..sim.log.len()).filter(|&i| matches!(sim.log[i].who, Who::Atc)));
        }
    }

    /// Call every frame. `transmitting`: the controller is talking, so wait.
    pub fn update(&mut self, sim: &Sim, transmitting: bool, conn: &Conn) {
        let len = sim.log.len();
        if !self.enabled {
            self.seen = len;
            self.queue.clear();
            self.atc.clear();
            return;
        }
        if self.seen > len {
            // a new airport resets the log
            self.seen = len;
            self.atc.clear();
        }
        if let Err(e) = conn.check() {
            self.status = Some(e);
            self.enabled = false;
            return;
        }

        // The account's voices, once. Until they are known, hold the transmissions.
        if self.voices.is_none() {
            match &self.voices_slot {
                None => {
                    let slot: Slot<Vec<String>> = Default::default();
                    conn.voices(slot.clone());
                    self.voices_slot = Some(slot);
                    return;
                }
                Some(slot) => match take(slot) {
                    None => return,
                    Some(Ok(v)) => self.voices = Some(v),
                    Some(Err(e)) => {
                        if is_auth_error(&e) {
                            self.status = Some(e);
                            self.enabled = false;
                            self.voices_slot = None;
                            return;
                        }
                        // Cannot list voices (e.g. a key without that permission): one voice for all.
                        self.status = Some(format!("{e} (using one voice for all pilots)"));
                        self.voices = Some(Vec::new());
                    }
                },
            }
        }
        let voices = self.voices.as_deref().unwrap_or_default();

        for (i, e) in sim.log.iter().enumerate().skip(self.seen) {
            let mut voices = match &e.who {
                Who::Pilot(cs) => tts::pilot_voices(cs, voices),
                Who::Atc if self.atc.contains(&i) => tts::CONTROLLER_VOICES.iter().map(|v| v.to_string()).collect(),
                _ => continue,
            };
            if let Ok(r) = self.refused.lock() {
                let usable: Vec<String> = voices.iter().filter(|v| !r.contains(*v)).cloned().collect();
                if !usable.is_empty() {
                    voices = usable;
                }
            }
            if self.queue.len() >= MAX_QUEUE {
                continue; // falling behind: skip rather than talk minutes late
            }
            // English radio phraseology is made speakable; a speech in another language is read as written.
            let (mut text, max) = match e.lang {
                None => (voice::speakable(&e.text), tts::MAX_TEXT),
                Some(_) => (e.text.clone(), tts::MAX_SPEECH),
            };
            text.truncate(text.char_indices().nth(max).map(|(i, _)| i).unwrap_or(text.len()));
            if e.lang.is_none() {
                text = tts::with_pronunciations(&text);
            }
            let slot: Slot<Vec<f32>> = Default::default();
            conn.speak(text, e.lang.clone(), voices, self.refused.clone(), slot.clone());
            self.queue.push_back(slot);
        }
        self.seen = len;
        self.atc.clear();

        // Play in order, one at a time, never over the controller.
        if transmitting || self.speaker.as_ref().is_some_and(Speaker::busy) {
            return;
        }
        while self.queue.front().is_some_and(done) {
            let slot = self.queue.pop_front().unwrap();
            match take(&slot) {
                Some(Ok(samples)) => {
                    if self.speaker.is_none() {
                        match Speaker::new() {
                            Ok(s) => self.speaker = Some(s),
                            Err(e) => {
                                self.status = Some(e);
                                self.enabled = false;
                                return;
                            }
                        }
                    }
                    self.clips += 1;
                    let fast = tts::time_stretch(&samples, tts::RATE, tts::PLAYBACK_TEMPO);
                    let radio = tts::radio_effect(&fast, tts::RATE, self.clips);
                    if let Some(s) = &mut self.speaker {
                        s.play(&radio, tts::RATE);
                    }
                    self.status = None;
                    return;
                }
                Some(Err(e)) => {
                    if is_auth_error(&e) {
                        self.enabled = false;
                        self.queue.clear();
                    }
                    self.status = Some(e);
                }
                None => {}
            }
        }
    }
}

fn is_auth_error(e: &str) -> bool {
    e.contains("error 401") || e.contains("error 403")
}
