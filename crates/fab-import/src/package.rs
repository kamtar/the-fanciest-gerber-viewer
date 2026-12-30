//! Opens zips, folders and loose files as one package. Nothing is unpacked to disk.

use crate::detect::{self, Role};
use crate::tables::{self, Table, TableKind};
use crate::{Artwork, Note, commands, excellon, gerber};
use fab_geom::BBox;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

// Archives come from outside, so refuse ones that would swamp the machine.
const MAX_FILE: u64 = 256 << 20;
const MAX_TOTAL: u64 = 1 << 30;
const MAX_FILES: usize = 5000;
const MAX_NESTING: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Gerber,
    Excellon,
}

#[derive(Clone, Debug)]
pub struct Layer {
    /// File name without folders.
    pub name: String,
    /// Full path, including the archives it came through.
    pub path: String,
    /// Archive or folder holding it. A package can contain several boards.
    pub set: String,
    pub format: Format,
    pub role: Role,
    pub art: Artwork,
}

/// A file that is not a drawable layer.
#[derive(Clone, Debug)]
pub struct OtherFile {
    pub path: String,
    pub size: usize,
    pub kind: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Package {
    pub title: String,
    pub layers: Vec<Layer>,
    /// Parts lists and placement files.
    pub tables: Vec<Table>,
    pub others: Vec<OtherFile>,
    /// Findings about a set as a whole, with the set they belong to.
    pub notes: Vec<(String, Note)>,
}

/// Layers done and layers in total, for a progress display.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
}

struct Entry {
    path: String,
    set: String,
    data: Vec<u8>,
}

#[derive(Default)]
struct Collector {
    entries: Vec<Entry>,
    total: u64,
    notes: Vec<(String, Note)>,
}

impl Collector {
    fn warn(&mut self, set: &str, text: String) {
        self.notes.push((set.to_string(), Note::warn(text)));
    }

    /// False once a limit is reached.
    fn admit(&mut self, path: &str, size: u64) -> bool {
        if size > MAX_FILE {
            self.warn("", format!("{path} is larger than 256 MB and was skipped"));
            return false;
        }
        if self.entries.len() >= MAX_FILES || self.total + size > MAX_TOTAL {
            let text = format!("Package is too large: {path} and later files were skipped");
            if !self.notes.iter().any(|n| n.1.text.starts_with("Package is too large")) {
                self.warn("", text);
            }
            return false;
        }
        self.total += size;
        true
    }

    fn add(&mut self, path: String, set: String, data: Vec<u8>, depth: usize) {
        if data.starts_with(b"PK\x03\x04") && !is_office(&path) {
            if depth >= MAX_NESTING {
                return self.warn("", format!("{path} is nested too deeply and was not opened"));
            }
            return self.zip(&path, data, depth + 1);
        }
        self.entries.push(Entry { path, set, data });
    }

    fn zip(&mut self, path: &str, data: Vec<u8>, depth: usize) {
        let mut z = match zip::ZipArchive::new(Cursor::new(data)) {
            Ok(z) => z,
            Err(e) => return self.warn("", format!("{path} cannot be opened: {e}")),
        };
        for i in 0..z.len() {
            let mut f = match z.by_index(i) {
                Ok(f) => f,
                Err(e) => {
                    self.warn("", format!("A file in {path} cannot be read: {e}"));
                    continue;
                }
            };
            let name = f.name().replace('\\', "/");
            if f.is_dir() || is_junk(&name) {
                continue;
            }
            let full = format!("{path}/{name}");
            if !self.admit(&full, f.size()) {
                continue;
            }
            let mut buf = Vec::new();
            // The size in the archive can lie, so cap what is actually read as well.
            let cap = f.size().min(MAX_FILE);
            match (&mut f).take(cap + 1).read_to_end(&mut buf) {
                Ok(n) if n as u64 > cap => {
                    self.warn("", format!("{full} is larger than declared and was skipped"));
                    continue;
                }
                Ok(_) => {}
                Err(e) => {
                    self.warn("", format!("{full} is damaged: {e}"));
                    continue;
                }
            }
            drop(f);
            let set = parent(&full);
            self.add(full, set, buf, depth);
        }
    }

