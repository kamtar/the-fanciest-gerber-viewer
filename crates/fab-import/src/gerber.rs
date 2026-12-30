//! Gerber interpreter: turns parsed commands into exact polygons.

use crate::{Artwork, Note, Object, ObjectKind, Tool, macros};
use fab_geom::{
    BBox, Contour, NM_PER_MM, P, arc_points, capsule, circle, contour, hole, obround, p, rect,
    regular, stroke_arc, sweep_angle, sweep_convex,
};
use gerber_types::*;
use std::collections::{BTreeMap, HashMap};
use std::io::BufReader;

/// Refuse absurd step-and-repeat expansions instead of running out of memory.
const MAX_OBJECTS: usize = 5_000_000;

/// Rewrites a file into one command per line, which is what the parser expects.
///
/// Also repeats a left-out operation code (allowed in old files) and takes out the `LN` layer
/// name, which the parser does not know. Returns the text and that name.
fn normalise(text: &str) -> (String, Option<String>) {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut name = None;
    let mut last_op = "";
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(r) = rest.strip_prefix('%') {
            let end = r.find('%').unwrap_or(r.len());
            let block = r[..end].trim();
            rest = r.get(end + 1..).unwrap_or("");
            if block.starts_with("AM") {
                let (name, body) = block[2..].split_once('*').unwrap_or((&block[2..], ""));
                let pad = if name.trim().len() == 1 { "_" } else { "" };
                out.push_str(&format!("%AM{}{pad}*{body}%\n", name.trim()));
                continue;
            }
            for c in block.split('*') {
                let mut c: String = c.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
                if let Some(n) = c.strip_prefix("LN") {
                    name = Some(n.trim().to_string());
                } else if !c.is_empty() {
                    lengthen_macro_name(&mut c);
                    out.push('%');
                    out.push_str(&c);
                    out.push_str("*%\n");
                }
            }
            continue;
        }
        let end = rest.find('*').unwrap_or(rest.len());
        let raw = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        if raw.is_empty() {
            continue; // A lone end-of-block does nothing.
        }
        if raw.starts_with("G04") || raw.starts_with("G4 ") {
            out.push_str(&raw.replace(['\r', '\n'], " "));
            out.push_str("*\n");
            continue;
        }
        let c: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        match c.as_str() {
            // Unit and mode codes from old files that the parser does not know.
            "G70" => out.push_str("%MOIN*%"),
            "G71" => out.push_str("%MOMM*%"),
            "G90" => {}
            _ => {
                out.push_str(&canonical(&c, &mut last_op).unwrap_or(c));
                out.push('*');
            }
        }
        out.push('\n');
    }
    (out, name)
}

/// The parser takes one-letter macro names for unknown standard shapes, so give them a tail.
fn lengthen_macro_name(c: &mut String) {
    let Some(r) = c.strip_prefix("ADD") else { return };
    let at = 3 + r.bytes().take_while(u8::is_ascii_digit).count();
    let single = c.len() == at + 1 || c.as_bytes().get(at + 1) == Some(&b',');
    if single && !matches!(c.as_bytes()[at], b'C' | b'R' | b'O' | b'P') {
        c.insert(at + 1, '_');
    }
}

/// Rewrites a drawing command as `G0n X Y I J D0n`. The parser silently misreads other orders
/// and plus signs. None when it is not a plain drawing command.
fn canonical(c: &str, last_op: &mut &'static str) -> Option<String> {
    let mut v: [Option<&str>; 6] = [None; 6];
    let b = c.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let slot = b"GXYIJD".iter().position(|k| *k == b[i])?;
        let start = i + 1;
        i = start;
        while i < b.len() && matches!(b[i], b'0'..=b'9' | b'+' | b'-') {
            i += 1;
        }
        if i == start || v[slot].replace(c[start..i].trim_start_matches('+')).is_some() {
            return None;
        }
    }
    let mut s = String::with_capacity(c.len() + 4);
    match v[0].map(|g| g.trim_start_matches('0')) {
        Some(g @ ("1" | "2" | "3")) => s = format!("G0{g}"),
        Some(_) => return None,
        None => {}
    }
    if v[1..5].iter().all(Option::is_none) {
        if let Some(d) = v[5] {
            s += &format!("D{d}");
        }
        return Some(s);
    }
    // The line must start with X or Y to be recognised, even for `I5J0D01`.
    s += &format!("X{}", v[1].unwrap_or(""));
    for (k, q) in [("Y", v[2]), ("I", v[3]), ("J", v[4])] {
        if let Some(q) = q {
            s += k;
            s += q;
        }
    }
    *last_op = match v[5].map(|d| d.trim_start_matches('0')) {
        Some("1") => "D01",
        Some("2") => "D02",
        Some("3") => {
            s += "D03";
            // A bare coordinate after a flash is not defined: leave it to be reported.
            *last_op = "";
            return Some(s);
        }
        Some(_) => return None,
        None => *last_op,
    };
    s += last_op;
    Some(s)
}

