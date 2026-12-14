//! Spoken clearances: the context sent to the speech-to-text service, and the
//! translation of a transcript ("Lufthansa four five two, cleared for take-off")
//! into a command line (`DLH452 CTO`).
//!
//! Nothing here touches the network; see `stt` for the transcription call.

use crate::airport::NodeKind;
use crate::sim::{Kind, Sim, Who};

/// ICAO airline designator → radio telephony designator(s). The first one is how
/// it is said; the others are spellings a transcriber may produce.
const TELEPHONY: &[(&str, &[&str])] = &[
    ("DLH", &["lufthansa"]),
    ("BAW", &["speedbird", "speed bird"]),
    ("AFR", &["air france", "airfrans"]),
    ("KLM", &["klm"]),
    ("EZY", &["easy", "easyjet", "easy jet"]),
    ("RYR", &["ryanair", "ryan air"]),
    ("SWR", &["swiss"]),
    ("AUA", &["austrian"]),
    ("SAS", &["scandinavian"]),
    ("EWG", &["eurowings", "euro wings"]),
    ("IBE", &["iberia"]),
    ("TAP", &["air portugal"]),
    ("NAX", &["norwegian", "nor shuttle"]),
    ("WIF", &["widerøe", "wideroe", "vidaroe"]),
    ("FIN", &["finnair", "finn air"]),
    ("NSZ", &["rednose", "red nose"]),
];

const NATO: &[&str] = &[
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliett", "kilo", "lima",
    "mike", "november", "oscar", "papa", "quebec", "romeo", "sierra", "tango", "uniform", "victor", "whiskey", "xray",
    "yankee", "zulu",
];

const DIGITS: &[&str] = &["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];

/// Phrases the controller uses, given to the transcriber as key terms.
const PHRASES: &[&str] = &[
    "cleared to",
    "via",
    "departure",
    "squawk",
    "push back approved",
    "push and start up approved",
    "facing north",
    "facing south",
    "taxi to holding point",
    "taxi to stand",
    "hold position",
    "continue taxi",
    "continue approach",
    "line up and wait",
    "cleared for take-off",
    "cleared to land",
    "go around",
    "contact departure",
    "contact approach",
    "contact ground",
    "wind",
    "runway",
    "niner",
    "tree",
];

/// The radio name of an ICAO airline designator, if known ("DLH" → "Lufthansa").
pub fn telephony(code: &str) -> Option<&'static str> {
    TELEPHONY.iter().find(|(c, _)| *c == code).map(|(_, t)| t[0])
}

