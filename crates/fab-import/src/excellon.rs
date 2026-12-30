//! Excellon drill reader: round holes, G85 slots and routed slots.

use crate::{Artwork, Note, Object, ObjectKind, Tool};
use fab_geom::{BBox, P, arc_points, capsule, circle, p, stroke_arc};
use std::collections::{BTreeMap, HashMap};

/// How to turn digits without a decimal point into millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub inch: bool,
    pub integers: usize,
    pub decimals: usize,
    /// Leading zeros are written, trailing ones left out (`LZ`).
    pub leading: bool,
}

impl Scale {
    pub fn describe(&self) -> String {
        let u = if self.inch { "inch" } else { "mm" };
        format!("{u}, {}.{} digits", self.integers, self.decimals)
    }
}

/// What the header says. Parts it leaves out are guessed by [`candidates`].
struct Header {
    inch: Option<bool>,
    digits: Option<(usize, usize)>,
    leading: bool,
}

fn header(text: &str) -> Header {
    let mut h = Header { inch: None, digits: None, leading: false };
    for l in text.lines().map(str::trim) {
        if let Some(v) = l.strip_prefix(";FILE_FORMAT=") {
            let mut n = v.split(':').map(|s| s.trim().parse().ok());
            h.digits = n.next().flatten().zip(n.next().flatten());
        }
        let u = l.to_uppercase();
        if u.starts_with("INCH") || u.starts_with("METRIC") {
            h.inch = Some(u.starts_with("INCH"));
            for q in u.split(',').skip(1) {
                match q.trim() {
                    "LZ" => h.leading = true,
                    "TZ" => h.leading = false,
                    // e.g. 000.000
                    f if f.contains('.') && f.bytes().all(|b| b == b'0' || b == b'.') => {
                        h.digits = f.split_once('.').map(|(a, b)| (a.len(), b.len()));
                    }
                    _ => {}
                }
            }
        }
        match l {
            "M71" => h.inch = Some(false),
            // Eagle writes M72 for its inch files.
            // The first format calls it M70.
            "M72" | "M70" => h.inch = Some(true),
            _ => {}
        }
        if l.starts_with('X') || l.starts_with('Y') {
            break;
        }
    }
    h
}

fn uses_decimal_points(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .filter(|l| l.starts_with('X') || l.starts_with('Y') || l.starts_with("G00X"))
        .take(50)
        .any(|l| l.contains('.'))
}

/// Possible scales, most likely first. More than one means the file does not say.
pub fn candidates(text: &str) -> Vec<Scale> {
    let h = header(text);
    let units: Vec<bool> = h.inch.map_or(vec![true, false], |u| vec![u]);
    let mut v = Vec::new();
    for inch in units {
        let digits = match h.digits {
            Some(d) => vec![d],
            None if inch => vec![(2, 4), (2, 5), (2, 6), (2, 3)],
            None => vec![(3, 3), (3, 2), (4, 2), (3, 4), (4, 4)],
        };
        for (integers, decimals) in digits {
            v.push(Scale { inch, integers, decimals, leading: h.leading });
        }
    }
    if uses_decimal_points(text) {
        // Digit counts are irrelevant then, only the unit can be open.
        v.dedup_by_key(|s| s.inch);
    }
    v
}

impl Scale {
    fn mm(&self, s: &str) -> Option<f64> {
        let unit = if self.inch { 25.4 } else { 1.0 };
        if s.contains('.') {
            return s.parse::<f64>().ok().map(|v| v * unit);
        }
        let (sign, d) = match s.strip_prefix('-') {
            Some(d) => (-1.0, d),
            None => (1.0, s.trim_start_matches('+')),
        };
        let v: f64 = d.parse().ok()?;
        let decimals = if self.leading {
            // Trailing zeros were dropped: the integer digits always come first.
            d.len() as i32 - self.integers as i32
        } else {
            self.decimals as i32
        };
        Some(sign * v / 10f64.powi(decimals) * unit)
    }
}