/// Shape of an aperture around the origin.
#[derive(Clone)]
enum Ap {
    Circle(f64),
    /// Convex outline, which can also be swept along a line.
    Convex { outline: Vec<P>, solid: Vec<Contour> },
    Shape(Vec<Contour>),
    Block(Vec<Object>),
}

#[derive(Clone, Copy, PartialEq)]
struct Xform {
    mirror: [bool; 2],
    rotation: f64,
    scale: f64,
}

impl Xform {
    const NONE: Xform = Xform { mirror: [false; 2], rotation: 0.0, scale: 1.0 };

    fn point(&self, q: P) -> P {
        let m = |on: bool| if on { -1.0 } else { 1.0 };
        p(q.x * m(self.mirror[0]) * self.scale, q.y * m(self.mirror[1]) * self.scale)
            .rotated(self.rotation.to_radians())
    }

    /// Moves contours to `at`, keeping solids solid and holes holes after mirroring.
    fn contours(&self, src: &[Contour], at: P) -> Vec<Contour> {
        if *self == Xform::NONE {
            let d = at.to_nm();
            let shift = |q: &fab_geom::Pt| {
                fab_geom::Pt::new(q.x.saturating_add(d.x), q.y.saturating_add(d.y))
            };
            return src.iter().map(|c| c.iter().map(shift).collect()).collect();
        }
        let flip = self.mirror[0] != self.mirror[1];
        src.iter()
            .map(|c| {
                let mut c: Contour = c
                    .iter()
                    .map(|q| {
                        let q = p(q.x as f64 / NM_PER_MM, q.y as f64 / NM_PER_MM);
                        (self.point(q) + at).to_nm()
                    })
                    .collect();
                if flip {
                    c.reverse();
                }
                c
            })
            .collect()
    }
}

struct Repeat {
    nx: u32,
    ny: u32,
    dx: f64,
    dy: f64,
}

/// Where new objects go: the file itself, a block aperture or a step-and-repeat.
enum Frame {
    Block(i32, Vec<Object>),
    Repeat(Repeat, Vec<Object>),
}

struct Interp {
    unit: f64,
    unit_set: bool,
    macros: HashMap<String, ApertureMacro>,
    apertures: HashMap<i32, Ap>,
    tool_index: HashMap<i32, u32>,
    current: Option<i32>,
    pos: P,
    mode: InterpolationMode,
    single_quadrant: bool,
    dark: bool,
    xform: Xform,
    region: Option<Vec<Vec<P>>>,
    frames: Vec<Frame>,
    art: Artwork,
    centre: BBox,
    net: Option<u32>,
    pin: Option<u32>,
    /// Part that is drawn, for artwork that belongs to no pin such as its silkscreen.
    component: Option<u32>,
    net_ids: HashMap<String, u32>,
    pin_ids: HashMap<String, u32>,
    /// Problems, counted so a repeated one is reported once.
    problems: BTreeMap<String, usize>,
    ended: bool,
}

/// Reads a gerber file. Always returns what could be drawn; anything doubtful is in the notes.
pub fn read(text: &str) -> (Artwork, Option<String>) {
    let (clean, name) = normalise(text);
    let mut it = Interp::new();
    let doc = match gerber_parser::parse(BufReader::new(clean.as_bytes())) {
        Ok(d) => d,
        Err((d, e)) => {
            it.problem(format!("Reading stopped early: {e}"));
            d
        }
    };
    if doc.format_specification.is_none() {
        it.problem("No coordinate format in the file".into());
    }
    // Old files may state the unit only after the apertures that depend on it.
    if let Some(u) = doc.units {
        it.set_unit(u);
    }
    for c in doc.commands {
        match c {
            Ok(c) => it.command(c),
            Err(e) => {
                let line = e.line.map(|(_, l)| l).unwrap_or_default();
                let line: String = line.chars().take(60).collect();
                it.problem(format!("Not understood and skipped ({}): {line}", e.error));
            }
        }
        if it.ended {
            break;
        }
    }
    (it.finish(), name)
}

