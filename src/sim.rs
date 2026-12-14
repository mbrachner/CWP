//! Traffic simulation: aircraft, their flight phases and pilot behaviour.

use crate::airport::{Airport, NodeId, NodeKind, RunwayEnd, Traffic};
use crate::geo::{FT, KT, NM, P, Rng, angle_diff, turn_toward};
use std::collections::VecDeque;

const STEP: f32 = 0.1;
const TAXI_SPEED: f32 = 15.0 * KT;
const PUSH_SPEED: f32 = 1.5;
const VR: f32 = 145.0 * KT;
const GLIDE_TAN: f32 = 0.052_408; // tan(3°)
const AIM_POINT: f32 = 300.0;
const BLOCK_DIST: f32 = 70.0;
/// Shortest take-off run a departure accepts; from a shorter entry it backtracks if it can.
const MIN_TORA: f32 = 1800.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Departure,
    Arrival,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    AtStand,
    Cleared,
    PushingBack,
    ReadyTaxi,
    Taxiing,
    HoldingShort,
    LiningUp,
    LinedUp,
    TakeoffRoll,
    Airborne,
    Approach,
    LandingRoll,
    Vacating,
    Vacated,
    TaxiIn,
    Parked,
    GoAround,
    /// Unannounced traffic that has landed on a taxiway (see `Flight::land_on`), rolling out
    /// and taxiing to a stand on its own.
    UnannouncedTaxi,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::AtStand => "STAND",
            Phase::Cleared => "CLRD",
            Phase::PushingBack => "PUSH",
            Phase::ReadyTaxi => "RDY TAXI",
            Phase::Taxiing => "TAXI",
            Phase::HoldingShort => "HOLD SHORT",
            Phase::LiningUp => "LINE UP",
            Phase::LinedUp => "LINED UP",
            Phase::TakeoffRoll => "T/O ROLL",
            Phase::Airborne => "AIRBORNE",
            Phase::Approach => "FINAL",
            Phase::LandingRoll => "LANDED",
            Phase::Vacating => "VACATING",
            Phase::Vacated => "VACATED",
            Phase::TaxiIn => "TAXI IN",
            Phase::Parked => "PARKED",
            Phase::GoAround => "GO AROUND",
            Phase::UnannouncedTaxi => "UNKNOWN",
        }
    }

    pub fn on_ground(self) -> bool {
        !matches!(self, Phase::Airborne | Phase::Approach | Phase::GoAround)
    }
}

/// Something the pilot has asked for and is waiting on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Clearance,
    Pushback,
    Taxi,
    Departure,
    Landing,
    TaxiIn,
}

impl Request {
    pub fn label(self) -> &'static str {
        match self {
            Request::Clearance => "REQ CLR",
            Request::Pushback => "REQ PUSH",
            Request::Taxi => "REQ TAXI",
            Request::Departure => "READY",
            Request::Landing => "REQ LAND",
            Request::TaxiIn => "REQ TAXI",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Aircraft {
    pub id: u32,
    /// Radio callsign. Unknown traffic has one in the scenario file, but it is never shown.
    pub callsign: String,
    /// Unknown traffic: no flight plan, no strip, no label, no radio, takes no instructions.
    pub unknown: bool,
    pub actype: String,
    pub wake: char,
    /// Wingspan, metres.
    pub span: f32,
    pub kind: Kind,
    pub adep: String,
    pub ades: String,
    pub stand: NodeId,
    pub sid: Option<String>,
    pub squawk: Option<u16>,
    /// Runway end in use (departure or landing).
    pub runway: String,
    /// Holding point the aircraft vacated the runway at.
    pub exit_via: String,
    pub pos: P,
    /// Degrees true.
    pub heading: f32,
    /// Ground speed, m/s.
    pub gs: f32,
    /// Altitude, feet MSL.
    pub alt: f32,
    pub phase: Phase,
    /// Taxi nodes still to reach.
    pub route: Vec<NodeId>,
    /// Last node reached.
    pub node: Option<NodeId>,
    pub reverse: bool,
    pub holding: bool,
    pub cleared_land: bool,
    /// Told to continue the approach: the call-in is answered, but not cleared to land.
    pub continuing: bool,
    pub cleared_takeoff: bool,
    pub blocked: bool,
    pub request: Option<Request>,
    pending: Option<(Request, f32)>,
    timer: f32,
    phase_time: f32,
    reminded: bool,
    late: bool,
    pub trail: VecDeque<P>,
    trail_t: f32,
}

impl Aircraft {
    pub fn on_ground(&self) -> bool {
        self.phase.on_ground()
    }
    /// Callsign as the controller sees it: unknown traffic has none.
    pub fn shown_name(&self) -> &str {
        if self.unknown { UNKNOWN_STATION } else { &self.callsign }
    }
    fn set_phase(&mut self, p: Phase) {
        self.phase = p;
        self.phase_time = 0.0;
    }
    fn schedule(&mut self, r: Request, delay: f32) {
        self.pending = Some((r, delay));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    Atc,
    Pilot(String),
    System,
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub time: f64,
    pub who: Who,
    pub text: String,
    /// Language of a transmission that is not in English (ISO 639-1, e.g. "no"): spoken as it is.
    pub lang: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub departures: u32,
    pub arrivals: u32,
    pub go_arounds: u32,
    pub late_handoffs: u32,
}

/// What a controller can do with an aircraft right now (used by strips and menus).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Clearance,
    Push,
    Taxi,
    Hold,
    Continue,
    LineUp,
    Takeoff,
    ContinueApproach,
    Land,
    GoAround,
    Handoff,
}

impl Action {
    pub fn command(self) -> &'static str {
        match self {
            Action::Clearance => "CLR",
            Action::Push => "PUSH",
            Action::Taxi => "TAXI",
            Action::Hold => "HOLD",
            Action::Continue => "CONT",
            Action::LineUp => "LU",
            Action::Takeoff => "CTO",
            Action::ContinueApproach => "CTN",
            Action::Land => "CTL",
            Action::GoAround => "GA",
            Action::Handoff => "HO",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Action::Clearance => "Clearance",
            Action::Push => "Pushback",
            Action::Taxi => "Taxi",
            Action::Hold => "Hold position",
            Action::Continue => "Continue taxi",
            Action::LineUp => "Line up & wait",
            Action::Takeoff => "Cleared take-off",
            Action::ContinueApproach => "Continue approach (not a landing clearance)",
            Action::Land => "Cleared to land",
            Action::GoAround => "Go around",
            Action::Handoff => "Hand off",
        }
    }
}

#[derive(Clone, Copy)]
struct Snap {
    id: u32,
    pos: P,
    ground: bool,
    /// Standing on its stand (parked or not yet pushed): off the taxi lane, never blocks.
    on_stand: bool,
    /// Runway index when on a runway surface (ground only).
    on_runway: Option<usize>,
}

enum Ev {
    Say(Who, String),
    Remove(u32),
    Turnaround(u32),
    GoAround,
    LateHandoff,
    Arrived,
    Flash(String),
}

const AIRLINES: &[&str] = &["DLH", "BAW", "AFR", "KLM", "EZY", "RYR", "SWR", "AUA", "SAS", "EWG", "IBE", "TAP"];
const DESTS: &[&str] =
    &["EDDM", "EGLL", "LFPG", "EHAM", "LOWW", "LSZH", "EKCH", "ESSA", "LEMD", "LIRF", "EPWA", "EBBR"];
/// Types flown when the airport names none.
const DEFAULT_TYPES: &[&str] = &["A320", "A20N", "A321", "B738", "B38M", "E190", "CRJ9", "AT76", "A333", "B789"];
/// ICAO type, wake category, wingspan in metres.
const TYPES: &[(&str, char, f32)] = &[
    ("A320", 'M', 35.8),
    ("A20N", 'M', 35.8),
    ("A321", 'M', 35.8),
    ("B738", 'M', 35.8),
    ("B38M", 'M', 35.9),
    ("E190", 'M', 28.7),
    ("CRJ9", 'M', 24.9),
    ("AT76", 'M', 27.1),
    ("A333", 'H', 60.3),
    ("B789", 'H', 60.1),
    ("DH8D", 'M', 28.4),
    ("E295", 'M', 35.1),
    ("A332", 'H', 60.3),
    // Not an aircraft: Santa's sleigh with reindeer, for the Bergen evening scenario.
    ("SLEI", 'L', 4.0),
];
/// Alert stages of the SMAS specification: INFORMATION (a potentially hazardous situation)
/// and ALARM (a critical situation that needs immediate action, with an audible warning).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Information,
    Alarm,
}

/// One active alert, as listed in the alert window: where, who, what.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub stage: Stage,
    /// Where it happens: "RWY 17/35", "TWY Y", "STAND 28", "AIR".
    pub location: String,
    /// Aircraft involved (ids), and their identification as shown.
    pub ids: Vec<u32>,
    pub names: Vec<String>,
    /// Alert text, e.g. "RUNWAY INCURSION", "NON COOP".
    pub text: String,
}

impl Alert {
    /// Stable key, e.g. to remember that the controller silenced this alert.
    pub fn key(&self) -> String {
        format!("{}|{}|{:?}", self.text, self.location, self.ids)
    }
}

/// How a station without a callsign (unknown traffic) appears in the log.
pub const UNKNOWN_STATION: &str = "UNKNOWN";

/// Where an aircraft is, for the alert window.
fn where_is(ap: &Airport, a: &Aircraft) -> String {
    if !a.on_ground() {
        return "AIR".into();
    }
    if let Some(n) = a.node {
        if ap.nodes[n].kind == NodeKind::Stand {
            return format!("STAND {}", ap.nodes[n].name);
        }
        let twy = a
            .route
            .first()
            .and_then(|&m| ap.edge_between(n, m))
            .or_else(|| ap.neighbors(n).map(|(_, e)| e).find(|e| !e.taxiway.is_empty()))
            .map(|e| e.taxiway.clone())
            .unwrap_or_default();
        if let Some(r) = ap.runway_at(a.pos, 5.0) {
            return format!("RWY {}", ap.runways[r].names.join("/"));
        }
        if !twy.is_empty() && twy != "RWY" {
            return format!("TWY {twy}");
        }
    }
    "APRON".into()
}

