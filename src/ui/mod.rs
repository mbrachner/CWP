//! The controller working position window.

mod alarm;
#[cfg(not(target_arch = "wasm32"))]
mod mic;
#[cfg(target_arch = "wasm32")]
#[path = "mic_web.rs"]
mod mic;
mod pilots;
mod radar;
#[cfg(not(target_arch = "wasm32"))]
mod speaker;
#[cfg(target_arch = "wasm32")]
mod speaker_web;

use cwp::airport::Airport;
use cwp::scenario::Scenario;
use cwp::sim::{Aircraft, Kind, Phase, Sim, Who};
use cwp::{command, voice};
use egui::{Color32, RichText};
use pilots::PilotVoices;
use radar::{Preset, RadarView};

pub struct CwpApp {
    sim: Sim,
    selected: Option<u32>,
    cmd: String,
    cmd_error: Option<String>,
    focus_cmd: bool,
    view: RadarView,
    /// Index into `Airport::BUILTIN`, or None for an airport loaded from a file.
    airport_choice: Option<usize>,
    /// Index into `Scenario::BUILTIN` of the fixed scenario being flown, or None for random traffic.
    scenario_choice: Option<usize>,
    /// Alerts whose audible warning the controller silenced (by `Alert::key`).
    silenced: std::collections::HashSet<String>,
    alarm: alarm::AlarmSound,
    /// Last speech-to-text result (message, is error).
    voice_status: Option<(String, bool)>,
    ptt: Ptt,
    pilots: PilotVoices,
}

const PTT_HINT: &str = "F12/PTT hold to talk · ";

type Pending = std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>;

/// Push-to-talk state: recording while the key or button is held, then one
/// transcription request on a worker thread.
#[derive(Default)]
struct Ptt {
    recording: Option<mic::Recording>,
    pending: Option<Pending>,
    button_held: bool,
    /// Browser build: relay address and password, and whether to show their window.
    #[cfg(target_arch = "wasm32")]
    relay: Relay,
}

#[cfg(target_arch = "wasm32")]
#[derive(Default)]
struct Relay {
    url: String,
    password: String,
    open: bool,
}

#[cfg(target_arch = "wasm32")]
impl Relay {
    /// Built-in address (set by the deploy workflow), unless changed in the browser.
    fn load() -> Self {
        let url = mic::load("cwp_relay_url").or(option_env!("CWP_RELAY_URL").map(str::to_string)).unwrap_or_default();
        Self { url, password: mic::load("cwp_relay_password").unwrap_or_default(), open: false }
    }
    fn ready(&self) -> bool {
        !self.url.trim().is_empty() && !self.password.is_empty()
    }
}

impl CwpApp {
    pub fn new(cc: &eframe::CreationContext<'_>, airport: Airport) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        let seed = random_seed();
        let sim = Sim::with_scenario(airport, seed);
        #[cfg(not(target_arch = "wasm32"))]
        let ptt = Ptt::default();
        #[cfg(target_arch = "wasm32")]
        let ptt = Ptt { relay: Relay::load(), ..Default::default() };
        #[cfg(not(target_arch = "wasm32"))]
        let voices_on = cwp::tts::api_key().is_ok();
        #[cfg(target_arch = "wasm32")]
        let voices_on = ptt.relay.ready();
        let pilots = PilotVoices::new(voices_on, &sim);
        Self {
            sim,
            selected: None,
            cmd: String::new(),
            cmd_error: None,
            focus_cmd: true,
            view: RadarView::default(),
            airport_choice: None,
            scenario_choice: None,
            silenced: Default::default(),
            alarm: Default::default(),
            voice_status: None,
            ptt,
            pilots,
        }
    }

    pub fn with_builtin(mut self, index: usize) -> Self {
        self.airport_choice = Some(index);
        self
    }

    fn load_builtin(&mut self, index: usize) {
        match Airport::from_json(Airport::BUILTIN[index].1) {
            Ok(ap) => {
                self.sim = Sim::with_scenario(ap, random_seed());
                self.airport_choice = Some(index);
                self.scenario_choice = None;
                self.selected = None;
                self.cmd_error = None;
                self.view = RadarView::default();
                self.pilots.set_enabled(self.pilots.enabled, &self.sim);
            }
            Err(e) => self.cmd_error = Some(format!("cannot load airport: {e}")),
        }
    }

