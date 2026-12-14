// node relay/test.mjs — exercises the relay with a stubbed AssemblyAI.
import assert from "node:assert/strict";
import relay from "./src/index.js";

const env = {
  ASSEMBLYAI_API_KEY: "KEY",
  ELEVENLABS_API_KEY: "ELKEY",
  RELAY_PASSWORD: "pw",
  ALLOWED_ORIGINS: "https://mbrachner.github.io",
};
let upstreamReq;
globalThis.fetch = async (url, init) => {
  upstreamReq = { url, init };
  if (url.includes("elevenlabs.io/v1/voices")) {
    return Response.json({ voices: [{ voice_id: "v1", name: "George", category: "premade", samples: [1, 2] }] });
  }
  if (url.includes("elevenlabs.io")) return new Response(new Uint8Array([1, 2, 3, 4]));
  return new Response(JSON.stringify({ text: "Lufthansa 452" }), { headers: { "Content-Type": "application/json" } });
};
const req = (headers, body = "--b\r\n", method = "POST", path = "/transcribe") =>
  new Request("https://relay.example" + path, { method, headers, body: method === "POST" ? body : undefined });
const good = { Origin: "https://mbrachner.github.io", "X-Relay-Password": "pw", "Content-Type": "multipart/form-data; boundary=b" };

let r = await relay.fetch(req(good), env);
assert.equal(r.status, 200);
assert.equal((await r.json()).text, "Lufthansa 452");
assert.equal(r.headers.get("Access-Control-Allow-Origin"), "https://mbrachner.github.io");
assert.equal(upstreamReq.url, "https://sync.assemblyai.com/v1/transcribe/live");
assert.equal(upstreamReq.init.headers.authorization, "KEY");
assert.equal(upstreamReq.init.headers["X-AAI-Model"], "universal-3-5-pro");
assert.equal(upstreamReq.init.headers["Content-Type"], "multipart/form-data; boundary=b");

assert.equal((await relay.fetch(req({ ...good, "X-Relay-Password": "nope" }), env)).status, 401);
assert.equal((await relay.fetch(req({ ...good, Origin: "https://evil.example" }), env)).status, 403);
assert.equal((await relay.fetch(req({ ...good, "Content-Type": "text/plain" }), env)).status, 415);
assert.equal((await relay.fetch(req(good, "x".repeat(2_600_000)), env)).status, 413);
assert.equal((await relay.fetch(req(good, "", "OPTIONS"), env)).status, 204);
assert.equal((await relay.fetch(req(good, "", "POST", "/other"), env)).status, 404);
assert.equal((await relay.fetch(req(good), { ...env, RELAY_PASSWORD: "" })).status, 500);
// Text to speech
const speakReq = (body, headers = {}) =>
  new Request("https://relay.example/speak", {
    method: "POST",
    headers: { ...good, "Content-Type": "application/json", ...headers },
    body: JSON.stringify(body),
  });
r = await relay.fetch(speakReq({ text: "Pushing back, Lufthansa four five two.", voice_id: "JBFqnCBsd6RMkjVDRZzb" }), env);
assert.equal(r.status, 200);
assert.deepEqual([...new Uint8Array(await r.arrayBuffer())], [1, 2, 3, 4]);
assert.equal(upstreamReq.url, "https://api.elevenlabs.io/v1/text-to-speech/JBFqnCBsd6RMkjVDRZzb?output_format=ulaw_8000");
assert.equal(upstreamReq.init.headers["xi-api-key"], "ELKEY");
const sent = JSON.parse(upstreamReq.init.body);
assert.equal(sent.model_id, "eleven_flash_v2");
assert.equal(sent.voice_settings.speed, 1.2);
assert.equal(sent.text, "Pushing back, Lufthansa four five two.");
assert.equal(sent.language_code, "en");
// A speech in another language: the multilingual model, unhurried.
r = await relay.fetch(speakReq({ text: "God jul!", voice_id: "vUmLiNBm6MDcy1NUHaVr", language: "no" }), env);
assert.equal(r.status, 200);
const sentNo = JSON.parse(upstreamReq.init.body);
assert.deepEqual([sentNo.model_id, sentNo.language_code, sentNo.voice_settings.speed], ["eleven_flash_v2_5", "no", 1.0]);
assert.equal((await relay.fetch(speakReq({ text: "hi", voice_id: "JBFqnCBsd6RMkjVDRZzb", language: "../x" }), env)).status, 400);
assert.equal((await relay.fetch(speakReq({ text: "x".repeat(1201), voice_id: "JBFqnCBsd6RMkjVDRZzb" }), env)).status, 400);
assert.equal((await relay.fetch(speakReq({ text: "hi", voice_id: "../v1/user" }), env)).status, 400);
assert.equal((await relay.fetch(speakReq({ text: "hi", voice_id: "JBFqnCBsd6RMkjVDRZzb" }, { "X-Relay-Password": "x" }), env)).status, 401);
assert.equal((await relay.fetch(speakReq({ text: "hi", voice_id: "JBFqnCBsd6RMkjVDRZzb" }), { ...env, ELEVENLABS_API_KEY: "" })).status, 500);

// Voice list
r = await relay.fetch(new Request("https://relay.example/voices", { headers: good }), env);
assert.equal(r.status, 200);
assert.deepEqual((await r.json()).voices, [{ voice_id: "v1", name: "George", category: "premade" }]);
assert.equal((await relay.fetch(new Request("https://relay.example/voices", { method: "POST", headers: good, body: "" }), env)).status, 405);

console.log("relay ok");
