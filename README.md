# CWP — Tower Controller Working Position

A tower controller working position (CWP) with a built-in traffic simulator, written in Rust
with [egui](https://github.com/emilk/egui). It's meant for training: you work as aerodrome
controller (delivery, ground and tower combined) for simulated IFR traffic. You give clearances
with typed commands, strip buttons or the radar context menu.

![CWP screenshot](docs/screenshot.png)

## Running

```bash
cargo run --release                         # demo airport
cargo run --release -- path/to/airport.json # your own layout
```

On Linux you need the usual X11/Wayland and GL/Vulkan libraries (e.g. `libxkbcommon-x11-0`).

### In the browser (WebAssembly)

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130   # must match wasm-bindgen in Cargo.lock
./scripts/build-web.sh
python3 -m http.server -d web/dist 8080            # then open http://localhost:8080
```

`web/dist` (`index.html`, `cwp.js`, `cwp_bg.wasm`) is a static site you can host anywhere. The web
build uses the demo airport and needs WebGL2 or WebGPU. Function keys work as hotkeys; the page
stops the browser's own F1–F9 actions.

## The screen

| Area | What it shows |
|------|---------------|
| **Top bar** | ICAO, UTC sim clock, wind, ATIS, runway in use (click to change), pause and sim speed (1–8x), manual traffic spawn, view presets (Ground / Tower / Approach), session stats |
| **Radar** (centre) | Runways, taxiways with signs, stop bars, stands, extended centreline with 1 NM ticks. Ground targets as aircraft symbols, airborne targets with altitude/speed label, history dots and 30 s speed vector. The selected aircraft's taxi route is drawn dashed. Alerts (runway incursion, occupied runway on short final, ground proximity, go-arounds, late hand-offs) flash top-left. Drag to pan, scroll to zoom, click to select, right-click for an instruction menu. |
| **Strip bays** (right) | One strip per flight, sorted into Arrivals, Airborne, Runway, Holding point, Taxi, Push/Start, Clearance and Parked. Departures are blue, arrivals amber. Pending pilot requests are highlighted, and buttons offer the instructions that are valid now. |
| **Log + command line** (bottom) | Radio log with controller phraseology and pilot readbacks; command line with error feedback. |

## Commands

`[CALLSIGN] INSTRUCTION [ARGS] [INSTRUCTION …]` — callsign may be omitted to address the
selected aircraft; several instructions can be chained (`DLH123 LU CTO`). Case-insensitive.

| Command | Hotkey | Meaning |
|---------|--------|---------|
| `CLR` | F1 | IFR clearance (SID + squawk assigned) |
| `PUSH` / `PB` | F2 | Push back approved |
| `TAXI [rwy\|hp\|stand] [VIA x y …]` | F3 | Departures: to the holding point of a runway (`TAXI 27`), or an intersection (`TAXI A5`). Arrivals: to the assigned stand or another one (`TAXI 14`). `VIA` restricts the route to those taxiways. |
| `HOLD` / `CONT` | F8 / F9 | Hold position / continue taxi |
| `LU` | F4 | Line up and wait |
| `CTO` | F5 | Cleared for take-off (lines up first if needed) |
| `CTL` | F6 | Cleared to land |
| `GA` | — | Go around |
| `HO` | F7 | Hand off (departure → Departure, go-around → Approach) |

Session commands: `RWY 09` (runway in use), `ARR [nm]` (spawn arrival on final), `DEP` (spawn
departure), `SPEED 4`, `PAUSE`.

## Traffic behaviour

- Departures appear at free stands and request clearance, then pushback, then taxi. At the holding point they report ready.
  Intersection departures are refused if there is less than 1800 m of runway remaining.
- Arrivals appear on a 3° glide path (10 NM, ≥ 3.5 NM apart), call established and remind you at 3 NM. They go
  around automatically without landing clearance by 1 NM, or if the runway is occupied at short final. After landing
  they vacate at the first suitable exit and request taxi. On stand they turn round into a new departure.
- Taxiing aircraft stop behind traffic ahead (orange symbol = waiting for traffic). Head-on conflicts are
  the controller's job: hold one aircraft or route it via another taxiway.
- Airborne departures expect a hand-off. Above 4000 ft AGL they call you (counted as a late hand-off); at 6000 ft they leave the frequency.

## Airport files

Layouts are JSON (see `assets/airports/demo.json`, a fictional single-runway field), in local metres (x east, y north):

- `runways`: width and two ends (`name`, `x`, `y`).
- `nodes`: `id`, `x`, `y`, `kind` (`taxiway`, `holding`, `runway`, `stand`) and a display `name` for stands and holding points.
- `edges`: `from`, `to`, `taxiway` name (`RWY` for runway segments, empty for stand lead-ins).

Runway nodes connect to holding points, and holding points connect to taxiway nodes. Taxi routing never uses the runway.

## Code layout

| Path | Contents |
|------|----------|
| `src/geo.rs` | Geometry, units, RNG |
| `src/airport.rs` | Airport model, JSON loader, taxi routing |
| `src/sim.rs` | Aircraft state machine, pilot behaviour, alerts |
| `src/command.rs` | Command line parser |
| `src/ui/` | egui window: radar, strips, log |

The core (`geo`, `airport`, `sim`, `command`) has no GUI dependency, and its tests run headless:

```bash
cargo test
```