/// How a callsign is said: "DLH452" → "Lufthansa 452", "BAW45K" → "Speedbird 45 Kilo".
pub fn spoken_callsign(cs: &str) -> String {
    let (code, rest) = cs.split_at(cs.len().min(3));
    let mut out = match telephony(code) {
        Some(t) => title(t),
        None => code.to_string(),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() {
        out.push(' ');
        out.push_str(&digits);
    }
    for c in rest.chars().skip(digits.len()) {
        out.push(' ');
        out.push_str(&spell(c));
    }
    out
}

fn title(s: &str) -> String {
    if s.len() <= 3 {
        return s.to_uppercase(); // KLM
    }
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// ICAO spelling of a letter or digit ("K" → "Kilo", "9" → "niner").
fn spell(c: char) -> String {
    match c {
        'A'..='Z' => title(NATO[(c as u8 - b'A') as usize]),
        '9' => "niner".into(),
        '0'..='8' => DIGITS[(c as u8 - b'0') as usize].into(),
        _ => c.to_string(),
    }
}

/// Spoken form of a designator such as a holding point or runway:
/// "A1" → "Alpha one", "01L" → "zero one left".
fn spoken_designator(d: &str) -> String {
    let chars: Vec<char> = d.chars().filter(char::is_ascii_alphanumeric).collect();
    let mut parts = Vec::new();
    for (k, &c) in chars.iter().enumerate() {
        let runway_suffix = k + 1 == chars.len() && k > 0 && chars[k - 1].is_ascii_digit();
        parts.push(match c {
            'L' if runway_suffix => "left".into(),
            'R' if runway_suffix => "right".into(),
            'C' if runway_suffix => "center".into(),
            _ => spell(c),
        });
    }
    parts.join(" ")
}

/// Everything the transcriber is told besides the audio.
#[derive(Clone, Debug, Default)]
pub struct SttContext {
    /// Instruction describing the situation (sent as `prompt`).
    pub prompt: String,
    /// Words and phrases likely to be said (sent as `keyterms_prompt`, ≤ 100).
    pub keyterms: Vec<String>,
    /// The recent radio exchanges, oldest first (sent as `conversation_context`).
    pub conversation: Vec<String>,
}

pub const MAX_KEYTERMS: usize = 100;
const MAX_PROMPT: usize = 6000;

/// Build the transcription context from the current traffic situation.
pub fn context(sim: &Sim, selected: Option<u32>) -> SttContext {
    let ap = &sim.airport;
    let tower = sim.tower_name();

    // Prompt: who is speaking, the phraseology, and what is going on right now.
    let mut p = format!(
        "This is a single radio transmission by the air traffic controller at {tower}, {} ({}). \
         It is spoken in English using ICAO standard phraseology and addresses exactly one aircraft by its \
         radio callsign: the airline telephony designator followed by digits and possibly letters of the ICAO \
         spelling alphabet (for example \"Lufthansa 4 5 2\" or \"Speedbird 4 5 Kilo\"). \
         Write the callsign and the instruction exactly as spoken. Write numbers as digits, \
         spelling-alphabet letters as the words (Alpha, Bravo, ...), and runways like \"runway 0 1 left\". \
         Typical instructions: ATC clearance with destination, SID and squawk; push back approved; \
         taxi to holding point (designator) via taxiways; hold position; continue taxi; continue approach; line up and wait; \
         cleared for take-off; cleared to land; go around; contact Departure or Approach.\n",
        ap.name, ap.icao
    );
    p.push_str(&format!(
        "Departure runway {} ({}), arrival runway {} ({}).\n",
        sim.dep_runway,
        spoken_designator(&sim.dep_runway),
        sim.arr_runway,
        spoken_designator(&sim.arr_runway)
    ));
    let holds = holding_names(sim);
    p.push_str(&format!("Holding points: {}.\n", holds.join(", ")));
    p.push_str(&format!("Taxiways: {}.\n", taxiway_names(sim).join(", ")));
    p.push_str("Aircraft on frequency:\n");
    let mut traffic: Vec<_> = sim.aircraft.iter().filter(|a| a.phase.label() != "PARKED").collect();
    // The selected aircraft first: it is the most likely one to be addressed.
    traffic.sort_by_key(|a| (Some(a.id) != selected, a.request.is_none()));
    for a in &traffic {
        let what = match a.kind {
            Kind::Departure => format!("departure to {}", a.ades),
            Kind::Arrival => format!("arrival from {}", a.adep),
        };
        let mut line = format!(
            "- {} ({}), {} {}, {}, runway {}",
            spoken_callsign(&a.callsign),
            a.callsign,
            a.actype,
            what,
            a.phase.label().to_lowercase(),
            a.runway
        );
        if let Some(r) = a.request {
            line.push_str(&format!(", {}", r.label().to_lowercase()));
        }
        if Some(a.id) == selected {
            line.push_str(" (selected by the controller)");
        }
        line.push('\n');
        if p.len() + line.len() > MAX_PROMPT {
            break;
        }
        p.push_str(&line);
    }

    // Key terms: callsigns first (most important), then phraseology, places.
    let mut keyterms: Vec<String> = Vec::new();
    let mut add = |t: String| {
        if keyterms.len() < MAX_KEYTERMS && !keyterms.contains(&t) {
            keyterms.push(t);
        }
    };
    add(tower.clone());
    for a in &traffic {
        add(spoken_callsign(&a.callsign));
    }
    for (_, names) in TELEPHONY {
        add(title(names[0]));
    }
    for ph in PHRASES {
        add(ph.to_string());
    }
    for r in ap.runway_end_names() {
        add(format!("runway {}", spoken_designator(&r)));
    }
    for h in &holds {
        add(format!("holding point {}", spoken_designator(h)));
    }
    for a in &traffic {
        if let Some(sid) = &a.sid {
            add(sid.clone());
        }
    }

    // Conversation: the last radio exchanges, callsigns in their spoken form.
    let start = sim.log.len().saturating_sub(30);
    let conversation = sim.log[start..]
        .iter()
        .filter(|e| !matches!(e.who, Who::System))
        .map(|e| {
            let mut t = e.text.clone();
            for a in &sim.aircraft {
                if t.contains(&a.callsign) {
                    t = t.replace(&a.callsign, &spoken_callsign(&a.callsign));
                }
            }
            t
        })
        .collect();

    SttContext { prompt: p, keyterms, conversation }
}

fn holding_names(sim: &Sim) -> Vec<String> {
    let mut v: Vec<String> = sim
        .airport
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Holding && !n.name.is_empty())
        .map(|n| n.name.clone())
        .collect();
    v.sort();
    v.dedup();
    v
}

fn taxiway_names(sim: &Sim) -> Vec<String> {
    let mut v: Vec<String> = sim
        .airport
        .edges
        .iter()
        .map(|e| e.taxiway.clone())
        .filter(|t| !t.is_empty() && t != "RWY" && !t.contains(' '))
        .collect();
    v.sort();
    v.dedup();
    v
}

// ---------------------------------------------------------------------------
// Transcript → command
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    /// A single letter or digit (from "alpha", "four", "4", "A1" ...).
    Ch(char),
    /// Any other word, lower case.
    W(String),
}