    fn disk(&mut self, path: &Path, shown: String) {
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) => return self.warn("", format!("{shown} cannot be read: {e}")),
        };
        if meta.is_dir() {
            let Ok(dir) = std::fs::read_dir(path) else {
                return self.warn("", format!("{shown} cannot be read"));
            };
            let mut v: Vec<_> = dir.flatten().collect();
            v.sort_by_key(|e| e.file_name());
            for e in v {
                let name = e.file_name().to_string_lossy().into_owned();
                // Links could lead anywhere, including back here.
                let link = e.file_type().is_ok_and(|t| t.is_symlink());
                if !link && !is_junk(&name) && self.entries.len() < MAX_FILES {
                    self.disk(&e.path(), format!("{shown}/{name}"));
                }
            }
            return;
        }
        if !self.admit(&shown, meta.len()) {
            return;
        }
        match std::fs::read(path) {
            Ok(d) => {
                let set = parent(&shown);
                self.add(shown, set, d, 0)
            }
            Err(e) => self.warn("", format!("{shown} cannot be read: {e}")),
        }
    }
}

fn parent(path: &str) -> String {
    path.rsplit_once('/').map_or("", |s| s.0).to_string()
}

fn is_junk(name: &str) -> bool {
    // `._name` holds what macOS knows about a file on disks that cannot store it otherwise.
    name.split('/')
        .any(|q| matches!(q, "__MACOSX" | ".DS_Store" | "Thumbs.db" | ".git" | ".svn") || q.starts_with("._"))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn is_office(path: &str) -> bool {
    let p = path.to_lowercase();
    [".xlsx", ".xlsm", ".docx", ".ods", ".odt"].iter().any(|e| p.ends_with(e))
}

fn kind_of(path: &str) -> &'static str {
    let p = path.to_lowercase();
    let name = p.rsplit('/').next().unwrap_or(&p);
    let ext = name.rsplit_once('.').map_or("", |s| s.1);
    match ext {
        "gbrjob" => "Gerber job file",
        "ipc" | "d356" | "356" => "Netlist (IPC-D-356)",
        "pdf" => "PDF",
        "drl" | "xln" | "exc" | "drd" => "Drill file without tools",
        "tgz" => "ODB++ or other archive (not opened)",
        "zip" | "rar" | "7z" | "gz" => "Archive (not opened)",
        "csv" | "xls" | "xlsx" | "txt" => "Text or table",
        _ => "Other",
    }
}

enum Parsed {
    Layer(Box<Layer>),
    /// A drill file whose number format has to be judged against the board.
    OpenDrill(Box<Layer>, String, Vec<excellon::Scale>),
    Table(Box<Table>),
    Other(OtherFile),
    Failed(String, String),
}

fn parse(e: &Entry, job: &HashMap<(String, String), String>) -> Parsed {
    // A byte order mark would make the first command unreadable.
    let text = String::from_utf8_lossy(e.data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&e.data));
    let name = file_name(&e.path).to_string();
    let format = if detect::looks_like_gerber(&text) {
        Format::Gerber
    } else if detect::looks_like_excellon(&text) {
        Format::Excellon
    } else if let Some(t) = tables::read(&e.path, &e.data) {
        return Parsed::Table(Box::new(t));
    } else {
        return Parsed::Other(OtherFile {
            path: e.path.clone(),
            size: e.data.len(),
            kind: kind_of(&e.path),
        });
    };
    let role = |layer_name: Option<&str>| {
        let function = detect::file_function(&text)
            .or_else(|| job.get(&(e.set.clone(), name.clone())).cloned());
        let by_name = || match detect::role_from_name(&name, format == Format::Excellon) {
            Role::Unknown => layer_name.map_or(Role::Unknown, |n| detect::role_from_name(n, false)),
            r => r,
        };
        let mut r = function
            .and_then(|f| detect::role_from_function(&f))
            .unwrap_or_else(by_name);
        if let Role::Drill { plated: plated @ None, .. } = &mut r {
            if text.contains(";TYPE=PLATED") {
                *plated = Some(true);
            } else if text.contains(";TYPE=NON_PLATED") {
                *plated = Some(false);
            }
        }
        r
    };
    let layer = |role, art| {
        Box::new(Layer {
            name: name.clone(),
            path: e.path.clone(),
            set: e.set.clone(),
            format,
            role,
            art,
        })
    };
    if format == Format::Gerber {
        let (mut art, layer_name) = gerber::read(&text);
        art.commands = commands::gerber(&text);
        return Parsed::Layer(layer(role(layer_name.as_deref()), art));
    }
    let scales = excellon::candidates(&text);
    let mut art = excellon::read(&text, scales[0]);
    art.commands = commands::excellon(&text);
    if scales.len() > 1 {
        return Parsed::OpenDrill(layer(role(None), art), text.into_owned(), scales);
    }
    art.finish();
    Parsed::Layer(layer(role(None), art))
}

