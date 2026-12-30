//! Lists the commands a file is written with, and which of them are out of date.
//!
//! Gerber: the Gerber Layer Format Specification 2026.05, section 8. Drills: the XNC specification
//! 2021.11, the subset of Excellon meant for sending boards to a manufacturer.

use crate::excellon::{self, words};
use crate::{Artwork, Object, ObjectKind};
use fab_geom::{BBox, NM_PER_MM, Pt};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Age {
    /// Should no longer be written.
    Old,
    /// Not in the specification, but common and harmless.
    Extra,
    Current,
}

/// One command and where the file uses it.
#[derive(Clone, Debug)]
pub struct Used {
    pub code: String,
    pub means: &'static str,
    /// What to write in its place, or why it does not matter.
    pub advice: &'static str,
    pub age: Age,
    pub count: usize,
    /// The first few lines with it, counted from 1.
    pub lines: Vec<usize>,
}

/// How many lines to remember per command.
const LINES: usize = 5;

#[derive(Default)]
struct List {
    all: Vec<Used>,
    index: HashMap<String, usize>,
}

type Meaning = (&'static str, Age, &'static str);

impl List {
    fn add(&mut self, code: &str, line: usize, (means, age, advice): Meaning) {
        let i = match self.index.get(code) {
            Some(i) => *i,
            None => {
                self.index.insert(code.into(), self.all.len());
                self.all.push(Used { code: code.into(), means, advice, age, count: 0, lines: Vec::new() });
                self.all.len() - 1
            }
        };
        let u = &mut self.all[i];
        u.count += 1;
        if u.lines.len() < LINES && u.lines.last() != Some(&line) {
            u.lines.push(line);
        }
    }

    /// Out of date ones first, otherwise as they come in the file.
    fn done(mut self) -> Vec<Used> {
        self.all.sort_by_key(|u| u.age);
        self.all
    }
}

const NO_EFFECT: &str = "Leave it out, it has no effect";

fn gerber_word(code: &str) -> Meaning {
    use Age::*;
    match code {
        "G01" => ("Straight lines", Current, ""),
        "G02" => ("Arcs, clockwise", Current, ""),
        "G03" => ("Arcs, counterclockwise", Current, ""),
        "G04" => ("Comment", Current, ""),
        "G36" => ("Start of a filled area", Current, ""),
        "G37" => ("End of a filled area", Current, ""),
        "G75" => ("Arcs of any angle", Current, ""),
        "D01" => ("Draw", Current, ""),
        "D02" => ("Move", Current, ""),
        "D03" => ("Flash a pad", Current, ""),
        "Dnn" => ("Select an aperture", Current, ""),
        "M02" => ("End of the file", Current, ""),
        "FS" => ("Coordinate format", Current, ""),
        "MO" => ("Units", Current, ""),
        "AD" => ("Define an aperture", Current, ""),
        "AM" => ("Aperture macro", Current, ""),
        "AB" => ("Block aperture", Current, ""),
        "SR" => ("Step and repeat", Current, ""),
        "LP" => ("Dark or clear", Current, ""),
        "LM" => ("Mirror apertures", Current, ""),
        "LR" => ("Rotate apertures", Current, ""),
        "LS" => ("Scale apertures", Current, ""),
        "TF" => ("File attribute", Current, ""),
        "TA" => ("Aperture attribute", Current, ""),
        "TO" => ("Object attribute, such as a net", Current, ""),
        "TD" => ("Delete attributes", Current, ""),
        "G54" => ("Announces an aperture", Old, "Select it with D10 and up alone"),
        "G55" => ("Announces a flash", Old, "D03 alone is enough"),
        "G70" => ("Units are inches", Old, "%MOIN*%"),
        "G71" => ("Units are millimetres", Old, "%MOMM*%"),
        "G74" => ("Arcs of up to 90°", Old, "G75"),
        "G90" => ("Absolute coordinates", Old, "%FSLA…*% says so already"),
        "G91" => ("Relative coordinates", Old, "Absolute coordinates, %FSLA…*%"),
        "M00" => ("Stop", Old, "M02"),
        "M01" => ("Optional stop", Old, NO_EFFECT),
        "IP" => ("Polarity of the whole image", Old, "Leave it out; %LPD*% and %LPC*% set the polarity"),
        "AS" => ("Swap the axes", Old, "Leave it out, the coordinates should be right as they are"),
        "IR" => ("Rotate the image", Old, "Leave it out, the coordinates should be right as they are"),
        "MI" => ("Mirror the image", Old, "Leave it out, the coordinates should be right as they are"),
        "OF" => ("Shift the image", Old, "Leave it out, the coordinates should be right as they are"),
        "SF" => ("Scale the image", Old, "Leave it out, the coordinates should be right as they are"),
        "IN" => ("Name of the image", Old, "A G04 comment or a TF attribute"),
        "LN" => ("Name of the layer", Old, "%TF.FileFunction,…*%"),
        _ => ("Not a gerber command", Extra, "Not in the specification"),
    }
}

