//! Speech to text with the AssemblyAI synchronous transcription API.
//!
//! One blocking HTTPS request per transmission: the recorded clip goes up as a
//! WAV file together with the context from `voice::context`, the transcript
//! comes back in the response. Native builds only.

use crate::voice::SttContext;
use std::time::Duration;

// NOTE: the key is in the source because the repository is private.
// Remove it (or rotate it) before the repository or a build is made public.
pub const API_KEY: &str = "464c4da0e64642b5b0e93384343af3c8";
pub const ENDPOINT: &str = "https://sync.assemblyai.com/v1/transcribe/live";
pub const MODEL: &str = "universal-3-5-pro";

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

/// Transcribe one clip. Blocks until the transcript is back (or 30 s pass).
pub fn transcribe(wav: &[u8], ctx: &SttContext) -> Result<String, String> {
    let boundary = format!("cwp-{:016x}", wav.len() as u64 ^ 0x9e37_79b9_7f4a_7c15);
    let body = multipart(&boundary, &config_json(ctx), wav);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut resp = agent
        .post(ENDPOINT)
        .header("authorization", API_KEY)
        .header("X-AAI-Model", MODEL)
        .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
        .send(&body[..])
        .map_err(|e| format!("speech service unreachable: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().map_err(|e| format!("speech service: {e}"))?;
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    if status != 200 {
        let detail = ["detail", "message", "error", "title"]
            .iter()
            .find_map(|k| v.get(k).and_then(|x| x.as_str()))
            .unwrap_or(text.as_str());
        return Err(format!("speech service error {status}: {detail}"));
    }
    v.get("text").and_then(|t| t.as_str()).map(str::to_string).ok_or_else(|| "speech service: no text".into())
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