/// Whether the file is in the first of the two formats, where many codes mean something else.
pub(crate) fn is_format_one(text: &str) -> bool {
    text.lines().take(200).any(|l| l.trim() == "FMAT,1")
}

/// Codes of the first format and what the second one calls them.
pub(crate) const FORMAT_ONE: [(&str, &str); 7] =
    [("M00", "M09"), ("M01", "M06"), ("M02", "M00"), ("M24", "M01"), ("M26", "M02"), ("M27", "M08"), ("M70", "M72")];
/// How the pattern commands turn or mirror, in both formats.
const TURNS: [(&str, &str); 3] = [("M23", "M70"), ("M21", "M80"), ("M22", "M90")];

/// Rewrites a line of the first format in the second one.
fn modern(l: &str) -> String {
    let mut s = String::new();
    for (c, v) in words(l) {
        let word = format!("{c}{v}");
        let new = FORMAT_ONE.iter().chain(&TURNS).find(|q| q.0 == word).map(|q| q.1);
        s.push_str(new.unwrap_or(&word));
    }
    s
}

/// `ICI` switches relative coordinates on, `ICI,OFF` off. None for other lines.
fn incremental_switch(l: &str) -> Option<bool> {
    let rest = l.strip_prefix("ICI")?;
    Some(rest.trim_start_matches(',').trim() != "OFF")
}

/// Splits `X1Y2G85X3` into letter and value pairs.
pub(crate) fn words(l: &str) -> Vec<(char, &str)> {
    let b = l.as_bytes();
    let mut v = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        let start = i + 1;
        i = start;
        while i < b.len() && matches!(b[i], b'0'..=b'9' | b'.' | b'-' | b'+') {
            i += 1;
        }
        if c.is_ascii_alphabetic() {
            v.push((c, &l[start..i]));
        }
    }
    v
}

struct Reader {
    scale: Scale,
    art: Artwork,
    index: HashMap<i32, u32>,
    tool: Option<u32>,
    /// Counted from `zero`.
    pos: P,
    /// Work zero, moved by G93.
    zero: P,
    /// Coordinates count from the last position.
    incremental: bool,
    ended: bool,
    /// Line that is read, counted from 1.
    line: u32,
    /// How many objects there were when M15 put the tool down.
    down: Option<usize>,
    /// Tool is down and milling.
    cutting: bool,
    routing: bool,
    centre: BBox,
    problems: BTreeMap<String, usize>,
}

pub fn read(text: &str, scale: Scale) -> Artwork {
    let mut r = Reader {
        scale,
        art: Artwork::default(),
        index: HashMap::new(),
        tool: None,
        pos: P::default(),
        zero: P::default(),
        incremental: false,
        ended: false,
        line: 0,
        down: None,
        cutting: false,
        routing: false,
        centre: BBox::EMPTY,
        problems: BTreeMap::new(),
    };
    let mut in_header = text.lines().take(12).any(|l| l.trim() == "M48");
    let format_one = is_format_one(text);
    for l in text.lines().map(str::trim) {
        r.line += 1;
        if l.is_empty() {
            continue;
        }
        if let Some(c) = l.strip_prefix(';') {
            if let Some(g) = c.trim().strip_prefix("DRILL file ") {
                r.art.generator = Some(g.split(" date").next().unwrap_or(g).to_string());
            }
            continue;
        }
        if r.ended {
            break;
        }
        if let Some(on) = incremental_switch(l) {
            r.incremental = on;
            continue;
        }
        match l {
            "%" | "M95" => in_header = false,
            _ if l.starts_with('T') => r.tool_line(l),
            _ if in_header => {}
            // Messages to the operator are no commands.
            _ if ["M45", "M47"].iter().any(|m| l.starts_with(m)) => {}
            _ if ["M97", "M98"].iter().any(|m| l.starts_with(m)) => {
                r.problem("The file drills a text (M97, M98), which is not supported, so holes are missing".into());
            }
            _ if format_one => r.body(&modern(l)),
            _ => r.body(l),
        }
    }
    if !r.ended {
        r.problem("The file has no end marker, so it may be cut off".into());
    }
    r.art.centre_bbox = (!r.centre.is_empty()).then_some(r.centre);
    for (t, n) in r.problems {
        let times = if n > 1 { format!(" ({n} times)") } else { String::new() };
        r.art.notes.push(Note::warn(t + &times));
    }
    r.art
}