/// Do the holes sit on the board and spread over a sensible part of it?
fn fits(holes: &BBox, board: &BBox) -> bool {
    let (h, b) = (holes.size_mm(), board.size_mm());
    let (h0, h1, b0, b1) = (holes.min_mm(), holes.max_mm(), board.min_mm(), board.max_mm());
    let margin = 0.05 * b[0].max(b[1]);
    h0.x >= b0.x - margin
        && h0.y >= b0.y - margin
        && h1.x <= b1.x + margin
        && h1.y <= b1.y + margin
        && h[0].max(h[1]) >= 0.2 * b[0].max(b[1])
}

/// Opens everything in `paths` as one package.
pub fn load(paths: &[PathBuf], progress: &Progress) -> Package {
    let mut c = Collector::default();
    for path in paths {
        let name = path.file_name().unwrap_or(path.as_os_str());
        c.disk(path, name.to_string_lossy().into_owned());
    }
    let title = title(paths);

    // The same file is often present loose and inside a zip: keep the first.
    let mut seen: HashMap<Vec<u8>, String> = HashMap::new();
    let mut entries = Vec::new();
    let mut copies: BTreeMap<String, usize> = BTreeMap::new();
    for mut e in c.entries {
        let key = file_name(&e.path).as_bytes().to_vec();
        let mut id = key;
        id.push(0);
        id.extend_from_slice(&e.data);
        match seen.get(&id) {
            Some(first) if *first != e.set => *copies.entry(e.set).or_default() += 1,
            Some(_) => {}
            None => {
                seen.insert(id, e.set.clone());
                e.data.shrink_to_fit();
                entries.push(e);
            }
        }
    }
    drop(seen);
    for (set, n) in copies {
        let t = format!("{n} files are exact copies of ones already loaded and are not repeated");
        c.notes.push((set, Note::info(t)));
    }

    let mut job: HashMap<(String, String), String> = HashMap::new();
    for e in entries.iter().filter(|e| e.path.to_lowercase().ends_with(".gbrjob")) {
        let Ok(j) = serde_json::from_slice::<serde_json::Value>(&e.data) else {
            c.notes.push((e.set.clone(), Note::warn("The gerber job file is damaged")));
            continue;
        };
        for f in j["FilesAttributes"].as_array().into_iter().flatten() {
            if let (Some(q), Some(f)) = (f["Path"].as_str(), f["FileFunction"].as_str()) {
                job.insert((e.set.clone(), file_name(q).to_string()), f.to_string());
            }
        }
    }
    for (set, file) in job.keys() {
        if !entries.iter().any(|e| e.set == *set && file_name(&e.path) == file_name(file)) {
            let t = format!("{file} is listed in the job file but is not in the package");
            c.notes.push((set.clone(), Note::warn(t)));
        }
    }

    progress.total.store(entries.len(), Ordering::Relaxed);
    let parsed: Vec<Parsed> = entries
        .par_iter()
        .map(|e| {
            // A damaged file must not take the rest of the package down with it.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parse(e, &job)));
            let r = r.unwrap_or(Parsed::Failed(e.set.clone(), e.path.clone()));
            progress.done.fetch_add(1, Ordering::Relaxed);
            r
        })
        .collect();

    let mut out = Package { title, notes: c.notes, ..Default::default() };
    let mut open = Vec::new();
    let mut tables = Vec::new();
    for q in parsed {
        match q {
            Parsed::Layer(l) => out.layers.push(*l),
            Parsed::OpenDrill(l, t, s) => open.push((l, t, s)),
            Parsed::Table(t) => tables.push(*t),
            Parsed::Other(o) => out.others.push(o),
            Parsed::Failed(set, path) => {
                let t = format!("{path} could not be read at all and is not shown");
                out.notes.push((set, Note::warn(t)));
            }
        }
    }
    // Before the drill formats are judged, because that takes the board.
    let sets: Vec<(String, Role)> =
        out.layers.iter().chain(open.iter().map(|o| &*o.0)).map(|l| (l.set.clone(), l.role.clone())).collect();
    let homes = homes(&sets);
    for l in out.layers.iter_mut().chain(open.iter_mut().map(|o| &mut *o.0)) {
        if let Some(h) = homes.get(&l.set) {
            l.set.clone_from(h);
        }
    }
    for (mut l, text, scales) in open {
        let board = out.board_box(&l.set);
        let pick = board.and_then(|b| {
            scales.iter().find_map(|s| {
                let a = excellon::read(&text, *s);
                a.centre_bbox.filter(|h| fits(h, &b)).map(|_| (*s, a))
            })
        });
        match pick {
            Some((s, a)) => {
                l.art = Artwork { commands: std::mem::take(&mut l.art.commands), ..a };
                let t = format!(
                    "The drill file does not state its number format. {} was chosen because the holes then fit the board.",
                    s.describe()
                );
                l.art.notes.push(Note::info(t));
            }
            None => {
                let t = format!(
                    "The drill file does not state its number format and no usual one fits the board. {} is assumed, so positions may be wrong.",
                    scales[0].describe()
                );
                l.art.notes.push(Note::warn(t));
            }
        }
        l.art.finish();
        out.layers.push(*l);
    }
    for l in out.layers.iter_mut().filter(|l| l.role.is_drill() || l.role == Role::Rout) {
        l.art.rows = commands::overlapping(&l.art);
        let (n, hits) = (l.art.rows.len(), l.art.rows.iter().map(|r| r.hits).sum::<usize>());
        if n > 0 {
            let what = if n == 1 { "One slot is".to_string() } else { format!("{n} slots are") };
            l.art.notes.push(Note::warn(format!(
                "{what} drilled as overlapping single hits ({hits} in all) instead of being cut in one go"
            )));
        }
    }
    out.layers
        .sort_by(|a, b| (&a.set, a.role.order(), &a.name).cmp(&(&b.set, b.role.order(), &b.name)));
    out.check_sets();
    out.tables = tables::join_sides(tables);
    // Units are judged by the board the table belongs to.
    let sets = out.sets();
    for i in 0..out.tables.len() {
        let t = &out.tables[i];
        let set = sets.iter().max_by_key(|s| kinship(&t.path, s));
        let board = set.and_then(|s| out.board_box(s));
        out.tables[i].settle(board);
    }
    out
}

