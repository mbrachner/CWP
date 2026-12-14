//! Pilot voices with the ElevenLabs text-to-speech API.
//!
//! Each pilot transmission is turned into speakable text (`voice::speakable`),
//! synthesised as 8 kHz μ-law (telephone quality, a sixth of 24 kHz PCM; the radio
//! filter cuts above 2.7 kHz anyway) in the voice of that aircraft, and given a
//! radio sound (`radio_effect`). The desktop build calls ElevenLabs directly
//! with the key from `ELEVENLABS_API_KEY`; the browser build goes through the
//! relay (`relay/`, routes `/speak` and `/voices`), which holds the key.

/// Low-latency English model; the relay uses the same settings. Unlike `eleven_flash_v2_5`
/// it reads phoneme tags (`with_pronunciations`); the multilingual model drops those words.
pub const MODEL: &str = "eleven_flash_v2";
/// Low-latency multilingual model, for the transmissions that are not in English.
pub const MULTILINGUAL_MODEL: &str = "eleven_flash_v2_5";
/// 8 kHz 8-bit G.711 μ-law: small to download; the relay asks for the same.
pub const OUTPUT_FORMAT: &str = "ulaw_8000";
const FORMAT_RATE: u32 = 8_000;
/// Rate the clips are processed and played at (`decode_clip` converts to it).
pub const RATE: u32 = 24_000;
/// A premade voice, used when the account's voice list cannot be read.
pub const FALLBACK_VOICE: &str = "JBFqnCBsd6RMkjVDRZzb";
/// Longest text sent for one transmission.
pub const MAX_TEXT: usize = 400;
/// Longest text of a transmission not in English (a scripted speech); the relay allows 1200.
pub const MAX_SPEECH: usize = 1200;
/// Speaking speed of a transmission not in English: unhurried.
pub const SPEECH_SPEED: f64 = 1.0;
/// Speaking speed asked of ElevenLabs: its maximum (the API accepts 0.7–1.2).
/// f64: as f32 it would be sent as 1.2000000476837158, which ElevenLabs rejects as above 1.2.
pub const SPEED: f64 = 1.2;
/// Pilots and controller talk faster still: playback tempo on top of `SPEED`, pitch kept (1.05 = 5 % faster).
pub const PLAYBACK_TEMPO: f32 = 1.05;

/// JSON body of a text-to-speech request; `lang` for a transmission not in English.
pub fn request_json(text: &str, lang: Option<&str>) -> serde_json::Value {
    let (model, code, speed) = match lang {
        Some(l) => (MULTILINGUAL_MODEL, l, SPEECH_SPEED),
        // Pilots talk quickly and evenly on the radio.
        None => (MODEL, "en", SPEED),
    };
    serde_json::json!({
        "text": text,
        "model_id": model,
        "language_code": code,
        "voice_settings": { "stability": 0.6, "similarity_boost": 0.75, "speed": speed },
    })
}

/// Voice ids from a `GET /v1/voices` response (or the relay's), in a stable order.
/// Premade and English voices are preferred, so the pilots sound like pilots.
pub fn parse_voices(json: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let list = v.get("voices").and_then(|l| l.as_array()).cloned().unwrap_or_default();
    let id = |x: &serde_json::Value| x.get("voice_id").and_then(|i| i.as_str()).map(str::to_string);
    let english = |x: &serde_json::Value| {
        let lang = x.pointer("/labels/language").and_then(|l| l.as_str()).unwrap_or("en");
        lang.is_empty() || lang.starts_with("en")
    };
    let premade = |x: &serde_json::Value| x.get("category").and_then(|c| c.as_str()) == Some("premade");
    let legacy = |x: &serde_json::Value| x.get("is_legacy").and_then(|l| l.as_bool()).unwrap_or(false);
    let mut ids: Vec<String> = list.iter().filter(|x| premade(x) && english(x) && !legacy(x)).filter_map(id).collect();
    if ids.is_empty() {
        ids = list.iter().filter_map(id).collect();
    }
    ids.sort();
    ids.dedup();
    ids
}

/// The voice of one aircraft: the same callsign always gets the same voice.
pub fn pick_voice<'a>(callsign: &str, voices: &'a [String]) -> &'a str {
    if voices.is_empty() {
        return FALLBACK_VOICE;
    }
    // FNV-1a
    let h = callsign.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    &voices[(h % voices.len() as u64) as usize]
}