/// KiCad writes `/` in a name as `{slash}`, and so on.
fn plain(name: String) -> String {
    const SIGNS: [(&str, &str); 10] = [
        ("{slash}", "/"), ("{backslash}", "\\"), ("{quote}", "'"), ("{dblquote}", "\""), ("{lt}", "<"),
        ("{gt}", ">"), ("{bar}", "|"), ("{colon}", ":"), ("{space}", " "), ("{dollar}", "$"),
    ];
    if !name.contains('{') {
        return name;
    }
    // The brace itself comes last, or it would start a new sign.
    let s = SIGNS.iter().fold(name, |s, (code, sign)| s.replace(code, sign));
    s.replace("{brace}", "{")
}

fn intern(ids: &mut HashMap<String, u32>, names: &mut Vec<String>, s: String) -> u32 {
    *ids.entry(s.clone()).or_insert_with(|| {
        names.push(s);
        names.len() as u32 - 1
    })
}

impl Interp {
    fn new() -> Self {
        Interp {
            unit: 1.0,
            unit_set: false,
            macros: HashMap::new(),
            apertures: HashMap::new(),
            tool_index: HashMap::new(),
            current: None,
            pos: P::default(),
            mode: InterpolationMode::Linear,
            single_quadrant: false,
            dark: true,
            xform: Xform::NONE,
            region: None,
            frames: Vec::new(),
            art: Artwork::default(),
            centre: BBox::EMPTY,
            net: None,
            pin: None,
            component: None,
            net_ids: HashMap::new(),
            pin_ids: HashMap::new(),
            problems: BTreeMap::new(),
            ended: false,
        }
    }

    fn problem(&mut self, s: String) {
        *self.problems.entry(s).or_default() += 1;
    }

    fn finish(mut self) -> Artwork {
        if !self.ended {
            self.problem("The file has no end marker, so it may be cut off".into());
        }
        if !self.unit_set {
            self.problem("No units in the file, millimetres assumed".into());
        }
        if !self.frames.is_empty() || self.region.is_some() {
            self.problem("A block, repeat or region is never closed".into());
        }
        while let Some(f) = self.frames.pop() {
            if let Frame::Repeat(_, o) = f {
                self.emit_all(o);
            }
        }
        self.art.finish();
        self.art.centre_bbox = (!self.centre.is_empty()).then_some(self.centre);
        for (text, n) in self.problems {
            let times = if n > 1 { format!(" ({n} times)") } else { String::new() };
            self.art.notes.push(Note::warn(text + &times));
        }
        self.art
    }

    fn emit(&mut self, o: Object) {
        match self.frames.last_mut() {
            Some(Frame::Block(_, v) | Frame::Repeat(_, v)) => v.push(o),
            None => self.art.objects.push(o),
        }
    }

    fn emit_all(&mut self, v: Vec<Object>) {
        v.into_iter().for_each(|o| self.emit(o));
    }

