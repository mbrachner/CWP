// CWP voice relay: a Cloudflare Worker between the browser version of CWP and
// the AssemblyAI synchronous transcription API. The page sends the same
// multipart request (config + WAV) it would send to AssemblyAI; the relay
// checks who is asking, adds the API key and passes the request on.
//
// Secrets (wrangler secret put / the deploy workflow):
//   ASSEMBLYAI_API_KEY  the AssemblyAI key
//   RELAY_PASSWORD      shared password the page sends as X-Relay-Password
// Variables (wrangler.toml):
//   ALLOWED_ORIGINS     comma-separated page origins allowed to call the relay

const ENDPOINT = "https://sync.assemblyai.com/v1/transcribe/live";
const MODEL = "universal-3-5-pro";
// About 70 s of 16 kHz 16-bit mono audio, plus the context.
const MAX_BYTES = 2_500_000;

export default {
  async fetch(request, env) {
    const origin = request.headers.get("Origin") || "";
    const allowed = (env.ALLOWED_ORIGINS || "").split(",").map((s) => s.trim()).filter(Boolean);
    const originOk = allowed.includes(origin);
    const cors = originOk
      ? {
          "Access-Control-Allow-Origin": origin,
          "Access-Control-Allow-Methods": "POST, OPTIONS",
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

    if (new URL(request.url).pathname !== "/transcribe") return reply(404, "not found");
    if (!originOk) return reply(403, "origin not allowed");
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: cors });
    if (request.method !== "POST") return reply(405, "use POST");
    if (!env.ASSEMBLYAI_API_KEY || !env.RELAY_PASSWORD) return reply(500, "relay is not configured");
    if (!(await sameSecret(request.headers.get("X-Relay-Password") || "", env.RELAY_PASSWORD))) {
      return reply(401, "wrong relay password");
    }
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