/// Type designator, wake category and wingspan of a type the simulator knows.
pub fn aircraft_type(name: &str) -> Option<(&'static str, char, f32)> {
    TYPES.iter().find(|t| t.0.eq_ignore_ascii_case(name)).copied()
}

const SID_FIXES: &[&str] = &["KERAX", "LOTIM", "NUBOS", "RAVEN", "TISKO"];

pub struct Sim {
    pub airport: Airport,
    pub aircraft: Vec<Aircraft>,
    /// Simulation seconds since start.
    pub time: f64,
    pub start_clock: u32,
    /// Runway end used for departures.
    pub dep_runway: String,
    /// Runway end used for arrivals.
    pub arr_runway: String,
    pub wind_dir: u32,
    pub wind_kt: u32,
    pub atis: char,
    pub log: Vec<LogEntry>,
    /// Alerts that are currently true (re-evaluated every step), most severe first.
    pub alerts: Vec<Alert>,
    /// Short-lived notices (late hand-offs, ...), shown until they expire.
    pub notices: Vec<String>,
    flashes: Vec<(String, f64)>,
    pub stats: Stats,
    pub paused: bool,
    pub speed: f32,
    pub auto_traffic: bool,
    /// Name of the fixed scenario being flown, if any.
    pub scenario: Option<String>,
    /// Scenario flights that have not appeared yet, earliest first.
    script: VecDeque<crate::scenario::Flight>,
    script_done: bool,
    rng: Rng,
    next_id: u32,
    next_arrival: f64,
    next_departure: f64,
    acc: f32,
}

impl Sim {
    pub fn new(airport: Airport, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let fallback = airport.runway_end_names().last().cloned().unwrap_or_default();
        let dep_runway = airport.default_departure.clone().unwrap_or(fallback);
        let arr_runway = airport.default_arrival.clone().unwrap_or_else(|| dep_runway.clone());
        let hdg = airport.runway_end(&arr_runway).map(|e| e.heading).unwrap_or(0.0);
        let wind_dir = ((hdg + rng.range(-30.0, 30.0)) / 10.0).round() as u32 * 10 % 360;
        let wind_kt = rng.range(4.0, 13.0) as u32;
        let atis = (b'A' + rng.below(26) as u8) as char;
        Self {
            airport,
            aircraft: Vec::new(),
            time: 0.0,
            start_clock: 14 * 3600,
            dep_runway,
            arr_runway,
            wind_dir: if wind_dir == 0 { 360 } else { wind_dir },
            wind_kt,
            atis,
            log: Vec::new(),
            alerts: Vec::new(),
            notices: Vec::new(),
            flashes: Vec::new(),
            stats: Stats::default(),
            paused: false,
            speed: 1.0,
            auto_traffic: true,
            scenario: None,
            script: VecDeque::new(),
            script_done: false,
            rng,
            next_id: 1,
            next_arrival: 150.0,
            next_departure: 200.0,
            acc: 0.0,
        }
    }

    /// A session with some initial traffic.
    pub fn with_scenario(airport: Airport, seed: u64) -> Self {
        let mut s = Self::new(airport, seed);
        let rwy = s.runways_in_use();
        s.system(format!("{} {} tower position open. {rwy}, ATIS {}.", s.airport.icao, s.airport.name, s.atis));
        for delay in [3.0, 35.0, 80.0] {
            let _ = s.spawn_departure(Some(delay));
        }
        let _ = s.spawn_arrival(7.0);
        s
    }

    /// A session flying a fixed scenario: its runway, wind, ATIS, clock and flights; no random
    /// traffic and no turnarounds.
    pub fn from_scenario(airport: Airport, sc: &crate::scenario::Scenario) -> Result<Self, String> {
        if sc.airport != airport.icao {
            return Err(format!("scenario {} is for {}, not {}", sc.name, sc.airport, airport.icao));
        }
        let mut s = Self::new(airport, sc.seed);
        s.set_runway(&sc.runway)?;
        s.log.clear();
        s.auto_traffic = false;
        s.start_clock = sc.start_seconds()?;
        s.wind_dir = sc.wind.0;
        s.wind_kt = sc.wind.1;
        s.atis = sc.atis;
        s.scenario = Some(sc.name.clone());
        s.script = sc.flights.iter().cloned().collect();
        let rwy = s.runways_in_use();
        s.system(format!("{} {} tower position open. {rwy}, ATIS {}.", s.airport.icao, s.airport.name, s.atis));
        s.system(format!("Scenario: {}. {}", sc.name, sc.description));
        s.scripted_traffic();
        Ok(s)
    }

    /// Bring in the scenario flights that are due. An arrival that would be too close behind
    /// another one on final comes 20 s later.
    fn scripted_traffic(&mut self) {
        while self.script.front().is_some_and(|f| f.at <= self.time) {
            let f = self.script.pop_front().unwrap();
            match self.spawn_flight(&f) {
                Ok(()) => {}
                Err(e) if e.contains("too close") => {
                    let mut f = f;
                    f.at = self.time + 20.0;
                    let at = self.script.iter().position(|g| g.at > f.at).unwrap_or(self.script.len());
                    self.script.insert(at, f);
                    return;
                }
                Err(e) => self.system(format!("{}: left out ({e}).", f.callsign)),
            }
        }
        if self.scenario.is_some() && self.script.is_empty() && !self.script_done {
            let busy = self.aircraft.iter().any(|a| a.phase != Phase::Parked);
            if !busy {
                self.script_done = true;
                let st = &self.stats;
                let msg = format!(
                    "Scenario complete: {} departures handed off, {} arrivals on stand, {} go-arounds, {} late hand-offs.",
                    st.departures, st.arrivals, st.go_arounds, st.late_handoffs
                );
                self.system(msg);
            }
        }
    }

    fn spawn_flight(&mut self, f: &crate::scenario::Flight) -> Result<(), String> {
        let t = aircraft_type(&f.actype).ok_or("unknown type")?;
        let wanted = self.airport.find_node(NodeKind::Stand, &f.stand);
        let stand = match wanted {
            Some(st) if self.stand_free(st) && self.stand_fits(st, t.2) => st,
            _ => self.free_stand(t.2).ok_or("no free stand")?,
        };
        if let Some(twy) = &f.land_on {
            return self.spawn_unannounced(f, t, stand, twy);
        }
        let id = if let Some(to) = &f.to {
            let ap = &self.airport;
            let (pos, heading, alt) = (ap.nodes[stand].pos, ap.stand_heading(stand), ap.elevation_ft);
            let mut ac = self.blank(t, Kind::Departure, stand, pos, heading, alt, Phase::AtStand);
            ac.node = Some(stand);
            ac.ades = to.clone();
            ac.schedule(Request::Clearance, f.call.unwrap_or(5.0));
            let id = ac.id;
            self.aircraft.push(ac);
            id
        } else {
            self.spawn_arrival_with(f.final_nm.unwrap_or(10.0), Some((t, stand)))?
        };
        let a = self.aircraft.iter_mut().find(|a| a.id == id).unwrap();
        a.callsign = f.callsign.clone();
        if let Some(from) = &f.from {
            a.adep = from.clone();
        }
        Ok(())
    }