pub fn gerber(text: &str) -> Vec<Used> {
    let mut list = List::default();
    let mut put = |code: &str, line| list.add(code, line, gerber_word(code));
    let mut special: Vec<(&str, usize, Meaning)> = Vec::new();
    let mut line = 1;
    let mut rest = text;
    while !rest.is_empty() {
        let blank = rest.len() - rest.trim_start().len();
        line += rest[..blank].matches('\n').count();
        rest = &rest[blank..];
        let extended = rest.starts_with('%');
        let body = rest.strip_prefix('%').unwrap_or(rest);
        let end = body.find(if extended { '%' } else { '*' }).unwrap_or(body.len());
        let block = &body[..end];
        rest = body.get(end + 1..).unwrap_or("");
        let mut at = line;
        line += block.matches('\n').count();
        if extended {
            for c in block.split('*') {
                let c1 = c.trim_start();
                let here = at + c[..c.len() - c1.len()].matches('\n').count();
                at += c.matches('\n').count();
                let Some(code) = c1.get(..2) else { continue };
                put(code, here);
                if code == "AM" {
                    break; // The rest is the shape of the macro.
                }
                if code == "FS" {
                    format(c1, here, &mut special);
                }
            }
            continue;
        }
        if block.starts_with("G04") || block.starts_with("G4 ") {
            put("G04", at);
            continue;
        }
        let c: String = block.chars().filter(|c| !c.is_whitespace()).collect();
        let (mut draws, mut coords, mut op) = (false, false, false);
        for (k, v) in words(&c) {
            match (k, v.parse::<u32>()) {
                ('G', Ok(n)) => {
                    draws |= (1..=3).contains(&n);
                    put(&format!("G{n:02}"), at);
                }
                ('M', Ok(n)) => put(&format!("M{n:02}"), at),
                ('D', Ok(n @ 0..10)) => {
                    op = true;
                    put(&format!("D{n:02}"), at);
                }
                ('D', Ok(_)) => {
                    op = true;
                    put("Dnn", at);
                }
                ('X' | 'Y' | 'I' | 'J', _) => coords = true,
                _ => {}
            }
        }
        if coords && !op {
            special.push(("X…Y…", at, ("Coordinates without a D code", Age::Old, "Repeat D01 on every line")));
        } else if coords && draws {
            special.push(("G01…D01", at, ("G and D code in one command", Age::Old, "Two commands: G01* and X…Y…D01*")));
        }
    }
    for (code, at, m) in special {
        list.add(code, at, m);
    }
    list.done()
}