    /// Restart on the current airport with a fixed scenario, or with random traffic (None).
    fn load_scenario(&mut self, index: Option<usize>) {
        let ap = self.sim.airport.clone();
        let sim = match index {
            None => Ok(Sim::with_scenario(ap, random_seed())),
            Some(i) => Scenario::from_json(Scenario::BUILTIN[i].1).and_then(|sc| Sim::from_scenario(ap, &sc)),
        };
        match sim {
            Ok(sim) => {
                self.sim = sim;
                self.scenario_choice = index;
                self.selected = None;
                self.cmd_error = None;
                self.pilots.set_enabled(self.pilots.enabled, &self.sim);
            }
            Err(e) => self.cmd_error = Some(format!("cannot load scenario: {e}")),
        }
    }

    fn run(&mut self, line: &str) {
        // "SAY <transmission>" runs typed text through the speech parser.
        if let Some(text) = line.trim().strip_prefix("SAY ").or_else(|| line.trim().strip_prefix("say ")) {
            self.heard(text);
            return;
        }
        match command::execute(&mut self.sim, line, self.selected) {
            Ok(id) => {
                if id.is_some() {
                    self.selected = id;
                }
                self.cmd_error = None;
            }
            Err(e) => self.cmd_error = Some(e),
        }
    }

    /// An instruction given by clicking (strip button, radar menu, F-key): run it and,
    /// with voices on, speak the controller's transmission.
    fn run_clicked(&mut self, line: &str) {
        let from = self.sim.log.len();
        self.run(line);
        self.pilots.speak_atc_from(from, &self.sim);
    }

    /// A transmission from the controller, as text: translate and execute it.
    fn heard(&mut self, text: &str) {
        match voice::to_command(&self.sim, text, self.selected) {
            Ok(cmd) => {
                self.run(&cmd);
                let ok = self.cmd_error.is_none();
                self.voice_status = Some((format!("🎙 \"{}\"  →  {cmd}", text.trim()), !ok));
            }
            Err(e) => self.voice_status = Some((format!("🎙 \"{}\"  →  {e}", text.trim()), true)),
        }
    }

    /// Push-to-talk: F12 or the PTT button held down records, release transcribes.
    fn push_to_talk(&mut self, ui: &egui::Ui) {
        let down = ui.input(|i| i.key_down(egui::Key::F12)) || self.ptt.button_held;
        if down && self.ptt.recording.is_none() && self.ptt.pending.is_none() {
            #[cfg(target_arch = "wasm32")]
            if !self.ptt.relay.ready() {
                self.ptt.relay.open = true;
                return;
            }
            // Desktop: no point recording without a key.
            #[cfg(not(target_arch = "wasm32"))]
            if let Err(e) = cwp::stt::api_key() {
                let e = format!("🎙 {e}");
                if !matches!(&self.voice_status, Some((m, true)) if *m == e) {
                    self.voice_status = Some((e, true));
                }
                return;
            }
            match mic::Recording::start() {
                Ok(r) => {
                    self.ptt.recording = Some(r);
                    self.voice_status = Some(("🎙 transmitting… (release to send)".into(), false));
                }
                Err(e) => {
                    // Only report once per press.
                    if !matches!(&self.voice_status, Some((m, true)) if *m == e) {
                        self.voice_status = Some((e, true));
                    }
                }
            }
        }
        if let Some(e) = self.ptt.recording.as_ref().and_then(|r| r.error()) {
            self.ptt.recording = None;
            self.voice_status = Some((format!("🎙 {e}"), true));
        }
        if !down && let Some(rec) = self.ptt.recording.take() {
            if rec.seconds() < 0.4 {
                self.voice_status = Some(("🎙 transmission too short (or microphone not ready yet)".into(), true));
            } else {
                let wav = cwp::stt::wav(&rec.finish(), cwp::stt::RATE);
                let ctx = voice::context(&self.sim, self.selected);
                let slot: Pending = Default::default();
                self.send(wav, ctx, slot.clone());
                self.ptt.pending = Some(slot);
                self.voice_status = Some(("🎙 transcribing…".into(), false));
            }
        }
        let done = self.ptt.pending.as_ref().and_then(|p| p.lock().ok()?.take());
        if let Some(res) = done {
            self.ptt.pending = None;
            match res {
                Ok(text) if text.trim().is_empty() => self.voice_status = Some(("🎙 nothing heard".into(), true)),
                Ok(text) => self.heard(&text),
                Err(e) => {
                    #[cfg(target_arch = "wasm32")]
                    if e.contains("error 401") {
                        self.ptt.relay.open = true;
                    }
                    self.voice_status = Some((format!("🎙 {e}"), true));
                }
            }
        }
    }