/// Pilots of these airlines speak with the accent of the airline's country: voices from the
/// ElevenLabs voice library (native speakers reading English). ElevenLabs adds a library voice
/// to the account's voices the first time it is used; if it cannot be used (e.g. no free voice
/// slot), the pilot falls back to one of the account's premade voices.
pub const ACCENTS: &[(&str, &[&str], &[&str])] = &[
    // accent, airlines, voices
    ("Norwegian", &["NAX", "WIF", "NSZ"], &["xF681s0UeE04gsf0mVsJ", "nhvaqgRyAq6BmFs3WcdX", "uNsWM1StCcpydKYOjKyu"]),
    ("Scandinavian", &["SAS"], &["ISDDl0xPNLMD73L5PQj4", "xj6X4BCUsv9oxohm1E8o", "2z4pujvcLHrr5ilDhLnD"]),
    (
        "German",
        &["DLH", "EWG", "AUA", "SWR"],
        &["Jvf6TAXwMUVTSR20U0f9", "rE9Do9cqtRVOXi2fNKRD", "Seca2SXp7hIZ3wdrjhWc"],
    ),
    ("Dutch", &["KLM"], &["g5MYumTmZlFU9tYSmTp9", "8B6lPskx1bcErhNkFdqo"]),
    ("Finnish", &["FIN"], &["GdUwr3tVJwSb22ROvLCr", "3OArekHEkHv5XvmZirVD"]),
    ("French", &["AFR"], &["tNzBzSLJ9eF9PpvcnIms", "wEX5B9Qnok4EldiXyzxe"]),
    ("Spanish", &["IBE"], &["3xATW5paiEuC6JI5e3fg"]),
    ("Portuguese", &["TAP"], &["mJm5EpIPbgaWD68XVzoI"]),
    ("Irish", &["RYR"], &["GFyWqnwcF2mv6dWlo3u1", "UwtFVYnvYG6hxAbc4I6T"]),
    // British premade voices (George, Daniel, Alice, Lily)
    (
        "British",
        &["BAW", "EZY"],
        &["JBFqnCBsd6RMkjVDRZzb", "onwK4e9ZLuTAKqWW03F9", "Xb7hH8MSUJpSbSDYk0k2", "pFZP5JQG7iQjIQuC4Bku"],
    ),
];

/// The controller's voice, then a fallback: chosen for a brisk, flat delivery. Measured on the
/// same clearances at the same settings, Dennis (a Norwegian voice from the library, as at
/// Flesland and Gardermoen) speaks about 7 syllables a second with an even pitch; the premade
/// voice the controller had before (Bill, an advertisement voice) only 3.6-4.6, which sounded
/// slow and jolly. Eric (premade, about 6.5) is the fallback.
pub const CONTROLLER_VOICES: &[&str] = &["s2xtA7B2CTXPPlJzch1v", "cjVigY5qzO86Huf0OWal"];

/// The unknown station (Santa on the Bergen evening, who speaks Norwegian): Helge ("Natural,
/// Deep and Calm", a Norwegian library voice no pilot uses), then Øyvind ("Deep, Calm").
pub const UNKNOWN_STATION_VOICES: &[&str] = &["vUmLiNBm6MDcy1NUHaVr", "nhvaqgRyAq6BmFs3WcdX"];

/// Voices to try for a pilot, in order: the accent of the airline (if listed), then `pool`.
pub fn pilot_voices(callsign: &str, pool: &[String]) -> Vec<String> {
    if callsign == crate::sim::UNKNOWN_STATION {
        let mut out: Vec<String> = UNKNOWN_STATION_VOICES.iter().map(|v| v.to_string()).collect();
        out.extend(pool.first().cloned());
        return out;
    }
    let airline: String = callsign.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let mut out = Vec::new();
    if let Some((_, _, voices)) = ACCENTS.iter().find(|(_, airlines, _)| airlines.contains(&airline.as_str())) {
        let voices: Vec<String> = voices.iter().map(|v| v.to_string()).collect();
        out.push(pick_voice(callsign, &voices).to_string());
    }
    let fallback = pick_voice(callsign, pool).to_string();
    if !out.contains(&fallback) {
        out.push(fallback);
    }
    out
}