    fn draw(&mut self, kind: ObjectKind, contours: Vec<Contour>) {
        let contours: Vec<Contour> = contours.into_iter().filter(|c| c.len() > 2).collect();
        if contours.is_empty() {
            return;
        }
        let tool = (kind != ObjectKind::Region)
            .then(|| self.current.and_then(|c| self.tool_index.get(&c).copied()))
            .flatten();
        if let Some(t) = tool {
            let t = &mut self.art.tools[t as usize];
            match kind {
                ObjectKind::Flash => t.flashes += 1,
                _ => t.strokes += 1,
            }
        }
        let bbox = BBox::of(&contours);
        let (dark, net, pin) = (self.dark, self.net, self.pin.or(self.component));
        let written = match (kind, self.mode) {
            (ObjectKind::Flash | ObjectKind::Hole, _) => "D03",
            (ObjectKind::Region, _) => "G36",
            (_, InterpolationMode::ClockwiseCircular) => "G02 D01",
            (_, InterpolationMode::CounterclockwiseCircular) => "G03 D01",
            _ => "G01 D01",
        };
        self.emit(Object { kind, dark, contours, bbox, tool, net, pin, written, line: None });
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::FunctionCode(FunctionCode::DCode(d)) => match d {
                DCode::SelectAperture(n) => {
                    if !self.apertures.contains_key(&n) {
                        self.problem(format!("Aperture D{n} is used but not defined"));
                    }
                    self.current = Some(n);
                }
                DCode::Operation(op) => self.operation(op),
            },
            Command::FunctionCode(FunctionCode::GCode(g)) => match g {
                GCode::InterpolationMode(m) => self.mode = m,
                GCode::RegionMode(true) => self.region = Some(vec![vec![self.pos]]),
                GCode::RegionMode(false) => {
                    for pts in self.region.take().unwrap_or_default() {
                        if pts.len() > 2 {
                            self.draw(ObjectKind::Region, vec![contour(pts)]);
                        }
                    }
                }
                GCode::QuadrantMode(q) => self.single_quadrant = q == QuadrantMode::Single,
                GCode::Unit(u) => self.set_unit(u),
                GCode::Comment(CommentContent::Standard(s)) => match s {
                    StandardComment::FileAttribute(a) => self.file_attribute(a),
                    StandardComment::ObjectAttribute(a) => self.object_attribute(a),
                    StandardComment::DeleteAttribute(d) => self.delete_attribute(d),
                    StandardComment::ApertureAttribute(_) => {}
                },
                GCode::Comment(CommentContent::String(s)) => {
                    let s = s.trim();
                    let known = ["CAM350", "Created by", "EAGLE", "File Origin"];
                    if self.art.generator.is_none() && known.iter().any(|k| s.contains(k)) {
                        self.art.generator = Some(s.to_string());
                    }
                }
                // The parser already applies the mode to the coordinate format.
                GCode::CoordinateMode(CoordinateMode::Incremental) => {
                    self.problem("Incremental coordinates (G91) are not supported".into())
                }
                GCode::CoordinateMode(CoordinateMode::Absolute) | GCode::SelectAperture => {}
            },
            Command::FunctionCode(FunctionCode::MCode(MCode::EndOfFile)) => self.ended = true,
            Command::ExtendedCode(e) => self.extended(e),
        }
    }

    fn set_unit(&mut self, u: Unit) {
        self.unit = match u {
            Unit::Inches => 25.4,
            Unit::Millimeters => 1.0,
        };
        self.unit_set = true;
    }

    fn extended(&mut self, e: ExtendedCode) {
        match e {
            ExtendedCode::Unit(u) => self.set_unit(u),
            ExtendedCode::ApertureMacro(m) => {
                self.macros.insert(m.name.clone(), m);
            }
            ExtendedCode::ApertureDefinition(d) => self.define(d),
            ExtendedCode::LoadPolarity(q) => self.dark = q == Polarity::Dark,
            ExtendedCode::LoadMirroring(m) => {
                self.xform.mirror = match m {
                    Mirroring::None => [false, false],
                    Mirroring::X => [true, false],
                    Mirroring::Y => [false, true],
                    Mirroring::XY => [true, true],
                }
            }
            ExtendedCode::LoadRotation(r) => self.xform.rotation = r.rotation,
            ExtendedCode::LoadScaling(s) => self.xform.scale = s.scale,
            ExtendedCode::StepAndRepeat(s) => {
                self.close_repeat();
                if let StepAndRepeat::Open { repeat_x, repeat_y, distance_x, distance_y } = s {
                    if (repeat_x, repeat_y) != (1, 1) {
                        let r = Repeat {
                            nx: repeat_x,
                            ny: repeat_y,
                            dx: distance_x * self.unit,
                            dy: distance_y * self.unit,
                        };
                        self.frames.push(Frame::Repeat(r, Vec::new()));
                    }
                }
            }
            ExtendedCode::ApertureBlock(ApertureBlock::Open { code }) => {
                self.frames.push(Frame::Block(code, Vec::new()))
            }
            ExtendedCode::ApertureBlock(ApertureBlock::Close) => {
                self.close_repeat();
                match self.frames.pop() {
                    Some(Frame::Block(code, v)) => {
                        self.apertures.insert(code, Ap::Block(v));
                        self.add_tool(code, "block".into(), None);
                    }
                    other => {
                        self.frames.extend(other);
                        self.problem("A block is closed but was never opened".into());
                    }
                }
            }
            ExtendedCode::FileAttribute(a) => self.file_attribute(a),
            ExtendedCode::ObjectAttribute(a) => self.object_attribute(a),
            ExtendedCode::DeleteAttribute(d) => self.delete_attribute(d),
            ExtendedCode::CoordinateFormat(f) => {
                if f.coordinate_mode == CoordinateMode::Incremental {
                    self.problem("Incremental coordinates are not supported".into());
                }
            }
            // Whole-image settings from old files: harmless at their defaults.
            ExtendedCode::MirrorImage(ImageMirroring::None)
            | ExtendedCode::RotateImage(ImageRotation::None)
            | ExtendedCode::ImagePolarity(ImagePolarity::Positive)
            | ExtendedCode::AxisSelect(AxisSelect::AXBY)
            | ExtendedCode::ApertureAttribute(_)
            | ExtendedCode::ImageName(_) => {}
            ExtendedCode::OffsetImage(o) if o.a == 0.0 && o.b == 0.0 => {}
            // The parser reports an omitted factor as zero.
            ExtendedCode::ScaleImage(s)
                if [s.a, s.b].iter().all(|v| *v == 1.0 || *v == 0.0) => {}
            ExtendedCode::ImagePolarity(ImagePolarity::Negative) => {
                self.problem("The file asks for a negative image, which is not applied".into())
            }
            other => {
                let t = format!("{other:?}");
                self.problem(format!("Old whole-image setting is not applied: {t}"));
            }
        }
    }

    fn close_repeat(&mut self) {
        if !matches!(self.frames.last(), Some(Frame::Repeat(..))) {
            return;
        }
        let Some(Frame::Repeat(r, objs)) = self.frames.pop() else { return };
        let total = objs.len() as u64 * r.nx as u64 * r.ny as u64;
        if total > MAX_OBJECTS as u64 {
            self.problem("Step-and-repeat is too large, only the first copy is shown".into());
            return self.emit_all(objs);
        }
        for ix in 0..r.nx {
            for iy in 0..r.ny {
                let at = p(ix as f64 * r.dx, iy as f64 * r.dy);
                for o in &objs {
                    self.emit(moved(o, &Xform::NONE, at, o.dark));
                }
            }
        }
    }

    fn file_attribute(&mut self, a: FileAttribute) {
        if let FileAttribute::GenerationSoftware(g) = a {
            let v = g.version.unwrap_or_default();
            self.art.generator = Some(format!("{} {} {v}", g.vendor, g.application).trim().into());
        }
    }

    fn object_attribute(&mut self, a: ObjectAttribute) {
        match a {
            ObjectAttribute::Net(Net::Connected(v)) => {
                self.net = Some(intern(&mut self.net_ids, &mut self.art.nets, plain(v.join(", "))));
            }
            ObjectAttribute::Net(Net::NotConnected) => {
                self.net = Some(intern(&mut self.net_ids, &mut self.art.nets, "N/C".into()));
            }
            ObjectAttribute::Net(Net::None) => self.net = None,
            ObjectAttribute::Pin(q) => {
                let mut t = format!("{} pin {}", q.refdes, q.name);
                if let Some(f) = q.function.filter(|f| !f.is_empty()) {
                    t += &format!(" ({f})");
                }
                self.pin = Some(intern(&mut self.pin_ids, &mut self.art.pins, plain(t)));
            }
            // A new part replaces the one before; files do not delete it in between.
            ObjectAttribute::Component(c) => {
                self.component = Some(intern(&mut self.pin_ids, &mut self.art.pins, plain(c)));
            }
            _ => {}
        }
    }

    fn delete_attribute(&mut self, d: AttributeDeletionCriterion) {
        match d {
            AttributeDeletionCriterion::AllApertureAndObjectAttributes => {
                (self.net, self.pin, self.component) = (None, None, None)
            }
            AttributeDeletionCriterion::SingleObjectAttribute(n)
            | AttributeDeletionCriterion::SingleApertureAttribute(n) => {
                match n.trim_start_matches('.') {
                    "N" => self.net = None,
                    "P" => self.pin = None,
                    "C" => self.component = None,
                    _ => {}
                }
            }
        }
    }

    fn add_tool(&mut self, code: i32, name: String, diameter: Option<f64>) {
        self.tool_index.insert(code, self.art.tools.len() as u32);
        self.art.tools.push(Tool { code, name, diameter, flashes: 0, strokes: 0 });
    }

    fn define(&mut self, d: ApertureDefinition) {
        let u = self.unit;
        let c0 = p(0.0, 0.0);
        let with_hole = |c: Contour, h: Option<f64>| {
            let mut v = vec![c];
            if let Some(h) = h.filter(|h| *h > 0.0) {
                v.push(hole(circle(c0, h * u)));
            }
            v
        };
        let points = |c: &Contour| -> Vec<P> {
            c.iter().map(|q| p(q.x as f64 / NM_PER_MM, q.y as f64 / NM_PER_MM)).collect()
        };
        let convex = |c: Contour, h: Option<f64>| Ap::Convex {
            outline: points(&c),
            solid: with_hole(c, h),
        };
        let mm = |v: f64| format!("{:.3}", v * u);
        let mut diameter = None;
        let (ap, name) = match d.aperture {
            Aperture::Circle(c) => {
                diameter = Some(c.diameter * u);
                let name = format!("round {}", mm(c.diameter));
                match c.hole_diameter.filter(|h| *h > 0.0) {
                    None => (Ap::Circle(c.diameter * u), name),
                    h => (convex(circle(c0, c.diameter * u), h), name + " with hole"),
                }
            }
            Aperture::Rectangle(r) => (
                convex(rect(c0, r.x * u, r.y * u), r.hole_diameter),
                format!("rectangle {} × {}", mm(r.x), mm(r.y)),
            ),
            Aperture::Obround(r) => (
                convex(obround(c0, r.x * u, r.y * u), r.hole_diameter),
                format!("oval {} × {}", mm(r.x), mm(r.y)),
            ),
            Aperture::Polygon(q) => {
                let rot = q.rotation.unwrap_or(0.0).to_radians();
                let c = regular(c0, q.diameter * u, q.vertices.max(3) as usize, rot);
                (
                    convex(c, q.hole_diameter),
                    format!("{}-sided {}", q.vertices, mm(q.diameter)),
                )
            }
            Aperture::Macro(name, args) => {
                let args: Result<Vec<f64>, String> = args
                    .unwrap_or_default()
                    .iter()
                    .map(|a| match a {
                        MacroDecimal::Value(v) => Ok(*v),
                        _ => Err("macro argument is not a number".to_string()),
                    })
                    .collect();
                let built = match self.macros.get(&name) {
                    None => Err("macro is not defined".to_string()),
                    Some(m) => args.and_then(|a| macros::build(m, &a, u)),
                };
                match built {
                    Ok(c) => {
                        let s = BBox::of(&c).size_mm();
                        (Ap::Shape(c), format!("{name} {:.3} × {:.3}", s[0], s[1]))
                    }
                    Err(e) => {
                        self.problem(format!("Aperture D{} ({name}) is not drawn: {e}", d.code));
                        (Ap::Shape(Vec::new()), name)
                    }
                }
            }
        };
        self.apertures.insert(d.code, ap);
        self.add_tool(d.code, name, diameter);
    }

    fn target(&mut self, c: &Option<Coordinates>) -> P {
        let Some(c) = c else { return self.pos };
        let v = |n: &Option<CoordinateNumber>, old: f64| {
            n.as_ref().map_or(old, |n| f64::from(*n) * self.unit)
        };
        let q = p(v(&c.x, self.pos.x), v(&c.y, self.pos.y));
        if !q.in_range() {
            self.problem("Coordinates further than a metre from the origin are clipped".into());
        }
        q
    }

    fn operation(&mut self, op: Operation) {
        match op {
            Operation::Move(c) => {
                self.pos = self.target(&c);
                if let Some(r) = &mut self.region {
                    r.push(vec![self.pos]);
                }
            }
            Operation::Flash(c) => {
                self.pos = self.target(&c);
                if self.region.is_some() {
                    return self.problem("Flash inside a region is ignored".into());
                }
                self.flash();
            }
            Operation::Interpolate(c, offset) => {
                let from = self.pos;
                let to = self.target(&c);
                self.pos = to;
                let arc = match self.mode {
                    InterpolationMode::Linear => None,
                    m => {
                        let ccw = m == InterpolationMode::CounterclockwiseCircular;
                        let part = |n: Option<CoordinateNumber>| {
                            n.map_or(0.0, |n| f64::from(n) * self.unit)
                        };
                        let o = offset.map_or(p(0.0, 0.0), |o| p(part(o.x), part(o.y)));
                        self.centre_of(from, to, o, ccw).map(|c| (c, ccw))
                    }
                };
                if let Some(r) = &mut self.region {
                    let pts = match arc {
                        Some((c, ccw)) => arc_points(from, to, c, ccw).split_off(1),
                        None => vec![to],
                    };
                    match r.last_mut() {
                        Some(last) => last.extend(pts),
                        None => r.push(pts),
                    }
                } else {
                    self.stroke(from, to, arc);
                }
            }
        }
    }

    /// Arc centre; none when the arc is degenerate and should be a straight line.
    fn centre_of(&mut self, a: P, b: P, o: P, ccw: bool) -> Option<P> {
        if o.len() < 1e-9 {
            return None;
        }
        if !self.single_quadrant {
            return Some(a + o);
        }
        // Old single-quadrant arcs leave out the signs: take the centre that fits best.
        if (a - b).len() < 1e-9 {
            return None;
        }
        [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
            .iter()
            .map(|s| a + p(o.x.abs() * s.0, o.y.abs() * s.1))
            .filter(|c| sweep_angle(a, b, *c, ccw).abs() <= std::f64::consts::FRAC_PI_2 + 1e-3)
            .min_by(|c, d| {
                let err = |c: &P| ((a - *c).len() - (b - *c).len()).abs();
                err(c).total_cmp(&err(d))
            })
            .or_else(|| {
                self.problem("An arc has no valid centre and is drawn straight".into());
                None
            })
    }

    fn aperture(&mut self) -> Option<Ap> {
        let ap = self.current.and_then(|c| self.apertures.get(&c).cloned());
        if ap.is_none() {
            self.problem("Something is drawn without a valid aperture and is skipped".into());
        }
        ap
    }

    fn flash(&mut self) {
        let (at, x) = (self.pos, self.xform);
        let c = match self.aperture() {
            None => return,
            Some(Ap::Circle(d)) => vec![circle(at, d * x.scale)],
            Some(Ap::Convex { solid, .. }) => x.contours(&solid, at),
            Some(Ap::Shape(s)) => x.contours(&s, at),
            Some(Ap::Block(objs)) => {
                for o in &objs {
                    // Clear polarity inverts the whole block.
                    let m = moved(o, &x, at, o.dark == self.dark);
                    self.emit(m);
                }
                return;
            }
        };
        self.draw(ObjectKind::Flash, c);
    }

    fn stroke(&mut self, a: P, b: P, arc: Option<(P, bool)>) {
        let pts = match arc {
            Some((c, ccw)) => arc_points(a, b, c, ccw),
            None => vec![a, b],
        };
        pts.iter().for_each(|q| self.centre.add(q.to_nm()));
        let kind = if arc.is_some() { ObjectKind::Arc } else { ObjectKind::Line };
        let x = self.xform;
        let c = match self.aperture() {
            None => return,
            Some(Ap::Circle(d)) => {
                let mut w = d * x.scale;
                if w < 0.001 {
                    self.problem("Zero-width lines are shown 0.01 mm wide".into());
                    w = 0.01;
                }
                match arc {
                    Some((c, ccw)) => stroke_arc(a, b, c, ccw, w),
                    None => vec![capsule(a, b, w)],
                }
            }
            Some(Ap::Convex { outline, .. }) => {
                let o: Vec<P> = outline.iter().map(|q| x.point(*q)).collect();
                pts.windows(2).map(|s| sweep_convex(&o, s[0], s[1])).collect()
            }
            Some(_) => {
                return self.problem("A line drawn with a macro or block shape is skipped".into());
            }
        };
        self.draw(kind, c);
    }
}

