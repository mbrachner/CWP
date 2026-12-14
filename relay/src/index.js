// CWP voice relay: a Cloudflare Worker between the browser version of CWP and
// the speech services, so the page never holds an API key.
//
//   POST /transcribe  controller speech → text (AssemblyAI synchronous API). The page
//                     sends the multipart request (config + WAV) it would send to AssemblyAI.
//   POST /speak       pilot text → speech (ElevenLabs), body {"text", "voice_id"};
//                     answers 8 kHz G.711 mu-law (ulaw_8000).
//   GET  /voices      the ElevenLabs voices to choose pilot voices from.
//
// Every route checks the page origin and the shared password, then adds the key.
//
// Secrets (wrangler secret put / the deploy workflow):
//   ASSEMBLYAI_API_KEY  the AssemblyAI key
//   ELEVENLABS_API_KEY  the ElevenLabs key
//   RELAY_PASSWORD      shared password the page sends as X-Relay-Password
// Variables (wrangler.toml):
//   ALLOWED_ORIGINS     comma-separated page origins allowed to call the relay

const ENDPOINT = "https://sync.assemblyai.com/v1/transcribe/live";
const MODEL = "universal-3-5-pro";
// About 70 s of 16 kHz 16-bit mono audio, plus the context.
const MAX_BYTES = 2_500_000;
// Text to speech: the same settings as src/tts.rs.
const TTS_MODEL = "eleven_flash_v2"; // English; reads the IPA phoneme tags the app adds
const TTS_MULTILINGUAL_MODEL = "eleven_flash_v2_5"; // for a transmission in another language (body.language)
const TTS_FORMAT = "ulaw_8000";
// 400 characters of speech plus the phoneme tags of the pronunciation dictionary.
const MAX_TEXT = 1200;
const ROUTES = ["/transcribe", "/speak", "/voices"];

export default {
  async fetch(request, env) {
    const origin = request.headers.get("Origin") || "";
    const allowed = (env.ALLOWED_ORIGINS || "").split(",").map((s) => s.trim()).filter(Boolean);
    const originOk = allowed.includes(origin);
    const cors = originOk
      ? {
          "Access-Control-Allow-Origin": origin,
          "Access-Control-Allow-Methods": "GET, POST, OPTIONS",
          "Access-Control-Allow-Headers": "Content-Type, X-Relay-Password",
          "Access-Control-Max-Age": "86400",
          Vary: "Origin",
        }
      : { Vary: "Origin" };
    const reply = (status, error) =>
      new Response(JSON.stringify({ error }), {
        status,
        headers: { ...cors, "Content-Type": "application/json" },
      });

    const path = new URL(request.url).pathname;
    if (!ROUTES.includes(path)) return reply(404, "not found");
    if (!originOk) return reply(403, "origin not allowed");
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: cors });
    if (!env.RELAY_PASSWORD) return reply(500, "relay is not configured");
    if (!(await sameSecret(request.headers.get("X-Relay-Password") || "", env.RELAY_PASSWORD))) {
      return reply(401, "wrong relay password");
    }
    if (path === "/voices") {
      if (request.method !== "GET") return reply(405, "use GET");
      return voices(env, cors, reply);
    }
    if (request.method !== "POST") return reply(405, "use POST");
    if (path === "/speak") return speak(request, env, cors, reply);
    if (!env.ASSEMBLYAI_API_KEY) return reply(500, "relay has no AssemblyAI key");
    const type = request.headers.get("Content-Type") || "";
    if (!type.startsWith("multipart/form-data")) return reply(415, "expected multipart/form-data");
    if (Number(request.headers.get("Content-Length") || 0) > MAX_BYTES) return reply(413, "transmission too long");
    const body = await request.arrayBuffer();
    if (body.byteLength > MAX_BYTES) return reply(413, "transmission too long");

    let upstream;
    try {
      upstream = await fetch(ENDPOINT, {
        method: "POST",
        headers: { authorization: env.ASSEMBLYAI_API_KEY, "X-AAI-Model": MODEL, "Content-Type": type },
        body,
      });
    } catch (e) {
      return reply(502, `AssemblyAI unreachable: ${e}`);
    }
    return new Response(await upstream.text(), {
      status: upstream.status,
      headers: { ...cors, "Content-Type": upstream.headers.get("Content-Type") || "application/json" },
    });
  },
};