fn tokenize(text: &str) -> Vec<Tok> {
    let cleaned: String =
        text.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { ' ' }).collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        i += 1;
        if let Some(d) = DIGITS.iter().position(|x| *x == w) {
            out.push(Tok::Ch((b'0' + d as u8) as char));
            continue;
        }
        match w {
            "niner" => out.push(Tok::Ch('9')),
            "tree" => out.push(Tok::Ch('3')),
            "fower" => out.push(Tok::Ch('4')),
            "fife" => out.push(Tok::Ch('5')),
            "oh" => out.push(Tok::Ch('0')),
            "alfa" => out.push(Tok::Ch('A')),
            "juliet" => out.push(Tok::Ch('J')),
            "whisky" => out.push(Tok::Ch('W')),
            "x" if words.get(i) == Some(&"ray") => {
                i += 1;
                out.push(Tok::Ch('X'));
            }
            _ => {
                if let Some(n) = NATO.iter().position(|x| *x == w) {
                    out.push(Tok::Ch((b'A' + n as u8) as char));
                } else if let Some(n) = tens(w) {
                    // "fifty two" → 5 2, "fifty" → 5 0
                    out.push(Tok::Ch((b'0' + n) as char));
                    match words.get(i).and_then(|u| DIGITS.iter().position(|x| x == u)) {
                        Some(u) if u > 0 => {
                            i += 1;
                            out.push(Tok::Ch((b'0' + u as u8) as char));
                        }
                        _ => out.push(Tok::Ch('0')),
                    }
                } else if let Some(n) = teens(w) {
                    out.push(Tok::Ch('1'));
                    out.push(Tok::Ch((b'0' + n) as char));
                } else if w.chars().any(|c| c.is_ascii_digit()) || w.len() == 1 {
                    // "452", "a1", "01l", "d"
                    out.extend(w.chars().map(|c| Tok::Ch(c.to_ascii_uppercase())));
                } else {
                    out.push(Tok::W(w.to_string()));
                }
            }
        }
    }
    out
}

fn tens(w: &str) -> Option<u8> {
    ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"]
        .iter()
        .position(|x| *x == w)
        .map(|p| p as u8 + 2)
}

fn teens(w: &str) -> Option<u8> {
    ["ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"]
        .iter()
        .position(|x| *x == w)
        .map(|p| p as u8)
}

fn is_word(t: Option<&Tok>, w: &str) -> bool {
    matches!(t, Some(Tok::W(x)) if x == w)
}

fn starts_with_words(toks: &[Tok], phrase: &str) -> bool {
    let ws: Vec<&str> = phrase.split(' ').collect();
    ws.len() <= toks.len() && ws.iter().enumerate().all(|(k, w)| is_word(toks.get(k), w))
}

/// Length of a callsign match for `cs` at the start of `toks`, if any.
fn match_callsign(toks: &[Tok], cs: &str) -> Option<usize> {
    let (code, rest) = cs.split_at(cs.len().min(3));
    let mut heads: Vec<usize> = Vec::new();
    // Telephony designator ("lufthansa", "speed bird").
    if let Some((_, names)) = TELEPHONY.iter().find(|(c, _)| *c == code) {
        for n in names.iter() {
            if starts_with_words(toks, n) {
                heads.push(n.split(' ').count());
            }
        }
    }
    // ICAO code spelled or written ("D L H", "DLH" is a word).
    if code.chars().enumerate().all(|(k, c)| toks.get(k) == Some(&Tok::Ch(c))) {
        heads.push(code.len());
    }
    if is_word(toks.first(), &code.to_lowercase()) {
        heads.push(1);
    }
    for h in heads {
        let tail = &toks[h..];
        if rest.chars().enumerate().all(|(k, c)| tail.get(k) == Some(&Tok::Ch(c)))
            && !matches!(tail.get(rest.len()), Some(Tok::Ch(c)) if c.is_ascii_digit())
        {
            return Some(h + rest.len());
        }
    }
    None
}

