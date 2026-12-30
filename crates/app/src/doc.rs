//! Loaded packages and comparisons, prepared in the background.

use crate::copper::Copper;
use crate::gpu::Mesh;
use crate::look::Look;
use crate::parts::Parts;
use eframe::egui::Color32;
use fab_diff::{Comparison, Options, Transform};
use fab_geom::{BBox, Pt};
use fab_import::{Layer, Package, Progress, Role, Side};
use rayon::prelude::*;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::sync::mpsc::{Receiver, channel};

pub struct Doc {
    pub paths: Vec<PathBuf>,
    pub pkg: Arc<Package>,
    pub meshes: Vec<Arc<Mesh>>,
    pub set: String,
    /// The eye next to each layer. See [`Doc::shown`] for what is drawn.
    pub visible: Vec<bool>,
    /// Layer drawn on top and used for details.
    pub active: Option<usize>,
    /// Transparency of single layers in percent, where it differs from the common one.
    pub transparency: Vec<Option<f32>>,
    /// Layers selected for the multiview, in no particular order.
    pub panes: Vec<usize>,
    /// Layer clicked last without Shift, where a range starts.
    pub anchor: Option<usize>,
    /// Selected layer to return to when the multiview is left.
    pub before: Option<usize>,
    /// Nets, tracks and zones. Prepared in the background after opening.
    pub copper: Arc<OnceLock<Copper>>,
    /// The finished board, prepared when it is first asked for.
    pub look: Arc<OnceLock<Look>>,
    looking: bool,
    /// Open eyes to return to when the X-ray is left.
    eyes: Option<Vec<bool>>,
    ctx: eframe::egui::Context,
    pub parts: Parts,
}

impl Doc {
    /// Layers of the chosen set, top of the board first.
    pub fn layers(&self) -> Vec<usize> {
        let mut v: Vec<usize> =
            (0..self.pkg.layers.len()).filter(|i| self.pkg.layers[*i].set == self.set).collect();
        v.sort_by_key(|i| self.pkg.layers[*i].role.order());
        v
    }

    /// Name in the list; the file name tells equal kinds apart.
    pub fn title(&self, i: usize) -> String {
        let l = &self.pkg.layers[i];
        let name = layer_name(l);
        let same = |x: &&Layer| x.set == l.set && x.role == l.role;
        if name != l.name && self.pkg.layers.iter().filter(same).count() > 1 {
            return format!("{name} {}", stem(&l.name));
        }
        name
    }

    /// The selected layer is drawn too, for as long as it is selected.
    pub fn shown(&self, i: usize) -> bool {
        self.visible[i] || self.active == Some(i)
    }

    /// Outline and holes give orientation in every pane of the multiview.
    pub fn is_guide(&self, i: usize) -> bool {
        let r = &self.pkg.layers[i].role;
        *r == Role::Outline || r.is_drill()
    }

    /// Whether a layer is drawn in the pane of another one, or in the normal view.
    pub fn drawn(&self, pane: Option<usize>, i: usize) -> bool {
        match pane {
            Some(p) => p == i || self.is_guide(i) && self.visible[i],
            None => self.shown(i),
        }
    }

    pub fn toggle_pane(&mut self, i: usize) {
        if self.panes.contains(&i) {
            self.panes.retain(|p| *p != i);
        } else {
            self.panes.push(i);
        }
    }

    /// Select the layers from the one clicked last up to this one, instead of the others or with them.
    pub fn select_range(&mut self, to: usize, add: bool) {
        let all = self.layers();
        let at = |i: usize| all.iter().position(|x| *x == i);
        let Some(end) = at(to) else { return };
        let start = self.anchor.or(self.active).and_then(at).unwrap_or(0);
        self.anchor = Some(all[start]);
        if !add {
            self.panes.clear();
        }
        for i in &all[start.min(end)..=start.max(end)] {
            if !self.panes.contains(i) {
                self.panes.push(*i);
            }
        }
        if self.active.is_some_and(|a| !self.panes.contains(&a)) {
            self.active = None;
        }
    }