impl Reader {
    fn problem(&mut self, s: String) {
        *self.problems.entry(s).or_default() += 1;
    }

    /// `T1C0.3` defines a tool, `T1` selects it, `T0` puts it away.
    fn tool_line(&mut self, l: &str) {
        let w = words(l);
        let Ok(mut code) = w[0].1.parse::<i32>() else {
            return self.problem(format!("Tool line not understood: {l}"));
        };
        if let Some((_, c)) = w.iter().find(|(c, _)| *c == 'C') {
            // Tool sizes always carry their decimal point.
            let unit = if self.scale.inch { 25.4 } else { 1.0 };
            match c.parse::<f64>() {
                Ok(d) if d > 0.0 => {
                    let d = d * unit;
                    self.index.insert(code, self.art.tools.len() as u32);
                    self.art.tools.push(Tool {
                        code,
                        name: format!("drill {d:.3}"),
                        diameter: Some(d),
                        flashes: 0,
                        strokes: 0,
                    });
                }
                _ => self.problem(format!("Tool T{code} has no valid size")),
            }
        } else {
            // `T0101` selects tool 1 with offset 1.
            if !self.index.contains_key(&code) && w[0].1.len() == 4 {
                code /= 100;
            }
            self.tool = self.index.get(&code).copied();
            self.cutting = false;
            if code != 0 && self.tool.is_none() {
                self.problem(format!("Tool T{code} is used but not defined"));
            }
        }
    }