    /// One transcription request; the result lands in `slot`.
    #[cfg(not(target_arch = "wasm32"))]
    fn send(&self, wav: Vec<u8>, ctx: voice::SttContext, slot: Pending) {
        std::thread::spawn(move || {
            let res = cwp::stt::transcribe(&wav, &ctx);
            if let Ok(mut s) = slot.lock() {
                *s = Some(res);
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn send(&self, wav: Vec<u8>, ctx: voice::SttContext, slot: Pending) {
        let (url, password) = (self.ptt.relay.url.trim().to_string(), self.ptt.relay.password.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let res = cwp::stt::transcribe_via_relay(&url, &password, &wav, &ctx).await;
            if let Ok(mut s) = slot.lock() {
                *s = Some(res);
            }
        });
    }

    /// Browser build: where to send speech, and the relay password.
    #[cfg(target_arch = "wasm32")]
    fn relay_window(&mut self, ctx: &egui::Context) {
        let r = &mut self.ptt.relay;
        let mut open = r.open;
        let mut save = false;
        egui::Window::new("Voice relay").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label("Speech is transcribed through your relay, which holds the AssemblyAI key.");
            egui::Grid::new("relay").num_columns(2).show(ui, |ui| {
                ui.label("Relay URL");
                ui.add(egui::TextEdit::singleline(&mut r.url).desired_width(320.0).hint_text("https://….workers.dev"));
                ui.end_row();
                ui.label("Password");
                let resp = ui.add(egui::TextEdit::singleline(&mut r.password).password(true).desired_width(320.0));
                save |= resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.end_row();
            });
            ui.label(RichText::new("Kept in this browser's local storage.").weak().small());
            save |= ui.button("Save").clicked();
        });
        if save {
            mic::save("cwp_relay_url", r.url.trim());
            mic::save("cwp_relay_password", &r.password);
            open = false;
            if !self.pilots.enabled {
                self.pilots.set_enabled(true, &self.sim);
            }
            self.focus_cmd = true;
        }
        self.ptt.relay.open = open;
    }

    fn hotkeys(&mut self, ui: &egui::Ui) {
        use egui::Key;
        let keys = [
            (Key::F1, "CLR"),
            (Key::F2, "PUSH"),
            (Key::F3, "TAXI"),
            (Key::F4, "LU"),
            (Key::F5, "CTO"),
            (Key::F6, "CTL"),
            (Key::F7, "HO"),
            (Key::F8, "HOLD"),
            (Key::F9, "CONT"),
            (Key::F10, "CTN"),
        ];
        for (k, c) in keys {
            if ui.input(|i| i.key_pressed(k)) && self.selected.is_some() {
                self.run_clicked(c);
            }
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.selected = None;
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let mut pick = None;
        let mut pick_scenario = None;
        ui.horizontal_wrapped(|ui| {
            let s = &mut self.sim;
            ui.label(RichText::new(format!("{} TWR", s.airport.icao)).strong().size(16.0));
            let current = match self.airport_choice {
                Some(i) => Airport::BUILTIN[i].0.to_string(),
                None => s.airport.name.clone(),
            };
            egui::ComboBox::from_id_salt("airport").selected_text(current).show_ui(ui, |ui| {
                for (i, (name, _)) in Airport::BUILTIN.iter().enumerate() {
                    if ui.selectable_label(self.airport_choice == Some(i), *name).clicked() {
                        pick = Some(i);
                    }
                }
            });
            // Every airport has the Traffic menu; most only offer random traffic.
            let current = match self.scenario_choice {
                Some(i) => Scenario::BUILTIN[i].0,
                None => "Random traffic",
            };
            egui::ComboBox::from_id_salt("scenario").selected_text(current).show_ui(ui, |ui| {
                if ui.selectable_label(self.scenario_choice.is_none(), "Random traffic").clicked() {
                    pick_scenario = Some(None);
                }
                for i in Scenario::for_airport(&s.airport.icao) {
                    if ui.selectable_label(self.scenario_choice == Some(i), Scenario::BUILTIN[i].0).clicked() {
                        pick_scenario = Some(Some(i));
                    }
                }
            });
            ui.separator();
            ui.label(RichText::new(s.clock()).monospace().size(16.0).color(Color32::from_rgb(140, 230, 140)));
            ui.separator();
            ui.label(RichText::new(format!("WIND {}", s.wind())).monospace());
            ui.label(RichText::new(format!("ATIS {}", s.atis)).monospace());
            ui.separator();
            for (label, dep) in [("DEP", true), ("ARR", false)] {
                ui.label(label);
                for r in s.airport.runway_end_names() {
                    let current = if dep { &s.dep_runway } else { &s.arr_runway };
                    if ui.selectable_label(*current == r, RichText::new(&r).monospace()).clicked() && *current != r {
                        let _ = if dep { s.set_dep_runway(&r) } else { s.set_arr_runway(&r) };
                    }
                }
            }
            ui.separator();
            let pause = if s.paused { "▶ Resume" } else { "⏸ Pause" };
            if ui.button(pause).clicked() {
                s.paused = !s.paused;
            }
            for f in [1.0, 2.0, 4.0, 8.0] {
                if ui.selectable_label(s.speed == f, format!("{f}x")).clicked() {
                    s.speed = f;
                }
            }
            ui.separator();
            if ui.button("+ Arrival").clicked()
                && let Err(e) = s.spawn_arrival(10.0)
            {
                self.cmd_error = Some(e);
            }
            if ui.button("+ Departure").clicked()
                && let Err(e) = s.spawn_departure(Some(3.0))
            {
                self.cmd_error = Some(e);
            }
            ui.checkbox(&mut s.auto_traffic, "Auto traffic");
            let mut voices = self.pilots.enabled;
            if ui
                .checkbox(&mut voices, "🔊 Pilot voices")
                .on_hover_text("Speak pilot transmissions (ElevenLabs)")
                .changed()
            {
                self.pilots.set_enabled(voices, s);
            }
            ui.separator();
            ui.label("View");
            for (p, name) in [(Preset::Ground, "Ground"), (Preset::Tower, "Tower"), (Preset::Approach, "Approach")] {
                if ui.button(name).clicked() {
                    self.view.fit_request = Some(p);
                }
            }
            let up = self.view.up();
            if ui.button("⟲").on_hover_text("Rotate the map 15° anticlockwise").clicked() {
                self.view.rotate(-15.0);
            }
            ui.label(RichText::new(format!("{up:03.0}°↑")).monospace())
                .on_hover_text("Heading at the top of the radar");
            if ui.button("⟳").on_hover_text("Rotate the map 15° clockwise").clicked() {
                self.view.rotate(15.0);
            }
            if ui.selectable_label(up == 0.0, "N↑").on_hover_text("North up").clicked() {
                self.view.up = Some(0.0);
            }
            let default = self.sim.airport.radar_up;
            if default != 0.0
                && ui
                    .selectable_label(up == default, "RWY↔")
                    .on_hover_text("This airport's default: runways horizontal")
                    .clicked()
            {
                self.view.up = Some(default);
            }
            ui.separator();
            let st = &self.sim.stats;
            ui.label(
                RichText::new(format!(
                    "DEP {}  ARR {}  GA {}  LATE HO {}",
                    st.departures, st.arrivals, st.go_arounds, st.late_handoffs
                ))
                .monospace()
                .weak(),
            );
        });
        if let Some(i) = pick {
            self.load_builtin(i);
        }
        if let Some(choice) = pick_scenario {
            self.load_scenario(choice);
        }
    }

    fn bottom(&mut self, ui: &mut egui::Ui) {
        let target = self.selected.and_then(|id| self.sim.get(id)).map(|a| a.callsign.clone());
        ui.horizontal(|ui| {
            {
                let busy = self.ptt.recording.is_some() || self.ptt.pending.is_some();
                let label = if self.ptt.recording.is_some() { "● TX" } else { "🎙 PTT" };
                let btn = egui::Button::new(RichText::new(label).strong()).selected(busy);
                let resp = ui
                    .add(btn.sense(egui::Sense::click_and_drag()))
                    .on_hover_text("Hold to talk (or hold F12), release to send the clearance");
                self.ptt.button_held = resp.is_pointer_button_down_on();
                #[cfg(target_arch = "wasm32")]
                if ui.small_button("⚙").on_hover_text("Voice relay settings").clicked() {
                    self.ptt.relay.open = true;
                }
            }
            ui.label(RichText::new(target.clone().unwrap_or_else(|| "—".into())).monospace().strong().size(15.0));
            let hint = match &target {
                Some(cs) => format!("Instruction for {cs} (e.g. TAXI 27 VIA B D A), or CALLSIGN INSTR …"),
                None => "CALLSIGN INSTRUCTION   e.g.  DLH123 CLR   ·   DEPRWY 19L   ·   ARR 8".into(),
            };
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.cmd)
                    .font(egui::TextStyle::Monospace)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY),
            );
            if self.focus_cmd {
                resp.request_focus();
                self.focus_cmd = false;
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let line = std::mem::take(&mut self.cmd);
                self.run(&line);
                self.focus_cmd = true;
            }
        });
        if let Some((m, err)) = &self.voice_status {
            let c = if *err { Color32::from_rgb(255, 170, 110) } else { Color32::from_rgb(150, 200, 255) };
            ui.label(RichText::new(m).monospace().color(c));
        }
        if let Some(m) = &self.pilots.status {
            ui.label(RichText::new(format!("🔊 {m}")).monospace().color(Color32::from_rgb(255, 170, 110)));
        }
        if let Some(e) = &self.cmd_error {
            ui.label(RichText::new(e).color(Color32::from_rgb(255, 110, 110)));
        } else {
            ui.label(
                RichText::new(format!(
                    "{PTT_HINT}F1 CLR · F2 PUSH · F3 TAXI · F4 LU · F5 CTO · F6 CTL · F7 HO · F8 HOLD · F9 CONT · Esc deselect · \
                     right-click aircraft for menu · drag to pan, scroll to zoom"),
                )
                .weak()
                .small(),
            );
        }
        ui.separator();
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            let start = self.sim.log.len().saturating_sub(300);
            for e in &self.sim.log[start..] {
                let t = (self.sim.start_clock as f64 + e.time) as u64 % 86_400;
                let ts = format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
                let (who, color) = match &e.who {
                    Who::Atc => ("TWR".to_string(), Color32::from_rgb(140, 230, 140)),
                    Who::Pilot(cs) => (cs.clone(), Color32::from_gray(225)),
                    Who::System => ("SYS".to_string(), Color32::from_rgb(230, 170, 90)),
                };
                ui.label(RichText::new(format!("{ts}  {who:<8} {}", e.text)).monospace().color(color));
            }
        });
    }

    fn strips(&mut self, ui: &mut egui::Ui) {
        const BAYS: &[(&str, &[Phase])] = &[
            ("ARRIVALS", &[Phase::Approach, Phase::GoAround]),
            ("AIRBORNE", &[Phase::Airborne]),
            ("RUNWAY", &[Phase::LiningUp, Phase::LinedUp, Phase::TakeoffRoll, Phase::LandingRoll, Phase::Vacating]),
            ("HOLDING POINT", &[Phase::HoldingShort]),
            ("TAXI", &[Phase::ReadyTaxi, Phase::Taxiing, Phase::Vacated, Phase::TaxiIn]),
            ("PUSH / START", &[Phase::Cleared, Phase::PushingBack]),
            ("CLEARANCE", &[Phase::AtStand]),
            ("PARKED", &[Phase::Parked]),
        ];
        let mut commands: Vec<String> = Vec::new();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (title, phases) in BAYS {
                let list: Vec<&Aircraft> =
                    self.sim.aircraft.iter().filter(|a| !a.unknown && phases.contains(&a.phase)).collect();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(*title).strong().color(Color32::from_gray(170)));
                    ui.label(RichText::new(format!("{}", list.len())).weak());
                });
                for a in list {
                    if let Some(c) = strip(ui, &self.sim, a, &mut self.selected) {
                        commands.push(c);
                    }
                }
                ui.add_space(6.0);
            }
        });
        for c in commands {
            self.run_clicked(&c);
        }
    }
}

