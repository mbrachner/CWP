# CWP — Tower Controller Working Position

A tower controller working position (CWP) with a built-in traffic simulator, written in Rust
with [egui](https://github.com/emilk/egui). It's meant for training: you work as aerodrome
controller (delivery, ground and tower combined) for simulated IFR traffic. You give clearances
with typed commands, strip buttons or the radar context menu.

![CWP screenshot](docs/screenshot.png)

## Running

```bash
cargo run --release                         # Bergen Flesland (switch airports in the top bar)
cargo run --release -- path/to/airport.json # your own layout
```

For voice clearances and pilot voices, set your AssemblyAI and ElevenLabs keys first (in PowerShell:
`$env:ASSEMBLYAI_API_KEY = "…"`):

```bash
export ASSEMBLYAI_API_KEY=…
export ELEVENLABS_API_KEY=…
```

On Linux you need the usual X11/Wayland and GL/Vulkan libraries (e.g. `libxkbcommon-x11-0`), and ALSA (`libasound2-dev`) for
the microphone and speaker.

### In the browser (WebAssembly)

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130   # must match wasm-bindgen in Cargo.lock
./scripts/build-web.sh
python3 -m http.server -d web/dist 8080            # then open http://localhost:8080
```

`web/dist` (`index.html`, `cwp.js`, `cwp_bg.wasm`) is a static site you can host anywhere. The web
build includes all built-in airports and needs WebGL2 or WebGPU. Function keys work as hotkeys; the page
stops the browser's own F1–F9 and F12 actions.

For voice in a local build, set `CWP_RELAY_URL` when building (or enter it in the ⚙ window next to PTT).

### Deployment: GitHub Pages + voice relay on Cloudflare Workers

The browser cannot hold API keys, so it sends speech and pilot text to a small relay (`relay/`, a Cloudflare Worker)
that checks a shared password and the page's origin, adds the AssemblyAI or ElevenLabs key and forwards the request. Every push to `main`
runs `.github/workflows/deploy.yml`, which deploys the relay and then builds the browser version with the relay's
address and publishes it to GitHub Pages.

One-time setup:

1. Cloudflare: create an API token from the **Edit Cloudflare Workers** template, and note your account id.
2. GitHub → Settings → Secrets and variables → Actions, add the secrets `CLOUDFLARE_API_TOKEN`,
   `CLOUDFLARE_ACCOUNT_ID`, `ASSEMBLYAI_API_KEY`, `RELAY_PASSWORD` (a long random string, e.g. `openssl rand -base64 24`)
   and, for pilot voices, `ELEVENLABS_API_KEY` (optional: without it the relay deploys without pilot voices).
3. GitHub → Settings → Pages → Source: **GitHub Actions**.
4. Run the workflow (Actions → Deploy → Run workflow, or push).

Open the Pages site, hold **F12** or **PTT**, and enter the relay password once (kept in the browser's local
storage). The relay only answers pages from `ALLOWED_ORIGINS` in `relay/wrangler.toml`, rejects audio over 2.5 MB
and text over 400 characters. `node relay/test.mjs` tests it.

## The screen

| Area | What it shows |
|------|---------------|
| **Top bar** | ICAO and airport chooser, UTC sim clock, wind, ATIS, departure and arrival runways (click to change), pause and sim speed (1–8x), manual traffic spawn, view presets (Ground / Tower / Approach), map rotation (⟲ / ⟳ in 15° steps, N↑ north up, RWY↔ the airport's default), session stats |
| **Radar** (centre) | Runways, taxiways with signs, stop bars, stands, extended centreline with 1 NM ticks. Ground targets as aircraft symbols, airborne targets with altitude/speed label, history dots and 30 s speed vector. The selected aircraft's taxi route is drawn dashed. Alerts follow the EUROCONTROL SMAS specification (Surface Movement Awareness System, figure 12): an **ALERT WINDOW** at the top lists each alert with location, identification on the alert colour, alert text and a speaker button; the label of the aircraft concerned shows the alert text above its identification, which sits on a red (ALARM) or yellow (INFORMATION) box, and the target is ringed. ALARMs (RUNWAY INCURSION, RWY OCCUPIED, PROXIMITY, NON COOP) sound a two-tone chime until you click the speaker button; while it sounds, the identification (in the label and the alert window) blinks. Go-arounds and late hand-offs flash top-left. Drag to pan, scroll to zoom, click to select, right-click for an instruction menu. The map can be turned; a north arrow sits above the scale bar. Gardermoen, Bergen and Tromsø open with their runways horizontal, south on the left and north on the right. |
| **Strip bays** (right) | One strip per flight, sorted into Arrivals, Airborne, Runway, Holding point, Taxi, Push/Start, Clearance and Parked. Departures are blue, arrivals amber. Pending pilot requests are highlighted, and buttons offer the instructions that are valid now. |
| **Log + command line** (bottom) | Radio log with controller phraseology and pilot readbacks; command line with error feedback. |

## Commands

`[CALLSIGN] INSTRUCTION [ARGS] [INSTRUCTION …]` — callsign may be omitted to address the
selected aircraft; several instructions can be chained (`DLH123 LU CTO`). Case-insensitive.

| Command | Hotkey | Meaning |
|---------|--------|---------|
| `CLR` | F1 | IFR clearance (SID + squawk assigned) |
| `PUSH` / `PB` | F2 | Push back approved |
| `TAXI [rwy\|hp\|stand] [VIA x y …]` | F3 | Departures: to the holding point of a runway (`TAXI 27`), or an intersection (`TAXI A5`). Arrivals: to the assigned stand or another one (`TAXI 14`). `VIA` restricts the route to those taxiways; apron lanes, the taxiway the aircraft is on and the lead-in named like the holding point (A9 into A9) need not be listed. |
| `HOLD` / `CONT` | F8 / F9 | Hold position / continue taxi |
| `LU` | F4 | Line up and wait |
| `CTO` | F5 | Cleared for take-off (lines up first if needed) |
| `CTN` | F10 | Continue approach: answers the call-in "established ILS"; not a landing clearance, which is still needed (the pilot asks again at 3 NM and goes around at 1 NM without it) |
| `CTL` | F6 | Cleared to land |
| `GA` | — | Go around |
| `HO` | F7 | Hand off (departure → Departure, go-around → Approach) |

Session commands: `RWY 09` (one runway for everything), `DEPRWY 01L` / `ARRRWY 01R` (segregated runways), `ARR [nm]` (spawn arrival on final), `DEP` (spawn
departure), `SPEED 4`, `PAUSE`.

## Voice clearances

Hold **F12** (or the **🎙 PTT** button left of the command line), speak the clearance, release. The clip goes to the
[AssemblyAI](https://www.assemblyai.com/) synchronous transcription API in a single request (`universal-3-5-pro`
model). Then the transcript is turned into a command and run, so the aircraft reads it back in the log:

| You say | Becomes |
|---------|---------|
| "Lufthansa 452, cleared to Munich via GM 1 B departure, squawk 4512" | `DLH452 CLR` |
| "Speedbird 45 Kilo, push back approved" | `BAW45K PUSH` |
| "Lufthansa 452, taxi to holding point Alpha 1 via Romeo, Papa, Delta" | `DLH452 TAXI A1 VIA R P D` |
| "Scandinavian 1234, runway 01R, cleared to land" | `SAS1234 CTL` |
| "Speedbird 45K, line up and wait … cleared for take-off" | `BAW45K LU CTO` |

Callsigns are recognised by airline telephony designator (Lufthansa, Speedbird, Air France, KLM, Easy, Ryanair, Swiss,
Austrian, Scandinavian, Eurowings, Iberia, Air Portugal, Norwegian, Widerøe, Finnair, Rednose) or spelled ICAO code, digits spoken or written, ICAO
spelling alphabet. Without a recognised callsign the selected aircraft is addressed. Each request carries context
built from the live situation (`src/voice.rs`):

- `prompt`: the tower and airport, ICAO phraseology and the transcription format, runways in use, holding points,
  taxiways, and every aircraft on frequency with its spoken callsign, phase and pending request (selected one first);
- `keyterms_prompt` (≤ 100): spoken callsigns of the traffic, airline names, phraseology, runways, holding points, SIDs;
- `conversation_context`: the last radio exchanges, callsigns in spoken form.

`SAY <text>` on the command line runs typed text through the same parser. The desktop build calls AssemblyAI
directly with the key from the `ASSEMBLYAI_API_KEY` environment variable (the same name as the GitHub secret);
the browser build goes through the relay (see Deployment). Neither has a key in its code.

## Pilot voices

With **🔊 Pilot voices** on (top bar), every pilot transmission in the radio log is spoken with
[ElevenLabs](https://elevenlabs.io/) text to speech (`eleven_flash_v2`, fetched as 8 kHz μ-law, `ulaw_8000`: about
8 KB per second of speech, a sixth of 24 kHz PCM, and nothing the radio filter would keep is lost):

- the text is rewritten the way a pilot says it (`src/voice.rs`, `speakable`): "Cleared LOWW NUBOS3E, runway 01L,
  squawk 4103, TAP967." becomes "Cleared Vienna NUBOS three Echo, runway zero one left, squawk four one zero three,
  Air Portugal niner six seven."; taxiways named by one letter use the phonetic alphabet ("via B, W" is
  "via Bravo, Whiskey");
- each aircraft keeps its own voice, picked from the English premade voices of your ElevenLabs account;
- pilots speak with the accent of their airline's country (`ACCENTS` in `src/tts.rs`): Norwegian for Norwegian,
  Widerøe and Rednose, Scandinavian for SAS, German for Lufthansa, Eurowings, Austrian and Swiss, Dutch for KLM,
  Finnish for Finnair, French for Air France, Spanish for Iberia, Portuguese for Air Portugal, Irish for Ryanair,
  British for Speedbird and easyJet. These are voices from the ElevenLabs voice library (native speakers reading
  English); ElevenLabs adds each to your account's voices the first time it is used. If one cannot be used (for
  example no free voice slot), that pilot falls back to a premade voice;
- local names are said the local way: `assets/pronunciation.json` is a pronunciation dictionary (word → CMU
  ARPAbet, the phoneme set the model reads exactly) for Lufthansa, Widerøe, Flesland, Bergen, Bodø, Tromsø, Ålesund,
  Gardermoen and more; each word is sent as a phoneme tag. A callsign with such a word ("Lufthansa four five two
  Kilo") is sent as one tag, digits and letters included, because the voice pauses after a tag followed by plain
  words. This needs `eleven_flash_v2` (English), as the multilingual models skip phoneme tags;
- instructions you give by clicking (strip buttons, the radar right-click menu, F1–F9) are spoken too, in the
  controller voice (`CONTROLLER_VOICES` in `src/tts.rs`: a brisk, even Norwegian voice from the ElevenLabs library,
  with a premade fallback), before the readback.
  Instructions you speak with PTT or type on the command line are not repeated;
- pilots and the controller talk fast: ElevenLabs speaks at its maximum speed (1.2), and playback is a further 5 % faster
  without raising the pitch (`PLAYBACK_TEMPO` in `src/tts.rs`);
- every clip goes through a VHF radio filter: a carrier click when the pilot keys the mic, the voice squeezed into
  350–2700 Hz with a nasal mid boost, compressed and overdriven, slightly lo-fi, static and a little fading under
  it, and a squelch tail when the pilot lets go;
- transmissions play in order and never over the controller: while you hold PTT they wait. If more than four are
  waiting, later ones are skipped rather than spoken minutes late.

The desktop build reads the key from `ELEVENLABS_API_KEY` and is on by default when it is set; the browser build
uses the relay (`/speak`, `/voices`) and turns on once the relay password is saved.

## Traffic behaviour

- Departures appear at free stands and request clearance, then pushback, then taxi. At the holding point they report ready.
  Intersection departures are refused if there is less than 1800 m of runway remaining. Where no holding point of
  the runway end gives 1800 m (Tromsø 18), line-up and take-off clearances include a backtrack instead
  ("runway 18, backtrack, line up and wait"): the aircraft taxis down the runway to the threshold and turns.
- Arrivals appear on a 3° glide path (10 NM, ≥ 3.5 NM apart), call established and remind you at 3 NM. They go
  around automatically without landing clearance by 1 NM, or if the runway is occupied at short final. After landing
  they vacate at the first suitable exit and request taxi. On stand they turn round into a new departure.
- Taxiing aircraft stop behind traffic ahead (orange symbol = waiting for traffic). Head-on conflicts are
  the controller's job: hold one aircraft or route it via another taxiway.
- Airborne departures expect a hand-off. Above 4000 ft AGL they call you (counted as a late hand-off); at 6000 ft they leave the frequency.

## Airports

| Airport | File | Source |
|---------|------|--------|
| **ENBR Bergen Flesland** (default) | `assets/airports/enbr.json` | Converted from the [AirportSim](https://github.com/mbrachner/AirportSim) layout (OpenStreetMap geometry, AIP Norway AIRAC 26 NOV 2026) |
| **ENTC Tromsø Langnes** | `assets/airports/entc.json` | Converted from the [AirportSim](https://github.com/mbrachner/AirportSim) layout (OpenStreetMap geometry, AIP Norway data, taxiways F, G and W from the AIP chart) |
| **ENGM Oslo Gardermoen** | `assets/airports/engm.json` | Converted from the [AirportSim](https://github.com/mbrachner/AirportSim) layout (OpenStreetMap geometry, AIP Norway data) |
| ZZDF Demo Field | `assets/airports/demo.json` | Fictional single-runway field |

Gardermoen opens with departures on 01L and arrivals on 01R. It has 85 stands with AIP wingspan
limits (heavies only get stands that fit them) and runway holding points A1–A9 and B1–B9. Taxi
routes follow the real taxiways, e.g. stand 77 → A1 via R, P, D, D1, Y, H, G1, G, E, K, N. Landing
traffic leaves at the first usable exit, rapid exits included.

The remote stands 321–332, and holding points C2–C4, are west of runway 01L/19R. They can only be reached by crossing that
runway, which the CWP does not support yet, so they are not used.

Bergen (Flesland Tower) has one runway, 17/35, for arrivals and departures; it opens on 35. Departures
line up from A9 (35) or A1 (17), and arrivals vacate via A1–A9. It has 32 AIP stands (codes B–E, so the
B787 / A330 class only gets stands 10, 24 and 27) and holding points A1–A9. Its traffic is Bergen-like: SAS,
Norwegian, Widerøe, KLM, Lufthansa, Finnair and British Airways to Norwegian and European airports, with
Dash 8 and E2 jets in the mix, and SIDs to the AIP's SID end points (OLDAS, INTUM, GOKAB, TINIG, TUXIL, EPOTU,
REKLI). Not modelled: helicopters (the heli aprons and TWY Y operations), stand 1 and the de-ice pads (not in
OpenStreetMap), and the displaced thresholds: the runway runs between the pavement ends, so landings touch down
about 265 m before the real thresholds.

Tromsø (Tromsø Tower) has one runway, 18/36, and opens on 36. The runway ends have no taxiway, so
departures enter at A (36, 1990 m ahead) or E (18, 1697 m): from E they backtrack to the threshold of 18. It has
19 AIP stands (1, 12–26, and 55–57 in the north) and holding points A–E; the de-ice pads 40–42 are not used.
Holding points H and J are east of the runway and left out, like Gardermoen's remote stands. Traffic is northern
Norway's: Norwegian, SAS, Widerøe and Norse with Dash 8s and narrow-bodies, plus a few European carriers, to
Oslo, Bergen, Bodø, Alta, Kirkenes, Longyearbyen and European hubs, with SIDs to AMIMO, ERPUG, EVANI, GILGU, LITPI,
LOMVI, MOKAX and ROSKO. The new taxiways F, G and W and the central de-ice area are not in OpenStreetMap yet, so
AirportSim adds them from the AIP chart (`data/osm/entc-supplement.json` there).

Map data © OpenStreetMap contributors, available under the [ODbL](https://opendatacommons.org/licenses/odbl/).
The AIP values are transcribed for simulation only. **Not for navigation.**

To regenerate an airport file from an AirportSim checkout (its `traffic`, `signs` and `radio_name` are kept):

```bash
python3 scripts/import_airportsim.py ../AirportSim/data/layout/engm-layout.json assets/airports/engm.json
```

```bash
python3 scripts/import_airportsim.py ../AirportSim/data/layout/enbr-layout.json assets/airports/enbr.json
```

```bash
python3 scripts/import_airportsim.py ../AirportSim/data/layout/entc-layout.json assets/airports/entc.json
```

The taxiway signs are placed as on the AIP aerodrome chart (AD 2 ENGM 2-1). The script ties the chart to the
layout by its runways (ends match to within 9 m) and writes every taxiway label of the chart into the layout's
`signs`; run it again after regenerating the file (needs `pip install pymupdf`):

```bash
python3 scripts/chart_signs.py EN-AD-2.ENGM-en.pdf assets/airports/engm.json
```

Tromsø's signs come the same way from its aerodrome chart (AD 2 ENTC 2-1):

```bash
python3 scripts/chart_signs.py AD2-ENTC-2-1.pdf assets/airports/entc.json
```

Bergen's aerodrome chart (AD 2 ENBR 2-1) is a scanned image, so its label positions were read once from the
picture and are kept in `scripts/raster_chart_signs.py`. The script finds the runway in the image, ties its ends to
the layout and writes the signs (needs `pip install pymupdf numpy`):

```bash
python3 scripts/raster_chart_signs.py AD2-ENBR-2-1.pdf assets/airports/enbr.json
```

### Fixed scenarios

Next to the airport picker, the **Traffic** menu offers "Random traffic" (the default) and the fixed scenarios
written for that airport (so far only Bergen has some; at the others the menu only holds random traffic). A scenario is the same in every run: runway, wind, ATIS, clock time and a timeline of flights with
callsign, type, stand and destination or origin. Nothing else is generated: no random traffic and no turnarounds.
When the last flight is handed off or on stand, the log shows a summary (departures, arrivals, go-arounds, late
hand-offs). Picking the scenario again restarts it.

| Scenario | Runway | What it trains |
|----------|--------|----------------|
| ENBR 1 Quiet evening | 35 | One departure and one arrival (and Santa at 21:44:25): the whole flow once |
| ENBR 2 Morning departure bank | 35 | Nine departures from neighbouring stands within ten minutes, three arrivals in between |
| ENBR 3 Southerly, mixed | 17 | Arrivals about four minutes apart, a departure in every gap |

Scenarios are JSON files in `assets/scenarios` and are listed in `Scenario::BUILTIN` (`src/scenario.rs`):

```json
{
 "name": "ENBR 1 Quiet evening", "airport": "ENBR", "description": "…",
 "start": "21:40", "runway": "35", "wind": [320, 6], "atis": "K", "seed": 11,
 "flights": [
  {"at": 0, "callsign": "WIF684", "type": "DH8D", "stand": "1R", "to": "ENZV", "call": 5},
  {"at": 60, "callsign": "NAX603", "type": "B738", "stand": "25", "from": "ENGM", "final_nm": 10}
 ]
}
```

A flight with `"land_on": "Y"` (and neither `to` nor `from`) is unknown traffic: it has no flight plan, no strip
and no label, never gives a callsign, takes no instructions, appears at `at` just landed on that taxiway without clearance (at
the start of the longest straight stretch on its way to the stand, rolling at landing speed) and taxis to its
stand by itself. It raises a NON COOP alert:
ALARM while it moves, INFORMATION once it stands on the stand, labelled "UNKNOWN". (The SMAS specification
itself cannot detect non-cooperative mobiles and defines no such alert; it asks for a list of them "through means
of an additional table, mobile list or labels on the HMI", which this alert provides.) Its type can be `SLEI`, which the radar draws as a sleigh with two reindeer.
An optional `"says": "…"` is transmitted once when it appears, from "UNKNOWN", in a deep, calm Norwegian voice;
with `"language": "no"` (any ISO 639-1 code) it is read as written by ElevenLabs' multilingual model (up to 1200
characters) instead of as English radio phraseology. Santa uses it for a Christmas greeting in Norwegian.

`at` is seconds after the start. A departure (`to`) appears at its stand and asks for clearance `call` seconds
later; an arrival (`from`) appears on final `final_nm` out and parks at its stand. If the stand is taken, another
free one is used; an arrival too close behind another comes 20 s later. A test works every scenario to the end with
a simple automatic controller, without go-arounds.

### File format

Layouts are JSON in local metres (x east, y north):

- Top level: `icao`, `name`, `elevation_ft`, optional `radio_name` ("Gardermoen" → "Gardermoen Tower"),
  `attribution`, `departure_runway` / `arrival_runway` (runway configuration to start with), and `radar_up_heading`
  (heading shown at the top of the radar; 0 or missing = north up). The AirportSim converter sets it so the
  longest runway lies horizontally with its northern end on the right (286 for Gardermoen).
- `traffic` (optional): `airlines`, `destinations`, `types` (ICAO types the simulator knows) and `sid_fixes` of
  the scenario's traffic. A missing or empty list uses the built-in central-European mix.
- `signs` (optional): taxiway signs at fixed places, `text`, `x`, `y`. A taxiway without one gets a sign at the
  middle of its longest segment.
- `runways`: width and two ends (`name`, `x`, `y` of the threshold).
- `nodes`: `id`, `x`, `y`, `kind` (`taxiway`, `holding`, `runway`, `stand`), and a display `name` for stands and holding points.
  Holding points may give `runway_node` (the runway node they protect). Without it, the nearest runway node reachable within 800 m is used.
  Stands may give `entry` (where the lead-in line starts; pushback ends there) and `max_wingspan` (metres).
- `edges`: `from`, `to`, `taxiway` name (`RWY` for runway segments, empty for stand lead-ins).

Taxi routing never uses a runway. Line-up and vacating follow the path between a holding point and its runway node.

## Code layout

| Path | Contents |
|------|----------|
| `src/geo.rs` | Geometry, units, RNG |
| `src/airport.rs` | Airport model, JSON loader, taxi routing |
| `src/sim.rs` | Aircraft state machine, pilot behaviour, alerts |
| `src/command.rs` | Command line parser |
| `src/voice.rs` | Transcript → command, speech-to-text context |
| `src/stt.rs` | AssemblyAI request (desktop: direct, browser: via relay) |
| `src/tts.rs` | ElevenLabs request, voice choice, radio effect |
| `relay/` | Cloudflare Worker that adds the API keys for the browser |
| `src/ui/` | egui window: radar, strips, log, push-to-talk recording, pilot voice playback |

The core (`geo`, `airport`, `sim`, `command`, `voice`, `stt`, `tts`) has no GUI dependency, and its tests run headless:

```bash
cargo test
```