    fn body(&mut self, l: &str) {
        let w = words(l);
        // These carry coordinates that are no holes.
        let is = |c: char, codes: &[&str]| w.iter().any(|(k, v)| *k == c && codes.contains(v));
        let travel = || w.iter().filter(|(c, _)| matches!(c, 'X' | 'Y')).any(|(_, v)| v.bytes().any(|b| matches!(b, b'1'..=b'9')));
        // The end of the file, with or without a place to park.
        if is('M', &["30", "00"]) {
            self.ended = true;
            return;
        }
        // Stops for the operator, and a pause as long as its X says.
        if is('M', &["06", "09"]) || is('G', &["04", "4"]) {
            return;
        }
        if is('G', &["92", "93"]) {
            let mut zero = self.zero;
            for (c, v) in &w {
                match (c, self.scale.mm(v)) {
                    ('X', Some(mm)) => zero.x = mm,
                    ('Y', Some(mm)) => zero.y = mm,
                    ('X' | 'Y', None) => return self.problem(format!("Not understood and skipped: {l}")),
                    _ => {}
                }
            }
            self.zero = zero;
            return;
        }
        if is('M', &["02", "2"]) && (travel() || is('M', &["70", "80", "90"])) {
            return self.problem("The file repeats a pattern of holes (M02), which is not supported, so holes are missing".into());
        }
        // One line for a whole group of holes. A single hole in its place would be wrong.
        const GROUPS: [&str; 6] = ["32", "33", "82", "83", "84", "87"];
        if let Some((c, v)) = w.iter().find(|(c, v)| *c == 'P' || *c == 'G' && GROUPS.contains(v)) {
            let code = if *c == 'P' { "P" } else { &format!("G{v}") };
            self.problem(format!("The file drills a ready-made shape ({code}), which is not supported, so holes are missing"));
            self.follow(&w);
            return;
        }
        let mut target = self.pos;
        let mut slot_from = None;
        let (mut moved, mut arc) = (false, None);
        let (mut offset, mut radius) = (None::<P>, None);
        let mut repeat = None;
        for (c, v) in &w {
            match (c, *v) {
                ('X' | 'Y' | 'I' | 'J' | 'A', v) => {
                    let Some(mm) = self.scale.mm(v) else {
                        return self.problem(format!("Not understood and skipped: {l}"));
                    };
                    match c {
                        'X' => target.x = if self.incremental && repeat.is_none() { target.x + mm } else { mm },
                        'Y' => target.y = if self.incremental && repeat.is_none() { target.y + mm } else { mm },
                        'I' => offset.get_or_insert(p(0.0, 0.0)).x = mm,
                        'J' => offset.get_or_insert(p(0.0, 0.0)).y = mm,
                        _ => radius = Some(mm),
                    }
                    moved |= matches!(c, 'X' | 'Y');
                }
                ('G', "85") => slot_from = Some(target),
                ('G', "00" | "0") => (self.routing, self.cutting) = (true, false),
                ('G', "01" | "1") => {}
                ('G', "02" | "2") => arc = Some(false),
                ('G', "03" | "3") => arc = Some(true),
                ('G', "05" | "5" | "81") => (self.routing, self.cutting) = (false, false),
                ('G', "90") => self.incremental = false,
                ('G', "91") => self.incremental = true,
                // Cutter compensation off.
                ('G', "40") => {}
                // M14 controls the depth as well.
                ('M', "14" | "15") => {
                    self.cutting = true;
                    self.down = (*v == "15").then_some(self.art.objects.len());
                }
                ('M', "16" | "17") => {
                    self.cutting = false;
                    // One cut from down to up: a slot.
                    if self.down.take().is_some_and(|n| n + 1 == self.art.objects.len()) && *v == "16" {
                        if let Some(o) = self.art.objects.last_mut().filter(|o| o.written == "G01") {
                            o.written = "G00 M15 G01 M16";
                        }
                    }
                }
                ('M', _) | ('F' | 'S', _) => {}
                ('R', n) => {
                    repeat = n.parse::<u32>().ok();
                    target = p(0.0, 0.0);
                }
                _ => self.problem(format!("Command {c}{v} is not supported and was skipped")),
            }
        }
        if !moved {
            return;
        }
        if let Some(n) = repeat {
            // `R5X1` drills five more holes, each one step further.
            for _ in 0..n.min(100_000) {
                self.pos = self.pos + target;
                self.hole(self.pos, "R");
            }
            return;
        }
        if !(target + self.zero).in_range() {
            return self.problem("Holes further than a metre from the origin are skipped".into());
        }
        let from = std::mem::replace(&mut self.pos, target);
        if let Some(a) = slot_from {
            self.slot(a, target, None, "G85");
        } else if !self.routing {
            self.hole(target, "X…Y…");
        } else if self.cutting {
            let centre = arc.and_then(|ccw| match (offset, radius) {
                (Some(o), _) => Some((from + o, ccw)),
                (None, Some(r)) => centre_from_radius(from, target, r, ccw).map(|c| (c, ccw)),
                _ => None,
            });
            if arc.is_some() && centre.is_none() {
                self.problem("A routed arc has no centre and is drawn straight".into());
            }
            let written = match arc {
                None => "G01",
                Some(false) => "G02",
                Some(true) => "G03",
            };
            self.slot(from, target, centre, written);
        }
    }

    /// Goes where a skipped command ends, so that the coordinates after it stay right.
    fn follow(&mut self, w: &[(char, &str)]) {
        for (c, v) in w {
            let Some(mm) = self.scale.mm(v) else { continue };
            let from = if self.incremental { self.pos } else { P::default() };
            match c {
                'X' => self.pos.x = from.x + mm,
                'Y' => self.pos.y = from.y + mm,
                _ => {}
            }
        }
    }

    fn diameter(&mut self) -> Option<(u32, f64)> {
        let t = self
            .tool
            .and_then(|t| self.art.tools[t as usize].diameter.map(|d| (t, d)));
        if t.is_none() {
            self.problem("A hole without a tool was skipped".into());
        }
        t
    }