/// The pronunciation dictionary (`assets/pronunciation.json`): words and callsign words → ARPAbet.
pub struct Pronunciations {
    pub words: Vec<(String, String)>,
    /// Digits and spelling-alphabet letters, lower case: they join a callsign's tag.
    pub callsign_words: Vec<(String, String)>,
}

pub fn pronunciations() -> &'static Pronunciations {
    static DICT: std::sync::OnceLock<Pronunciations> = std::sync::OnceLock::new();
    DICT.get_or_init(|| {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../assets/pronunciation.json")).unwrap_or_default();
        let map = |key: &str| -> Vec<(String, String)> {
            let m = v.get(key).and_then(|w| w.as_object()).cloned().unwrap_or_default();
            m.into_iter().filter_map(|(k, v)| Some((k, v.as_str()?.to_string()))).collect()
        };
        Pronunciations { words: map("words"), callsign_words: map("callsign_words") }
    })
}

/// Send dictionary words as phoneme tags. A dictionary word followed by digits and letters
/// (a callsign: "Lufthansa four five two Kilo") becomes one tag, so the voice does not pause
/// inside it: `contact Flesland Ground` →
/// `contact <phoneme alphabet="cmu-arpabet" ph="F L EH1 S L AA0 N">Flesland</phoneme> Ground`.
pub fn with_pronunciations(text: &str) -> String {
    let dict = pronunciations();
    // Words and the text between them.
    let mut tokens: Vec<(bool, String)> = Vec::new();
    for c in text.chars() {
        let alpha = c.is_alphabetic();
        match tokens.last_mut() {
            Some((a, t)) if *a == alpha => t.push(c),
            _ => tokens.push((alpha, c.to_string())),
        }
    }
    let lookup = |list: &[(String, String)], w: &str| list.iter().find(|(k, _)| k == w).map(|(_, p)| p.clone());
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0;
    while i < tokens.len() {
        let (alpha, t) = &tokens[i];
        let Some(ph) = alpha.then(|| lookup(&dict.words, t)).flatten() else {
            out.push_str(t);
            i += 1;
            continue;
        };
        let (mut phones, mut shown, mut j) = (vec![ph], t.clone(), i + 1);
        // Take in following callsign words, separated by single spaces.
        while j + 1 < tokens.len() && tokens[j].1 == " " && tokens[j + 1].0 {
            let Some(p) = lookup(&dict.callsign_words, &tokens[j + 1].1.to_lowercase()) else { break };
            phones.push(p);
            shown = format!("{shown} {}", tokens[j + 1].1);
            j += 2;
        }
        out.push_str(&format!("<phoneme alphabet=\"cmu-arpabet\" ph=\"{}\">{shown}</phoneme>", phones.join(" ")));
        i = j;
    }
    out
}

/// G.711 μ-law bytes → samples in -1..1.
pub fn ulaw_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .iter()
        .map(|&b| {
            let u = !b;
            let t = ((((u & 0x0f) as i32) << 3) + 0x84) << ((u & 0x70) >> 4);
            let v = if u & 0x80 != 0 { 0x84 - t } else { t - 0x84 };
            v as f32 / 32768.0
        })
        .collect()
}

/// Linear interpolation to `factor` times the sample rate (the radio filter removes the images).
pub fn upsample(samples: &[f32], factor: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(samples.len() * factor);
    for (i, &a) in samples.iter().enumerate() {
        let b = samples.get(i + 1).copied().unwrap_or(a);
        out.extend((0..factor).map(|k| a + (b - a) * k as f32 / factor as f32));
    }
    out
}

/// A clip as ElevenLabs sends it (`OUTPUT_FORMAT`) → samples at `RATE`.
pub fn decode_clip(bytes: &[u8]) -> Vec<f32> {
    upsample(&ulaw_to_f32(bytes), (RATE / FORMAT_RATE) as usize)
}

/// Little-endian 16-bit PCM bytes → samples in -1..1.
pub fn pcm_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
}

