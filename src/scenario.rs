//! Fixed scenarios: a scripted timeline of flights for one airport, the same in every run.
//!
//! A scenario file names its airport, the runway in use, wind, ATIS and clock time, and lists
//! flights by the second they appear. Departures appear at their stand and call for clearance;
//! arrivals appear on final. Nothing else is generated: no random traffic and no turnarounds.

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Scenario {
    pub name: String,
    /// ICAO code of the airport the scenario is written for.
    pub airport: String,
    /// What the session trains, shown when it starts.
    #[serde(default)]
    pub description: String,
    /// Clock time at the start, "HH:MM".
    pub start: String,
    /// Runway end used for departures and arrivals.
    pub runway: String,
    /// Wind direction (degrees) and speed (knots).
    pub wind: (u32, u32),
    pub atis: char,
    /// Seed for squawks and SID numbers.
    #[serde(default = "one")]
    pub seed: u64,
    pub flights: Vec<Flight>,
}

fn one() -> u64 {
    1
}

#[derive(Clone, Debug, Deserialize)]
pub struct Flight {
    /// Seconds after the start when the flight appears.
    pub at: f64,
    pub callsign: String,
    /// ICAO aircraft type, one the simulator knows.
    #[serde(rename = "type")]
    pub actype: String,
    /// Stand: where a departure waits, where an arrival parks. If it is taken or too small when
    /// the flight appears, another free stand is used.
    pub stand: String,
    /// Destination of a departure.
    #[serde(default)]
    pub to: Option<String>,
    /// Origin of an arrival.
    #[serde(default)]
    pub from: Option<String>,
    /// Departures: seconds until the clearance request (default 5).
    #[serde(default)]
    pub call: Option<f32>,
    /// Arrivals: distance from the threshold when it appears, in NM (default 10).
    #[serde(default)]
    pub final_nm: Option<f32>,
    /// Unknown traffic: appears at `at` just landed on this taxiway (no approach), without a
    /// word, and taxis to `stand` on its own.
    /// It has no flight plan (no "to" or "from"), no strip and no label, and takes no
    /// instructions.
    #[serde(default)]
    pub land_on: Option<String>,
    /// Unknown traffic: what it says on the frequency when it appears, as "UNKNOWN" (it never
    /// gives a callsign).
    #[serde(default)]
    pub says: Option<String>,
    /// Language of `says` (ISO 639-1, e.g. "no"); English if not given.
    #[serde(default)]
    pub language: Option<String>,
}

impl Flight {
    pub fn is_departure(&self) -> bool {
        self.to.is_some()
    }
}

impl Scenario {
    /// Built-in scenarios: (file name, JSON).
    pub const BUILTIN: &'static [(&'static str, &'static str)] = &[
        ("ENBR 1 Quiet evening", include_str!("../assets/scenarios/enbr-1-quiet-evening.json")),
        ("ENBR 2 Morning departure bank", include_str!("../assets/scenarios/enbr-2-morning-bank.json")),
        ("ENBR 3 Southerly, mixed", include_str!("../assets/scenarios/enbr-3-southerly-mixed.json")),
    ];

    pub fn from_json(json: &str) -> Result<Self, String> {
        let mut s: Scenario = serde_json::from_str(json).map_err(|e| e.to_string())?;
        for f in &s.flights {
            let plans = f.to.is_some() as u8 + f.from.is_some() as u8 + f.land_on.is_some() as u8;
            if plans != 1 {
                return Err(format!(
                    "{}: give one of \"to\" (departure), \"from\" (arrival) or \"land_on\" (unknown traffic)",
                    f.callsign
                ));
            }
            if crate::sim::aircraft_type(&f.actype).is_none() {
                return Err(format!("{}: unknown aircraft type {}", f.callsign, f.actype));
            }
        }
        s.flights.sort_by(|a, b| a.at.total_cmp(&b.at));
        Ok(s)
    }

    /// Clock time at the start in seconds after midnight.
    pub fn start_seconds(&self) -> Result<u32, String> {
        let (h, m) = self.start.split_once(':').ok_or("start must be HH:MM")?;
        let (h, m): (u32, u32) = (h.parse().map_err(|_| "bad hour")?, m.parse().map_err(|_| "bad minute")?);
        Ok(h * 3600 + m * 60)
    }

    /// Indices into `BUILTIN` of the scenarios for an airport.
    pub fn for_airport(icao: &str) -> Vec<usize> {
        Self::BUILTIN
            .iter()
            .enumerate()
            .filter(|(_, (_, json))| Self::from_json(json).is_ok_and(|s| s.airport == icao))
            .map(|(i, _)| i)
            .collect()
    }
}