async function speak(request, env, cors, reply) {
  if (!env.ELEVENLABS_API_KEY) return reply(500, "relay has no ElevenLabs key");
  if (!(request.headers.get("Content-Type") || "").startsWith("application/json")) {
    return reply(415, "expected application/json");
  }
  let body;
  try {
    body = await request.json();
  } catch {
    return reply(400, "invalid JSON");
  }
  const text = typeof body.text === "string" ? body.text.trim() : "";
  const voice = typeof body.voice_id === "string" ? body.voice_id : "";
  if (!text || text.length > MAX_TEXT) return reply(400, `text must be 1-${MAX_TEXT} characters`);
  if (!/^[A-Za-z0-9]{10,40}$/.test(voice)) return reply(400, "invalid voice_id");
  const language = body.language === undefined ? "en" : body.language;
  if (typeof language !== "string" || !/^[a-z]{2}$/.test(language)) return reply(400, "invalid language");
  const english = language === "en";
  let upstream;
  try {
    upstream = await fetch(`https://api.elevenlabs.io/v1/text-to-speech/${voice}?output_format=${TTS_FORMAT}`, {
      method: "POST",
      headers: { "xi-api-key": env.ELEVENLABS_API_KEY, "Content-Type": "application/json" },
      body: JSON.stringify({
        text,
        model_id: english ? TTS_MODEL : TTS_MULTILINGUAL_MODEL,
        language_code: language,
        // Pilots talk fast (1.2 is the API maximum); a speech in another language is unhurried.
        voice_settings: { stability: 0.6, similarity_boost: 0.75, speed: english ? 1.2 : 1.0 },
      }),
    });
  } catch (e) {
    return reply(502, `ElevenLabs unreachable: ${e}`);
  }
  if (!upstream.ok) return reply(upstream.status, await upstreamError(upstream));
  return new Response(upstream.body, { status: 200, headers: { ...cors, "Content-Type": "application/octet-stream" } });
}

async function voices(env, cors, reply) {
  if (!env.ELEVENLABS_API_KEY) return reply(500, "relay has no ElevenLabs key");
  let upstream;
  try {
    upstream = await fetch("https://api.elevenlabs.io/v1/voices", { headers: { "xi-api-key": env.ELEVENLABS_API_KEY } });
  } catch (e) {
    return reply(502, `ElevenLabs unreachable: ${e}`);
  }
  if (!upstream.ok) return reply(upstream.status, await upstreamError(upstream));
  const data = await upstream.json();
  // Only what the page needs to choose voices.
  const list = (data.voices || []).map((v) => ({
    voice_id: v.voice_id,
    name: v.name,
    category: v.category,
    is_legacy: v.is_legacy,
    labels: v.labels,
  }));
  return new Response(JSON.stringify({ voices: list }), {
    status: 200,
    headers: { ...cors, "Content-Type": "application/json" },
  });
}

async function upstreamError(r) {
  const text = await r.text();
  try {
    const j = JSON.parse(text);
    return (j.detail && (j.detail.message || j.detail)) || j.error || text;
  } catch {
    return text;
  }
}

// Compare digests so the time taken does not reveal how much of the password matched.
async function sameSecret(given, expected) {
  const enc = new TextEncoder();
  const [a, b] = await Promise.all(
    [given, expected].map(async (s) => new Uint8Array(await crypto.subtle.digest("SHA-256", enc.encode(s)))),
  );
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i] ^ b[i];
  return diff === 0;
}
