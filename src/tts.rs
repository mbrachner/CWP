//! Pilot voices with the ElevenLabs text-to-speech API.
//!
//! Each pilot transmission is turned into speakable text (`voice::speakable`),
//! synthesised as 24 kHz 16-bit PCM in the voice of that aircraft, and given a
//! radio sound (`radio_effect`). The desktop build calls ElevenLabs directly
//! with the key from `ELEVENLABS_API_KEY`; the browser build goes through the
//! relay (`relay/`, routes `/speak` and `/voices`), which holds the key.

/// Low-latency model; the relay uses the same settings.
pub const MODEL: &str = "eleven_flash_v2_5";
pub const OUTPUT_FORMAT: &str = "pcm_24000";
pub const RATE: u32 = 24_000;
/// A premade voice, used when the account's voice list cannot be read.
pub const FALLBACK_VOICE: &str = "JBFqnCBsd6RMkjVDRZzb";
/// Longest text sent for one transmission.
pub const MAX_TEXT: usize = 400;

/// JSON body of a text-to-speech request.
pub fn request_json(text: &str) -> serde_json::Value {
    serde_json::json!({
        "text": text,
        "model_id": MODEL,
        "language_code": "en",
        // Pilots talk quickly and evenly on the radio.
        "voice_settings": { "stability": 0.6, "similarity_boost": 0.75, "speed": 1.1 },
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

/// Little-endian 16-bit PCM bytes → samples in -1..1.
pub fn pcm_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
}

/// Make a clean voice sound like VHF radio: band-limited to 300–3000 Hz,
/// slightly overdriven, with a little hiss and a squelch burst at the end.
pub fn radio_effect(samples: &[f32], rate: u32, seed: u64) -> Vec<f32> {
    let rate = rate as f32;
    let a_hp = (-2.0 * std::f32::consts::PI * 300.0 / rate).exp();
    let a_lp = (-2.0 * std::f32::consts::PI * 3000.0 / rate).exp();
    let mut rng = crate::geo::Rng::new(seed | 1);
    let (mut hp_y, mut hp_x, mut lp1, mut lp2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut filter = |x: f32| {
        // one-pole high-pass, then two one-pole low-passes
        hp_y = a_hp * (hp_y + x - hp_x);
        hp_x = x;
        lp1 = (1.0 - a_lp) * hp_y + a_lp * lp1;
        lp2 = (1.0 - a_lp) * lp1 + a_lp * lp2;
        lp2
    };
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-3);
    let lead = (0.06 * rate) as usize;
    let tail = (0.12 * rate) as usize;
    let mut out = Vec::with_capacity(samples.len() + lead + tail);
    for i in 0..lead + samples.len() + tail {
        let voice = if i >= lead && i - lead < samples.len() { samples[i - lead] / peak } else { 0.0 };
        let hiss = (rng.f32() - 0.5) * if i >= lead + samples.len() { 0.5 } else { 0.03 };
        let y = filter(voice * 1.8 + hiss);
        out.push(y.tanh() * 0.8);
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
pub fn synthesize(text: &str, voice: &str) -> Result<Vec<f32>, String> {
    let key = api_key()?;
    let url = format!("https://api.elevenlabs.io/v1/text-to-speech/{voice}?output_format={OUTPUT_FORMAT}");
    let mut resp = agent()
        .post(&url)
        .header("xi-api-key", &key)
        .send_json(request_json(text))
        .map_err(|e| format!("voice service unreachable: {e}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(error_text(status, &body));
    }
    let bytes = resp.body_mut().with_config().limit(20_000_000).read_to_vec().map_err(|e| e.to_string())?;
    Ok(pcm_to_f32(&bytes))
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
pub async fn synthesize_via_relay(relay: &str, password: &str, text: &str, voice: &str) -> Result<Vec<f32>, String> {
    let body = serde_json::json!({ "text": text, "voice_id": voice }).to_string();
    let (status, bytes) = relay_fetch(relay, password, "/speak", Some(body)).await?;
    if status != 200 {
        return Err(relay_error(status, &bytes));
    }
    Ok(pcm_to_f32(&bytes))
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
    fn audio() {
        assert_eq!(pcm_to_f32(&[0x00, 0x40, 0x00, 0xc0]), vec![0.5, -0.5]);
        let tone: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.2).sin()).collect();
        let out = radio_effect(&tone, RATE, 7);
        assert!(out.len() > tone.len());
        assert!(out.iter().all(|s| s.abs() <= 0.8 && s.is_finite()));
        assert!(out.iter().any(|s| s.abs() > 0.2));
        let body = request_json("Pushing back, Lufthansa four five two.");
        assert_eq!(body["model_id"], MODEL);
        assert_eq!(body["text"], "Pushing back, Lufthansa four five two.");
    }
}