    /// Unknown traffic that has just landed on taxiway `twy` without a word and taxis to `stand`
    /// on its own. It appears at the moment of touchdown, at the start of the longest straight
    /// stretch of that taxiway on its way to the stand, rolling at landing speed.
    fn spawn_unannounced(
        &mut self,
        f: &crate::scenario::Flight,
        t: (&'static str, char, f32),
        stand: NodeId,
        twy: &str,
    ) -> Result<(), String> {
        let (route, _) =
            self.airport.taxiway_landing(twy, stand).ok_or_else(|| format!("no straight stretch of {twy}"))?;
        let ap = &self.airport;
        let (td, next) = (ap.nodes[route[0]].pos, ap.nodes[route[1]].pos);
        let (heading, alt) = ((next - td).heading(), ap.elevation_ft);
        let mut ac = self.blank(t, Kind::Arrival, stand, td, heading, alt, Phase::UnannouncedTaxi);
        ac.callsign = f.callsign.clone();
        ac.unknown = true;
        ac.adep = String::new();
        ac.ades = String::new();
        ac.gs = 110.0 * KT;
        ac.node = Some(route[0]);
        ac.route = route[1..].to_vec();
        self.aircraft.push(ac);
        if let Some(text) = &f.says {
            self.pilot(UNKNOWN_STATION, text.clone());
            self.log.last_mut().unwrap().lang = f.language.clone().filter(|l| l != "en");
        }
        Ok(())
    }

    pub fn tower_name(&self) -> String {
        format!("{} Tower", self.airport.radio_name)
    }

    pub fn clock(&self) -> String {
        let t = (self.start_clock as f64 + self.time) as u64 % 86_400;
        format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    }

    pub fn wind(&self) -> String {
        format!("{:03}/{:02}", self.wind_dir, self.wind_kt)
    }

    pub fn get(&self, id: u32) -> Option<&Aircraft> {
        self.aircraft.iter().find(|a| a.id == id)
    }

    pub fn find_callsign(&self, cs: &str) -> Option<u32> {
        self.aircraft.iter().find(|a| !a.unknown && a.callsign.eq_ignore_ascii_case(cs)).map(|a| a.id)
    }

    fn say(&mut self, who: Who, text: String) {
        self.log.push(LogEntry { time: self.time, who, text, lang: None });
    }
    pub fn system(&mut self, text: String) {
        self.say(Who::System, text);
    }
    fn atc(&mut self, text: String) {
        self.say(Who::Atc, text);
    }
    fn pilot(&mut self, cs: &str, text: String) {
        self.say(Who::Pilot(cs.to_string()), text);
    }

    /// "Runway 27 in use" or "Departures 01L, arrivals 01R".
    pub fn runways_in_use(&self) -> String {
        if self.dep_runway == self.arr_runway {
            format!("Runway {} in use", self.dep_runway)
        } else {
            format!("Departures runway {}, arrivals runway {}", self.dep_runway, self.arr_runway)
        }
    }

    /// Use one runway end for both departures and arrivals.
    pub fn set_runway(&mut self, name: &str) -> Result<(), String> {
        let end = self.airport.runway_end(name).ok_or_else(|| format!("unknown runway {name}"))?;
        self.dep_runway = end.name.clone();
        self.arr_runway = end.name;
        self.system(format!("{}. New arrivals and taxi clearances use it.", self.runways_in_use()));
        Ok(())
    }

    pub fn set_dep_runway(&mut self, name: &str) -> Result<(), String> {
        let end = self.airport.runway_end(name).ok_or_else(|| format!("unknown runway {name}"))?;
        self.dep_runway = end.name;
        self.system(format!("{}.", self.runways_in_use()));
        Ok(())
    }

    pub fn set_arr_runway(&mut self, name: &str) -> Result<(), String> {
        let end = self.airport.runway_end(name).ok_or_else(|| format!("unknown runway {name}"))?;
        self.arr_runway = end.name;
        self.system(format!("{}.", self.runways_in_use()));
        Ok(())
    }

    // ----------------------------------------------------------------- spawning

    fn stand_free(&self, stand: NodeId) -> bool {
        !self.aircraft.iter().any(|a| {
            a.stand == stand
                && match a.kind {
                    Kind::Arrival => true,
                    Kind::Departure => matches!(a.phase, Phase::AtStand | Phase::Cleared | Phase::PushingBack),
                }
        })
    }

    fn stand_fits(&self, stand: NodeId, span: f32) -> bool {
        self.airport.nodes[stand].max_wingspan.is_none_or(|m| span <= m + 0.5)
    }

    /// A random free stand that fits the wingspan.
    fn free_stand(&mut self, span: f32) -> Option<NodeId> {
        let free: Vec<NodeId> =
            self.airport.stands().into_iter().filter(|&s| self.stand_free(s) && self.stand_fits(s, span)).collect();
        if free.is_empty() { None } else { Some(*self.rng.pick(&free)) }
    }

    /// Pick an aircraft type and a free stand it fits on.
    fn type_and_stand(&mut self) -> Option<((&'static str, char, f32), NodeId)> {
        for _ in 0..8 {
            let names = &self.airport.traffic.types;
            let own: Vec<_> = TYPES.iter().filter(|t| names.iter().any(|n| n == t.0)).copied().collect();
            let pool: Vec<_> = if own.is_empty() {
                TYPES.iter().filter(|t| DEFAULT_TYPES.contains(&t.0)).copied().collect()
            } else {
                own
            };
            let t = *self.rng.pick(&pool);
            if let Some(s) = self.free_stand(t.2) {
                return Some((t, s));
            }
        }
        None
    }

    /// A random name from the airport's traffic list, or from the defaults if it has none.
    fn pick_name(&mut self, list: fn(&Traffic) -> &Vec<String>, default: &[&str]) -> String {
        let own = list(&self.airport.traffic);
        if own.is_empty() {
            self.rng.pick(default).to_string()
        } else {
            let i = self.rng.below(own.len());
            list(&self.airport.traffic)[i].clone()
        }
    }

    fn new_callsign(&mut self, airline: Option<&str>) -> String {
        loop {
            let al = match airline {
                Some(a) => a.to_string(),
                None => self.pick_name(|t| &t.airlines, AIRLINES),
            };
            let num = 10 + self.rng.below(990);
            let cs = if self.rng.f32() < 0.3 {
                let l = (b'A' + self.rng.below(26) as u8) as char;
                format!("{al}{}{l}", num % 100)
            } else {
                format!("{al}{num}")
            };
            if self.find_callsign(&cs).is_none() {
                return cs;
            }
        }
    }

    fn new_squawk(&mut self) -> u16 {
        let mut code = 0u16;
        code = code * 10 + 4 + self.rng.below(3) as u16;
        for _ in 0..3 {
            code = code * 10 + self.rng.below(8) as u16;
        }
        code
    }

    #[allow(clippy::too_many_arguments)]
    fn blank(
        &mut self,
        (t, w, span): (&str, char, f32),
        kind: Kind,
        stand: NodeId,
        pos: P,
        heading: f32,
        alt: f32,
        phase: Phase,
    ) -> Aircraft {
        let id = self.next_id;
        self.next_id += 1;
        let callsign = self.new_callsign(None);
        let other = self.pick_name(|t| &t.destinations, DESTS);
        let (adep, ades) = match kind {
            Kind::Departure => (self.airport.icao.clone(), other),
            Kind::Arrival => (other, self.airport.icao.clone()),
        };
        Aircraft {
            id,
            callsign,
            actype: t.to_string(),
            wake: w,
            span,
            kind,
            adep,
            ades,
            stand,
            sid: None,
            squawk: None,
            runway: match kind {
                Kind::Departure => self.dep_runway.clone(),
                Kind::Arrival => self.arr_runway.clone(),
            },
            exit_via: String::new(),
            pos,
            heading,
            gs: 0.0,
            alt,
            phase,
            route: Vec::new(),
            node: None,
            reverse: false,
            holding: false,
            cleared_land: false,
            continuing: false,
            cleared_takeoff: false,
            blocked: false,
            request: None,
            pending: None,
            timer: 0.0,
            phase_time: 0.0,
            reminded: false,
            late: false,
            trail: VecDeque::new(),
            trail_t: 0.0,
            unknown: false,
        }
    }

    /// Add a departure at a free stand. `delay` = seconds until it calls for clearance.
    pub fn spawn_departure(&mut self, delay: Option<f32>) -> Result<u32, String> {
        let (t, stand) = self.type_and_stand().ok_or("no free stand")?;
        let ap = &self.airport;
        let pos = ap.nodes[stand].pos;
        let heading = ap.stand_heading(stand);
        let alt = ap.elevation_ft;
        let mut ac = self.blank(t, Kind::Departure, stand, pos, heading, alt, Phase::AtStand);
        ac.node = Some(stand);
        let d = delay.unwrap_or_else(|| self.rng.range(5.0, 40.0));
        ac.schedule(Request::Clearance, d);
        let id = ac.id;
        self.aircraft.push(ac);
        Ok(id)
    }

    /// Add an arrival established on final at `dist_nm` from the threshold of the arrival runway.
    pub fn spawn_arrival(&mut self, dist_nm: f32) -> Result<u32, String> {
        self.spawn_arrival_with(dist_nm, None)
    }

    #[allow(clippy::type_complexity)]
    fn spawn_arrival_with(
        &mut self,
        dist_nm: f32,
        given: Option<((&'static str, char, f32), NodeId)>,
    ) -> Result<u32, String> {
        let end = self.airport.runway_end(&self.arr_runway).ok_or("no arrival runway")?;
        let too_close = self.aircraft.iter().any(|a| {
            matches!(a.phase, Phase::Approach)
                && a.runway == end.name
                && (-(a.pos - end.threshold).dot(end.dir) - dist_nm * NM).abs() < 3.5 * NM
        });
        if too_close {
            return Err("another arrival is too close on final".into());
        }
        let (t, stand) = match given {
            Some(g) => g,
            None => self.type_and_stand().ok_or("no free stand")?,
        };
        let pos = end.threshold - end.dir * (dist_nm * NM);
        let alt = self.airport.elevation_ft + (dist_nm * NM + AIM_POINT) * GLIDE_TAN / FT;
        let mut ac = self.blank(t, Kind::Arrival, stand, pos, end.heading, alt, Phase::Approach);
        ac.gs = 160.0 * KT;
        ac.squawk = Some(self.new_squawk());
        ac.schedule(Request::Landing, 1.0);
        let id = ac.id;
        self.aircraft.push(ac);
        Ok(id)
    }

    // ----------------------------------------------------------------- actions

    pub fn actions(&self, ac: &Aircraft) -> Vec<Action> {
        use Action::*;
        if ac.unknown {
            return vec![];
        }
        match ac.phase {
            Phase::AtStand => vec![Clearance],
            Phase::Cleared => vec![Push],
            Phase::ReadyTaxi | Phase::Vacated => vec![Taxi],
            Phase::Taxiing | Phase::TaxiIn => vec![if ac.holding { Continue } else { Hold }, Taxi],
            Phase::HoldingShort => vec![LineUp, Takeoff],
            Phase::LiningUp | Phase::LinedUp if !ac.cleared_takeoff => vec![Takeoff],
            Phase::Airborne => vec![Handoff],
            Phase::Approach if !ac.cleared_land && !ac.continuing => vec![ContinueApproach, Land, GoAround],
            Phase::Approach if !ac.cleared_land => vec![Land, GoAround],
            Phase::Approach => vec![GoAround],
            Phase::GoAround => vec![Handoff],
            _ => vec![],
        }
    }

    fn idx(&self, id: u32) -> Result<usize, String> {
        self.aircraft.iter().position(|a| a.id == id).ok_or_else(|| "aircraft no longer exists".to_string())
    }

    fn unable(&self, i: usize, what: &str) -> String {
        let a = &self.aircraft[i];
        format!("{}: cannot {what} while {}", a.callsign, a.phase.label())
    }

    pub fn clearance(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        if self.aircraft[i].phase != Phase::AtStand {
            return Err(self.unable(i, "give clearance"));
        }
        let end = self.airport.runway_end(&self.dep_runway).ok_or("no departure runway")?;
        let suffix = if end.dir.x < 0.0 { 'W' } else { 'E' };
        let fix = self.pick_name(|t| &t.sid_fixes, SID_FIXES);
        let sid = format!("{fix}{}{suffix}", 1 + self.rng.below(3));
        let sq = self.new_squawk();
        let delay = self.rng.range(15.0, 45.0);
        let a = &mut self.aircraft[i];
        a.sid = Some(sid.clone());
        a.squawk = Some(sq);
        a.runway = end.name.clone();
        a.request = None;
        a.set_phase(Phase::Cleared);
        a.schedule(Request::Pushback, delay);
        let (cs, ades) = (a.callsign.clone(), a.ades.clone());
        self.atc(format!("{cs}, cleared to {ades} via {sid} departure, runway {}, squawk {sq:04}.", end.name));
        self.pilot(&cs, format!("Cleared {ades} {sid}, runway {}, squawk {sq:04}, {cs}.", end.name));
        Ok(())
    }

    pub fn pushback(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        if self.aircraft[i].phase != Phase::Cleared {
            return Err(self.unable(i, "push back"));
        }
        let path = self.airport.pushback_path(self.aircraft[i].stand).ok_or("stand has no lead-in")?;
        let epos = self.airport.nodes[*path.last().ok_or("stand has no lead-in")?].pos;
        let cs = self.aircraft[i].callsign.clone();
        let traffic = self.aircraft.iter().any(|o| o.id != id && o.on_ground() && o.pos.dist(epos) < 60.0);
        self.atc(format!("{cs}, push back approved."));
        if traffic {
            self.pilot(&cs, format!("Unable, traffic behind us, {cs}."));
            return Ok(());
        }
        let a = &mut self.aircraft[i];
        a.route = path;
        a.reverse = true;
        a.request = None;
        a.pending = None;
        a.set_phase(Phase::PushingBack);
        self.pilot(&cs, format!("Pushing back, {cs}."));
        Ok(())
    }

    /// Taxi to a runway (`target` = runway end or intersection holding point) or, for arrivals, a stand.
    pub fn taxi(&mut self, id: u32, target: Option<&str>, via: &[String]) -> Result<(), String> {
        let i = self.idx(id)?;
        let a = &self.aircraft[i];
        let ok = match a.kind {
            Kind::Departure => matches!(a.phase, Phase::ReadyTaxi | Phase::Taxiing | Phase::HoldingShort),
            Kind::Arrival => matches!(a.phase, Phase::Vacated | Phase::TaxiIn),
        };
        if !ok {
            return Err(self.unable(i, "taxi"));
        }
        let mid_edge = !a.route.is_empty();
        let start = if mid_edge { a.route[0] } else { a.node.ok_or("aircraft position unknown")? };
        let ap = &self.airport;
        let (dest, runway, stand) = match a.kind {
            Kind::Departure => {
                let t = target.unwrap_or(&self.dep_runway);
                if let Some(end) = ap.runway_end(t) {
                    (ap.holding_for_end(&end).ok_or("runway has no holding point")?, end.name, a.stand)
                } else if let Some(h) = ap.find_node(NodeKind::Holding, t) {
                    // Intersection: the direction of that runway closest to the departure runway's.
                    let hold = ap.hold(h).ok_or_else(|| format!("{t} does not lead onto a runway"))?;
                    let dep_hdg = ap.runway_end(&self.dep_runway).map(|e| e.heading).unwrap_or(0.0);
                    let rwy = ap.runways[hold.runway]
                        .names
                        .iter()
                        .filter_map(|n| ap.runway_end(n))
                        .min_by(|x, y| {
                            angle_diff(x.heading, dep_hdg).abs().total_cmp(&angle_diff(y.heading, dep_hdg).abs())
                        })
                        .map(|e| e.name)
                        .ok_or("runway not found")?;
                    (h, rwy, a.stand)
                } else {
                    return Err(format!("unknown runway or holding point {t}"));
                }
            }
            Kind::Arrival => {
                let stand = match target {
                    None => a.stand,
                    Some(t) => {
                        let s = ap.find_node(NodeKind::Stand, t).ok_or_else(|| format!("unknown stand {t}"))?;
                        if s != a.stand && !self.stand_free(s) {
                            return Err(format!("stand {t} is occupied"));
                        }
                        if !self.stand_fits(s, a.span) {
                            return Err(format!("stand {t} is too small for a {}", a.actype));
                        }
                        s
                    }
                };
                (stand, a.runway.clone(), stand)
            }
        };
        let route = ap.route(start, dest, via).ok_or("no taxi route found (check VIA)")?;
        let names: Vec<String> = ap.route_taxiways(&route).into_iter().filter(|n| n != &ap.nodes[dest].name).collect();
        let dest_name = ap.nodes[dest].name.clone();
        let a = &mut self.aircraft[i];
        a.route = if mid_edge { route } else { route[1..].to_vec() };
        a.reverse = false;
        a.holding = false;
        a.request = None;
        a.pending = None;
        a.stand = stand;
        a.runway = runway.clone();
        let cs = a.callsign.clone();
        let via_txt = if names.is_empty() { String::new() } else { format!(" via {}", names.join(", ")) };
        match a.kind {
            Kind::Departure => {
                a.set_phase(Phase::Taxiing);
                self.atc(format!("{cs}, taxi to holding point {dest_name} runway {runway}{via_txt}."));
                self.pilot(&cs, format!("Taxi to holding point {dest_name} runway {runway}{via_txt}, {cs}."));
            }
            Kind::Arrival => {
                a.set_phase(Phase::TaxiIn);
                self.atc(format!("{cs}, taxi to stand {dest_name}{via_txt}."));
                self.pilot(&cs, format!("Taxi to stand {dest_name}{via_txt}, {cs}."));
            }
        }
        Ok(())
    }

    pub fn hold(&mut self, id: u32, hold: bool) -> Result<(), String> {
        let i = self.idx(id)?;
        if !matches!(self.aircraft[i].phase, Phase::Taxiing | Phase::TaxiIn | Phase::PushingBack) {
            return Err(self.unable(i, if hold { "hold position" } else { "continue" }));
        }
        let a = &mut self.aircraft[i];
        a.holding = hold;
        let cs = a.callsign.clone();
        if hold {
            self.atc(format!("{cs}, hold position."));
            self.pilot(&cs, format!("Holding position, {cs}."));
        } else {
            self.atc(format!("{cs}, continue taxi."));
            self.pilot(&cs, format!("Continue taxi, {cs}."));
        }
        Ok(())
    }

    /// Line-up path for the aircraft at a holding point, and whether it backtracks. An entry with
    /// less than `MIN_TORA` ahead backtracks to the threshold, but only where no holding point
    /// of that runway end gives `MIN_TORA` (no taxiway to the threshold, as at Tromsø).
    fn line_up_plan(&mut self, i: usize) -> Result<(Vec<NodeId>, bool), String> {
        let a = &self.aircraft[i];
        let h = a.node.ok_or("aircraft position unknown")?;
        let ap = &self.airport;
        let hold = ap.hold(h).ok_or("not at a runway holding point")?;
        let end = ap.runway_end(&a.runway).ok_or("unknown runway")?;
        if hold.runway != end.runway {
            return Err(format!("{}: holding point {} is not for runway {}", a.callsign, ap.nodes[h].name, end.name));
        }
        let remaining = ap.remaining_from(h, &end);
        if remaining >= MIN_TORA {
            return Ok((ap.line_up_path(h).ok_or("no path onto the runway")?, false));
        }
        let full = ap.holding_for_end(&end).map_or(0.0, |f| ap.remaining_from(f, &end));
        if full < MIN_TORA
            && let Some(path) = ap.backtrack_path(h, &end)
        {
            let from = path.last().map_or(0.0, |&n| (end.far - ap.nodes[n].pos).dot(end.dir));
            if from >= MIN_TORA {
                return Ok((path, true));
            }
        }
        let cs = a.callsign.clone();
        let msg = format!("Negative, {cs} requires more runway than {remaining:.0} m from {}.", ap.nodes[h].name);
        self.pilot(&cs, msg);
        Err(format!("{cs}: not enough runway remaining ({remaining:.0} m)"))
    }

    fn line_up_setup(&mut self, i: usize, path: Vec<NodeId>) {
        let a = &mut self.aircraft[i];
        a.route = path;
        a.request = None;
        a.pending = None;
        a.set_phase(Phase::LiningUp);
    }

    pub fn line_up(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        if self.aircraft[i].phase != Phase::HoldingShort {
            return Err(self.unable(i, "line up"));
        }
        let (cs, rwy) = (self.aircraft[i].callsign.clone(), self.aircraft[i].runway.clone());
        let plan = self.line_up_plan(i);
        let back = if matches!(plan, Ok((_, true))) { "backtrack, " } else { "" };
        self.atc(format!("{cs}, runway {rwy}, {back}line up and wait."));
        let (path, _) = plan?;
        self.line_up_setup(i, path);
        let back = if back.is_empty() { "" } else { "Backtracking, " };
        let lining = if back.is_empty() { "Lining up" } else { "lining up" };
        self.pilot(&cs, format!("{back}{lining} and waiting runway {rwy}, {cs}."));
        Ok(())
    }

    pub fn takeoff(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        let phase = self.aircraft[i].phase;
        if !matches!(phase, Phase::HoldingShort | Phase::LiningUp | Phase::LinedUp) {
            return Err(self.unable(i, "take off"));
        }
        let (cs, rwy) = (self.aircraft[i].callsign.clone(), self.aircraft[i].runway.clone());
        let wind = self.wind();
        let plan = (phase == Phase::HoldingShort).then(|| self.line_up_plan(i));
        let back = if matches!(plan, Some(Ok((_, true)))) { "backtrack, " } else { "" };
        self.atc(format!("{cs}, wind {wind}, runway {rwy}, {back}cleared for take-off."));
        if let Some(plan) = plan {
            let (path, _) = plan?;
            self.line_up_setup(i, path);
        }
        let a = &mut self.aircraft[i];
        a.cleared_takeoff = true;
        a.request = None;
        self.pilot(&cs, format!("Cleared for take-off runway {rwy}, {cs}."));
        Ok(())
    }

    /// "Continue approach": answers the call-in; the landing clearance is still to come.
    pub fn continue_approach(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        if self.aircraft[i].phase != Phase::Approach {
            return Err(self.unable(i, "continue the approach"));
        }
        if self.aircraft[i].cleared_land {
            return Err(format!("{}: already cleared to land", self.aircraft[i].callsign));
        }
        let a = &mut self.aircraft[i];
        a.continuing = true;
        a.request = None;
        let (cs, rwy) = (a.callsign.clone(), a.runway.clone());
        self.atc(format!("{cs}, continue approach runway {rwy}."));
        self.pilot(&cs, format!("Continue approach runway {rwy}, {cs}."));
        Ok(())
    }

    pub fn land(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        if self.aircraft[i].phase != Phase::Approach {
            return Err(self.unable(i, "be cleared to land"));
        }
        let wind = self.wind();
        let a = &mut self.aircraft[i];
        a.cleared_land = true;
        a.request = None;
        let (cs, rwy) = (a.callsign.clone(), a.runway.clone());
        self.atc(format!("{cs}, wind {wind}, runway {rwy}, cleared to land."));
        self.pilot(&cs, format!("Cleared to land runway {rwy}, {cs}."));
        Ok(())
    }

    pub fn go_around(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        if self.aircraft[i].phase != Phase::Approach {
            return Err(self.unable(i, "go around"));
        }
        let a = &mut self.aircraft[i];
        a.set_phase(Phase::GoAround);
        a.request = None;
        let cs = a.callsign.clone();
        self.stats.go_arounds += 1;
        self.atc(format!("{cs}, go around, I say again, go around."));
        self.pilot(&cs, format!("Going around, {cs}."));
        Ok(())
    }

    pub fn handoff(&mut self, id: u32) -> Result<(), String> {
        let i = self.idx(id)?;
        let a = &self.aircraft[i];
        let (unit, freq) = match a.phase {
            Phase::Airborne => ("Departure", "119.850"),
            Phase::GoAround => ("Approach", "120.400"),
            _ => return Err(self.unable(i, "hand off")),
        };
        let cs = a.callsign.clone();
        if a.phase == Phase::Airborne {
            self.stats.departures += 1;
        }
        self.atc(format!("{cs}, contact {unit} {freq}, goodbye."));
        self.pilot(&cs, format!("{freq}, {cs}, bye."));
        self.aircraft.remove(i);
        Ok(())
    }

    // ----------------------------------------------------------------- simulation

    /// Advance by `real_dt` seconds of wall time (scaled by `speed`, fixed internal steps).
    pub fn update(&mut self, real_dt: f32) {
        if self.paused {
            return;
        }
        self.acc += real_dt * self.speed;
        let mut n = 0;
        while self.acc >= STEP && n < 400 {
            self.acc -= STEP;
            self.step(STEP);
            n += 1;
        }
    }

    /// Run `secs` seconds of simulation regardless of pause/speed (tests, fast-forward).
    pub fn run_for(&mut self, secs: f32) {
        let steps = (secs / STEP).round() as usize;
        for _ in 0..steps {
            self.step(STEP);
        }
    }

    fn step(&mut self, dt: f32) {
        self.time += dt as f64;
        if self.auto_traffic {
            self.traffic();
        }
        if self.scenario.is_some() {
            self.scripted_traffic();
        }
        let ap = &self.airport;
        let snap: Vec<Snap> = self
            .aircraft
            .iter()
            .map(|a| Snap {
                id: a.id,
                pos: a.pos,
                ground: a.on_ground(),
                on_stand: matches!(a.phase, Phase::AtStand | Phase::Cleared | Phase::Parked),
                on_runway: if a.on_ground() { ap.runway_at(a.pos, 5.0) } else { None },
            })
            .collect();
        let mut evs = Vec::new();
        let tower = self.tower_name();
        for a in &mut self.aircraft {
            tick(a, ap, &snap, dt, &tower, &mut evs);
        }
        for ev in evs {
            match ev {
                Ev::Say(who, text) => self.say(who, text),
                Ev::Remove(id) => self.aircraft.retain(|a| a.id != id),
                Ev::Turnaround(id) => self.turnaround(id),
                Ev::GoAround => self.stats.go_arounds += 1,
                Ev::LateHandoff => self.stats.late_handoffs += 1,
                Ev::Arrived => self.stats.arrivals += 1,
                Ev::Flash(t) => self.flashes.push((t, self.time + 8.0)),
            }
        }
        self.update_alerts();
    }

    fn traffic(&mut self) {
        if self.time >= self.next_arrival {
            self.next_arrival = match self.spawn_arrival(10.0) {
                Ok(_) => self.time + self.rng.range(150.0, 300.0) as f64,
                Err(_) => self.time + 20.0,
            };
        }
        if self.time >= self.next_departure {
            self.next_departure = match self.spawn_departure(None) {
                Ok(_) => self.time + self.rng.range(120.0, 260.0) as f64,
                Err(_) => self.time + 30.0,
            };
        }
    }

    fn turnaround(&mut self, id: u32) {
        let Some(i) = self.aircraft.iter().position(|a| a.id == id) else { return };
        if self.scenario.is_some() {
            // Scenarios have no turnarounds: the aircraft stays on stand.
            self.aircraft[i].timer = f32::INFINITY;
            return;
        }
        let airline: String = self.aircraft[i].callsign.chars().take(3).collect();
        let cs = self.new_callsign(Some(&airline));
        let dest = self.pick_name(|t| &t.destinations, DESTS);
        let delay = self.rng.range(10.0, 40.0);
        let icao = self.airport.icao.clone();
        let rwy = self.dep_runway.clone();
        let a = &mut self.aircraft[i];
        a.callsign = cs;
        a.kind = Kind::Departure;
        a.adep = icao;
        a.ades = dest;
        a.sid = None;
        a.squawk = None;
        a.runway = rwy;
        a.cleared_land = false;
        a.continuing = false;
        a.cleared_takeoff = false;
        a.route.clear();
        a.trail.clear();
        a.set_phase(Phase::AtStand);
        a.schedule(Request::Clearance, delay);
    }

    fn update_alerts(&mut self) {
        let now = self.time;
        self.flashes.retain(|(_, t)| *t > now);
        self.notices = self.flashes.iter().map(|(s, _)| s.clone()).collect();
        let mut alerts: Vec<Alert> = Vec::new();
        let ap = &self.airport;
        let alarm = |location: String, who: &[&Aircraft], text: &str| Alert {
            stage: Stage::Alarm,
            location,
            ids: who.iter().map(|a| a.id).collect(),
            names: who.iter().map(|a| a.shown_name().to_string()).collect(),
            text: text.to_string(),
        };
        for r in 0..ap.runways.len() {
            let rwy = format!("RWY {}", ap.runways[r].names.join("/"));
            let on_rwy: Vec<&Aircraft> =
                self.aircraft.iter().filter(|a| a.on_ground() && ap.runway_at(a.pos, 5.0) == Some(r)).collect();
            if on_rwy.len() >= 2 && on_rwy.iter().any(|a| a.gs > 20.0 * KT) {
                alerts.push(alarm(rwy.clone(), &on_rwy, "RUNWAY INCURSION"));
            }
            for a in &self.aircraft {
                if a.phase == Phase::Approach
                    && a.cleared_land
                    && let Some(end) = ap.runway_end(&a.runway)
                    && end.runway == r
                {
                    let d = -(a.pos - end.threshold).dot(end.dir);
                    if d < 2.0 * NM && !on_rwy.is_empty() {
                        alerts.push(alarm(format!("RWY {}", end.name), &[a], "RWY OCCUPIED"));
                    }
                }
            }
        }
        let ground: Vec<&Aircraft> = self.aircraft.iter().filter(|a| a.on_ground()).collect();
        for (k, a) in ground.iter().enumerate() {
            for b in &ground[k + 1..] {
                let parked = |x: &Aircraft| matches!(x.phase, Phase::AtStand | Phase::Cleared | Phase::Parked);
                if a.pos.dist(b.pos) < 35.0 && !(parked(a) && parked(b)) {
                    alerts.push(alarm(where_is(ap, a), &[a, b], "PROXIMITY"));
                }
            }
        }
        // Non-cooperative traffic (no transponder, no flight plan): ALARM while it moves,
        // INFORMATION once it stands still on a stand, for as long as it is there.
        for a in self.aircraft.iter().filter(|a| a.unknown) {
            let mut al = alarm(where_is(ap, a), &[a], "NON COOP");
            if a.phase == Phase::Parked {
                al.stage = Stage::Information;
            }
            alerts.push(al);
        }
        alerts.sort_by_key(|a| a.stage != Stage::Alarm);
        self.alerts = alerts;
    }

    /// The most severe alert an aircraft is involved in.
    pub fn alert_for(&self, id: u32) -> Option<&Alert> {
        self.alerts.iter().find(|a| a.ids.contains(&id))
    }
}

/// Follow `route` along the taxi graph. Returns true when the route is complete.
/// How far before a runway holding point (its stop bar) a departure stops: its centre, so that
/// the nose (about 20 m ahead) stays clear of the bar.
const HOLD_SHORT_M: f32 = 30.0;

fn follow(a: &mut Aircraft, ap: &Airport, dt: f32, vmax: f32) -> bool {
    follow_short(a, ap, dt, vmax, 0.0)
}

/// Like `follow`, but stops `short` metres before the last node (at most the length of the last
/// leg) and counts as arrived there: `a.node` becomes the last node.
fn follow_short(a: &mut Aircraft, ap: &Airport, dt: f32, vmax: f32, short: f32) -> bool {
    if a.route.is_empty() {
        a.gs = 0.0;
        return true;
    }
    let mut rem = 0.0;
    let mut prev = a.pos;
    for &n in &a.route {
        rem += prev.dist(ap.nodes[n].pos);
        prev = ap.nodes[n].pos;
    }
    let last = *a.route.last().unwrap();
    let leg = match a.route.len() {
        1 => a.node.map_or(rem, |n| ap.nodes[n].pos.dist(ap.nodes[last].pos)),
        k => ap.nodes[a.route[k - 2]].pos.dist(ap.nodes[last].pos),
    };
    let short = short.min(leg - 1.0).max(0.0);
    if short > 0.0 && rem <= short + 0.05 {
        a.route.clear();
        a.node = Some(last);
        a.gs = 0.0;
        return true;
    }
    let rem = rem - short;
    let mut target = vmax.min((2.0 * 1.2 * rem).sqrt() + 0.3);
    if a.route.len() >= 2 && !a.reverse {
        let p0 = ap.nodes[a.route[0]].pos;
        let p1 = ap.nodes[a.route[1]].pos;
        let d0 = a.pos.dist(p0);
        if d0 > 0.5 && d0 < 60.0 && angle_diff((p0 - a.pos).heading(), (p1 - p0).heading()).abs() > 35.0 {
            target = target.min(4.0 + d0 * 0.08);
        }
    }
    if a.blocked || a.holding {
        target = 0.0;
    }
    a.gs = if a.gs < target { (a.gs + 1.0 * dt).min(target) } else { (a.gs - 2.0 * dt).max(target) };
    let mut d = a.gs * dt;
    while d > 0.0 && !a.route.is_empty() {
        let tp = ap.nodes[a.route[0]].pos;
        let seg = tp - a.pos;
        let l = seg.len();
        if a.route.len() == 1 && short > 0.0 && l - short <= d {
            a.pos += seg.norm() * (l - short).max(0.0);
            a.route.clear();
            a.node = Some(last);
            break;
        }
        if l <= d {
            a.pos = tp;
            d -= l;
            a.node = Some(a.route.remove(0));
        } else {
            a.pos += seg.norm() * d;
            d = 0.0;
        }
    }
    if !a.reverse
        && let Some(&n) = a.route.first()
    {
        let seg = ap.nodes[n].pos - a.pos;
        if seg.len() > 0.5 {
            a.heading = turn_toward(a.heading, seg.heading(), 30.0 * dt);
        }
    }
    if a.route.is_empty() {
        a.gs = 0.0;
        true
    } else {
        false
    }
}

fn blocked_by_traffic(a: &Aircraft, snap: &[Snap]) -> bool {
    snap.iter().any(|s| {
        if s.id == a.id || !s.ground || s.on_stand {
            return false;
        }
        let v = s.pos - a.pos;
        let d = v.len();
        d > 0.1 && d < BLOCK_DIST && angle_diff(a.heading, v.heading()).abs() < 40.0
    })
}

fn request_text(a: &Aircraft, ap: &Airport, tower: &str, r: Request) -> String {
    let cs = &a.callsign;
    match r {
        Request::Clearance => {
            format!("{tower}, {cs}, stand {}, {}, request clearance to {}.", ap.nodes[a.stand].name, a.actype, a.ades)
        }
        Request::Pushback => format!("{cs}, request push back."),
        Request::Taxi => format!("{cs}, request taxi."),
        Request::Departure => {
            let hp = a.node.map(|n| ap.nodes[n].name.clone()).unwrap_or_default();
            format!("{cs}, holding point {hp} runway {}, ready for departure.", a.runway)
        }
        Request::Landing => {
            let d = ap.runway_end(&a.runway).map(|e| -(a.pos - e.threshold).dot(e.dir) / NM).unwrap_or(0.0);
            format!("{tower}, {cs}, {}, established ILS runway {}, {d:.0} miles.", a.actype, a.runway)
        }
        Request::TaxiIn => {
            format!("{cs}, runway vacated via {}, request taxi to stand.", a.exit_via)
        }
    }
}

fn tick(a: &mut Aircraft, ap: &Airport, snap: &[Snap], dt: f32, tower: &str, evs: &mut Vec<Ev>) {
    a.phase_time += dt;
    let elev = ap.elevation_ft;
    let cs = a.callsign.clone();
    let say = |evs: &mut Vec<Ev>, t: String| evs.push(Ev::Say(Who::Pilot(cs.clone()), t));

    if let Some((r, t)) = a.pending {
        let t = t - dt;
        if t <= 0.0 {
            a.pending = None;
            a.request = Some(r);
            say(evs, request_text(a, ap, tower, r));
        } else {
            a.pending = Some((r, t));
        }
    }

    a.trail_t += dt;
    if a.trail_t >= 4.0 {
        a.trail_t = 0.0;
        a.trail.push_back(a.pos);
        if a.trail.len() > 6 {
            a.trail.pop_front();
        }
    }

    let end: Option<RunwayEnd> = ap.runway_end(&a.runway);

    match a.phase {
        Phase::AtStand | Phase::Cleared | Phase::ReadyTaxi | Phase::Vacated => a.gs = 0.0,
        Phase::PushingBack => {
            a.blocked = false;
            if follow(a, ap, dt, PUSH_SPEED) {
                a.reverse = false;
                a.set_phase(Phase::ReadyTaxi);
                a.schedule(Request::Taxi, 6.0);
            }
        }
        Phase::Taxiing | Phase::TaxiIn | Phase::Vacating => {
            a.blocked = a.phase != Phase::Vacating && blocked_by_traffic(a, snap);
            let vmax = if a.phase == Phase::Vacating { 10.0 } else { TAXI_SPEED };
            let to_hold =
                a.phase == Phase::Taxiing && a.route.last().is_some_and(|&n| ap.nodes[n].kind == NodeKind::Holding);
            if follow_short(a, ap, dt, vmax, if to_hold { HOLD_SHORT_M } else { 0.0 }) {
                let at = a.node.map(|n| ap.nodes[n].kind);
                match a.phase {
                    Phase::Taxiing if at == Some(NodeKind::Holding) => {
                        a.set_phase(Phase::HoldingShort);
                        a.schedule(Request::Departure, 3.0);
                    }
                    Phase::Taxiing => {
                        a.set_phase(Phase::ReadyTaxi);
                        a.schedule(Request::Taxi, 3.0);
                    }
                    Phase::Vacating => {
                        a.set_phase(Phase::Vacated);
                        a.schedule(Request::TaxiIn, 3.0);
                    }
                    _ => {
                        if at == Some(NodeKind::Stand) {
                            a.set_phase(Phase::Parked);
                            a.timer = 150.0;
                            evs.push(Ev::Arrived);
                            say(evs, format!("{cs}, on stand. Good day."));
                        } else {
                            a.set_phase(Phase::Vacated);
                            a.schedule(Request::TaxiIn, 3.0);
                        }
                    }
                }
            }
        }
        Phase::HoldingShort => a.gs = 0.0,
        Phase::LiningUp => {
            a.blocked = false;
            // Backtracking along the runway goes at taxi speed; the turn onto it is slow.
            let backtrack = a.route.last().is_some_and(|&n| ap.nodes[n].pos.dist(a.pos) > 150.0);
            if follow(a, ap, dt, if backtrack { TAXI_SPEED } else { 5.0 })
                && let Some(e) = &end
            {
                a.heading = turn_toward(a.heading, e.heading, 15.0 * dt);
                if angle_diff(a.heading, e.heading).abs() < 0.5 {
                    a.heading = e.heading;
                    if a.cleared_takeoff {
                        a.set_phase(Phase::TakeoffRoll);
                    } else {
                        a.set_phase(Phase::LinedUp);
                    }
                }
            }
        }
        Phase::LinedUp => {
            a.gs = 0.0;
            if a.cleared_takeoff {
                a.set_phase(Phase::TakeoffRoll);
            }
        }
        Phase::TakeoffRoll => {
            let dir = P::from_heading(a.heading);
            a.gs += 2.2 * dt;
            a.pos += dir * (a.gs * dt);
            if a.gs >= VR {
                a.set_phase(Phase::Airborne);
                a.node = None;
            }
        }
        Phase::Airborne => {
            let dir = P::from_heading(a.heading);
            a.gs = (a.gs + 1.0 * dt).min(210.0 * KT);
            a.alt = (a.alt + 33.0 * dt).min(elev + 8000.0);
            a.pos += dir * (a.gs * dt);
            let agl = a.alt - elev;
            if agl > 4000.0 && !a.late {
                a.late = true;
                evs.push(Ev::LateHandoff);
                evs.push(Ev::Flash(format!("LATE HANDOFF: {cs}")));
                say(evs, format!("{tower}, {cs}, passing 4000 ft, still with you?"));
            }
            if agl >= 6000.0 {
                evs.push(Ev::Say(Who::System, format!("{cs} left your frequency without a hand-off.")));
                evs.push(Ev::Remove(a.id));
            }
        }
        Phase::Approach => {
            let Some(e) = &end else { return };
            let along = (a.pos - e.threshold).dot(e.dir);
            let to_thr = -along;
            let target = if to_thr > 4.0 * NM { 160.0 * KT } else { 135.0 * KT };
            a.gs = if a.gs > target { (a.gs - 0.6 * dt).max(target) } else { target };
            a.pos += e.dir * (a.gs * dt);
            a.heading = e.heading;
            a.alt = elev + (AIM_POINT - along).max(0.0) * GLIDE_TAN / FT;
            let occupied = snap.iter().any(|s| s.id != a.id && s.on_runway == Some(e.runway));
            if !a.cleared_land && to_thr < 3.0 * NM && !a.reminded {
                a.reminded = true;
                say(evs, format!("{cs}, 3 miles final runway {}, request landing clearance.", a.runway));
            }
            let reason = if !a.cleared_land && to_thr < 1.0 * NM {
                Some("no landing clearance")
            } else if a.cleared_land && to_thr < 400.0 && occupied {
                Some("runway occupied")
            } else {
                None
            };
            if let Some(r) = reason {
                a.set_phase(Phase::GoAround);
                a.request = None;
                evs.push(Ev::GoAround);
                evs.push(Ev::Flash(format!("GO AROUND: {cs} ({r})")));
                say(evs, format!("{cs}, going around, {r}."));
            } else if along >= AIM_POINT {
                a.alt = elev;
                a.set_phase(Phase::LandingRoll);
            }
        }
        Phase::LandingRoll => {
            let Some(e) = &end else { return };
            a.heading = e.heading;
            a.gs = (a.gs - 2.0 * dt).max(12.0);
            a.pos += e.dir * (a.gs * dt);
            if a.gs <= 14.0
                && let Some((path, h)) = ap.exit_ahead(e, a.pos, 15.0)
            {
                a.route = path;
                a.exit_via = ap.nodes[h].name.clone();
                a.set_phase(Phase::Vacating);
            }
        }
        Phase::UnannouncedTaxi => {
            a.blocked = blocked_by_traffic(a, snap);
            if follow(a, ap, dt, TAXI_SPEED) {
                // On stand: no turnaround, no "on stand" call, not counted.
                a.set_phase(Phase::Parked);
                a.timer = f32::INFINITY;
            }
        }
        Phase::Parked => {
            a.gs = 0.0;
            a.timer -= dt;
            if a.timer <= 0.0 {
                evs.push(Ev::Turnaround(a.id));
            }
        }
        Phase::GoAround => {
            let dir = P::from_heading(a.heading);
            a.gs = (a.gs + 1.0 * dt).min(170.0 * KT);
            a.alt = (a.alt + 25.0 * dt).min(elev + 3000.0);
            a.pos += dir * (a.gs * dt);
            if a.phase_time > 120.0 {
                evs.push(Ev::Say(Who::System, format!("{cs} switched to Approach for re-sequencing.")));
                evs.push(Ev::Remove(a.id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sim() -> Sim {
        let mut s = Sim::new(Airport::demo(), 7);
        s.auto_traffic = false;
        s
    }

    fn run_until(s: &mut Sim, id: u32, phase: Phase, max_secs: f32) {
        let mut t = 0.0;
        while s.get(id).map(|a| a.phase) != Some(phase) {
            s.run_for(1.0);
            t += 1.0;
            assert!(t < max_secs, "timed out waiting for {phase:?}, at {:?}", s.get(id).map(|a| a.phase));
        }
    }

    #[test]
    fn full_departure() {
        let mut s = sim();
        let id = s.spawn_departure(Some(1.0)).unwrap();
        s.run_for(2.0);
        assert_eq!(s.get(id).unwrap().request, Some(Request::Clearance));
        s.clearance(id).unwrap();
        s.pushback(id).unwrap();
        run_until(&mut s, id, Phase::ReadyTaxi, 200.0);
        s.taxi(id, None, &[]).unwrap();
        run_until(&mut s, id, Phase::HoldingShort, 600.0);
        s.takeoff(id).unwrap();
        run_until(&mut s, id, Phase::Airborne, 200.0);
        s.run_for(20.0);
        assert!(s.get(id).unwrap().alt > s.airport.elevation_ft + 300.0);
        s.handoff(id).unwrap();
        assert!(s.get(id).is_none());
        assert_eq!(s.stats.departures, 1);
    }

    /// A departure stops before the stop bar, on the taxiway side, not on it, at every airport.
    #[test]
    fn stops_before_the_stop_bar() {
        for icao in ["ENBR", "ENTC", "ENGM"] {
            let mut s = Sim::new(super::scenario_tests::airport_for(icao), 5);
            s.auto_traffic = false;
            let id = s.spawn_departure(Some(1.0)).unwrap();
            s.clearance(id).unwrap();
            s.pushback(id).unwrap();
            run_until(&mut s, id, Phase::ReadyTaxi, 300.0);
            s.taxi(id, None, &[]).unwrap();
            run_until(&mut s, id, Phase::HoldingShort, 1500.0);
            let a = s.get(id).unwrap();
            let h = a.node.unwrap();
            let d = s.airport.holding_dir(h).unwrap();
            let behind = (s.airport.nodes[h].pos - a.pos).dot(d);
            assert!(behind > 20.0 && behind < 31.0, "{icao}: {behind:.1} m before the bar");
            // and it still lines up and takes off from there
            s.takeoff(id).unwrap();
            run_until(&mut s, id, Phase::Airborne, 300.0);
        }
    }

    #[test]
    fn full_arrival() {
        let mut s = sim();
        let id = s.spawn_arrival(5.0).unwrap();
        s.land(id).unwrap();
        run_until(&mut s, id, Phase::Vacated, 400.0);
        assert!(s.airport.runway_at(s.get(id).unwrap().pos, 5.0).is_none(), "should be clear of runway");
        s.taxi(id, None, &[]).unwrap();
        run_until(&mut s, id, Phase::Parked, 600.0);
        assert_eq!(s.stats.arrivals, 1);
    }

    #[test]
    fn go_around_without_clearance() {
        let mut s = sim();
        let id = s.spawn_arrival(3.0).unwrap();
        run_until(&mut s, id, Phase::GoAround, 200.0);
        assert_eq!(s.stats.go_arounds, 1);
    }

    #[test]
    fn go_around_when_runway_occupied() {
        let mut s = sim();
        let dep = s.spawn_departure(Some(1.0)).unwrap();
        s.clearance(dep).unwrap();
        s.pushback(dep).unwrap();
        run_until(&mut s, dep, Phase::ReadyTaxi, 200.0);
        s.taxi(dep, None, &[]).unwrap();
        run_until(&mut s, dep, Phase::HoldingShort, 600.0);
        s.line_up(dep).unwrap();
        run_until(&mut s, dep, Phase::LinedUp, 100.0);
        let arr = s.spawn_arrival(3.0).unwrap();
        s.land(arr).unwrap();
        run_until(&mut s, arr, Phase::GoAround, 200.0);
    }

    fn engm() -> Sim {
        let ap = Airport::from_json(include_str!("../assets/airports/engm.json")).unwrap();
        let mut s = Sim::new(ap, 11);
        s.auto_traffic = false;
        s
    }

    #[test]
    fn engm_segregated_runways() {
        let mut s = engm();
        assert_eq!((s.dep_runway.as_str(), s.arr_runway.as_str()), ("01L", "01R"));
        // A departure taxiing out on 01L while an arrival lands on 01R: no go-around.
        let dep = s.spawn_departure(Some(1.0)).unwrap();
        s.clearance(dep).unwrap();
        s.pushback(dep).unwrap();
        run_until(&mut s, dep, Phase::ReadyTaxi, 300.0);
        s.taxi(dep, None, &[]).unwrap();
        run_until(&mut s, dep, Phase::HoldingShort, 1500.0);
        assert_eq!(s.airport.nodes[s.get(dep).unwrap().node.unwrap()].name, "A1");
        s.line_up(dep).unwrap();
        run_until(&mut s, dep, Phase::LinedUp, 200.0);
        let arr = s.spawn_arrival(4.0).unwrap();
        s.land(arr).unwrap();
        run_until(&mut s, arr, Phase::Vacated, 400.0);
        assert_eq!(s.stats.go_arounds, 0);
        assert!(s.airport.runway_at(s.get(arr).unwrap().pos, 5.0).is_none(), "arrival should be clear of 01R");
        s.takeoff(dep).unwrap();
        run_until(&mut s, dep, Phase::Airborne, 200.0);
        s.taxi(arr, None, &[]).unwrap();
        run_until(&mut s, arr, Phase::Parked, 1500.0);
    }

    #[test]
    fn enbr_single_runway_cycle() {
        let ap = Airport::from_json(include_str!("../assets/airports/enbr.json")).unwrap();
        let mut s = Sim::new(ap, 5);
        s.auto_traffic = false;
        assert_eq!((s.dep_runway.as_str(), s.arr_runway.as_str()), ("35", "35"));
        assert_eq!(s.tower_name(), "Flesland Tower");
        // Departure from A9, then an arrival on the same runway that taxis in.
        let dep = s.spawn_departure(Some(1.0)).unwrap();
        let a = s.get(dep).unwrap();
        assert!(s.airport.traffic.types.contains(&a.actype), "{}", a.actype);
        assert!(s.airport.traffic.destinations.contains(&a.ades), "{}", a.ades);
        assert!(s.airport.traffic.airlines.iter().any(|al| a.callsign.starts_with(al.as_str())), "{}", a.callsign);
        s.clearance(dep).unwrap();
        let fix = s.get(dep).unwrap().sid.clone().unwrap();
        assert!(s.airport.traffic.sid_fixes.iter().any(|f| fix.starts_with(f.as_str())), "{fix}");
        s.pushback(dep).unwrap();
        run_until(&mut s, dep, Phase::ReadyTaxi, 300.0);
        s.taxi(dep, None, &[]).unwrap();
        run_until(&mut s, dep, Phase::HoldingShort, 1500.0);
        assert_eq!(s.airport.nodes[s.get(dep).unwrap().node.unwrap()].name, "A9");
        s.line_up(dep).unwrap();
        run_until(&mut s, dep, Phase::LinedUp, 200.0);
        s.takeoff(dep).unwrap();
        run_until(&mut s, dep, Phase::Airborne, 200.0);
        let arr = s.spawn_arrival(4.0).unwrap();
        s.land(arr).unwrap();
        run_until(&mut s, arr, Phase::Vacated, 600.0);
        assert_eq!(s.stats.go_arounds, 0);
        s.taxi(arr, None, &[]).unwrap();
        run_until(&mut s, arr, Phase::Parked, 1500.0);
    }

    #[test]
    fn taxi_via_after_pushback() {
        let ap = Airport::from_json(include_str!("../assets/airports/enbr.json")).unwrap();
        let mut s = Sim::new(ap, 5);
        s.auto_traffic = false;
        let dep = s.spawn_departure(Some(1.0)).unwrap();
        s.clearance(dep).unwrap();
        s.pushback(dep).unwrap();
        run_until(&mut s, dep, Phase::ReadyTaxi, 300.0);
        // The taxiways of the default route, as a controller would say them (without A9 itself).
        let a = s.get(dep).unwrap();
        let ap = &s.airport;
        let h = ap.find_node(NodeKind::Holding, "A9").unwrap();
        let route = ap.route(a.node.unwrap(), h, &[]).unwrap();
        let via: Vec<String> = ap.route_taxiways(&route).into_iter().filter(|t| t != "A9").collect();
        assert!(!via.is_empty());
        s.taxi(dep, Some("A9"), &via).unwrap_or_else(|e| panic!("via {via:?}: {e}"));
        run_until(&mut s, dep, Phase::HoldingShort, 1500.0);
    }

    #[test]
    fn entc_single_runway_cycle() {
        for rwy in ["36", "18"] {
            let ap = Airport::from_json(include_str!("../assets/airports/entc.json")).unwrap();
            let mut s = Sim::new(ap, 7);
            s.auto_traffic = false;
            s.dep_runway = rwy.to_string();
            s.arr_runway = rwy.to_string();
            assert_eq!(s.tower_name(), "Tromsø Tower");
            let dep = s.spawn_departure(Some(1.0)).unwrap();
            s.clearance(dep).unwrap();
            let fix = s.get(dep).unwrap().sid.clone().unwrap();
            assert!(s.airport.traffic.sid_fixes.iter().any(|f| fix.starts_with(f.as_str())), "{fix}");
            s.pushback(dep).unwrap();
            run_until(&mut s, dep, Phase::ReadyTaxi, 300.0);
            s.taxi(dep, None, &[]).unwrap();
            run_until(&mut s, dep, Phase::HoldingShort, 1500.0);
            s.line_up(dep).unwrap();
            run_until(&mut s, dep, Phase::LinedUp, 400.0);
            // From E, 18 has 1697 m ahead: the departure backtracks to the threshold and turns.
            let end = s.airport.runway_end(rwy).unwrap();
            let a = s.get(dep).unwrap();
            let ahead = (end.far - a.pos).dot(end.dir);
            assert!(crate::geo::angle_diff(a.heading, end.heading).abs() < 1.0);
            if rwy == "18" {
                assert!(ahead > 2300.0, "{ahead}");
                assert!(s.log.iter().any(|l| l.text.contains("backtrack, line up")));
            } else {
                assert!((ahead - 1990.0).abs() < 20.0, "{ahead}");
            }
            s.takeoff(dep).unwrap();
            run_until(&mut s, dep, Phase::Airborne, 200.0);
            let arr = s.spawn_arrival(4.0).unwrap();
            s.land(arr).unwrap();
            run_until(&mut s, arr, Phase::Vacated, 600.0);
            assert_eq!(s.stats.go_arounds, 0, "runway {rwy}");
            s.taxi(arr, None, &[]).unwrap();
            run_until(&mut s, arr, Phase::Parked, 1500.0);
        }
    }

    #[test]
    fn engm_heavies_get_big_stands() {
        let mut s = engm();
        for _ in 0..40 {
            if let Ok(id) = s.spawn_departure(Some(100.0)) {
                let a = s.get(id).unwrap();
                let max = s.airport.nodes[a.stand].max_wingspan.unwrap_or(f32::MAX);
                assert!(a.span <= max + 0.5, "{} on stand {}", a.actype, s.airport.nodes[a.stand].name);
            }
        }
    }

    #[test]
    fn intersection_departure_too_short() {
        let mut s = sim();
        let id = s.spawn_departure(Some(1.0)).unwrap();
        s.clearance(id).unwrap();
        s.pushback(id).unwrap();
        run_until(&mut s, id, Phase::ReadyTaxi, 200.0);
        // A3 leaves only 1000 m for runway 27.
        s.taxi(id, Some("A3"), &[]).unwrap();
        run_until(&mut s, id, Phase::HoldingShort, 600.0);
        assert!(s.line_up(id).is_err());
    }
}

#[cfg(test)]
mod scenario_tests {
    use super::*;
    use crate::scenario::Scenario;

    pub(super) fn airport_for(icao: &str) -> Airport {
        let (_, json) = Airport::BUILTIN
            .iter()
            .find(|(_, j)| Airport::from_json(j).unwrap().icao == icao)
            .unwrap_or_else(|| panic!("no built-in airport {icao}"));
        Airport::from_json(json).unwrap()
    }

    #[test]
    fn builtin_scenarios_are_valid() {
        for (name, json) in Scenario::BUILTIN {
            let sc = Scenario::from_json(json).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(&sc.name, name);
            let ap = airport_for(&sc.airport);
            assert!(ap.runway_end(&sc.runway).is_some(), "{name}: runway {}", sc.runway);
            sc.start_seconds().unwrap();
            let mut seen = std::collections::HashSet::new();
            for f in &sc.flights {
                assert!(seen.insert(f.callsign.clone()), "{name}: {} twice", f.callsign);
                let st = ap.find_node(NodeKind::Stand, &f.stand).unwrap_or_else(|| panic!("{name}: stand {}", f.stand));
                let span = aircraft_type(&f.actype).unwrap().2;
                assert!(
                    ap.nodes[st].max_wingspan.is_none_or(|m| span <= m + 0.5),
                    "{name}: {} too big for {}",
                    f.actype,
                    f.stand
                );
                if let Some(other) = f.to.as_ref().or(f.from.as_ref()) {
                    assert!(
                        ap.traffic.destinations.contains(other),
                        "{name}: {other} is not in the airport's destinations"
                    );
                }
                if let Some(twy) = &f.land_on {
                    let (_, len) = ap.taxiway_landing(twy, st).unwrap();
                    assert!(len > 500.0, "{name}: {} has only {len:.0} m of straight {twy}", f.callsign);
                }
            }
        }
        assert_eq!(Scenario::for_airport("ENBR").len(), 3);
    }

    /// A simple controller that answers every request works each scenario to the end.
    /// Santa on the Quiet evening appears just landed on taxiway Y, without clearance or a word
    /// on the radio, rolls out along Y and taxis to stand 28 by himself.
    #[test]
    fn santa_lands_on_taxiway_y() {
        let sc = Scenario::from_json(Scenario::BUILTIN[0].1).unwrap();
        let mut s = Sim::from_scenario(airport_for("ENBR"), &sc).unwrap();
        let at = sc.flights.iter().find(|f| f.land_on.is_some()).unwrap().at;
        assert_eq!(at, 265.0, "Santa appears at 21:44:25");
        s.run_for(at as f32 + 1.0);
        let santa = s.aircraft.iter().find(|a| a.unknown).map(|a| a.id).expect("santa is on the way");
        let a = s.get(santa).unwrap();
        // It appears already landed: on the ground, on Y, at landing speed.
        assert_eq!((a.phase, a.actype.as_str()), (Phase::UnannouncedTaxi, "SLEI"));
        assert!(a.on_ground() && a.gs > 40.0, "{}", a.gs);
        let n = a.node.unwrap();
        assert!(s.airport.edges.iter().any(|e| e.taxiway == "Y" && (e.a == n || e.b == n)), "not on Y");
        assert!(s.actions(a).is_empty());
        // One call on the frequency when he appears, without a callsign.
        let calls: Vec<&LogEntry> = s.log.iter().filter(|l| l.who == Who::Pilot(UNKNOWN_STATION.into())).collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].time.round(), at);
        assert!(calls[0].text.starts_with("Kjære alle sammen!") && calls[0].text.ends_with("står bak ATM-timen!"));
        assert_eq!(calls[0].lang.as_deref(), Some("no"));
        assert!(calls[0].text.chars().count() <= crate::tts::MAX_SPEECH);
        // SMAS-style NON COOP alert: ALARM while it moves, INFORMATION on the stand.
        let al = s.alert_for(santa).expect("NON COOP alert");
        assert_eq!((al.stage, al.text.as_str(), al.location.as_str()), (Stage::Alarm, "NON COOP", "TWY Y"));
        assert_eq!(al.names, ["UNKNOWN"]);
        let mut seen_y = false;
        for _ in 0..900 {
            s.run_for(1.0);
            let a = s.get(santa).unwrap();
            assert!(s.airport.runway_at(a.pos, 5.0).is_none(), "santa is on the runway");
            let al = s.alert_for(santa).unwrap();
            if a.phase == Phase::UnannouncedTaxi && al.location == "TWY Y" {
                assert_eq!(al.stage, Stage::Alarm);
                seen_y = true;
            }
            if a.phase == Phase::Parked {
                break;
            }
        }
        let a = s.get(santa).unwrap();
        assert_eq!((a.phase, s.airport.nodes[a.node.unwrap()].name.as_str()), (Phase::Parked, "28"));
        assert!(seen_y, "the alert never said TWY Y");
        let al = s.alert_for(santa).unwrap();
        assert_eq!((al.stage, al.text.as_str(), al.location.as_str()), (Stage::Information, "NON COOP", "STAND 28"));
    }

    #[test]
    fn scenarios_can_be_worked_to_the_end() {
        for (name, json) in Scenario::BUILTIN {
            let sc = Scenario::from_json(json).unwrap();
            let mut s = Sim::from_scenario(airport_for(&sc.airport), &sc).unwrap();
            assert_eq!((s.dep_runway.as_str(), s.wind_kt), (sc.runway.as_str(), sc.wind.1));
            let mut t = 0.0;
            while !s.log.iter().any(|l| l.text.starts_with("Scenario complete")) {
                let ids: Vec<u32> = s.aircraft.iter().map(|a| a.id).collect();
                for id in ids {
                    let Some(a) = s.get(id) else { continue };
                    let rwy = s.airport.runway_end(&a.runway).unwrap();
                    let runway_busy = s.aircraft.iter().any(|b| {
                        b.id != id
                            && (matches!(b.phase, Phase::TakeoffRoll | Phase::LiningUp | Phase::LinedUp)
                                || (b.phase == Phase::Approach && -(b.pos - rwy.threshold).dot(rwy.dir) < 6.0 * NM)
                                || (b.on_ground() && s.airport.runway_at(b.pos, 5.0).is_some()))
                    });
                    let _ = match (a.phase, a.request) {
                        (Phase::AtStand, Some(_)) => s.clearance(id),
                        (Phase::Cleared, Some(_)) => s.pushback(id),
                        (Phase::ReadyTaxi | Phase::Vacated, Some(_)) => s.taxi(id, None, &[]),
                        (Phase::HoldingShort, _) if !runway_busy => s.takeoff(id),
                        (Phase::Approach, _) if !a.cleared_land => s.land(id),
                        (Phase::Airborne, _) if a.alt - s.airport.elevation_ft > 1500.0 => s.handoff(id),
                        _ => Ok(()),
                    };
                }
                s.run_for(2.0);
                t += 2.0;
                assert!(t < 3600.0, "{name}: not complete after an hour");
            }
            let n_dep = sc.flights.iter().filter(|f| f.is_departure()).count() as u32;
            let n_arr = sc.flights.iter().filter(|f| f.from.is_some()).count() as u32;
            assert_eq!((s.stats.departures, s.stats.arrivals), (n_dep, n_arr), "{name}");
            // Unknown traffic ends up on its stand, without a strip or a word on the radio.
            for f in sc.flights.iter().filter(|f| f.land_on.is_some()) {
                let a = s.aircraft.iter().find(|a| a.callsign == f.callsign).expect("unknown traffic is still there");
                assert!(a.unknown && a.phase == Phase::Parked);
                assert_eq!(s.airport.nodes[a.node.unwrap()].name, f.stand, "{name}");
                assert!(s.find_callsign(&f.callsign).is_none());
                assert!(!s.log.iter().any(|l| l.text.contains(&f.callsign)), "{name}: {} was mentioned", f.callsign);
            }
            assert_eq!((s.stats.go_arounds, s.stats.late_handoffs), (0, 0), "{name}");
        }
    }
}