fn moved(o: &Object, x: &Xform, at: P, dark: bool) -> Object {
    let contours = x.contours(&o.contours, at);
    Object { bbox: BBox::of(&contours), contours, dark, ..o.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fab_geom::area_mm2;
    use std::f64::consts::PI;

    const HEAD: &str = "%FSLAX36Y36*%%MOMM*%%ADD10C,1*%%ADD11R,2X1*%";

    fn area(body: &str) -> (f64, Vec<String>) {
        let (a, _) = read(&format!("{HEAD}{body}M02*"));
        (area_mm2(&a.shapes), a.notes.iter().map(|n| n.text.clone()).collect())
    }

    #[track_caller]
    fn check(body: &str, want: f64) {
        let (a, notes) = area(body);
        assert!((a - want).abs() < 0.01, "area {a}, expected {want}");
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn flashes_and_lines() {
        check("D11*X0Y0D03*", 2.0);
        check("D10*X0Y0D02*G01X10000000D01*", 10.0 + PI / 4.0);
        // Rectangle dragged along X.
        check("D11*X0Y0D02*G01*X3000000Y0D01*", 5.0);
    }

    #[test]
    fn operation_code_carries_over() {
        check("D10*X0Y0D02*G01*X5000000D01*X10000000*", 10.0 + PI / 4.0);
    }

    #[test]
    fn unusual_spelling() {
        // Reversed axes, plus signs, short codes and a full circle without end point.
        check("D11*Y+0X+0D3*Y5000000X5000000D3*", 4.0);
        check("G75*D10*X5000000Y0D02*G03*I-5000000J0D01*", 10.0 * PI);
        let (a, _) = read("%FSLAX24Y24*%%ADD10C,0.1*%G70*G90*D10*X10000Y0D03*M02*");
        assert!((area_mm2(&a.shapes) - PI * 1.27 * 1.27).abs() < 0.01);
    }

    #[test]
    fn clear_then_dark_again() {
        check("D11*X0Y0D03*%LPC*%D10*X0Y0D03*%LPD*%", 2.0 - PI / 4.0);
        check("D11*X0Y0D03*%LPC*%X0Y0D03*%LPD*%D10*X0Y0D03*", PI / 4.0);
    }

    #[test]
    fn region_with_arc() {
        // Half disc of radius 2.
        check(
            "G36*X2000000Y0D02*G75*G03*X-2000000Y0I-2000000J0D01*G01*X2000000Y0D01*G37*",
            2.0 * PI,
        );
        // The same quarter arc in both quadrant modes.
        for (q, i) in [("G75", "I-2000000J0"), ("G74", "I2000000J0")] {
            check(
                &format!("G36*X2000000Y0D02*{q}*G03*X0Y2000000{i}D01*G01*X0Y0D01*X2000000Y0D01*G37*"),
                PI,
            );
        }
    }

    #[test]
    fn repeat_and_block() {
        check("%SRX3Y2I5J5*%D11*X0Y0D03*%SR*%", 12.0);
        check("%ABD20*%D11*X0Y0D03*X5000000D03*%AB*%D20*X0Y0D03*Y9000000D03*", 8.0);
    }

    #[test]
    fn macro_with_arithmetic_and_rotation() {
        check("%AMB*21,1,$1x2,$1,0,0,$2*%%ADD12B,1X90*%D12*X0Y0D03*", 2.0);
        check("%AMT*7,0,0,4,2,0.5,0*%%ADD12T*%D12*X0Y0D03*", {
            // Ring minus the four arms.
            let arm = |r: f64| {
                let h = 0.25f64;
                h * (r * r - h * h).sqrt() + r * r * (h / r).asin()
            };
            3.0 * PI - 4.0 * (arm(2.0) - arm(1.0))
        });
    }

    #[test]
    fn mirrored_and_rotated_flash() {
        check("%AMH*4,1,3,0,0,2,0,0,1,0,0,0*%%ADD12H*%D12*%LMX*%%LR30*%%LS2*%X0Y0D03*", 4.0);
    }

    #[test]
    fn problems_are_reported() {
        let (_, n) = area("D55*X0Y0D03*");
        assert!(n.iter().any(|t| t.contains("D55")), "{n:?}");
        let (a, _) = read(&format!("{HEAD}D10*X0Y0D03*"));
        assert!(a.notes.iter().any(|n| n.text.contains("end marker")));
    }

    #[test]
    fn names_are_written_plainly() {
        assert_eq!(plain("~{OE}{slash}A{space}1".into()), "~{OE}/A 1");
        assert_eq!(plain("{brace}slash}".into()), "{slash}");
        assert_eq!(plain("GND".into()), "GND");
    }

    #[test]
    fn each_part_keeps_its_own_silkscreen() {
        let line = |y: u32| format!("X0Y{y}000000D02*X1000000Y{y}000000D01*");
        let body = format!(
            "D10*%TO.C,R1*%{}%TO.C,R2*%{}%TO.P,U1,3*%{}%TD.P*%{}%TD*%{}",
            line(0), line(5), line(10), line(15), line(20)
        );
        let (a, _) = read(&format!("{HEAD}{body}M02*"));
        let names: Vec<Option<&str>> = a.objects.iter().map(|o| o.pin.map(|i| a.pins[i as usize].as_str())).collect();
        assert_eq!(names, [Some("R1"), Some("R2"), Some("U1 pin 3"), Some("R2"), None]);
    }

    #[test]
    fn layer_name_is_read() {
        assert_eq!(read(&format!("{HEAD}%LNTOP*%*M02*")).1.as_deref(), Some("TOP"));
    }
}