/// Words that begin a new instruction (and so end a list of taxiways).
fn instruction_start(toks: &[Tok]) -> bool {
    ["cleared", "line", "lineup", "contact", "monitor", "continue", "push", "pushback", "go", "squawk", "taxi"]
        .iter()
        .any(|w| is_word(toks.first(), w))
        || starts_with_words(toks, "hold position")
}

/// Read a designator (letters and digits) at the start of `toks`, preferring the
/// longest one that is in `known`. Returns it and the number of tokens used.
fn designator(toks: &[Tok], known: &[String]) -> Option<(String, usize)> {
    let mut s = String::new();
    let mut best = None;
    for (k, t) in toks.iter().enumerate().take(4) {
        let Tok::Ch(c) = t else { break };
        s.push(*c);
        if known.contains(&s) {
            best = Some((s.clone(), k + 1));
        }
    }
    best
}

/// A runway designator: "0 1 left", "1 9 right", "27".
fn runway(toks: &[Tok], names: &[String]) -> Option<(String, usize)> {
    let mut digits = String::new();
    let mut k = 0;
    while let Some(Tok::Ch(c)) = toks.get(k) {
        if !c.is_ascii_digit() || digits.len() == 2 {
            break;
        }
        digits.push(*c);
        k += 1;
    }
    if digits.is_empty() {
        return None;
    }
    if digits.len() == 1 {
        digits.insert(0, '0');
    }
    match toks.get(k) {
        Some(Tok::W(w)) if w == "left" => (digits.push('L'), k += 1).1,
        Some(Tok::W(w)) if w == "right" => (digits.push('R'), k += 1).1,
        Some(Tok::W(w)) if w == "center" || w == "centre" => (digits.push('C'), k += 1).1,
        Some(Tok::Ch(c @ ('L' | 'R' | 'C'))) => (digits.push(*c), k += 1).1,
        _ => {}
    }
    names.contains(&digits).then_some((digits, k))
}

/// Translate a transcript into a command line for `command::execute`.
///
/// The callsign is looked up among the aircraft on frequency; without one the
/// selected aircraft is used. Instructions are kept in the order spoken.
pub fn to_command(sim: &Sim, text: &str, selected: Option<u32>) -> Result<String, String> {
    let text = text.trim();
    let toks = tokenize(text);
    if toks.is_empty() {
        return Err("nothing heard".into());
    }

    // Find the callsign (earliest, then longest match).
    let mut found: Option<(usize, usize, &str)> = None;
    for start in 0..toks.len() {
        for a in &sim.aircraft {
            if let Some(len) = match_callsign(&toks[start..], &a.callsign)
                && found.is_none_or(|(s, l, _)| s == start && len > l)
            {
                found = Some((start, len, &a.callsign));
            }
        }
        if found.is_some() {
            break;
        }
    }
    let (callsign, rest): (String, &[Tok]) = match found {
        Some((s, l, cs)) => (cs.to_string(), &toks[s + l..]),
        None => {
            let a = selected.and_then(|id| sim.get(id)).ok_or_else(|| format!("no known callsign in \"{text}\""))?;
            (a.callsign.clone(), &toks[..])
        }
    };

    let ap = &sim.airport;
    let runways = ap.runway_end_names();
    let holds = holding_names(sim);
    let taxiways = taxiway_names(sim);
    let stands: Vec<String> =
        ap.nodes.iter().filter(|n| n.kind == NodeKind::Stand && !n.name.is_empty()).map(|n| n.name.clone()).collect();

    let mut cmds: Vec<String> = Vec::new();
    let push = |c: String, cmds: &mut Vec<String>| {
        if !cmds.contains(&c) {
            cmds.push(c);
        }
    };
    let mut i = 0;
    while i < rest.len() {
        let t = &rest[i..];
        if starts_with_words(t, "cleared for take off") || starts_with_words(t, "cleared for takeoff") {
            push("CTO".into(), &mut cmds);
            i += 3;
        } else if starts_with_words(t, "cleared to land") {
            push("CTL".into(), &mut cmds);
            i += 3;
        } else if is_word(t.first(), "cleared") || is_word(t.first(), "squawk") {
            push("CLR".into(), &mut cmds);
            i += 1;
        } else if starts_with_words(t, "line up") {
            push("LU".into(), &mut cmds);
            i += 2;
        } else if is_word(t.first(), "lineup") {
            push("LU".into(), &mut cmds);
            i += 1;
        } else if starts_with_words(t, "go around") {
            push("GA".into(), &mut cmds);
            i += 2;
        } else if starts_with_words(t, "push back")
            || is_word(t.first(), "pushback")
            || starts_with_words(t, "push and")
        {
            push("PUSH".into(), &mut cmds);
            i += 2;
        } else if starts_with_words(t, "hold position") {
            push("HOLD".into(), &mut cmds);
            i += 2;
        } else if starts_with_words(t, "continue approach") {
            push("CTN".into(), &mut cmds);
            i += 2;
        } else if starts_with_words(t, "continue taxi") || starts_with_words(t, "continue taxiing") {
            push("CONT".into(), &mut cmds);
            i += 2;
        } else if is_word(t.first(), "contact") || is_word(t.first(), "monitor") {
            push("HO".into(), &mut cmds);
            i += 1;
        } else if is_word(t.first(), "taxi") {
            let (cmd, used) = taxi(&t[1..], &runways, &holds, &taxiways, &stands);
            push(cmd, &mut cmds);
            i += 1 + used;
        } else {
            i += 1;
        }
    }
    if cmds.is_empty() {
        return Err(format!("{callsign}: no instruction recognised in \"{text}\""));
    }
    Ok(format!("{callsign} {}", cmds.join(" ")))
}