    /// Without a selection, split up what is on screen, else the copper layers.
    pub fn choose_panes(&mut self) {
        if self.panes.len() > 1 {
            return;
        }
        let all = self.layers();
        let of = |f: &dyn Fn(usize) -> bool| all.iter().copied().filter(|i| f(*i)).collect::<Vec<_>>();
        let choices = [
            of(&|i| self.shown(i) && !self.is_guide(i)),
            of(&|i| self.pkg.layers[i].role.is_copper()),
            of(&|i| !self.is_guide(i)),
        ];
        self.panes = choices.into_iter().find(|v| v.len() > 1).unwrap_or(all);
    }

    /// Open or close the eye. Closing it on the selected layer ends the selection, so that it does disappear.
    pub fn toggle_eye(&mut self, i: usize) {
        self.visible[i] = !self.visible[i];
        if !self.visible[i] && self.active == Some(i) {
            self.active = None;
        }
    }

    pub fn show_only(&mut self, want: impl Fn(&Role) -> bool) {
        for i in self.layers() {
            self.visible[i] = want(&self.pkg.layers[i].role);
        }
        if self.active.is_some_and(|a| !self.visible[a]) {
            self.active = None;
        }
    }

    pub fn choose_set(&mut self, set: String) {
        self.parts = Parts::new(&self.pkg, &set);
        self.set = set;
        self.active = None;
        self.panes.clear();
        self.anchor = None;
        self.before = None;
        self.first_view();
        self.prepare();
        if self.eyes.take().is_some() {
            self.xray(true);
        }
    }

    /// Start working out the finished board, unless that is under way.
    pub fn want_look(&mut self) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        let (out, pkg, set, layers, ctx) =
            (self.look.clone(), self.pkg.clone(), self.set.clone(), self.layers(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = out.set(Look::new(&pkg, &set, &layers));
            ctx.request_repaint();
        });
    }

    fn prepare(&mut self) {
        self.copper = Default::default();
        self.look = Default::default();
        self.looking = false;
        let (out, pkg, layers, ctx) = (self.copper.clone(), self.pkg.clone(), self.layers(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = out.set(Copper::new(&pkg, &layers));
            ctx.request_repaint();
        });
    }

    /// The X-ray opens the eyes of all copper layers, and gives back the old ones afterwards.
    pub fn xray(&mut self, on: bool) {
        if on {
            self.eyes.get_or_insert(self.visible.clone());
            let guides: Vec<bool> = (0..self.visible.len()).map(|i| self.is_guide(i)).collect();
            for i in self.layers() {
                self.visible[i] = guides[i] || self.pkg.layers[i].role.is_copper();
            }
        } else if let Some(v) = self.eyes.take() {
            self.visible = v;
        }
    }

    /// Layers were chosen on purpose, so leaving the X-ray keeps them.
    pub fn forget_eyes(&mut self) {
        self.eyes = None;
    }

    /// What to show right after opening.
    pub fn first_view(&mut self) {
        self.show_only(|r| *r == Role::Outline || r.is_drill() || r.side() == Some(Side::Top) && !matches!(r, Role::Paste(_) | Role::Mask(_)));
        let any = self.layers().iter().any(|i| {
            self.visible[*i] && !self.pkg.layers[*i].role.is_drill() && self.pkg.layers[*i].role != Role::Outline
        });
        if !any {
            self.show_only(|_| true);
        }
    }

    pub fn extent(&self) -> Option<BBox> {
        self.pkg.board_box(&self.set).or_else(|| {
            let mut b = BBox::EMPTY;
            for i in self.layers() {
                if let Some(x) = &self.pkg.layers[i].art.bbox {
                    b.join(x);
                }
            }
            // Only a placement file: go by the parts.
            if b.is_empty() {
                self.parts.rows.iter().filter_map(|r| r.bbox()).for_each(|x| b.join(&x));
            }
            (!b.is_empty()).then_some(b)
        })
    }
}