/// Options of the coordinate format, as in `FSLAX24Y24`.
fn format(c: &str, at: usize, out: &mut Vec<(&'static str, usize, Meaning)>) {
    let b = c.as_bytes();
    if b.get(2) == Some(&b'T') {
        out.push(("FST", at, ("Trailing zeros left out", Age::Old, "%FSLA…*%, which leaves out the leading ones")));
    }
    if b.get(3) == Some(&b'I') {
        out.push(("FSLI", at, ("Relative coordinates", Age::Old, "Absolute coordinates, %FSLA…*%")));
    }
    let decimals = c.split_once('X').and_then(|x| x.1.as_bytes().get(1).copied());
    if decimals.is_some_and(|d| d.is_ascii_digit() && d < b'6') {
        out.push(("FS…X2n", at, ("Fewer than 6 decimals", Age::Old, "6 decimals, as in %FSLAX46Y46*%")));
    }
}

const STEP: &str = "Write every hole with its own coordinates";
const SLOT: &str = "Rout it: G00, M15, G01, M16";

fn drill_word(code: &str) -> Meaning {
    use Age::*;
    match code {
        "M48" => ("Start of the header", Current, ""),
        "%" => ("End of the header", Current, ""),
        "METRIC" => ("Units are millimetres", Current, ""),
        "INCH" => ("Units are inches", Current, ""),
        "TnC" => ("Define a tool", Current, ""),
        "Tn" => ("Select a tool", Current, ""),
        "X…Y…" => ("Drill a hole", Current, ""),
        "G05" => ("Drill mode", Current, ""),
        "G00" => ("Rout mode, move", Current, ""),
        "G01" => ("Rout a line", Current, ""),
        "G02" => ("Rout an arc, clockwise", Current, ""),
        "G03" => ("Rout an arc, counterclockwise", Current, ""),
        "M15" => ("Tool down", Current, ""),
        "M16" => ("Tool up", Current, ""),
        "M30" => ("End of the file", Current, ""),
        "FMAT,2" => ("Second Excellon format", Extra, "Harmless, it is the usual one"),
        "G90" => ("Absolute coordinates", Extra, "Harmless, they always are"),
        "M95" => ("End of the header", Extra, "Harmless, the same as %"),
        "M17" => ("Tool up", Extra, "Harmless, the same as M16"),
        "G40" => ("Cutter compensation off", Extra, "Harmless, it is off already"),
        "LZ" => ("Leading zeros written", Extra, "Not needed with decimal points"),
        "TZ" => ("Trailing zeros written", Extra, "Not needed with decimal points"),
        "VER" | "DETECT" | "ATC" | "TCST" | "AFS" => ("Setting of the machine", Extra, "Leave it to the manufacturer"),
        "G85" => ("Slot between two points", Extra, "Common and widely read. The specification routs slots: G00, M15, G01, M16"),
        "FMAT,1" => ("First Excellon format, from before 1979", Old, "Leave it out and use the codes of the second format"),
        "M71" => ("Units are millimetres", Old, "METRIC in the header"),
        "M72" | "M70" => ("Units are inches", Old, "INCH in the header"),
        "G81" => ("Drill mode", Old, "G05"),
        "G91" | "ICI" => ("Relative coordinates", Old, "Absolute coordinates"),
        "G92" | "G93" => ("Moves the zero point", Old, "Use the same zero point as the gerbers"),
        "R" => ("Repeats a hole", Old, STEP),
        "M25" => ("Start of a repeated pattern", Old, STEP),
        "M01" => ("End of a repeated pattern", Old, STEP),
        "M02" => ("Repeats a pattern", Old, STEP),
        "M08" => ("End of the repeats", Old, STEP),
        "M97" | "M98" => ("Drills a text", Old, STEP),
        "P" | "M99" => ("Stored pattern", Old, STEP),
        "G82" | "G83" => ("Drills the pins of a chip", Old, STEP),
        "G84" => ("Circle of holes", Old, "Rout it with G02 or G03"),
        "G32" | "G33" => ("Routs a circle", Old, "Rout it with G02 or G03"),
        "G87" => ("Slot routed in steps", Old, SLOT),
        "G41" | "G42" => ("Cutter compensation", Old, "Write the centre line of the cut"),
        "M14" => ("Tool down with controlled depth", Old, "M15"),
        "M00" => ("End of the program", Old, "M30"),
        "M06" | "M09" => ("Stop for the operator", Old, "Leave it out"),
        "M45" | "M47" => ("Message to the operator", Old, "A comment, with ; in front"),
        "G04" => ("Pause", Old, "Leave it out"),
        "F" | "S" | "B" | "H" | "Z" => ("Feed, speed or depth", Extra, "Leave it to the manufacturer"),
        _ => ("Not in the specification", Extra, "Made for drilling machines, not for sending boards"),
    }
}

pub fn excellon(text: &str) -> Vec<Used> {
    const HEADER: [&str; 8] = ["METRIC", "INCH", "VER", "DETECT", "ATC", "TCST", "AFS", "ICI"];
    const TEXT: [&str; 5] = ["M45", "M47", "M97", "M98", "M99"];
    let mut list = List::default();
    let one = excellon::is_format_one(text);
    let mut header = text.lines().take(12).any(|l| l.trim() == "M48");
    let mut routing = false;
    for (i, l) in text.lines().enumerate() {
        let (l, at) = (l.trim(), i + 1);
        if l.is_empty() || l.starts_with(';') {
            continue;
        }
        let mut put = |code: &str| list.add(code, at, drill_word(code));
        if l == "%" || l == "M95" {
            // A percent sign in the body starts a pattern and is only noise.
            if header || l == "M95" {
                put(l);
            }
            header = false;
            continue;
        }
        if let Some(h) = HEADER.iter().find(|h| l.starts_with(**h)) {
            put(h);
            l.split(',').skip(1).filter(|q| ["LZ", "TZ"].contains(q)).for_each(&mut put);
            continue;
        }
        if l.starts_with("FMAT") || l == "M48" {
            put(l);
            continue;
        }
        if let Some(t) = TEXT.iter().find(|t| l.starts_with(**t)) {
            put(t);
            continue;
        }
        let w = words(l);
        if l.starts_with('T') {
            put(if w.iter().any(|q| q.0 == 'C') { "TnC" } else { "Tn" });
            continue;
        }
        if header && !matches!(l.as_bytes()[0], b'G' | b'M') {
            put(l.split(',').next().unwrap_or(l));
            continue;
        }
        let (mut coords, mut point, mut code) = (false, true, false);
        for (c, v) in w {
            match c {
                'X' | 'Y' => {
                    coords = true;
                    point &= v.contains('.') || v.trim_matches(['0', '-', '+']).is_empty();
                }
                'G' | 'M' => {
                    code = true;
                    let word = format!("{c}{:0>2}", v);
                    match word.as_str() {
                        "G00" => routing = true,
                        "G05" | "G81" => routing = false,
                        _ => {}
                    }
                    let new = excellon::FORMAT_ONE.iter().find(|q| one && q.0 == word);
                    match new {
                        // The same code means something else there.
                        Some((_, new)) => {
                            let (means, _, advice) = drill_word(new);
                            let advice = if advice.is_empty() { "The code of the second format" } else { advice };
                            list.add(&word, at, (means, Age::Old, advice));
                        }
                        None => list.add(&word, at, drill_word(&word)),
                    }
                }
                'R' | 'P' | 'F' | 'S' | 'B' | 'H' | 'Z' => {
                    code |= matches!(c, 'R' | 'P');
                    list.add(&c.to_string(), at, drill_word(&c.to_string()));
                }
                _ => {}
            }
        }
        if coords && !code && !routing {
            list.add("X…Y…", at, drill_word("X…Y…"));
        }
        if coords && !point {
            let m = ("Numbers without a decimal point", Age::Old, "Write the point. Without it, the size has to be guessed");
            list.add("X1234", at, m);
        }
    }
    list.done()
}

/// A slot or cutout drilled hit by hit, each overlapping the one before.
#[derive(Clone, Debug)]
pub struct Row {
    /// Index into [`Artwork::tools`].
    pub tool: u32,
    pub hits: usize,
    pub bbox: BBox,
}

impl Row {
    /// Whether an object of the same file is one of its hits.
    pub fn holds(&self, o: &Object) -> bool {
        o.tool == Some(self.tool)
            && matches!(o.kind, ObjectKind::Hole | ObjectKind::Flash)
            && (0..2).all(|i| self.bbox.min[i] <= o.bbox.min[i] && o.bbox.max[i] <= self.bbox.max[i])
    }
}

/// Whether the command that drew an object is out of date.
pub fn is_old(o: &Object) -> bool {
    o.line.is_some() && drill_word(o.written).1 == Age::Old
}

/// Finds holes of one tool that run into each other. Holes at the same place count once.
pub fn overlapping(art: &Artwork) -> Vec<Row> {
    let mut by_tool: HashMap<u32, Vec<(Pt, &Object)>> = HashMap::new();
    for o in art.objects.iter().filter(|o| o.dark && matches!(o.kind, ObjectKind::Hole | ObjectKind::Flash)) {
        if let Some(t) = o.tool.filter(|t| art.tools[*t as usize].diameter.is_some()) {
            let mid = |i: usize| o.bbox.min[i] / 2 + o.bbox.max[i] / 2;
            by_tool.entry(t).or_default().push((Pt::new(mid(0), mid(1)), o));
        }
    }
    let mut rows = Vec::new();
    for (tool, mut v) in by_tool {
        v.sort_by_key(|q| (q.0.x, q.0.y));
        let near = |a: Pt, b: Pt, d: f64| ((a.x as f64 - b.x as f64).powi(2) + (a.y as f64 - b.y as f64).powi(2)).sqrt() < d;
        v.dedup_by(|b, a| near(a.0, b.0, 2000.0));
        // Holes that only touch are apart.
        let d = art.tools[tool as usize].diameter.unwrap_or(0.0) * NM_PER_MM * 0.99;
        // Every hole points to an earlier one of its group, the first to itself.
        let mut root: Vec<usize> = (0..v.len()).collect();
        fn top(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        for i in 0..v.len() {
            for j in i + 1..v.len() {
                if (v[j].0.x as f64 - v[i].0.x as f64) >= d {
                    break;
                }
                if near(v[i].0, v[j].0, d) {
                    let (a, b) = (top(&mut root, i), top(&mut root, j));
                    root[a.max(b)] = a.min(b);
                }
            }
        }
        let mut groups: HashMap<usize, Row> = HashMap::new();
        for (i, q) in v.iter().enumerate() {
            let g = groups.entry(top(&mut root, i)).or_insert(Row { tool, hits: 0, bbox: BBox::EMPTY });
            g.hits += 1;
            g.bbox.join(&q.1.bbox);
        }
        rows.extend(groups.into_values().filter(|g| g.hits > 1));
    }
    rows.sort_by_key(|r| (r.bbox.min[0], r.bbox.min[1]));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(v: &[Used], age: Age) -> Vec<&str> {
        v.iter().filter(|u| u.age == age).map(|u| u.code.as_str()).collect()
    }

    #[test]
    fn gerber_as_allegro_writes_it() {
        let t = "G04 old*\n%FSLAX25Y25*MOIN*%\n%IR0*IPPOS*OFA0.0B0.0*%\n%AMX*\n21,1,G54,0*%\n%ADD10C,.01*%\nG54D10*\nX0Y0D02*\nG01X100Y0D01*\nY5*\nM02*\n";
        let v = gerber(t);
        assert_eq!(codes(&v, Age::Old), ["IR", "IP", "OF", "G54", "FS…X2n", "G01…D01", "X…Y…"]);
        let g = v.iter().find(|u| u.code == "G54").unwrap();
        assert_eq!((g.count, &g.lines[..]), (1, &[7][..]));
        let new = "%FSLAX46Y46*%\n%MOMM*%\n%LPD*%\nG01*\n%ADD10C,0.1*%\nD10*\nX0Y0D02*\nX1Y1D01*\nM02*\n";
        assert!(gerber(new).iter().all(|u| u.age == Age::Current), "{:?}", gerber(new));
    }

    #[test]
    fn drills() {
        let kicad = "M48\nFMAT,2\nMETRIC\nT1C1.0\n%\nG90\nG05\nT1\nX1.0Y1.0\nG00X2.0Y2.0\nM15\nG01X3.0Y2.0\nM16\nM30\n";
        let v = excellon(kicad);
        assert!(codes(&v, Age::Old).is_empty());
        assert_eq!(codes(&v, Age::Extra), ["FMAT,2", "G90"]);
        assert_eq!(v.iter().find(|u| u.code == "X…Y…").unwrap().count, 1);
        let old = "M48\nINCH,TZ\nT01C.02\n%\nT01\nX5000Y5000\nR03X100\nM30\n";
        let v = excellon(old);
        assert_eq!(codes(&v, Age::Old), ["X1234", "R"]);
        assert_eq!(v.iter().find(|u| u.code == "R").unwrap().lines, [7]);
        let v = excellon("M48\nFMAT,1\nMETRIC\nT1C1.0\n%\nT1\nX1.0Y1.0\nM02\n");
        assert_eq!(v.iter().find(|u| u.code == "M02").unwrap().means, "End of the program");
    }

    #[test]
    fn slots_of_single_hits() {
        let read = |body: &str| {
            let t = format!("M48\nMETRIC\nT1C0.6\nT2C0.6\n%\nT1\n{body}M30\n");
            overlapping(&excellon::read(&t, excellon::candidates(&t)[0]))
        };
        let v = read("X1.0Y1.0\nX1.2Y1.0\nX1.4Y1.0\nX1.6Y1.0\nX5.0Y5.0\nX5.6Y5.0\n");
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].hits, v[0].bbox.size_mm().map(|s| (s * 100.0).round())), (4, [120.0, 60.0]));
        // The same hole twice, another tool, or a real slot.
        assert!(read("X1.0Y1.0\nX1.0Y1.0\nT2\nX1.2Y1.0\n").is_empty());
        assert!(read("G00X1.0Y1.0\nM15\nG01X1.8\nM16\n").is_empty());
    }
}