/// Play `samples` faster (`tempo` > 1) without raising the pitch: WSOLA, i.e. overlap-add of
/// 30 ms windows taken from the input at `tempo` times the output hop, each shifted by up to
/// ±8 ms to where it best continues the previous window.
pub fn time_stretch(samples: &[f32], rate: u32, tempo: f32) -> Vec<f32> {
    let n = ((0.03 * rate as f32) as usize / 2) * 2;
    let hop = n / 2;
    let tol = (0.008 * rate as f32) as usize;
    if (tempo - 1.0).abs() < 1e-3 || samples.len() < n + 2 * tol {
        return samples.to_vec();
    }
    // Periodic Hann: windows at half overlap sum to one.
    let win: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
    let mut out = vec![0.0f32; (samples.len() as f32 / tempo) as usize + n];
    let mut prev: Option<usize> = None;
    let mut k = 0usize;
    loop {
        let nominal = (k as f32 * hop as f32 * tempo).round() as usize;
        if nominal + tol + n > samples.len() {
            break;
        }
        let start = match prev {
            None => nominal,
            Some(p) => {
                // The input that would naturally follow the previous window.
                let natural = (p + hop).min(samples.len() - hop);
                let lo = nominal.saturating_sub(tol);
                (lo..=nominal + tol)
                    .max_by(|&a, &b| {
                        let c = |s: usize| (0..hop).map(|i| samples[natural + i] * samples[s + i]).sum::<f32>();
                        c(a).total_cmp(&c(b))
                    })
                    .unwrap_or(nominal)
            }
        };
        let at = k * hop;
        for i in 0..n {
            out[at + i] += samples[start + i] * win[i];
        }
        prev = Some(start);
        k += 1;
    }
    out.truncate(k * hop + hop);
    out
}

/// Second-order IIR section (RBJ audio EQ cookbook).
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    fn new(b: [f32; 3], a0: f32, a: [f32; 2]) -> Self {
        Self { b: b.map(|v| v / a0), a: a.map(|v| v / a0), x: [0.0; 2], y: [0.0; 2] }
    }
    fn parts(f: f32, q: f32, rate: f32) -> (f32, f32) {
        let w = 2.0 * std::f32::consts::PI * f / rate;
        (w.cos(), w.sin() / (2.0 * q))
    }
    fn low_pass(f: f32, q: f32, rate: f32) -> Self {
        let (c, al) = Self::parts(f, q, rate);
        Self::new([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], 1.0 + al, [-2.0 * c, 1.0 - al])
    }
    fn high_pass(f: f32, q: f32, rate: f32) -> Self {
        let (c, al) = Self::parts(f, q, rate);
        Self::new([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], 1.0 + al, [-2.0 * c, 1.0 - al])
    }
    fn peak(f: f32, q: f32, gain_db: f32, rate: f32) -> Self {
        let (c, al) = Self::parts(f, q, rate);
        let g = 10f32.powf(gain_db / 40.0);
        Self::new([1.0 + al * g, -2.0 * c, 1.0 - al * g], 1.0 + al / g, [-2.0 * c, 1.0 - al / g])
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// A chain of sections: the narrow band of an aircraft VHF set.
fn radio_band(rate: f32) -> Vec<Biquad> {
    vec![
        Biquad::high_pass(350.0, 0.71, rate),
        Biquad::high_pass(350.0, 0.71, rate),
        Biquad::low_pass(2700.0, 0.71, rate),
        Biquad::low_pass(2700.0, 0.71, rate),
        Biquad::peak(1700.0, 1.0, 6.0, rate),
    ]
}

/// Make a clean voice sound like VHF radio: a carrier click, the voice squeezed into
/// 350–2700 Hz with a nasal mid boost, compressed and overdriven, slightly lo-fi, with
/// static and a little fading under it, and the squelch tail ("kshh") at the end.
pub fn radio_effect(samples: &[f32], rate: u32, seed: u64) -> Vec<f32> {
    let r = rate as f32;
    let mut rng = crate::geo::Rng::new(seed | 1);
    let mut band = radio_band(r);
    let mut out_band = radio_band(r);
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-3);
    let lead = (0.08 * r) as usize;
    let tail = (0.22 * r) as usize;
    let n = lead + samples.len() + tail;
    // Compressor envelope: fast attack, slow release.
    let (att, rel) = ((-1.0 / (0.004 * r)).exp(), (-1.0 / (0.12 * r)).exp());
    let mut env = 0.0f32;
    // Lo-fi: hold each value for `hold` samples (about 8 kHz) and round to coarse steps.
    let hold = ((r / 8000.0).round() as usize).max(1);
    let mut held = 0.0f32;
    // Slow random fading of the carrier.
    let (fade_hz, fade_phase) = (2.0 + rng.f32() * 2.0, rng.f32() * std::f32::consts::TAU);
    let mut noise_lp = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / r;
        let in_voice = i >= lead && i - lead < samples.len();
        let x = if in_voice { samples[i - lead] / peak } else { 0.0 };
        // Voice: band-limit, compress, overdrive.
        let v = band.iter_mut().fold(x, |v, f| f.run(v));
        env = if v.abs() > env { att * env + (1.0 - att) * v.abs() } else { rel * env + (1.0 - rel) * v.abs() };
        let gain = 0.5 / env.max(0.05);
        let v = (v * gain * 3.0).tanh();
        // Static: always there, louder when the voice pauses; a click at keying, then the squelch tail.
        let white = rng.f32() * 2.0 - 1.0;
        noise_lp = 0.6 * noise_lp + 0.4 * white;
        let static_level = if i < (0.015 * r) as usize {
            0.9
        } else if i >= lead + samples.len() {
            let k = (i - lead - samples.len()) as f32 / tail as f32;
            if k < 0.85 { 0.45 } else { 0.45 * (1.0 - k) / 0.15 }
        } else {
            0.06 + 0.06 * (1.0 - env.min(1.0))
        };
        let fade = 1.0 - 0.12 * (0.5 + 0.5 * (2.0 * std::f32::consts::PI * fade_hz * t + fade_phase).sin());
        let mixed = v * 0.75 * fade + noise_lp * static_level;
        if i % hold == 0 {
            held = (mixed * 48.0).round() / 48.0;
        }
        let y = out_band.iter_mut().fold(held, |v, f| f.run(v));
        out.push((y * 1.2).tanh() * 0.8);
    }
    out
}