/// Colour of a layer; every kind is recognisable on its background.
pub fn color(r: &Role, dark: bool) -> Color32 {
    const INNER: [(u8, u8, u8); 8] = [
        (194, 160, 44),
        (46, 160, 126),
        (198, 100, 48),
        (126, 104, 206),
        (150, 158, 52),
        (52, 142, 178),
        (188, 88, 136),
        (112, 150, 92),
    ];
    let c = |r, g, b| Color32::from_rgb(r, g, b);
    match r {
        Role::Copper(Side::Top) => c(206, 68, 58),
        Role::Copper(Side::Bottom) => c(68, 118, 214),
        Role::Inner(n) => {
            let (r, g, b) = INNER[*n as usize % INNER.len()];
            c(r, g, b)
        }
        Role::Mask(Side::Top) => c(170, 84, 178),
        Role::Mask(Side::Bottom) => c(44, 150, 156),
        Role::Paste(Side::Top) => c(150, 134, 134),
        Role::Paste(Side::Bottom) => c(120, 140, 152),
        Role::Silk(_) if dark => c(226, 222, 200),
        Role::Silk(_) => c(86, 84, 74),
        Role::Outline if dark => c(232, 206, 84),
        Role::Outline => c(150, 118, 0),
        Role::Drill { .. } if dark => c(240, 240, 244),
        Role::Drill { .. } => c(36, 38, 44),
        Role::Rout => c(238, 146, 66),
        _ => c(140, 144, 152),
    }
}

pub fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |s| s.0)
}

pub fn layer_name(l: &Layer) -> String {
    match l.role {
        Role::Unknown | Role::Drawing => l.name.clone(),
        _ => l.role.label(),
    }
}

pub struct Loading {
    pub which: usize,
    pub progress: Arc<Progress>,
    result: Receiver<Result<Doc, String>>,
}

pub enum Poll<T> {
    Waiting,
    Ready(Result<T, String>),
}

fn poll<T>(r: &Receiver<Result<T, String>>) -> Poll<T> {
    match r.try_recv() {
        Ok(v) => Poll::Ready(v),
        Err(std::sync::mpsc::TryRecvError::Empty) => Poll::Waiting,
        Err(_) => Poll::Ready(Err("The work stopped unexpectedly.".into())),
    }
}

