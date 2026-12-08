// node relay/test.mjs — exercises the relay with a stubbed AssemblyAI.
import assert from "node:assert/strict";
import relay from "./src/index.js";

const env = { ASSEMBLYAI_API_KEY: "KEY", RELAY_PASSWORD: "pw", ALLOWED_ORIGINS: "https://mbrachner.github.io" };
let upstreamReq;
globalThis.fetch = async (url, init) => {
  upstreamReq = { url, init };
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
console.log("relay ok");