/// Name for the window: the folder or file, with the folder around it when that says more.
fn title(paths: &[PathBuf]) -> String {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let first = paths.first().map(|p| name(p)).unwrap_or_default();
    match paths {
        [one] => {
            // Nearly every project has its files in a folder with a name like this.
            const COMMON: [&str; 16] = [
                "fab", "fabrication", "gerber", "gerbers", "gerber files", "output", "outputs", "out",
                "plot", "plots", "production", "manufacturing", "cam", "export", "jlcpcb", "release",
            ];
            match one.parent().map(name).filter(|p| !p.is_empty()) {
                Some(p) if COMMON.contains(&first.to_lowercase().as_str()) => format!("{p} / {first}"),
                _ => first,
            }
        }
        [_, rest @ ..] => {
            let more = rest.len();
            format!("{first} and {more} more file{}", if more == 1 { "" } else { "s" })
        }
        [] => first,
    }
}

/// Finds sets that belong to a board next to them, like a folder `NC Drill` beside `Gerber`.
/// Only when it is plain which board is meant, and only files that this board lacks.
fn homes(layers: &[(String, Role)]) -> HashMap<String, String> {
    let mut sets: BTreeMap<&str, Vec<&Role>> = BTreeMap::new();
    for (s, r) in layers {
        sets.entry(s).or_default().push(r);
    }
    let copper = |v: &[&Role]| v.iter().any(|r| r.is_copper());
    let mut out = HashMap::new();
    for (s, roles) in sets.iter().filter(|e| !copper(e.1)) {
        let near = |b: &str| parent(b) == parent(s) || parent(s) == b || parent(b) == **s;
        let mut boards = sets.iter().filter(|e| copper(e.1) && near(e.0));
        let (Some((board, have)), None) = (boards.next(), boards.next()) else { continue };
        let known = |r: &Role| !matches!(r, Role::Drawing | Role::Unknown);
        let same = |a: &Role, b: &Role| a.is_drill() && b.is_drill() || a.order() == b.order();
        if !roles.iter().any(|r| known(r) && have.iter().any(|h| same(r, h))) {
            out.insert(s.to_string(), board.to_string());
        }
    }
    out
}