impl Loading {
    pub fn start(which: usize, paths: Vec<PathBuf>, ctx: eframe::egui::Context) -> Loading {
        let progress = Arc::new(Progress::default());
        let shared = progress.clone();
        let (tx, result) = channel();
        std::thread::spawn(move || {
            let pkg = fab_import::load(&paths, &shared);
            let r = if pkg.layers.is_empty() && pkg.tables.is_empty() {
                let why: Vec<&str> = pkg.notes.iter().take(3).map(|n| n.1.text.as_str()).collect();
                let name = paths.first().map(|p| p.display().to_string()).unwrap_or_default();
                Err(format!("No gerber, drill, BOM or placement files found in {name}.\n{}", why.join("\n")))
            } else {
                let meshes = pkg.layers.par_iter().map(|l| Mesh::new(&l.art.shapes)).collect();
                let n = pkg.layers.len();
                let set = pkg.main_set().unwrap_or_default();
                let parts = Parts::new(&pkg, &set);
                let mut d = Doc {
                    parts,
                    paths,
                    pkg: Arc::new(pkg),
                    meshes,
                    set,
                    visible: vec![true; n],
                    active: None,
                    transparency: vec![None; n],
                    panes: Vec::new(),
                    anchor: None,
                    before: None,
                    copper: Default::default(),
                    look: Default::default(),
                    looking: false,
                    eyes: None,
                    ctx: ctx.clone(),
                };
                d.first_view();
                d.prepare();
                Ok(d)
            };
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        Loading { which, progress, result }
    }
    pub fn poll(&self) -> Poll<Doc> {
        poll(&self.result)
    }
}

pub struct Compared {
    pub c: Comparison,
    /// Removed and added areas of each layer.
    pub meshes: Vec<[Arc<Mesh>; 2]>,
    /// Holes of the changed package, then the removed and the added parts of holes.
    pub holes: [Arc<Mesh>; 3],
}

fn compare_holes(old: &Package, old_set: &str, new: &Package, new_set: &str, t: &Transform) -> [Arc<Mesh>; 3] {
    let collect = |k: &Package, set: &str, t: &Transform, want: &dyn Fn(&Role) -> bool| {
        let layers = k.layers.iter().filter(|l| l.set == set && want(&l.role));
        let v: Vec<fab_geom::Contour> =
            layers.flat_map(|l| t.shapes(&l.art.shapes)).flatten().collect();
        fab_geom::union(&v)
    };
    let before = collect(old, old_set, &Transform::IDENTITY, &|r| r.is_drill());
    let after = collect(new, new_set, t, &|r| r.is_drill());
    // Holes that moved to the milling file are not lost.
    let cut = collect(new, new_set, t, &|r| r.is_drill() || *r == Role::Rout);
    // Two micrometres hide the rounding between inches and millimetres.
    let less = |a: &fab_geom::Shapes, b: &fab_geom::Shapes| {
        fab_geom::subtract(a, &fab_geom::grow(b, 2000))
    };
    [Mesh::new(&after), Mesh::new(&less(&before, &cut)), Mesh::new(&less(&after, &before))]
}

pub struct Comparing {
    result: Receiver<Result<Compared, String>>,
}

impl Comparing {
    pub fn start(old: &Doc, new: &Doc, options: Options, ctx: eframe::egui::Context) -> Comparing {
        let (tx, result) = channel();
        let (a, b) = (old.pkg.clone(), new.pkg.clone());
        let (sa, sb) = (old.set.clone(), new.set.clone());
        std::thread::spawn(move || {
            let c = fab_diff::compare(&a, &sa, &b, &sb, &options);
            let meshes = c
                .layers
                .par_iter()
                .map(|l| [Mesh::new(&l.removed), Mesh::new(&l.added)])
                .collect();
            let holes = compare_holes(&a, &sa, &b, &sb, &c.placements[c.used]);
            let _ = tx.send(Ok(Compared { c, meshes, holes }));
            ctx.request_repaint();
        });
        Comparing { result }
    }
    pub fn poll(&self) -> Poll<Compared> {
        poll(&self.result)
    }
}

/// A point worth measuring from.
pub struct Catch {
    pub at: Pt,
    /// Edges come second, however close; then the distance decides.
    pub rank: (bool, f64),
}

/// Best point to measure from near `q`: the centre of a pad, else the closest edge.
pub fn snap<'a>(layers: impl Iterator<Item = &'a Layer>, q: Pt, reach: f64) -> Option<Catch> {
    let (qx, qy) = (q.x as f64, q.y as f64);
    let d2 = |x: f64, y: f64| (x - qx).powi(2) + (y - qy).powi(2);
    let mut centre: Option<(f64, Pt)> = None;
    let mut edge: Option<(f64, Pt)> = None;
    for l in layers {
        for o in l.art.objects.iter().filter(|o| o.dark) {
            let b = &o.bbox;
            let out = |i: usize, v: f64| (b.min[i] as f64 - v).max(v - b.max[i] as f64).max(0.0);
            if out(0, qx).hypot(out(1, qy)) > reach {
                continue;
            }
            let c = fab_diff::align::centre(b);
            let d = d2(c.x as f64, c.y as f64);
            use fab_import::ObjectKind::*;
            if matches!(o.kind, Flash | Hole) && d < reach * reach && centre.is_none_or(|w| d < w.0) {
                centre = Some((d, c));
            }
            for s in &o.contours {
                for i in 0..s.len() {
                    let (a, b) = (s[i], s[(i + 1) % s.len()]);
                    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
                    let len = dx * dx + dy * dy;
                    let t = if len == 0.0 { 0.0 } else { ((qx - a.x as f64) * dx + (qy - a.y as f64) * dy) / len };
                    let t = t.clamp(0.0, 1.0);
                    let (x, y) = (a.x as f64 + t * dx, a.y as f64 + t * dy);
                    let d = d2(x, y);
                    if d < reach * reach && edge.is_none_or(|w| d < w.0) {
                        edge = Some((d, Pt::new(x.round() as i32, y.round() as i32)));
                    }
                }
            }
        }
    }
    let catch = |edge: bool| move |e: (f64, Pt)| Catch { at: e.1, rank: (edge, e.0) };
    centre.map(catch(false)).or(edge.map(catch(true)))
}