    fn push(&mut self, kind: ObjectKind, tool: u32, contours: Vec<fab_geom::Contour>, written: &'static str) {
        self.art.objects.push(Object {
            kind,
            dark: true,
            bbox: BBox::of(&contours),
            contours,
            tool: Some(tool),
            net: None,
            pin: None,
            written,
            line: Some(self.line),
        });
    }

    fn hole(&mut self, at: P, written: &'static str) {
        let Some((t, d)) = self.diameter() else { return };
        let at = at + self.zero;
        self.centre.add(at.to_nm());
        self.art.tools[t as usize].flashes += 1;
        self.push(ObjectKind::Hole, t, vec![circle(at, d)], written);
    }

    fn slot(&mut self, a: P, b: P, arc: Option<(P, bool)>, written: &'static str) {
        let Some((t, d)) = self.diameter() else { return };
        let (a, b, arc) = (a + self.zero, b + self.zero, arc.map(|(c, ccw)| (c + self.zero, ccw)));
        self.art.tools[t as usize].strokes += 1;
        let (pts, c) = match arc {
            Some((c, ccw)) => (arc_points(a, b, c, ccw), stroke_arc(a, b, c, ccw, d)),
            None => (vec![a, b], vec![capsule(a, b, d)]),
        };
        pts.iter().for_each(|q| self.centre.add(q.to_nm()));
        self.push(ObjectKind::Slot, t, c, written);
    }
}