/// One flight progress strip. Returns a command if a button was pressed.
fn strip(ui: &mut egui::Ui, sim: &Sim, a: &Aircraft, selected: &mut Option<u32>) -> Option<String> {
    let sel = *selected == Some(a.id);
    let (fill, accent) = match a.kind {
        Kind::Departure => (Color32::from_rgb(28, 44, 64), radar::DEP),
        Kind::Arrival => (Color32::from_rgb(60, 50, 26), radar::ARR),
    };
    let stroke =
        if sel { egui::Stroke::new(2.0, Color32::WHITE) } else { egui::Stroke::new(1.0, accent.gamma_multiply(0.5)) };
    let mut out = None;
    egui::Frame::new().fill(fill).stroke(stroke).corner_radius(3).inner_margin(egui::Margin::symmetric(6, 4)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let cs = RichText::new(&a.callsign).monospace().strong().size(15.0).color(accent);
                if ui.selectable_label(sel, cs).clicked() {
                    *selected = if sel { None } else { Some(a.id) };
                }
                ui.label(RichText::new(format!("{}/{}", a.actype, a.wake)).monospace());
                let route = match a.kind {
                    Kind::Departure => format!("→{}", a.ades),
                    Kind::Arrival => format!("{}→", a.adep),
                };
                ui.label(RichText::new(route).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("RWY {}", a.runway)).monospace().weak());
                    ui.label(RichText::new(format!("STD {}", sim.airport.nodes[a.stand].name)).monospace().weak());
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(a.phase.label()).monospace().color(Color32::from_gray(210)));
                if let Some(sid) = &a.sid {
                    ui.label(RichText::new(sid).monospace().weak());
                }
                if let Some(sq) = a.squawk {
                    ui.label(RichText::new(format!("{sq:04}")).monospace().weak());
                }
                if a.holding {
                    ui.label(RichText::new("HOLDING").monospace().color(Color32::from_rgb(255, 140, 80)));
                }
                if a.cleared_land || a.cleared_takeoff {
                    ui.label(RichText::new("CLRD").monospace().color(Color32::from_rgb(120, 255, 140)));
                }
                if let Some(r) = a.request {
                    ui.label(
                        RichText::new(r.label())
                            .monospace()
                            .strong()
                            .background_color(Color32::from_rgb(200, 160, 30))
                            .color(Color32::BLACK),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for act in sim.actions(a).into_iter().rev() {
                        if ui.small_button(act.command()).on_hover_text(act.label()).clicked() {
                            out = Some(format!("{} {}", a.callsign, act.command()));
                        }
                    }
                });
            });
        },
    );
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn random_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