/// How much of the beginning two paths share.
fn kinship(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
        .count()
}

impl Package {
    /// Archives or folders that contain layers.
    pub fn sets(&self) -> Vec<String> {
        let mut v: Vec<String> = self.layers.iter().map(|l| l.set.clone()).collect();
        v.dedup();
        if v.is_empty() && !self.tables.is_empty() {
            v.push(String::new());
        }
        v
    }

    /// The set to show first: the most complete board, not a lone file that sorts before it.
    pub fn main_set(&self) -> Option<String> {
        let score = |s: &str| {
            let v = || self.layers.iter().filter(|l| l.set == s);
            (v().filter(|l| l.role.is_copper()).count(), v().count())
        };
        // The first of equally good ones.
        self.sets().into_iter().rev().max_by_key(|s| score(s))
    }

    /// Parts list or placement file of a set. A folder can hold several boards, each with its
    /// own tables beside the archive, so the one with the most similar path is taken.
    pub fn table(&self, set: &str, kind: TableKind) -> Option<&Table> {
        let score = |t: &&Table| (kinship(&t.path, set), std::cmp::Reverse(t.path.len()));
        self.tables.iter().filter(|t| t.kind == kind).max_by_key(score)
    }

    /// Extents of a set: the outline when there is one, else its copper, else everything.
    pub fn board_box(&self, set: &str) -> Option<BBox> {
        let join = |f: &dyn Fn(&Layer) -> Option<BBox>| {
            let mut b = BBox::EMPTY;
            self.layers
                .iter()
                .filter(|l| l.set == set)
                .filter_map(f)
                .for_each(|x| b.join(&x));
            (!b.is_empty()).then_some(b)
        };
        join(&|l| l.art.centre_bbox.filter(|_| l.role == Role::Outline))
            .or_else(|| join(&|l| l.art.bbox.filter(|_| l.role.is_copper())))
            .or_else(|| join(&|l| l.art.bbox))
    }

    pub fn has_outline(&self, set: &str) -> bool {
        self.layers.iter().any(|l| l.set == set && l.role == Role::Outline)
    }