/// The ElevenLabs key for the desktop build, from the environment.
#[cfg(not(target_arch = "wasm32"))]
pub const KEY_VAR: &str = "ELEVENLABS_API_KEY";

#[cfg(not(target_arch = "wasm32"))]
pub fn api_key() -> Result<String, String> {
    match std::env::var(KEY_VAR) {
        Ok(k) if !k.trim().is_empty() => Ok(k.trim().to_string()),
        _ => Err(format!("set {KEY_VAR} to your ElevenLabs key for pilot voices")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .into()
}

#[cfg(not(target_arch = "wasm32"))]
fn error_text(status: u16, body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let detail = v
        .pointer("/detail/message")
        .or_else(|| v.get("detail"))
        .or_else(|| v.get("error"))
        .and_then(|d| d.as_str())
        .unwrap_or(body);
    format!("voice service error {status}: {detail}")
}

/// The account's voices (desktop).
#[cfg(not(target_arch = "wasm32"))]
pub fn voices() -> Result<Vec<String>, String> {
    let key = api_key()?;
    let mut resp = agent()
        .get("https://api.elevenlabs.io/v1/voices")
        .header("xi-api-key", &key)
        .call()
        .map_err(|e| format!("voice service unreachable: {e}"))?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(error_text(status, &body));
    }
    Ok(parse_voices(&body))
}

/// Synthesise one transmission (desktop). Blocks until the audio is back.
#[cfg(not(target_arch = "wasm32"))]
pub fn synthesize(text: &str, voice: &str, lang: Option<&str>) -> Result<Vec<f32>, String> {
    let key = api_key()?;
    let url = format!("https://api.elevenlabs.io/v1/text-to-speech/{voice}?output_format={OUTPUT_FORMAT}");
    let mut resp = agent()
        .post(&url)
        .header("xi-api-key", &key)
        .send_json(request_json(text, lang))
        .map_err(|e| format!("voice service unreachable: {e}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(error_text(status, &body));
    }
    let bytes = resp.body_mut().with_config().limit(20_000_000).read_to_vec().map_err(|e| e.to_string())?;
    Ok(decode_clip(&bytes))
}

/// Browser build: `GET {relay}/voices` or `POST {relay}/speak`.
#[cfg(target_arch = "wasm32")]
async fn relay_fetch(relay: &str, password: &str, path: &str, body: Option<String>) -> Result<(u16, Vec<u8>), String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let js =
        |e: wasm_bindgen::JsValue| format!("relay unreachable: {}", e.as_string().unwrap_or_else(|| format!("{e:?}")));
    let headers = web_sys::Headers::new().map_err(js)?;
    headers.set("X-Relay-Password", password).map_err(js)?;
    let init = web_sys::RequestInit::new();
    init.set_headers(&headers);
    match body {
        Some(b) => {
            headers.set("Content-Type", "application/json").map_err(js)?;
            init.set_method("POST");
            init.set_body(&wasm_bindgen::JsValue::from_str(&b));
        }
        None => init.set_method("GET"),
    }
    let url = format!("{}{path}", relay.trim_end_matches('/'));
    let req = web_sys::Request::new_with_str_and_init(&url, &init).map_err(js)?;
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response =
        JsFuture::from(window.fetch_with_request(&req)).await.map_err(js)?.dyn_into().map_err(js)?;
    let status = resp.status();
    let buf = JsFuture::from(resp.array_buffer().map_err(js)?).await.map_err(js)?;
    Ok((status, js_sys::Uint8Array::new(&buf).to_vec()))
}

#[cfg(target_arch = "wasm32")]
fn relay_error(status: u16, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let detail = v.get("error").and_then(|d| d.as_str()).map(str::to_string).unwrap_or_else(|| text.to_string());
    format!("voice service error {status}: {detail}")
}

#[cfg(target_arch = "wasm32")]
pub async fn voices_via_relay(relay: &str, password: &str) -> Result<Vec<String>, String> {
    let (status, body) = relay_fetch(relay, password, "/voices", None).await?;
    if status != 200 {
        return Err(relay_error(status, &body));
    }
    Ok(parse_voices(&String::from_utf8_lossy(&body)))
}

#[cfg(target_arch = "wasm32")]
pub async fn synthesize_via_relay(
    relay: &str,
    password: &str,
    text: &str,
    voice: &str,
    lang: Option<&str>,
) -> Result<Vec<f32>, String> {
    let mut body = serde_json::json!({ "text": text, "voice_id": voice });
    if let Some(l) = lang {
        body["language"] = l.into();
    }
    let body = body.to_string();
    let (status, bytes) = relay_fetch(relay, password, "/speak", Some(body)).await?;
    if status != 200 {
        return Err(relay_error(status, &bytes));
    }
    Ok(decode_clip(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_and_selection() {
        let json = r#"{"voices":[
            {"voice_id":"zzz","category":"premade","labels":{"language":"en"}},
            {"voice_id":"aaa","category":"premade","labels":{"accent":"british"}},
            {"voice_id":"old","category":"premade","is_legacy":true},
            {"voice_id":"de1","category":"premade","labels":{"language":"de"}},
            {"voice_id":"mine","category":"cloned"}]}"#;
        let v = parse_voices(json);
        assert_eq!(v, vec!["aaa".to_string(), "zzz".to_string()]);
        assert_eq!(pick_voice("DLH452", &v), pick_voice("DLH452", &v));
        let all: std::collections::HashSet<_> =
            ["DLH452", "BAW45K", "SAS17", "KLM770", "EZY88I", "RYR755"].iter().map(|c| pick_voice(c, &v)).collect();
        assert_eq!(all.len(), 2, "callsigns spread over the voices");
        assert_eq!(pick_voice("DLH452", &[]), FALLBACK_VOICE);
        assert_eq!(parse_voices(r#"{"voices":[{"voice_id":"x","category":"cloned"}]}"#), vec!["x".to_string()]);
    }

    #[test]
    fn accents_and_pronunciations() {
        let pool = vec!["p1".to_string(), "p2".to_string()];
        let v = pilot_voices("DLH452", &pool);
        assert_eq!(v.len(), 2);
        assert!(ACCENTS[2].2.contains(&v[0].as_str()) && pool.contains(&v[1]));
        assert_eq!(pilot_voices("DLH452", &pool), v, "same voice every time");
        assert!(ACCENTS[0].2.contains(&pilot_voices("WIF12K", &pool)[0].as_str()));
        assert_eq!(pilot_voices("XYZ123", &pool).len(), 1);
        assert_eq!(pilot_voices("XYZ123", &[]), vec![FALLBACK_VOICE.to_string()]);

        let d = pronunciations();
        assert!(d.words.len() >= 10 && d.callsign_words.len() == 37);
        let tag = |ph: &str, w: &str| format!("<phoneme alphabet=\"cmu-arpabet\" ph=\"{ph}\">{w}</phoneme>");
        assert_eq!(
            with_pronunciations(
                "Lufthansa four five two Kilo, contact Flesland Ground one two one. Lufthansas, Bergenx."
            ),
            format!(
                "{}, contact {} Ground one two one. Lufthansas, Bergenx.",
                tag("L UH1 F T HH AA2 N Z AH0 F AO1 R F AY1 V T UW1 K IY1 L OW0", "Lufthansa four five two Kilo"),
                tag("F L EH1 S L AA0 N", "Flesland")
            )
        );
        assert_eq!(
            with_pronunciations("Cleared Bodø via OLDAS, Widerøe niner Xray."),
            format!(
                "Cleared {} via OLDAS, {}.",
                tag("B UW1 D ER0", "Bodø"),
                tag("V IY1 D EH0 R ER0 N AY1 N ER0 EH1 K S R EY2", "Widerøe niner Xray")
            )
        );
        // Every sound is one the model knows.
        let arpabet = [
            "AA", "AE", "AH", "AO", "AW", "AY", "B", "CH", "D", "DH", "EH", "ER", "EY", "F", "G", "HH", "IH", "IY",
            "JH", "K", "L", "M", "N", "NG", "OW", "OY", "P", "R", "S", "SH", "T", "TH", "UH", "UW", "V", "W", "Y", "Z",
            "ZH",
        ];
        for (_, p) in d.words.iter().chain(&d.callsign_words) {
            for ph in p.split(' ') {
                assert!(arpabet.contains(&ph.trim_end_matches(['0', '1', '2'])), "{ph} in {p}");
            }
        }
    }

    #[test]
    fn audio() {
        assert_eq!(pcm_to_f32(&[0x00, 0x40, 0x00, 0xc0]), vec![0.5, -0.5]);
        // μ-law: 0xff/0x7f are silence, 0x80/0x00 the loudest positive/negative values.
        let u = ulaw_to_f32(&[0xff, 0x7f, 0x80, 0x00]);
        assert_eq!(&u[..2], &[0.0, 0.0]);
        assert!((u[2] - 32124.0 / 32768.0).abs() < 1e-6 && (u[3] + 32124.0 / 32768.0).abs() < 1e-6);
        assert_eq!(upsample(&[0.0, 0.3], 3), vec![0.0, 0.1, 0.2, 0.3, 0.3, 0.3]);
        assert_eq!(decode_clip(&[0xff; 80]).len(), 240);
        let tone: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.2).sin()).collect();
        let out = radio_effect(&tone, RATE, 7);
        assert!(out.len() > tone.len());
        assert!(out.iter().all(|s| s.abs() <= 0.8 && s.is_finite()));
        assert!(out.iter().any(|s| s.abs() > 0.2));
        // Narrow band: a 100 Hz hum and an 8 kHz whistle are mostly removed, 1.5 kHz passes.
        let level = |f: f32| {
            let x: Vec<f32> = (0..(RATE as usize))
                .map(|i| (2.0 * std::f32::consts::PI * f * i as f32 / RATE as f32).sin() * 0.05)
                .collect();
            let mut band = radio_band(RATE as f32);
            let y: Vec<f32> = x.iter().map(|&v| band.iter_mut().fold(v, |v, b| b.run(v))).collect();
            y[y.len() / 2..].iter().fold(0.0f32, |m, v| m.max(v.abs()))
        };
        // Time stretch: 20 % shorter, same pitch (zero crossings per second unchanged).
        let tone: Vec<f32> =
            (0..RATE as usize).map(|i| (2.0 * std::f32::consts::PI * 200.0 * i as f32 / RATE as f32).sin()).collect();
        let fast = time_stretch(&tone, RATE, 1.2);
        let secs = fast.len() as f32 / RATE as f32;
        assert!((secs - 1.0 / 1.2).abs() < 0.03, "{secs}");
        let mid = &fast[fast.len() / 4..fast.len() * 3 / 4];
        let crossings = mid.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count() as f32;
        let hz = crossings / 2.0 / (mid.len() as f32 / RATE as f32);
        assert!((hz - 200.0).abs() < 10.0, "{hz} Hz");
        assert!(level(1500.0) > 0.05 && level(100.0) < 0.005 && level(8000.0) < 0.005);
        let body = request_json("Pushing back, Lufthansa four five two.", None);
        assert_eq!(body["model_id"], MODEL);
        assert!(body.to_string().contains(r#""speed":1.2,"#) || body.to_string().contains(r#""speed":1.2}"#));
        assert_eq!(body["text"], "Pushing back, Lufthansa four five two.");
    }
}
