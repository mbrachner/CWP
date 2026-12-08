//! Speech to text with the AssemblyAI synchronous transcription API.
//!
//! One request per transmission: the recorded clip goes up as a WAV file
//! together with the context from `voice::context`, the transcript comes back
//! in the response. The desktop build calls AssemblyAI directly; the browser
//! build sends the same request to the relay in `relay/`, which adds the key.

use crate::voice::SttContext;

/// Sample rate of the clips sent for transcription.
pub const RATE: u32 = 16_000;

/// Environment variable holding the AssemblyAI key for the desktop build (the
/// same name as the GitHub secret the relay is deployed with).
#[cfg(not(target_arch = "wasm32"))]
pub const KEY_VAR: &str = "ASSEMBLYAI_API_KEY";

/// The AssemblyAI key, read from the environment when it is needed.
#[cfg(not(target_arch = "wasm32"))]
pub fn api_key() -> Result<String, String> {
    match std::env::var(KEY_VAR) {
        Ok(k) if !k.trim().is_empty() => Ok(k.trim().to_string()),
        _ => Err(format!("set {KEY_VAR} to your AssemblyAI key to use voice")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub const ENDPOINT: &str = "https://sync.assemblyai.com/v1/transcribe/live";
#[cfg(not(target_arch = "wasm32"))]
pub const MODEL: &str = "universal-3-5-pro";

/// Linear-interpolation resampling (speech only needs to be intelligible).
pub fn resample(src: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || src.is_empty() || from == 0 {
        return src.to_vec();
    }
    let n = (src.len() as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let k = x as usize;
            let f = (x - k as f64) as f32;
            let a = src[k.min(src.len() - 1)];
            let b = src[(k + 1).min(src.len() - 1)];
            a + (b - a) * f
        })
        .collect()
}

/// Float samples at `rate` → 16 kHz 16-bit samples.
pub fn to_pcm16(src: &[f32], rate: u32) -> Vec<i16> {
    resample(src, rate, RATE).into_iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
}

/// Mono 16-bit PCM as a WAV file.
pub fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes()); // byte rate
    b.extend_from_slice(&2u16.to_le_bytes()); // block align
    b.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// The `config` part of the request.
pub fn config_json(ctx: &SttContext) -> serde_json::Value {
    let mut c = serde_json::json!({});
    if !ctx.prompt.is_empty() {
        c["prompt"] = ctx.prompt.clone().into();
    } else {
        c["language_codes"] = serde_json::json!(["en"]);
    }
    if !ctx.keyterms.is_empty() {
        c["keyterms_prompt"] = ctx.keyterms.clone().into();
    }
    if !ctx.conversation.is_empty() {
        c["conversation_context"] = ctx.conversation.clone().into();
    }
    c
}

/// multipart/form-data body: the `config` JSON part, then the `audio` part.
pub fn multipart(boundary: &str, config: &serde_json::Value, wav: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(wav.len() + 4096);
    b.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"config\"\r\n\
             Content-Type: application/json\r\n\r\n{config}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"transmission.wav\"\r\n\
             Content-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    b.extend_from_slice(wav);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    b
}

/// A multipart boundary that does not occur in the body.
fn boundary(wav: &[u8]) -> String {
    let mut seed = wav.len() as u64 ^ 0x9e37_79b9_7f4a_7c15;
    loop {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let b = format!("cwp-boundary-{seed:016x}");
        if !wav.windows(b.len()).any(|w| w == b.as_bytes()) {
            return b;
        }
    }
}

/// Read a transcription response (from AssemblyAI or the relay).
pub fn parse_response(status: u16, text: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or(serde_json::Value::Null);
    if status != 200 {
        let detail = ["detail", "message", "error", "title"]
            .iter()
            .find_map(|k| v.get(k).and_then(|x| x.as_str()))
            .unwrap_or(text);
        return Err(format!("speech service error {status}: {detail}"));
    }
    v.get("text").and_then(|t| t.as_str()).map(str::to_string).ok_or_else(|| "speech service: no text".into())
}

/// Transcribe one clip. Blocks until the transcript is back (or 30 s pass).
#[cfg(not(target_arch = "wasm32"))]
pub fn transcribe(wav: &[u8], ctx: &SttContext) -> Result<String, String> {
    use std::time::Duration;
    let key = api_key()?;
    let boundary = boundary(wav);
    let body = multipart(&boundary, &config_json(ctx), wav);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut resp = agent
        .post(ENDPOINT)
        .header("authorization", &key)
        .header("X-AAI-Model", MODEL)
        .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
        .send(&body[..])
        .map_err(|e| format!("speech service unreachable: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().map_err(|e| format!("speech service: {e}"))?;
    parse_response(status, &text)
}

/// Browser build: send the request to the relay, which adds the API key.
/// `password` is the relay's shared password (`X-Relay-Password`).
#[cfg(target_arch = "wasm32")]
pub async fn transcribe_via_relay(relay: &str, password: &str, wav: &[u8], ctx: &SttContext) -> Result<String, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let js =
        |e: wasm_bindgen::JsValue| format!("relay unreachable: {}", e.as_string().unwrap_or_else(|| format!("{e:?}")));
    let boundary = boundary(wav);
    let body = multipart(&boundary, &config_json(ctx), wav);
    let headers = web_sys::Headers::new().map_err(js)?;
    headers.set("Content-Type", &format!("multipart/form-data; boundary={boundary}")).map_err(js)?;
    headers.set("X-Relay-Password", password).map_err(js)?;
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    init.set_headers(&headers);
    init.set_body(&js_sys::Uint8Array::from(&body[..]));
    let url = format!("{}/transcribe", relay.trim_end_matches('/'));
    let req = web_sys::Request::new_with_str_and_init(&url, &init).map_err(js)?;
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response =
        JsFuture::from(window.fetch_with_request(&req)).await.map_err(js)?.dyn_into().map_err(js)?;
    let status = resp.status();
    let text = JsFuture::from(resp.text().map_err(js)?).await.map_err(js)?.as_string().unwrap_or_default();
    parse_response(status, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header() {
        let w = wav(&[0, 1, -1], 16_000);
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 6);
    }

    #[test]
    fn errors_and_resampling() {
        assert_eq!(parse_response(200, r#"{"text":"Lufthansa 452"}"#), Ok("Lufthansa 452".into()));
        assert_eq!(
            parse_response(401, r#"{"error":"wrong relay password"}"#).unwrap_err(),
            "speech service error 401: wrong relay password"
        );
        assert_eq!(resample(&[0.0; 48_000], 48_000, RATE).len(), 16_000);
        assert_eq!(to_pcm16(&[2.0, -1.0], RATE), vec![32767, -32767]);
    }

    #[test]
    fn request_body() {
        let ctx = SttContext {
            prompt: "Tower".into(),
            keyterms: vec!["Lufthansa 452".into()],
            conversation: vec!["Lufthansa 452, ready".into()],
        };
        let cfg = config_json(&ctx);
        assert_eq!(cfg["keyterms_prompt"][0], "Lufthansa 452");
        assert!(cfg.get("language_codes").is_none());
        let body = multipart("XX", &cfg, b"RIFFdata");
        let s = String::from_utf8_lossy(&body);
        assert!(s.starts_with("--XX\r\nContent-Disposition: form-data; name=\"config\""));
        assert!(s.find("name=\"config\"").unwrap() < s.find("name=\"audio\"").unwrap());
        assert!(s.ends_with("RIFFdata\r\n--XX--\r\n"));
    }
}