    /// Looks for gaps in the copper stack and other set-wide oddities.
    fn check_sets(&mut self) {
        for set in self.sets() {
            let inner: BTreeMap<u32, &str> = self
                .layers
                .iter()
                .filter(|l| l.set == set)
                .filter_map(|l| match l.role {
                    Role::Inner(n) => Some((n, l.name.as_str())),
                    _ => None,
                })
                .collect();
            let mut found = Vec::new();
            let mut before = "the top layer";
            let mut expected = 2;
            for (n, name) in &inner {
                if *n > expected {
                    let gap = match n - expected {
                        1 => format!("Copper layer L{expected} seems to be missing"),
                        _ => format!("Copper layers L{expected} to L{} seem to be missing", n - 1),
                    };
                    found.push(Note::warn(format!("{gap}: the files go from {before} to {name}")));
                }
                before = name;
                expected = n + 1;
            }
            let copper = self.layers.iter().any(|l| l.set == set && l.role.is_copper());
            if copper && !self.has_outline(&set) {
                found.push(Note::warn("There is no board outline layer"));
            }
            self.notes.extend(found.into_iter().map(|n| (set.clone(), n)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.5*%\nD10*\n";
    const DRILL: &str = "M48\nMETRIC\nT1C1.0\n%\nG90\nT1\nX5.0Y5.0\nM30\n";

    fn gerber(function: &str) -> String {
        format!("%TF.FileFunction,{function}*%\n{HEAD}X1000000Y1000000D03*\nX9000000Y9000000D03*\nM02*\n")
    }

    /// Writes the files, opens `paths` inside the folder and takes everything away again.
    fn open(name: &str, files: &[(&str, &str)], paths: &[&str]) -> Package {
        let dir = std::env::temp_dir().join(format!("fab-package-{name}-{}", std::process::id()));
        for (f, text) in files {
            let f = dir.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        let v: Vec<PathBuf> = paths.iter().map(|p| dir.join(p)).collect();
        let k = load(&v, &Progress::default());
        std::fs::remove_dir_all(&dir).unwrap();
        k
    }

    #[test]
    fn drills_in_a_folder_of_their_own() {
        let top = gerber("Copper,L1,Top");
        let k = open("split", &[("p/Gerber/a.gbr", &top), ("p/NC Drill/a.drl", DRILL)], &["p"]);
        assert_eq!(k.sets(), ["p/Gerber"]);
        assert_eq!(k.layers.len(), 2);
        // Two boards: nobody knows whose drills these are.
        let k = open("two", &[("p/a/a.gbr", &top), ("p/b/b.gbr", &top.replace("0.5", "0.6")), ("p/c/a.drl", DRILL)], &["p"]);
        assert_eq!(k.sets().len(), 3);
        // This board has drills already.
        let k = open("own", &[("p/a/a.gbr", &top), ("p/a/a.drl", DRILL), ("p/c/b.drl", &DRILL.replace("5.0", "6.0"))], &["p"]);
        assert_eq!(k.sets().len(), 2);
        assert_eq!(k.main_set().as_deref(), Some("p/a"));
    }

    #[test]
    fn loose_files_with_a_job_file() {
        let job = r#"{"FilesAttributes":[{"Path":"a.gbr","FileFunction":"Copper,L1,Top"},{"Path":"gone.gbr","FileFunction":"Copper,L2,Bot"}]}"#;
        let k = open("job", &[("a.gbr", &gerber("Copper,L1,Top")), ("b.gbrjob", job)], &["a.gbr", "b.gbrjob"]);
        let v: Vec<&str> = k.notes.iter().map(|n| n.1.text.as_str()).filter(|t| t.contains("job file")).collect();
        assert_eq!(v, ["gone.gbr is listed in the job file but is not in the package"]);
    }

    #[test]
    fn byte_order_mark_and_finder_files() {
        let marked = format!("\u{feff}{HEAD}X1000000Y1000000D03*\nM02*\n");
        let k = open("mark", &[("p/a.gtl", &marked), ("p/._a.gtl", "\0\u{5}\u{16}\u{7}")], &["p"]);
        assert_eq!((k.layers.len(), k.others.len()), (1, 0));
        assert!(k.layers[0].art.notes.is_empty(), "{:?}", k.layers[0].art.notes);
        assert_eq!(k.layers[0].art.objects.len(), 1);
    }

    #[test]
    fn titles() {
        let t = |v: &[&str]| title(&v.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(t(&["/x/Radio/gerbers"]), "Radio / gerbers");
        assert_eq!(t(&["/x/Radio.zip"]), "Radio.zip");
        assert_eq!(t(&["/x/a.gbr", "/x/b.gbr"]), "a.gbr and 1 more file");
    }
}