/// Parse what follows "taxi": a target (holding point, runway, stand) and a
/// taxiway list, in either order. Returns the command and tokens consumed.
fn taxi(t: &[Tok], runways: &[String], holds: &[String], taxiways: &[String], stands: &[String]) -> (String, usize) {
    let mut target: Option<String> = None;
    let mut via: Vec<String> = Vec::new();
    let mut in_via = false;
    let mut i = 0;
    while i < t.len() {
        let r = &t[i..];
        if instruction_start(r) {
            break;
        }
        if starts_with_words(r, "holding point") || is_word(r.first(), "holding") {
            let skip = if is_word(r.get(1), "point") { 2 } else { 1 };
            if let Some((d, n)) = designator(&r[skip..], holds) {
                target = Some(d);
                i += skip + n;
            } else {
                i += skip;
            }
            in_via = false;
        } else if is_word(r.first(), "runway") {
            match runway(&r[1..], runways) {
                Some((d, n)) => {
                    if target.is_none() {
                        target = Some(d);
                    }
                    i += 1 + n;
                }
                None => i += 1,
            }
            in_via = false;
        } else if ["stand", "gate", "parking", "position"].iter().any(|w| is_word(r.first(), w)) {
            match designator(&r[1..], stands) {
                Some((d, n)) => {
                    target = Some(d);
                    i += 1 + n;
                }
                None => i += 1,
            }
            in_via = false;
        } else if is_word(r.first(), "via") {
            in_via = true;
            i += 1;
        } else if in_via && let Some((d, n)) = designator(r, taxiways) {
            via.push(d);
            i += n;
        } else if matches!(r.first(), Some(Tok::W(w)) if ["and", "then", "to", "the", "on"].contains(&w.as_str())) {
            i += 1;
        } else if in_via {
            break;
        } else {
            // "taxi A1 via ..." – a bare designator right after taxi.
            match designator(r, holds).or_else(|| runway(r, runways)) {
                Some((d, n)) if target.is_none() => {
                    target = Some(d);
                    i += n;
                }
                _ => i += 1,
            }
        }
    }
    let mut cmd = "TAXI".to_string();
    if let Some(tg) = target {
        cmd.push(' ');
        cmd.push_str(&tg);
    }
    if !via.is_empty() {
        cmd.push_str(" VIA ");
        cmd.push_str(&via.join(" "));
    }
    (cmd, i)
}

// ---------------------------------------------------------------------------
// Pilot transmission → text for speech synthesis
// ---------------------------------------------------------------------------

/// Destinations as pilots say them.
const PLACES: &[(&str, &str)] = &[
    ("EDDM", "Munich"),
    ("EGLL", "Heathrow"),
    ("LFPG", "Charles de Gaulle"),
    ("EHAM", "Amsterdam"),
    ("LOWW", "Vienna"),
    ("LSZH", "Zurich"),
    ("EKCH", "Copenhagen"),
    ("ESSA", "Arlanda"),
    ("LEMD", "Madrid"),
    ("LIRF", "Rome"),
    ("EPWA", "Warsaw"),
    ("EBBR", "Brussels"),
    ("ENGM", "Gardermoen"),
    ("ENBR", "Bergen"),
    ("ENZV", "Stavanger"),
    ("ENVA", "Trondheim"),
    ("ENTC", "Tromsø"),
    ("ENBO", "Bodø"),
    ("ENAL", "Ålesund"),
    ("ENHD", "Haugesund"),
    ("ENKR", "Kirkenes"),
    ("ENAT", "Alta"),
    ("ENSB", "Longyearbyen"),
    ("EDDF", "Frankfurt"),
    ("EFHK", "Helsinki"),
    ("LEPA", "Palma"),
    ("LEAL", "Alicante"),
];