#[cfg(target_arch = "wasm32")]
fn random_seed() -> u64 {
    (js_sys::Math::random() * u64::MAX as f64) as u64
}

impl eframe::App for CwpApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        self.sim.update(dt);
        if self.selected.is_some_and(|id| self.sim.get(id).is_none()) {
            self.selected = None;
        }
        self.hotkeys(ui);
        self.push_to_talk(ui);
        let conn = pilots::Conn {
            #[cfg(target_arch = "wasm32")]
            url: self.ptt.relay.url.clone(),
            #[cfg(target_arch = "wasm32")]
            password: self.ptt.relay.password.clone(),
        };
        self.pilots.update(&self.sim, self.ptt.recording.is_some(), &conn);
        #[cfg(target_arch = "wasm32")]
        if self.ptt.relay.open {
            self.relay_window(ui.ctx());
        }

        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("log").resizable(true).default_size(220.0).show(ui, |ui| self.bottom(ui));
        egui::Panel::right("strips").resizable(true).default_size(430.0).min_size(320.0).show(ui, |ui| self.strips(ui));
        let mut menu_cmd = None;
        egui::CentralPanel::no_frame().show(ui, |ui| {
            menu_cmd = radar::show(ui, &self.sim, &mut self.view, &mut self.selected, &mut self.silenced);
            // Audible warning while an ALARM is up that has not been silenced.
            let keys: Vec<String> = self.sim.alerts.iter().map(|a| a.key()).collect();
            self.silenced.retain(|k| keys.contains(k));
            let alarm = !self.sim.paused
                && self
                    .sim
                    .alerts
                    .iter()
                    .any(|a| a.stage == cwp::sim::Stage::Alarm && !self.silenced.contains(&a.key()));
            self.alarm.update(alarm, ui.input(|i| i.time));
        });
        if let Some(c) = menu_cmd {
            self.run_clicked(&c);
        }
        ui.ctx().request_repaint();
    }
}