/// Centre of the shorter arc with radius `r`.
fn centre_from_radius(a: P, b: P, r: f64, ccw: bool) -> Option<P> {
    let d = b - a;
    let half = d.len() / 2.0;
    if half < 1e-9 || r < half - 1e-6 {
        return None;
    }
    let h = (r * r - half * half).max(0.0).sqrt() / d.len();
    let mid = a + p(d.x / 2.0, d.y / 2.0);
    let n = if ccw { p(-d.y, d.x) } else { p(d.y, -d.x) };
    Some(mid + p(n.x * h, n.y * h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(text: &str) -> Artwork {
        read(text, candidates(text)[0])
    }

    fn ends(a: &Artwork) -> Vec<[f64; 4]> {
        a.objects
            .iter()
            .map(|o| {
                let (l, h) = (o.bbox.min_mm(), o.bbox.max_mm());
                [l.x, l.y, h.x, h.y].map(|v| (v * 1000.0).round() / 1000.0)
            })
            .collect()
    }

    #[test]
    fn kicad_metric() {
        let a = first("M48\nFMAT,2\nMETRIC\nT1C1.000\n%\nG90\nG05\nT1\nX-1.0Y2.5\nX3.0Y2.5G85X5.0Y2.5\nT0\nM30\n");
        assert_eq!(ends(&a), [[-1.5, 2.0, -0.5, 3.0], [2.5, 2.0, 5.5, 3.0]]);
        assert!(a.notes.is_empty(), "{:?}", a.notes);
    }

    #[test]
    fn altium_leading_zeros_and_modal_axes() {
        let t = "M48\n;FILE_FORMAT=2:5\nINCH,LZ\nT1F00S00C0.01000\n%\nT01\nX01Y015\nY02\nM30\n";
        let a = first(t);
        assert_eq!(ends(&a)[0], [25.273, 37.973, 25.527, 38.227]);
        assert_eq!(ends(&a)[1], [25.273, 50.673, 25.527, 50.927]);
    }

    #[test]
    fn routed_slot() {
        let t = "M48\nMETRIC\nT1C1.0\n%\nG05\nT01\nG00X1.0Y1.0\nM15\nG01X4.0\nM16\nM30\n";
        let a = first(t);
        assert_eq!(ends(&a), [[0.5, 0.5, 4.5, 1.5]]);
        assert_eq!(a.objects[0].kind, ObjectKind::Slot);
        assert_eq!((a.objects[0].written, a.objects[0].line), ("G00 M15 G01 M16", Some(9)));
    }

    #[test]
    fn coordinates_that_are_not_holes() {
        let t = "M48\nMETRIC\nT1C1.0\n%\nG90\nT1\nG93X0Y0\nX5.0Y5.0\nM30\n";
        let a = first(t);
        assert_eq!((a.objects.len(), a.notes.len()), (1, 0));
        let a = first(&t.replace("M30", "M01\nM02X10.0Y0\nM08\nM30"));
        assert_eq!((a.objects.len(), a.notes.len()), (1, 1));
    }

    /// Left, bottom, right and top edge of all holes drilled by `body` with a 1 mm tool.
    fn body(header: &str, body: &str) -> (Vec<[f64; 4]>, usize) {
        let a = first(&format!("M48\n{header}METRIC\nT1C1.0\n%\nT1\n{body}"));
        (ends(&a), a.notes.len())
    }

    const TWO: [[f64; 4]; 2] = [[9.5, 9.5, 10.5, 10.5], [10.5, 9.5, 11.5, 10.5]];

    #[test]
    fn relative_coordinates() {
        let holes = "X10.0Y10.0\nX1.0\nM30\n";
        assert_eq!(body("ICI,ON\n", holes), (TWO.into(), 0));
        assert_eq!(body("", &format!("G91\n{holes}")), (TWO.into(), 0));
        assert_eq!(body("ICI,ON\n", "G90\nX10.0Y10.0\nX11.0\nM30\n"), (TWO.into(), 0));
        assert_eq!(body("ICI,OFF\n", "X10.0Y10.0\nX11.0\nM30\n"), (TWO.into(), 0));
        assert_eq!(body("", "G91\nX10.0Y10.0\nR1X1.0\nM30\n"), (TWO.into(), 0));
        let slot = "G91\nX10.0Y10.0G85X3.0Y0\nM30\n";
        assert_eq!(body("", slot), (vec![[9.5, 9.5, 13.5, 10.5]], 0));
    }

    #[test]
    fn moved_zero_point() {
        let t = "G93X5.0Y5.0\nX5.0Y5.0\nX6.0\nM30\n";
        assert_eq!(body("", t), (TWO.into(), 0));
        let t = "G93X5.0Y5.0\nG00X5.0Y5.0\nM15\nG01X8.0\nM16\nM30\n";
        assert_eq!(body("", t), (vec![[9.5, 9.5, 13.5, 10.5]], 0));
    }

    #[test]
    fn depth_controlled_slot() {
        let t = "G00X10.0Y10.0\nM14\nG01X13.0\nM17\nM30\n";
        assert_eq!(body("", t), (vec![[9.5, 9.5, 13.5, 10.5]], 0));
    }

    #[test]
    fn stops_and_pauses_are_not_holes() {
        let t = "X10.0Y10.0\nG04X1.5\nM06X0Y0\nM09X0Y0\nM47,CHANGE BITS\nX11.0Y10.0\nM30X0Y0\n";
        assert_eq!(body("", t), (TWO.into(), 0));
    }

    #[test]
    fn first_format() {
        let t = "G81\nX10.0Y10.0\nM00\nX11.0Y10.0\nM02\n";
        assert_eq!(body("FMAT,1\n", t), (TWO.into(), 0));
        let t = "X10.0Y10.0\nX11.0\nM24\nM26X20.0Y0\nM27\nM02\n";
        assert_eq!(body("FMAT,1\n", t), (TWO.into(), 1));
    }

    #[test]
    fn shapes_draw_no_wrong_hole() {
        for q in ["G32X20.0Y20.0A5.0", "X20.0Y20.0G84X25.0Y20.0", "X20.0Y20.0G82X27.0Y30.0", "P2X5.0"] {
            assert_eq!(body("", &format!("X10.0Y10.0\nX11.0\n{q}\nM30\n")), (TWO.into(), 1), "{q}");
        }
    }

    #[test]
    fn unknown_digits_offer_choices() {
        assert!(candidates("M48\nINCH,TZ\nT01C.008\n%\nX5057000Y1525750\n").len() > 1);
        assert_eq!(candidates("M48\nMETRIC\nT1C1.0\n%\nX1.0Y1.0\n").len(), 1);
    }
}
