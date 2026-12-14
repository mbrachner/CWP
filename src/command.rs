//! Command line parser.
//!
//! Syntax: `[CALLSIGN] INSTRUCTION [ARGS] [INSTRUCTION ...]`. Without a callsign the
//! selected aircraft is used. Several instructions can be chained, e.g. `DLH123 LU CTO`.
//!
//! | Command                      | Meaning                                         |
//! |------------------------------|-------------------------------------------------|
//! | `CLR`                        | IFR clearance (SID + squawk)                    |
//! | `PUSH` / `PB`                | push back approved                              |
//! | `TAXI [rwy/hp/stand] [VIA x y]` | taxi to runway holding point or stand        |
//! | `HOLD` / `CONT`              | hold position / continue taxi                   |
//! | `LU`                         | line up and wait                                |
//! | `CTO`                        | cleared for take-off                            |
//! | `CTL`                        | cleared to land                                 |
//! | `GA`                         | go around                                       |
//! | `HO`                         | hand off to departure / approach                |
//!
//! Session commands: `RWY 27` (both), `DEPRWY 01L`, `ARRRWY 01R`, `ARR [nm]`, `DEP`, `PAUSE`, `SPEED n`.

use crate::sim::Sim;

const KEYWORDS: &[&str] = &[
    "CLR", "CLEAR", "PUSH", "PB", "TAXI", "TX", "HOLD", "CONT", "CONTINUE", "LU", "LINEUP", "CTO", "TO", "CTN", "CTL",
    "LAND", "GA", "HO", "CONTACT",
];

/// Execute a command line. Returns the id of the aircraft addressed, if any.
pub fn execute(sim: &mut Sim, input: &str, selected: Option<u32>) -> Result<Option<u32>, String> {
    let tokens: Vec<String> = input.split_whitespace().map(|t| t.to_uppercase()).collect();
    let Some(first) = tokens.first() else { return Ok(None) };

    match first.as_str() {
        "RWY" | "RUNWAY" => {
            let r = tokens.get(1).ok_or("usage: RWY <runway>")?;
            sim.set_runway(r)?;
            return Ok(None);
        }
        "DEPRWY" => {
            let r = tokens.get(1).ok_or("usage: DEPRWY <runway>")?;
            sim.set_dep_runway(r)?;
            return Ok(None);
        }
        "ARRRWY" => {
            let r = tokens.get(1).ok_or("usage: ARRRWY <runway>")?;
            sim.set_arr_runway(r)?;
            return Ok(None);
        }
        "ARR" => {
            let nm = tokens.get(1).and_then(|t| t.parse().ok()).unwrap_or(10.0);
            return sim.spawn_arrival(nm).map(Some);
        }
        "DEP" => return sim.spawn_departure(Some(3.0)).map(Some),
        "PAUSE" => {
            sim.paused = !sim.paused;
            return Ok(None);
        }
        "SPEED" => {
            let v: f32 = tokens.get(1).and_then(|t| t.parse().ok()).ok_or("usage: SPEED <factor>")?;
            sim.speed = v.clamp(0.25, 16.0);
            return Ok(None);
        }
        _ => {}
    }

    let (id, rest) = match sim.find_callsign(first) {
        Some(id) => (id, &tokens[1..]),
        None if KEYWORDS.contains(&first.as_str()) => {
            (selected.ok_or("no aircraft selected; start with a callsign")?, &tokens[..])
        }
        None => return Err(format!("unknown callsign or command: {first}")),
    };
    if rest.is_empty() {
        return Ok(Some(id));
    }

    let mut i = 0;
    while i < rest.len() {
        let kw = rest[i].as_str();
        i += 1;
        match kw {
            "CLR" | "CLEAR" => sim.clearance(id)?,
            "PUSH" | "PB" => sim.pushback(id)?,
            "TAXI" | "TX" => {
                let mut target = None;
                let mut via = Vec::new();
                if i < rest.len() && rest[i] != "VIA" && !KEYWORDS.contains(&rest[i].as_str()) {
                    target = Some(rest[i].clone());
                    i += 1;
                }
                if i < rest.len() && rest[i] == "VIA" {
                    i += 1;
                    while i < rest.len() && !KEYWORDS.contains(&rest[i].as_str()) {
                        via.extend(rest[i].split(',').filter(|s| !s.is_empty()).map(str::to_string));
                        i += 1;
                    }
                }
                sim.taxi(id, target.as_deref(), &via)?;
            }
            "HOLD" => sim.hold(id, true)?,
            "CONT" | "CONTINUE" => sim.hold(id, false)?,
            "LU" | "LINEUP" => sim.line_up(id)?,
            "CTO" | "TO" => sim.takeoff(id)?,
            "CTN" => sim.continue_approach(id)?,
            "CTL" | "LAND" => sim.land(id)?,
            "GA" => sim.go_around(id)?,
            "HO" | "CONTACT" => sim.handoff(id)?,
            other => return Err(format!("unknown instruction: {other}")),
        }
    }
    Ok(Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airport::Airport;
    use crate::sim::Phase;

    #[test]
    fn parse_and_chain() {
        let mut s = Sim::new(Airport::demo(), 3);
        s.auto_traffic = false;
        let id = s.spawn_departure(Some(1.0)).unwrap();
        let cs = s.get(id).unwrap().callsign.clone();
        execute(&mut s, &format!("{} clr push", cs.to_lowercase()), None).unwrap();
        assert_eq!(s.get(id).unwrap().phase, Phase::PushingBack);
        s.run_for(120.0);
        execute(&mut s, "taxi 27 via B C A", Some(id)).unwrap();
        assert_eq!(s.get(id).unwrap().phase, Phase::Taxiing);
        assert!(execute(&mut s, "CTL", Some(id)).is_err());
        assert!(execute(&mut s, "XYZ123 CTO", None).is_err());
    }

    /// CTN answers the call-in but is no landing clearance: CTL is still offered, and without it
    /// the pilot asks again and finally goes around.
    #[test]
    fn continue_approach_is_not_a_landing_clearance() {
        use crate::sim::Action;
        let mut s = Sim::new(Airport::demo(), 3);
        s.auto_traffic = false;
        let id = s.spawn_arrival(6.0).unwrap();
        s.run_for(5.0);
        let a = s.get(id).unwrap();
        assert_eq!(s.actions(a), [Action::ContinueApproach, Action::Land, Action::GoAround]);
        execute(&mut s, "CTN", Some(id)).unwrap();
        let a = s.get(id).unwrap();
        assert!(a.continuing && !a.cleared_land && a.request.is_none());
        assert_eq!(s.actions(a), [Action::Land, Action::GoAround]);
        assert!(s.log.iter().any(|l| l.text.contains("continue approach runway")));
        s.run_for(300.0);
        assert!(s.log.iter().any(|l| l.text.contains("request landing clearance")));
        assert!(s.get(id).is_none_or(|a| a.phase != Phase::LandingRoll));
        assert!(s.log.iter().any(|l| l.text.to_lowercase().contains("going around")), "no go-around");
    }
}