/// Aircraft types as pilots say them.
const TYPE_NAMES: &[(&str, &str)] = &[
    ("A320", "Airbus three twenty"),
    ("A20N", "Airbus three twenty neo"),
    ("A321", "Airbus three twenty one"),
    ("B738", "Boeing seven three seven"),
    ("B38M", "Boeing seven three seven max"),
    ("E190", "Embraer one ninety"),
    ("CRJ9", "C R J nine hundred"),
    ("AT76", "A T R seventy two"),
    ("A333", "Airbus three thirty"),
    ("B789", "Boeing seven eight seven"),
    ("DH8D", "Dash eight"),
    ("E295", "Embraer one ninety five E two"),
    ("A332", "Airbus three thirty"),
];

/// Digits one by one, the radio way ("4103" → "four one zero three").
fn digit_words(d: &str) -> String {
    d.chars().filter(char::is_ascii_digit).map(spell).collect::<Vec<_>>().join(" ")
}

/// A callsign fully in words: "DLH452" → "Lufthansa four five two",
/// "BAW45K" → "Speedbird four five Kilo".
pub fn callsign_words(cs: &str) -> String {
    let (code, rest) = cs.split_at(cs.len().min(3));
    let mut parts = vec![match telephony(code) {
        Some(t) => title(t),
        None => code.chars().map(spell).collect::<Vec<_>>().join(" "),
    }];
    parts.extend(rest.chars().map(spell));
    parts.join(" ")
}

fn looks_like_callsign(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() >= 4
        && b.len() <= 8
        && b[..3].iter().all(u8::is_ascii_uppercase)
        && b[3].is_ascii_digit()
        && telephony(&w[..3]).is_some()
        && b[3..].iter().all(u8::is_ascii_alphanumeric)
}

/// One word of a pilot transmission, as it should be spoken.
fn speak_word(w: &str, prev: &str, next: &str) -> String {
    if looks_like_callsign(w) {
        return callsign_words(w);
    }
    if let Some((_, p)) = PLACES.iter().find(|(c, _)| *c == w) {
        return p.to_string();
    }
    if let Some((_, t)) = TYPE_NAMES.iter().find(|(c, _)| *c == w) {
        return t.to_string();
    }
    // Wind "170/08" → "one seven zero degrees, eight knots".
    if let Some((d, k)) = w.split_once('/')
        && d.len() == 3
        && !k.is_empty()
        && (d.to_owned() + k).chars().all(|c| c.is_ascii_digit())
    {
        let kt = k.trim_start_matches('0');
        let kt = if kt.is_empty() { "0" } else { kt };
        return format!("{} degrees, {} knots", digit_words(d), digit_words(kt));
    }
    // Taxiways named by one letter: "via B, W" → "via Bravo, Whiskey" ("I" is the pronoun).
    if w.len() == 1 && w != "I" && w.chars().all(|c| c.is_ascii_uppercase()) {
        return spell(w.chars().next().unwrap());
    }
    match w {
        "ft" => return "feet".into(),
        "RWY" => return "runway".into(),
        "m" if prev.chars().all(|c| c.is_ascii_digit()) => return "metres".into(),
        _ => {}
    }
    if w.chars().all(|c| c.is_ascii_digit() || c == '.') && w.chars().any(|c| c.is_ascii_digit()) {
        // Frequencies: "120.455" → "one two zero decimal four five five"
        if let Some((a, b)) = w.split_once('.') {
            return format!("{} decimal {}", digit_words(a), digit_words(b));
        }
        if next == "miles" || next == "m" {
            return w.to_string(); // "7 miles", "1800 m": read as a number
        }
        if w.len() >= 4 && w.ends_with("000") {
            return format!("{} thousand", digit_words(&w[..w.len() - 3]));
        }
        return digit_words(w);
    }
    if w.chars().any(|c| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_alphanumeric()) {
        // Runways, holding points, SIDs, stands: "01L", "A1", "NUBOS3E", "171L".
        if prev.eq_ignore_ascii_case("runway") {
            return spoken_designator(w).to_lowercase();
        }
        let mut parts: Vec<String> = Vec::new();
        let mut letters = String::new();
        let flush = |letters: &mut String, parts: &mut Vec<String>| {
            if letters.len() >= 3 {
                parts.push(std::mem::take(letters)); // a name such as NUBOS
            } else {
                parts.extend(letters.chars().map(spell));
                letters.clear();
            }
        };
        for c in w.chars() {
            if c.is_ascii_alphabetic() {
                letters.push(c);
            } else {
                flush(&mut letters, &mut parts);
                parts.push(spell(c));
            }
        }
        flush(&mut letters, &mut parts);
        return parts.join(" ");
    }
    w.to_string()
}

/// A pilot transmission from the radio log in words for speech synthesis:
/// "Cleared LOWW NUBOS3E, runway 01L, squawk 4103, TAP967." →
/// "Cleared Vienna NUBOS three Echo, runway zero one left, squawk four one zero three, Air Portugal nine six seven."
pub fn speakable(text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let mut out = Vec::with_capacity(words.len());
    for (i, raw) in words.iter().enumerate() {
        let core = raw.trim_end_matches([',', '.', '?', '!', ';', ':']);
        let punct = &raw[core.len()..];
        let bare = |k: usize| words.get(k).map(|w| w.trim_end_matches([',', '.', '?', '!'])).unwrap_or("");
        let prev = if i > 0 { bare(i - 1) } else { "" };
        out.push(format!("{}{punct}", speak_word(core, prev, bare(i + 1))));
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::airport::Airport;
    use crate::sim::Phase;

    fn engm() -> Sim {
        let mut s = Sim::new(Airport::from_json(include_str!("../assets/airports/engm.json")).unwrap(), 7);
        s.auto_traffic = false;
        s
    }

    fn named(s: &mut Sim, kind: Kind, cs: &str) -> u32 {
        let id = match kind {
            Kind::Departure => s.spawn_departure(Some(1.0)).unwrap(),
            Kind::Arrival => s.spawn_arrival(8.0).unwrap(),
        };
        s.aircraft.iter_mut().find(|a| a.id == id).unwrap().callsign = cs.into();
        id
    }

    #[test]
    fn taxi_clearances_spell_taxiways() {
        assert_eq!(
            speakable("SAS123, taxi to holding point A3 runway 17 via B, W, A."),
            "Scandinavian one two three, taxi to holding point Alpha three runway one seven via Bravo, Whiskey, Alpha."
        );
        assert_eq!(
            speakable("Taxi to stand 28 via L BLUE, Y, NAX45."),
            "Taxi to stand two eight via Lima BLUE, Yankee, Norwegian four five."
        );
        assert_eq!(
            speakable("NAX45, go around, I say again, go around."),
            "Norwegian four five, go around, I say again, go around."
        );
    }

    #[test]
    fn controller_phrases() {
        assert_eq!(
            speakable("SAS123, wind 170/08, runway 17, cleared for take-off."),
            "Scandinavian one two three, wind one seven zero degrees, eight knots, runway one seven, cleared for take-off."
        );
        assert_eq!(
            speakable("NAX45, contact Flesland Ground 121.6, goodbye."),
            "Norwegian four five, contact Flesland Ground one two one decimal six, goodbye."
        );
    }

    #[test]
    fn spoken_forms() {
        assert_eq!(spoken_callsign("DLH452"), "Lufthansa 452");
        assert_eq!(spoken_callsign("BAW45K"), "Speedbird 45 Kilo");
        assert_eq!(spoken_callsign("KLM12"), "KLM 12");
        assert_eq!(spoken_callsign("AFR9"), "Air France 9");
        assert_eq!(spoken_designator("A1"), "Alpha one");
        assert_eq!(spoken_designator("01L"), "zero one left");
        assert_eq!(spoken_designator("19R"), "one niner right");
    }

    #[test]
    fn transcripts_to_commands() {
        let mut s = engm();
        named(&mut s, Kind::Departure, "DLH452");
        named(&mut s, Kind::Departure, "BAW45K");
        named(&mut s, Kind::Arrival, "SAS1234");
        let cases = [
            ("Lufthansa 452, cleared for take-off runway 01L.", "DLH452 CTO"),
            ("Lufthansa four five two cleared for takeoff", "DLH452 CTO"),
            ("Speedbird 45 Kilo, line up and wait runway 0 1 left.", "BAW45K LU"),
            ("Scandinavian 1234, wind 010 degrees 5 knots, runway 01R cleared to land.", "SAS1234 CTL"),
            ("Scandinavian twelve thirty four go around", "SAS1234 GA"),
            ("Lufthansa 452, cleared to Munich via GM 1 B departure, squawk 4512.", "DLH452 CLR"),
            ("Lufthansa 452, push back approved, facing south.", "DLH452 PUSH"),
            ("Lufthansa 452, taxi to holding point Alpha 1 via Romeo, Papa, Delta.", "DLH452 TAXI A1 VIA R P D"),
            ("Lufthansa 452 taxi via Delta 1 Yankee to holding point A1", "DLH452 TAXI A1 VIA D1 Y"),
            ("Lufthansa 452, taxi to holding point Bravo 9.", "DLH452 TAXI B9"),
            ("Lufthansa 452, taxi runway 1 9 right.", "DLH452 TAXI 19R"),
            ("Scandinavian 1234 taxi to stand 12 via Kilo", "SAS1234 TAXI 12 VIA K"),
            ("Lufthansa 452 hold position", "DLH452 HOLD"),
            ("Lufthansa 452, continue taxi.", "DLH452 CONT"),
            ("Lufthansa 452, continue approach runway 17.", "DLH452 CTN"),
            ("Lufthansa 452, contact Departure 120.455, goodbye.", "DLH452 HO"),
            ("Delta Lima Hotel 452 line up and wait", "DLH452 LU"),
            ("Speedbird 45K line up and wait, cleared for take-off", "BAW45K LU CTO"),
        ];
        for (text, want) in cases {
            assert_eq!(to_command(&s, text, None).as_deref(), Ok(want), "{text}");
        }
        // Wrong flight number: not this aircraft.
        assert!(to_command(&s, "Lufthansa 4521 cleared for take off", None).is_err());
        // No callsign: the selected aircraft.
        let id = s.find_callsign("BAW45K");
        assert_eq!(to_command(&s, "cleared for take-off", id).as_deref(), Ok("BAW45K CTO"));
        assert!(to_command(&s, "Lufthansa 452 nice weather", None).is_err());
    }

    #[test]
    fn spoken_clearance_executes() {
        let mut s = engm();
        let id = named(&mut s, Kind::Departure, "DLH452");
        let line = to_command(&s, "Lufthansa 452, cleared to Munich, squawk 4512, push back approved", None).unwrap();
        crate::command::execute(&mut s, &line, None).unwrap();
        assert_eq!(s.get(id).unwrap().phase, Phase::PushingBack);
    }

    #[test]
    fn context_fits_limits() {
        let mut s = engm();
        let sel = named(&mut s, Kind::Departure, "DLH452");
        for _ in 0..30 {
            let _ = s.spawn_departure(Some(1.0));
            let _ = s.spawn_arrival(12.0);
        }
        crate::command::execute(&mut s, "DLH452 CLR", None).unwrap();
        let c = context(&s, Some(sel));
        assert!(c.prompt.len() <= MAX_PROMPT);
        assert!(c.keyterms.len() <= MAX_KEYTERMS);
        assert!(c.keyterms.iter().map(String::len).sum::<usize>() <= 8000);
        assert!(c.prompt.contains("Gardermoen Tower"));
        assert!(c.prompt.contains("Lufthansa 452 (DLH452)"));
        assert!(c.keyterms.contains(&"Lufthansa 452".to_string()));
        assert!(c.keyterms.contains(&"holding point Alpha one".to_string()));
        assert!(c.conversation.iter().any(|l| l.contains("Lufthansa 452")));
        assert!(!c.conversation.iter().any(|l| l.contains("DLH452")));
    }

    #[test]
    fn pilot_lines_are_speakable() {
        let cases = [
            (
                "Cleared LOWW NUBOS3E, runway 01L, squawk 4103, TAP967.",
                "Cleared Vienna NUBOS three Echo, runway zero one left, squawk four one zero three, Air Portugal niner six seven.",
            ),
            (
                "Gardermoen Tower, SAS17, A20N, established ILS runway 01R, 7 miles.",
                "Gardermoen Tower, Scandinavian one seven, Airbus three twenty neo, established ILS runway zero one right, 7 miles.",
            ),
            (
                "Taxi to holding point A1 runway 01L via R, P, D, BAW45K.",
                "Taxi to holding point Alpha one runway zero one left via Romeo, Papa, Delta, Speedbird four five Kilo.",
            ),
            ("120.455, DLH452, bye.", "one two zero decimal four five five, Lufthansa four five two, bye."),
            (
                "Gardermoen Tower, EZY88I, passing 4000 ft, still with you?",
                "Gardermoen Tower, Easy eight eight India, passing four thousand feet, still with you?",
            ),
            (
                "Negative, KLM770 requires more runway than 1800 m from A3.",
                "Negative, KLM seven seven zero requires more runway than 1800 metres from Alpha three.",
            ),
            (
                "Gardermoen Tower, RYR755, stand 171L, CRJ9, request clearance to EDDM.",
                "Gardermoen Tower, Ryanair seven five five, stand one seven one Lima, C R J nine hundred, request clearance to Munich.",
            ),
        ];
        for (text, want) in cases {
            assert_eq!(speakable(text), want);
        }
    }
}
