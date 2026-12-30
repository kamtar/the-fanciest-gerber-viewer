//! State of the program and everything a button or key can do.

use crate::doc::{Compared, Comparing, Doc, Loading, Poll};
use crate::gpu::{self, Camera, Mesh};
use eframe::egui::{self, Key, Modifiers, Rect};
use fab_diff::report::Decision;
use fab_diff::{Change, Level, Options, Topic};
use fab_geom::{BBox, Pt};
use fab_import::{Role, Side};
use ribbon::theme;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Some things are named and done differently on a Mac.
pub const MAC: bool = cfg!(target_os = "macos");

/// How many packages to remember.
const RECENT: usize = 8;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Prefs {
    pub dark: bool,
    /// Light or dark as the system is, until the user chooses.
    pub follow_system: bool,
    /// Two fingers on a trackpad zoom instead of moving the board.
    pub scroll_zooms: bool,
    /// How far a turn of the wheel or a pinch zooms; 1 is normal.
    pub zoom_speed: f64,
    pub compact: bool,
    pub mils: bool,
    /// Parts table open, placement markers shown.
    pub parts: bool,
    pub markers: bool,
    /// Of all layers in the View tab, in percent.
    pub transparency: f32,
    /// Pads, tracks and zones in the X-ray, in percent.
    pub xray: [f32; 3],
    pub tolerance_um: f64,
    /// Solder mask of the finished board, by place in [`crate::look::MASKS`], and its plating.
    pub mask: usize,
    pub tin: bool,
    /// Play the animation on the start screen.
    pub intro: bool,
    /// Packages opened before, the latest first.
    pub recent: Vec<Vec<PathBuf>>,
    /// Decisions per pair of packages, then per change.
    pub reviews: HashMap<String, HashMap<String, (Option<bool>, String)>>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            dark: true,
            // The windows on Linux do not say what the desktop uses.
            follow_system: !cfg!(target_os = "linux"),
            scroll_zooms: false,
            zoom_speed: 1.0,
            compact: false,
            mils: false,
            parts: false,
            markers: false,
            transparency: 20.0,
            xray: [10.0, 10.0, 75.0],
            tolerance_um: 5.0,
            mask: 0,
            tin: false,
            intro: true,
            recent: Vec::new(),
            reviews: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    View,
    Compare,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Differences,
    Swipe,
    SideBySide,
    Blink,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Open,
    OpenFolder,
    AddFiles,
    OpenChanged,
    OpenChangedFolder,
    Swap,
    ShowOther,
    Fit,
    ZoomIn,
    ZoomOut,
    Flip,
    Measure,
    LayersTop,
    LayersBottom,
    LayersCopper,
    LayersDrills,
    LayersAll,
    LayerUp,
    LayerDown,
    Multiview,
    Plain,
    Xray,
    Finished,
    Parts,
    Placement,
    Commands,
    TabView,
    TabCompare,
    Differences,
    Swipe,
    SideBySide,
    Blink,
    Holes,
    NextChange,
    PreviousChange,
    Accept,
    Reject,
    ExportReport,
    Units,
    Theme,
    FollowSystem,
    ScrollZooms,
    Compact,
    Settings,
    Search,
    Cancel,
}

use Action::*;

impl Action {
    /// Name, explanation and shortcut.
    pub fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Open => ("Open", "Open a package: zip, gerber, drill, BOM or placement files", "Ctrl+O"),
            OpenFolder => ("Open folder", "Open a folder of manufacturing files", ""),
            AddFiles => ("Add files", "Add files to the open package", ""),
            OpenChanged => ("Open changed", "Open the package to compare with, for example the one the manufacturer sent back", "Ctrl+Shift+O"),
            OpenChangedFolder => ("Changed folder", "Open a folder as the changed package", ""),
            Swap => ("Swap", "Swap the original and the changed package", ""),
            ShowOther => ("Other package", "Switch between the original and the changed package", "Tab"),
            Fit => ("Fit", "Show the whole board", "F"),
            ZoomIn => ("Zoom in", "Closer: show less of the board", "+"),
            ZoomOut => ("Zoom out", "Further away: show more of the board", "-"),
            Flip => ("From below", "Look at the board from below", "X"),
            Measure if MAC => ("Measure", "Measure a distance. Snaps to pad centres and edges; hold ⌥ to place freely", "M"),
            Measure => ("Measure", "Measure a distance. Snaps to pad centres and edges; hold Alt to place freely", "M"),
            LayersTop => ("Top", "Show the top side", "1"),
            LayersBottom => ("Bottom", "Show the bottom side", "2"),
            LayersCopper => ("Copper", "Show all copper layers", "3"),
            LayersDrills => ("Drills", "Show drills, milling and outline", "4"),
            LayersAll => ("All", "Show every layer", "5"),
            LayerUp => ("Layer up", "Go to the layer above", "["),
            LayerDown => ("Layer down", "Go to the layer below", "]"),
            Multiview if MAC => ("Multiview", "Show the selected layers next to each other, and back. ⌘-click or Shift-click layers in the list to select several", "V"),
            Multiview => ("Multiview", "Show the selected layers next to each other, and back. Ctrl+click or Shift+click layers in the list to select several", "V"),
            Plain => ("Layers", "Show the layers as they are in the files, without X-ray or finish", "W"),
            Xray => ("X-ray", "See through all copper layers, with tracks and zones apart. Click copper to follow its net", "Q"),
            Finished => ("Finished", "Show the finished board with its solder mask, plating and print. Look from below to see the other side", "L"),
            Parts => ("Parts list", "Show the table of parts with values, positions and checks", "T"),
            Placement => ("Placement", "Show the parts: an outline around their pads, and where the placement file puts them", "6"),
            Commands => ("Commands", "Write the commands over the holes, and show a table of all commands: outdated ones and slots drilled as single hits first", "C"),
            TabView => ("View tab", "Look at one package", ""),
            TabCompare => ("Compare tab", "Compare two packages", ""),
            Differences => ("Differences", "Unchanged grey, removed red, added green", "D"),
            Swipe => ("Swipe", "Original left of the line, changed right of it. Drag the line", "S"),
            SideBySide => ("Side by side", "Both packages next to each other", "E"),
            Blink => ("Blink", "Alternate between the two packages", "B"),
            Holes => ("Holes", "Show the holes of both packages", "H"),
            NextChange => ("Next", "Go to the next change", "N"),
            PreviousChange => ("Previous", "Go to the previous change", "P"),
            Accept => ("Accept", "Accept the selected change", "A"),
            Reject => ("Reject", "Reject the selected change", "R"),
            ExportReport => ("Export report", "Save the comparison and your decisions as a web page", "Ctrl+E"),
            Units => ("Units", "Switch between millimetres and mils", "U"),
            Theme => ("Light or dark", "Switch between light and dark", ""),
            FollowSystem => ("Match system", "Light or dark, whichever the system uses", ""),
            ScrollZooms => ("Zoom by scrolling", "Two fingers on the trackpad zoom instead of moving the board", ""),
            // The function keys do other things on a Mac.
            Compact => ("Compact ribbon", "Make the ribbon one row high", if MAC { "Ctrl+Alt+R" } else { "Ctrl+F1" }),
            Settings => ("Settings", "Appearance, units and zoom speed", "Ctrl+,"),
            Search => ("Search", "Search every action", "Ctrl+K"),
            Cancel => ("Cancel", "Leave the tool or clear the selection", "Esc"),
        }
    }

    pub const ALL: [Action; 46] = [
        Open, OpenFolder, AddFiles, OpenChanged, OpenChangedFolder, Swap, ShowOther, Fit, ZoomIn,
        ZoomOut, Flip, Measure, LayersTop, LayersBottom, LayersCopper, LayersDrills, LayersAll,
        LayerUp, LayerDown, Multiview, Plain, Xray, Finished, Parts, Placement, Commands, TabView, TabCompare, Differences, Swipe, SideBySide, Blink, Holes,
        NextChange, PreviousChange, Accept, Reject, ExportReport, Units, Theme,
        FollowSystem, ScrollZooms, Compact, Settings, Search, Cancel,
    ];

    /// Whether one of the `Layers…` actions shows a layer of this kind.
    pub fn filter(self, r: &Role) -> bool {
        match self {
            LayersTop => *r == Role::Outline || r.is_drill() || r.side() == Some(Side::Top),
            LayersBottom => *r == Role::Outline || r.is_drill() || r.side() == Some(Side::Bottom),
            LayersCopper => *r == Role::Outline || r.is_copper(),
            LayersDrills => matches!(r, Role::Outline | Role::Rout) || r.is_drill(),
            _ => true,
        }
    }

    /// Only about the View tab. Their keys do not leave the comparison by accident.
    fn only_view(self) -> bool {
        matches!(
            self,
            LayersTop | LayersBottom | LayersCopper | LayersDrills | LayersAll | Plain | Xray | Finished | Multiview | Parts | Commands
        )
    }

    fn pressed(self, i: &mut egui::InputState) -> bool {
        let keys: &[(Modifiers, Key)] = match self {
            Open => &[(Modifiers::COMMAND, Key::O)],
            OpenChanged => &[(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::O)],
            Fit => &[(Modifiers::NONE, Key::F), (Modifiers::NONE, Key::Home)],
            ZoomIn => &[(Modifiers::NONE, Key::Plus), (Modifiers::NONE, Key::Equals)],
            ZoomOut => &[(Modifiers::NONE, Key::Minus)],
            Flip => &[(Modifiers::NONE, Key::X)],
            Measure => &[(Modifiers::NONE, Key::M)],
            LayersTop => &[(Modifiers::NONE, Key::Num1)],
            LayersBottom => &[(Modifiers::NONE, Key::Num2)],
            LayersCopper => &[(Modifiers::NONE, Key::Num3)],
            LayersDrills => &[(Modifiers::NONE, Key::Num4)],
            LayersAll => &[(Modifiers::NONE, Key::Num5)],
            LayerUp => &[(Modifiers::NONE, Key::OpenBracket), (Modifiers::NONE, Key::PageUp)],
            LayerDown => &[(Modifiers::NONE, Key::CloseBracket), (Modifiers::NONE, Key::PageDown)],
            Multiview => &[(Modifiers::NONE, Key::V)],
            Plain => &[(Modifiers::NONE, Key::W)],
            Xray => &[(Modifiers::NONE, Key::Q)],
            Finished => &[(Modifiers::NONE, Key::L)],
            Parts => &[(Modifiers::NONE, Key::T)],
            Placement => &[(Modifiers::NONE, Key::Num6)],
            Commands => &[(Modifiers::NONE, Key::C)],
            Differences => &[(Modifiers::NONE, Key::D)],
            Swipe => &[(Modifiers::NONE, Key::S)],
            SideBySide => &[(Modifiers::NONE, Key::E)],
            Blink => &[(Modifiers::NONE, Key::B)],
            Holes => &[(Modifiers::NONE, Key::H)],
            NextChange => &[(Modifiers::NONE, Key::N)],
            PreviousChange => &[(Modifiers::NONE, Key::P)],
            Accept => &[(Modifiers::NONE, Key::A)],
            Reject => &[(Modifiers::NONE, Key::R)],
            ExportReport => &[(Modifiers::COMMAND, Key::E)],
            Units => &[(Modifiers::NONE, Key::U)],
            Compact if MAC => &[(Modifiers::COMMAND.plus(Modifiers::ALT), Key::R)],
            Compact => &[(Modifiers::COMMAND, Key::F1)],
            Settings => &[(Modifiers::COMMAND, Key::Comma)],
            Search => &[(Modifiers::COMMAND, Key::K)],
            Cancel => &[(Modifiers::NONE, Key::Escape)],
            // Tab is taken in `raw_input_hook` for ShowOther.
            _ => &[],
        };
        keys.iter().any(|(m, k)| i.consume_key(*m, *k))
    }
}

/// An object the user clicked, or a net.
pub struct Picked {
    pub which: usize,
    /// Layer and object, unless the net was chosen in the list.
    pub object: Option<(usize, usize)>,
    /// Index into [`crate::copper::Copper::nets`].
    pub net: Option<u32>,
    /// The object and everything on the same net, by layer and class.
    pub meshes: Vec<(usize, usize, Arc<Mesh>)>,
}

/// What a filter left as the only match, highlighted for as long as that is so.
#[derive(Clone, PartialEq)]
pub enum Found {
    Part(String),
    Net(u32),
}

pub struct App {
    pub keyboard: ribbon::keys::Keyboard,
    pub prefs: Prefs,
    /// Original and changed package.
    pub docs: [Option<Doc>; 2],
    /// Package shown in the View tab.
    pub which: usize,
    pub tab: Tab,
    pub mode: Mode,
    /// Every selected layer in a pane of its own.
    pub multi: bool,
    pub xray: bool,
    /// The View tab shows the finished board instead of its layers.
    pub finished: bool,
    pub net_filter: String,
    pub scroll_to_net: bool,
    /// Layer whose pane is under the pointer.
    pub pane: Option<usize>,
    pub camera: Camera,
    pub canvas: Rect,
    /// Frames left to keep fitting, because panels settle over a few frames.
    pub fit: u8,
    loading: Option<Loading>,
    /// Files waiting for the current load to finish.
    queue: Vec<(usize, Vec<PathBuf>)>,
    comparing: Option<Comparing>,
    recompare: bool,
    /// Selected change to find again after comparing once more.
    kept: Option<String>,
    pub compared: Option<Compared>,
    /// Layer pair shown in the Compare tab.
    pub pair: usize,
    pub change: Option<usize>,
    pub levels: [bool; 3],
    pub this_layer_only: bool,
    pub scroll_to_change: bool,
    pub placement: usize,
    pub holes: bool,
    pub swipe: f32,
    pub measuring: bool,
    pub measured: Vec<Pt>,
    pub picked: Option<Picked>,
    pub hover: Option<Pt>,
    /// Part selected in the table or on the board.
    pub part: Option<String>,
    pub part_filter: String,
    found: Option<Found>,
    /// The transparency slider sets the selected layer only.
    pub transparency_own: bool,
    /// Column and whether it runs downwards.
    pub part_sort: (usize, bool),
    pub scroll_to_part: bool,
    /// The whole board is in view and nobody zoomed or moved since.
    pub whole: bool,
    /// Layer pair when the Compare tab was entered.
    entered: Option<usize>,
    pub search: Option<(String, usize)>,
    /// The settings window is open.
    pub settings: bool,
    /// Commands are written over the holes, and their table is open.
    pub commands: bool,
    pub command_table: crate::commands::Table,
    pub message: Option<(String, bool)>,
    pub intro: crate::intro::Intro,
    /// Report that the message is about.
    pub saved: Option<PathBuf>,
    /// Tab was pressed to see the other package.
    other: bool,
    /// Whether the last scrolling came from a trackpad: its tail does not say so any more.
    pub trackpad: bool,
    /// Room for the window buttons in the tab row.
    pub lights: f32,
    #[cfg(target_os = "macos")]
    menu: Option<crate::mac::Menu>,
    #[cfg(feature = "script")]
    script: crate::script::Script,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, files: Vec<PathBuf>) -> Result<App, String> {
        let state = cc.wgpu_render_state.as_ref().ok_or("No graphics card interface available")?;
        gpu::install(state);
        let mut prefs: Prefs =
            cc.storage.and_then(|s| eframe::get_value(s, "prefs")).unwrap_or_default();
        if !(0.5..=1000.0).contains(&prefs.tolerance_um) {
            prefs.tolerance_um = 5.0;
        }
        if !crate::settings::ZOOM_SPEED.contains(&prefs.zoom_speed) {
            prefs.zoom_speed = 1.0;
        }
        prefs.mask = prefs.mask.min(crate::look::MASKS.len() - 1);
        theme::install_fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx, prefs.dark);
        // Whoever opens a file right away wants to see the board.
        let intro = crate::intro::Intro::new(prefs.intro && files.is_empty());
        let mut app = App {
            keyboard: Default::default(),
            prefs,
            docs: [None, None],
            which: 0,
            tab: Tab::View,
            mode: Mode::Differences,
            multi: false,
            xray: false,
            finished: false,
            net_filter: String::new(),
            scroll_to_net: false,
            pane: None,
            camera: Camera { centre: [0.0; 2], zoom: 5.0, flip: false },
            canvas: Rect::ZERO,
            fit: 3,
            loading: None,
            queue: Vec::new(),
            comparing: None,
            recompare: false,
            kept: None,
            compared: None,
            pair: 0,
            change: None,
            levels: [true; 3],
            this_layer_only: false,
            scroll_to_change: false,
            placement: 0,
            holes: false,
            swipe: 0.5,
            measuring: false,
            measured: Vec::new(),
            picked: None,
            hover: None,
            part: None,
            part_filter: String::new(),
            found: None,
            transparency_own: false,
            part_sort: (0, false),
            scroll_to_part: false,
            whole: true,
            entered: None,
            search: None,
            settings: false,
            commands: false,
            command_table: Default::default(),
            message: None,
            intro,
            saved: None,
            other: false,
            trackpad: false,
            lights: 0.0,
            #[cfg(target_os = "macos")]
            menu: crate::mac::Menu::install(&cc.egui_ctx),
            #[cfg(feature = "script")]
            script: crate::script::Script::from_env(),
        };
        if files.len() > 2 {
            app.load(0, files, &cc.egui_ctx);
        } else {
            for (i, f) in files.into_iter().enumerate() {
                app.load(i, vec![f], &cc.egui_ctx);
            }
        }
        Ok(app)
    }

    pub fn doc(&self) -> Option<&Doc> {
        self.docs[self.which].as_ref()
    }
    pub fn doc_mut(&mut self) -> Option<&mut Doc> {
        self.docs[self.which].as_mut()
    }

    pub fn busy(&self) -> Option<(String, Option<f32>)> {
        if let Some(l) = &self.loading {
            use std::sync::atomic::Ordering::Relaxed;
            let (d, t) = (l.progress.done.load(Relaxed), l.progress.total.load(Relaxed));
            let share = (t > 0).then(|| d as f32 / t as f32);
            return Some((format!("Reading files, {d} of {t}"), share));
        }
        self.comparing.as_ref().map(|_| ("Comparing the packages".to_string(), None))
    }

    pub fn load(&mut self, which: usize, paths: Vec<PathBuf>, ctx: &egui::Context) {
        if paths.is_empty() {
            return;
        }
        if self.loading.is_some() {
            self.queue.push((which, paths));
        } else {
            self.loading = Some(Loading::start(which, paths, ctx.clone()));
        }
    }

    pub fn length(&self, mm: f64) -> String {
        if self.prefs.mils { format!("{:.2} mil", mm / 0.0254) } else { format!("{mm:.3} mm") }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(l) = &self.loading {
            let which = l.which;
            match l.poll() {
                Poll::Waiting => ctx.request_repaint_after_secs(0.1),
                Poll::Ready(r) => {
                    self.loading = None;
                    match r {
                        Ok(mut d) => {
                            d.xray(self.xray);
                            self.set_multi(false);
                            self.remember(&d.paths);
                            // Files were added to the open package, so nothing new to compare.
                            let added = self.docs[which].as_ref().is_some_and(|old| old.paths.iter().all(|p| d.paths.contains(p)));
                            self.docs[which] = Some(d);
                            self.measured.clear();
                            // The changed package joins what is open already, so stay there.
                            if which == 0 || self.docs[0].is_none() || self.which == which {
                                self.which = which;
                                self.picked = None;
                                self.part = None;
                                self.fit = if added && !self.whole { self.fit } else { 3 };
                            }
                            self.placement = 0;
                            self.compared = None;
                            self.recompare = true;
                            if self.docs.iter().all(Option::is_some) {
                                self.pair = usize::MAX;
                                self.tab = if added { self.tab } else { Tab::Compare };
                                self.fit = if self.whole { 3 } else { self.fit };
                            }
                        }
                        Err(e) => self.message = Some((e, true)),
                    }
                    if !self.queue.is_empty() {
                        let (which, paths) = self.queue.remove(0);
                        self.load(which, paths, ctx);
                    }
                }
            }
        }
        if let Some(c) = &self.comparing {
            match c.poll() {
                Poll::Waiting => ctx.request_repaint_after_secs(0.1),
                Poll::Ready(r) => {
                    self.comparing = None;
                    match r {
                        // Outdated when the user changed something meanwhile.
                        Ok(_) if self.recompare => {}
                        Ok(c) => {
                            let first = (0..c.c.layers.len())
                                .find(|i| c.c.changes.iter().any(|x| x.layer == Some(*i)))
                                .unwrap_or(0);
                            let fresh = self.pair == usize::MAX;
                            self.compared = Some(c);
                            if fresh {
                                self.pair = self.pair_in_view(true).unwrap_or(first);
                            } else if self.pair >= self.compared.as_ref().map_or(0, |c| c.c.layers.len()) {
                                self.pair = first;
                            }
                            self.entered = Some(self.pair);
                            // The same change as before, when only a setting changed.
                            let key = self.kept.take();
                            self.change = key.and_then(|k| {
                                let c = self.compared.as_ref()?;
                                c.c.changes.iter().position(|x| self.change_key(x) == k)
                            });
                            if self.whole {
                                self.fit = 3;
                            }
                        }
                        Err(e) => self.message = Some((e, true)),
                    }
                }
            }
        }
        if self.recompare && self.loading.is_none() && self.comparing.is_none() {
            self.recompare = false;
            if let [Some(a), Some(b)] = &self.docs {
                let o = Options {
                    tolerance_mm: self.prefs.tolerance_um / 1000.0,
                    placement: self.placement,
                };
                self.comparing = Some(Comparing::start(a, b, o, ctx.clone()));
            }
        }
    }

    pub fn compare_again(&mut self) {
        if let Some(x) = self.change.and_then(|i| self.compared.as_ref()?.c.changes.get(i)) {
            self.kept = Some(self.change_key(x));
        }
        self.compared = None;
        self.change = None;
        self.recompare = true;
    }

    /// Layer pair that shows what is open in the View tab.
    fn pair_in_view(&self, only_chosen: bool) -> Option<usize> {
        let (d, c) = (self.doc()?, self.compared.as_ref()?);
        let pair = |i: usize| c.c.layers.iter().position(|l| (if self.which == 0 { l.old } else { l.new }) == Some(i));
        if let Some(q) = d.active.and_then(pair) {
            return Some(q);
        }
        if only_chosen {
            return None;
        }
        // Stay when the current pair is among the visible layers.
        let shown = |i: &usize| d.visible[*i];
        let now = c.c.layers.get(self.pair).and_then(|l| if self.which == 0 { l.old } else { l.new });
        // The outline is nearly always visible, so it says nothing about what is being looked at.
        let main = |i: &usize| d.pkg.layers[*i].role != Role::Outline && !d.pkg.layers[*i].role.is_drill();
        if now.is_some_and(|i| shown(&i) && main(&i)) {
            return Some(self.pair);
        }
        let v: Vec<usize> = d.layers().into_iter().filter(shown).collect();
        let copper = v.iter().find(|i| d.pkg.layers[**i].role.is_copper());
        copper.or(v.iter().find(|i| main(i))).or(v.first()).and_then(|i| pair(*i))
    }

    /// The View tab may show the changed package, which can lie elsewhere than the original.
    fn move_camera(&mut self, to_original: bool) {
        if self.which == 0 && self.tab != Tab::View {
            return;
        }
        let Some(t) = self.compared.as_ref().map(|c| c.c.placements[c.c.used]) else { return };
        let max = fab_geom::MAX_NM as f64;
        let [x, y] = self.camera.centre.map(|v| v.clamp(-max, max) as i32);
        let q = if to_original { t.apply(Pt::new(x, y)) } else { t.undo(Pt::new(x, y)) };
        self.camera.centre = [q.x as f64, q.y as f64];
    }

    /// Panes of the multiview with their layers, top of the board first. Empty in the normal view.
    pub fn panes(&self) -> Vec<(usize, Rect)> {
        let Some(d) = self.doc().filter(|_| self.multi && self.tab == Tab::View) else { return Vec::new() };
        let v: Vec<usize> = d.layers().into_iter().filter(|i| d.panes.contains(i)).collect();
        let board = d.extent().map_or([1.0; 2], |b| b.size_mm().map(|s| s.max(0.001)));
        let rects = crate::canvas::tile(self.canvas, v.len(), board);
        v.into_iter().zip(rects).collect()
    }

    /// Layers drawn anywhere on the canvas.
    pub fn on_screen(&self) -> Vec<usize> {
        let Some(d) = self.doc() else { return Vec::new() };
        let panes = self.panes();
        let mut v = d.layers();
        v.retain(|i| if panes.is_empty() { self.drawn(d, None, *i) } else { panes.iter().any(|p| d.drawn(Some(p.0), *i)) });
        v
    }

    /// Whether a layer of the open package can be seen in a pane, or in the normal view.
    pub fn drawn(&self, d: &Doc, pane: Option<usize>, i: usize) -> bool {
        if self.finished && pane.is_none() {
            let r = &d.pkg.layers[i].role;
            return *r == Role::Copper(self.facing()) || *r == Role::Silk(self.facing()) || r.is_drill();
        }
        d.drawn(pane, i)
    }

    /// Side of the board that is looked at.
    pub fn facing(&self) -> Side {
        if self.camera.flip { Side::Bottom } else { Side::Top }
    }

    /// Put a package first in the list of recent ones.
    fn remember(&mut self, paths: &[PathBuf]) {
        let r = &mut self.prefs.recent;
        // With files added to it, a package replaces its earlier entry.
        r.retain(|old| !old.iter().all(|p| paths.contains(p)));
        r.insert(0, paths.to_vec());
        r.truncate(RECENT);
    }

    pub fn open_recent(&mut self, index: usize, ctx: &egui::Context) {
        let Some(paths) = self.prefs.recent.get(index).cloned() else { return };
        if let Some(gone) = paths.iter().find(|p| !p.exists()) {
            self.message = Some((format!("{} is no longer there", gone.display()), true));
            self.prefs.recent.remove(index);
            return;
        }
        self.load(self.place_for_new(), paths, ctx);
    }

    /// Whether what is opened next is the original (0) or the changed package (1).
    fn place_for_new(&self) -> usize {
        (self.tab == Tab::Compare && self.docs[0].is_some() && self.docs[1].is_none()) as usize
    }

    pub fn set_multi(&mut self, on: bool) {
        if on == self.multi {
            return;
        }
        if let Some(d) = self.doc_mut() {
            if on {
                d.choose_panes();
                d.before = d.active.take();
            } else {
                d.active = d.before.take();
            }
        }
        self.multi = on;
        self.panes_changed();
    }

    /// Back to single layers.
    pub fn leave_finished(&mut self) {
        if std::mem::take(&mut self.finished) {
            self.picked = None;
        }
    }

    pub fn set_xray(&mut self, on: bool) {
        self.xray = on;
        self.docs.iter_mut().flatten().for_each(|d| d.xray(on));
    }

    /// Highlight a net from the list, or stop when it is highlighted already.
    pub fn pick_net(&mut self, net: u32, look: bool) {
        let which = self.which;
        let same = self.picked.as_ref().is_some_and(|q| q.which == which && q.net == Some(net));
        if same && !look {
            self.picked = None;
            return;
        }
        let Some(d) = self.doc() else { return };
        let Some(c) = d.copper.get() else { return };
        let (meshes, on, b) = (c.highlight(&d.pkg, net), c.nets[net as usize].layers.clone(), c.nets[net as usize].bbox);
        self.part = None;
        self.picked = Some(Picked { which, object: None, net: Some(net), meshes });
        // It may be on hidden layers only.
        let seen = self.on_screen();
        if !on.iter().any(|i| seen.contains(i)) && !self.multi {
            self.finished = false;
            self.set_xray(true);
        }
        if look {
            self.look_at(&b);
        }
    }

    /// Follow what is typed into a filter: highlight its only match, without moving the view.
    pub fn find(&mut self, now: Option<Found>) {
        let shown = |app: &App, f: &Found| match f {
            Found::Part(n) => app.part.as_ref() == Some(n),
            Found::Net(n) => app.picked.as_ref().is_some_and(|q| q.which == app.which && q.object.is_none() && q.net == Some(*n)),
        };
        // Whatever was clicked meanwhile stays.
        if let Some(old) = self.found.take().filter(|f| now.as_ref() != Some(f) && shown(self, f)) {
            match old {
                Found::Part(_) => self.part = None,
                Found::Net(_) => self.picked = None,
            }
        }
        match &now {
            Some(f) if shown(self, f) => {}
            Some(Found::Part(n)) => {
                self.part = Some(n.clone());
                self.picked = None;
            }
            Some(Found::Net(n)) => self.pick_net(*n, false),
            None => {}
        }
        self.found = now;
    }

    /// Panes that one of the `Layers…` actions opens in the multiview.
    pub fn filter_panes(&self, a: Action) -> Vec<usize> {
        let Some(d) = self.doc() else { return Vec::new() };
        let role = |i: &usize| &d.pkg.layers[*i].role;
        let mut v = d.layers();
        v.retain(|i| a.filter(role(i)) && *role(i) != Role::Outline);
        // The holes are in every pane already, unless they are all there is.
        if v.iter().any(|i| !d.is_guide(*i)) {
            v.retain(|i| !d.is_guide(*i));
        }
        v
    }

    pub fn panes_changed(&mut self) {
        if self.multi && self.doc().is_none_or(|d| d.panes.is_empty()) {
            return self.set_multi(false);
        }
        self.pane = None;
        self.picked = None;
        self.measured.clear();
        if self.whole {
            self.fit = 3;
        }
    }

    fn enter(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        match tab {
            Tab::Compare => {
                if self.which == 1 {
                    self.move_camera(true);
                }
                if let Some(i) = self.pair_in_view(false) {
                    self.pair = i;
                }
                self.entered = Some(self.pair);
            }
            Tab::View => {
                if self.which == 1 {
                    self.move_camera(false);
                }
                // Follow a layer chosen meanwhile, else leave the visible layers alone.
                let layer = self.compared.as_ref().and_then(|c| c.c.layers.get(self.pair));
                let layer = layer.and_then(|l| if self.which == 0 { l.old } else { l.new });
                if let (true, Some(i)) = (self.entered != Some(self.pair), layer) {
                    self.set_multi(false);
                    if let Some(d) = self.doc_mut() {
                        d.active = Some(i);
                    }
                }
            }
        }
        self.tab = tab;
        self.measured.clear();
        // The panels differ in width, so a fitted board has to be fitted again.
        if self.whole {
            self.fit = 3;
        }
    }

    /// Select a layer in the View tab, and look at a place on it.
    pub fn show_layer(&mut self, layer: usize, place: Option<BBox>) {
        if self.tab != Tab::View {
            self.enter(Tab::View);
        }
        self.set_multi(false);
        self.finished = false;
        self.picked = None;
        if let Some(d) = self.doc_mut() {
            d.panes.clear();
            d.active = Some(layer);
        }
        if let Some(mut b) = place {
            // Some surroundings help to recognise the place.
            for i in 0..2 {
                b.min[i] = b.min[i].saturating_sub(3_000_000);
                b.max[i] = b.max[i].saturating_add(3_000_000);
            }
            self.look_at(&b);
        }
    }

    /// Select a part and bring it into view, closer too if `near`.
    pub fn show_part(&mut self, name: &str, near: bool) {
        self.part = Some(name.to_string());
        self.picked = None;
        let Some(b) = self.doc().and_then(|d| d.parts.find(name)).and_then(|r| r.bbox()) else { return };
        let view = self.panes().first().map_or(self.canvas, |p| p.1);
        let (seen, big) = (self.screen_box(view, &b), view.shrink(30.0));
        if near || !big.contains_rect(seen) || seen.width().max(seen.height()) < 14.0 {
            // Some surroundings help to recognise the place.
            let r = (b.max[0] as i64 - b.min[0] as i64).max(b.max[1] as i64 - b.min[1] as i64).max(1_000_000) as i32;
            let mut w = b;
            for i in 0..2 {
                w.min[i] = w.min[i].saturating_sub(r.saturating_mul(2));
                w.max[i] = w.max[i].saturating_add(r.saturating_mul(2));
            }
            self.look_at(&w);
        }
    }

    fn review_key(&self) -> String {
        let one = |d: &Option<Doc>| {
            d.as_ref().map_or(String::new(), |d| {
                let v: Vec<String> = d.paths.iter().map(|p| p.display().to_string()).collect();
                format!("{} [{}]", v.join(";"), d.set)
            })
        };
        format!("{} -> {}", one(&self.docs[0]), one(&self.docs[1]))
    }

    fn change_key(&self, x: &Change) -> String {
        let l = x.layer.and_then(|l| self.compared.as_ref().map(|c| c.c.layers[l].role.label()));
        // The place tells equal looking changes apart and survives a small shift.
        let at = x.at.first().map(|b| {
            let q = b.min_mm();
            (q.x.round() as i64, q.y.round() as i64)
        });
        format!("{:?} {} {} {at:?}", x.topic, l.unwrap_or_default(), x.title)
    }

    pub fn decision(&self, x: &Change) -> Decision {
        self.prefs
            .reviews
            .get(&self.review_key())
            .and_then(|r| r.get(&self.change_key(x)))
            .map(|(accepted, note)| Decision { accepted: *accepted, note: note.clone() })
            .unwrap_or_default()
    }

    pub fn decide(&mut self, index: usize, d: Decision) {
        let Some(x) = self.compared.as_ref().map(|c| &c.c.changes[index]) else { return };
        let (review, key) = (self.review_key(), self.change_key(x));
        let r = self.prefs.reviews.entry(review).or_default();
        if d == Decision::default() {
            r.remove(&key);
        } else {
            r.insert(key, (d.accepted, d.note));
        }
    }

    /// Changes that pass the filters above the list.
    pub fn listed(&self) -> Vec<usize> {
        let Some(c) = &self.compared else { return Vec::new() };
        (0..c.c.changes.len())
            .filter(|i| {
                let x = &c.c.changes[*i];
                let level = match x.level {
                    Level::Blocking => 0,
                    Level::Review => 1,
                    Level::Info => 2,
                };
                self.levels[level] && (!self.this_layer_only || x.layer == Some(self.pair))
            })
            .collect()
    }

    /// Select a change and look at it.
    pub fn go_to(&mut self, index: usize) {
        let Some(x) = self.compared.as_ref().map(|c| c.c.changes[index].clone()) else { return };
        self.change = Some(index);
        self.scroll_to_change = true;
        if let Some(l) = x.layer {
            self.pair = l;
        }
        if x.topic == Topic::Drills {
            self.holes = true;
        }
        let mut b = BBox::EMPTY;
        x.at.iter().for_each(|a| b.join(a));
        if b.is_empty() {
            self.fit = 3;
        } else {
            self.look_at(&b);
        }
    }

    pub fn look_at(&mut self, b: &BBox) {
        let c = fab_diff::align::centre(b);
        let s = b.size_mm();
        let view = self.panes().first().map_or(self.canvas, |p| p.1);
        let mut w = view.width() as f64;
        if self.tab == Tab::Compare && self.mode == Mode::SideBySide {
            w /= 2.0;
        }
        let h = view.height() as f64;
        self.camera.centre = [c.x as f64, c.y as f64];
        // Leave a margin, and do not magnify a speck beyond recognition.
        let fit = (w / (s[0] * 1.12).max(3.0)).min(h / (s[1] * 1.12).max(3.0));
        self.camera.zoom = fit.max(0.01);
        self.whole = false;
    }

    fn step_change(&mut self, by: isize) {
        let list = self.listed();
        if list.is_empty() {
            return;
        }
        let n = list.len() as isize;
        let at = match self.change.and_then(|c| list.iter().position(|i| *i == c)) {
            Some(i) => (i as isize + by).rem_euclid(n),
            None if by > 0 => 0,
            None => n - 1,
        };
        self.go_to(list[at as usize]);
    }

    fn step_layer(&mut self, by: isize) {
        if self.tab == Tab::Compare {
            if let Some(n) = self.compared.as_ref().map(|c| c.c.layers.len()).filter(|n| *n > 0) {
                self.pair = (self.pair as isize + by).rem_euclid(n as isize) as usize;
            }
        } else if let Some(d) = self.doc_mut() {
            let v = d.layers();
            if v.is_empty() {
                return;
            }
            let at = d.active.and_then(|a| v.iter().position(|i| *i == a));
            let next = at.map_or(0, |i| (i as isize + by).rem_euclid(v.len() as isize) as usize);
            d.active = Some(v[next]);
        }
    }

    pub fn enabled(&self, a: Action) -> bool {
        let both = self.docs.iter().all(Option::is_some);
        match a {
            AddFiles | Fit | ZoomIn | ZoomOut | Flip | Measure | LayersTop | LayersBottom
            | LayersCopper | LayersDrills | LayersAll | Plain | Parts | Placement | Commands => self.doc().is_some(),
            LayerUp | LayerDown => self.doc().is_some() && !(self.multi && self.tab == Tab::View),
            Multiview => self.doc().is_some_and(|d| d.layers().len() > 1),
            Xray => self.doc().is_some_and(|d| d.layers().iter().any(|i| d.pkg.layers[*i].role.is_copper())),
            Finished => self.doc().is_some_and(|d| !d.layers().is_empty()),
            ShowOther | Swap | TabCompare => both || a == TabCompare,
            Differences | Swipe | SideBySide | Blink | Holes | NextChange | PreviousChange
            | ExportReport => self.compared.is_some(),
            Accept | Reject => self.change.is_some(),
            // The windows there do not say what the desktop uses.
            FollowSystem => !cfg!(target_os = "linux"),
            _ => true,
        }
    }

    pub fn run(&mut self, a: Action, ctx: &egui::Context) {
        if !self.enabled(a) {
            return;
        }
        match a {
            Open => self.ask(ctx, || choose("Open a package"), |app, f, ctx| app.load(0, f, ctx)),
            OpenChanged => self.ask(ctx, || choose("Open the changed package"), |app, f, ctx| app.load(1, f, ctx)),
            OpenFolder | OpenChangedFolder => {
                let to = (a == OpenChangedFolder) as usize;
                let folder = || rfd::FileDialog::new().set_title("Open a folder").pick_folder();
                self.ask(ctx, folder, move |app, f, ctx| app.load(to, vec![f], ctx));
            }
            AddFiles => {
                let to = self.which;
                self.ask(ctx, || choose("Add files"), move |app, f, ctx| app.add(to, f, ctx));
            }
            Swap => {
                self.set_multi(false);
                self.docs.swap(0, 1);
                self.picked = None;
                // Both belong to the package that was shown until now.
                self.part = None;
                self.measured.clear();
                self.fit = 3;
                self.placement = 0;
                self.compare_again();
            }
            ShowOther => {
                let multi = std::mem::take(&mut self.multi);
                if let Some(d) = self.doc_mut().filter(|_| multi) {
                    d.active = d.before.take();
                }
                if self.tab == Tab::View {
                    self.move_camera(self.which == 1);
                }
                // Keep showing the same kinds of layers.
                let kinds = |d: &Doc| -> (Vec<Role>, Option<Role>) {
                    let role = |i: usize| d.pkg.layers[i].role.clone();
                    (d.layers().into_iter().filter(|i| d.visible[*i]).map(role).collect(), d.active.map(role))
                };
                let seen = self.doc().map(kinds);
                let panes: Vec<Role> =
                    self.doc().map_or(vec![], |d| d.panes.iter().map(|i| d.pkg.layers[*i].role.clone()).collect());
                let own: Vec<(Role, f32)> = self.doc().map_or(vec![], |d| {
                    d.layers().into_iter().filter_map(|i| Some((d.pkg.layers[i].role.clone(), d.transparency[i]?))).collect()
                });
                self.which = 1 - self.which;
                if let (Some((v, active)), Some(d)) = (seen, self.doc_mut()) {
                    d.show_only(|r| v.contains(r) || r.is_drill() && v.iter().any(Role::is_drill));
                    for i in d.layers() {
                        let role = &d.pkg.layers[i].role;
                        d.transparency[i] = own.iter().find(|o| o.0 == *role).map(|o| o.1);
                    }
                    d.active = active.and_then(|a| d.layers().into_iter().find(|i| d.pkg.layers[*i].role == a));
                }
                if let Some(d) = self.doc_mut() {
                    d.panes = d.layers();
                    let pkg = d.pkg.clone();
                    d.panes.retain(|i| panes.contains(&pkg.layers[*i].role));
                }
                self.picked = None;
                self.measured.clear();
                if self.whole {
                    self.fit = 3;
                }
                self.set_multi(multi);
            }
            Fit => self.fit = 3,
            ZoomIn => {
                self.whole = false;
                self.camera.zoom = (self.camera.zoom * 1.5).min(crate::canvas::MAX_ZOOM)
            }
            ZoomOut => {
                self.whole = false;
                self.camera.zoom = (self.camera.zoom / 1.5).max(crate::canvas::MIN_ZOOM)
            }
            Flip => self.camera.flip = !self.camera.flip,
            Measure => {
                self.measuring = !self.measuring;
                self.measured.clear();
            }
            LayersTop | LayersBottom | LayersCopper | LayersDrills | LayersAll
                if self.multi && self.tab == Tab::View && !self.filter_panes(a).is_empty() =>
            {
                let v = self.filter_panes(a);
                if let Some(d) = self.doc_mut() {
                    d.panes = v;
                }
                self.panes_changed();
            }
            LayersTop | LayersBottom | LayersCopper | LayersDrills | LayersAll => {
                self.set_multi(false);
                self.leave_finished();
                self.picked = None;
                if let Some(d) = self.doc_mut() {
                    d.active = None;
                    d.panes.clear();
                    d.forget_eyes();
                    d.show_only(|r| a.filter(r));
                }
                self.enter(Tab::View);
            }
            Parts => {
                self.prefs.parts = !self.prefs.parts || self.tab != Tab::View;
                self.commands &= !self.prefs.parts;
                self.scroll_to_part = true;
                self.enter(Tab::View);
                if self.whole {
                    self.fit = 3;
                }
            }
            Placement => self.prefs.markers = !self.prefs.markers,
            Multiview => {
                let on = !self.multi || self.tab != Tab::View;
                self.enter(Tab::View);
                self.leave_finished();
                self.set_multi(on);
            }
            Plain => {
                self.enter(Tab::View);
                self.leave_finished();
                self.set_xray(false);
            }
            Xray => {
                let on = !self.xray || self.tab != Tab::View || self.finished;
                self.enter(Tab::View);
                self.leave_finished();
                self.set_xray(on);
            }
            Finished => {
                let on = !self.finished || self.tab != Tab::View;
                self.enter(Tab::View);
                self.set_multi(false);
                self.picked = None;
                self.finished = on;
            }
            LayerUp | LayerDown => {
                if self.tab == Tab::View {
                    self.leave_finished();
                }
                self.step_layer(if a == LayerUp { -1 } else { 1 });
            }
            TabView => self.enter(Tab::View),
            TabCompare => self.enter(Tab::Compare),
            Differences => self.mode = Mode::Differences,
            Swipe => self.mode = Mode::Swipe,
            SideBySide => self.mode = Mode::SideBySide,
            Blink => self.mode = Mode::Blink,
            Holes => self.holes = !self.holes,
            NextChange => self.step_change(1),
            PreviousChange => self.step_change(-1),
            Accept | Reject => {
                if let (Some(i), Some(c)) = (self.change, &self.compared) {
                    let mut d = self.decision(&c.c.changes[i]);
                    let want = Some(a == Accept);
                    if d.accepted == want {
                        d.accepted = None; // Same key again takes it back.
                        self.decide(i, d);
                    } else {
                        d.accepted = want;
                        self.decide(i, d);
                        self.step_change(1);
                    }
                }
            }
            ExportReport => {
                let file = || {
                    rfd::FileDialog::new()
                        .set_title("Save the report")
                        .set_file_name("comparison.html")
                        .add_filter("Web page", &["html"])
                        .save_file()
                };
                self.ask(ctx, file, |app, f, _| app.export(&f));
            }
            Units => self.prefs.mils = !self.prefs.mils,
            Theme => {
                self.prefs.follow_system = false;
                self.prefs.dark = !self.prefs.dark;
                theme::apply(ctx, self.prefs.dark);
            }
            FollowSystem => self.prefs.follow_system = !self.prefs.follow_system,
            ScrollZooms => self.prefs.scroll_zooms = !self.prefs.scroll_zooms,
            Compact => self.prefs.compact = !self.prefs.compact,
            Settings => self.settings = !self.settings,
            Search => {
                self.search = if self.search.is_some() { None } else { Some(Default::default()) }
            }
            Commands => {
                self.commands = !self.commands || self.tab != Tab::View;
                // Both tables together leave no room for the board.
                self.prefs.parts &= !self.commands;
                self.enter(Tab::View);
                self.leave_finished();
                if self.whole {
                    self.fit = 3;
                }
            }
            Cancel if self.settings => self.settings = false,
            Cancel => {
                if self.search.take().is_none() {
                    if !self.measured.is_empty() {
                        self.measured.clear();
                    } else if self.measuring {
                        self.measuring = false;
                    } else if self.multi && self.tab == Tab::View && self.picked.is_none() && self.part.is_none() {
                        self.set_multi(false);
                    } else {
                        if let (false, Some(d)) = (self.multi, self.doc_mut()) {
                            d.panes.clear();
                        }
                        self.picked = None;
                        self.part = None;
                        self.change = None;
                    }
                }
            }
        }
    }

    /// Show a dialog and use what was chosen in it. On macOS and Linux that happens in a later frame.
    #[cfg(target_os = "macos")]
    fn ask<T: Send + 'static>(
        &mut self,
        _: &egui::Context,
        dialog: impl FnOnce() -> Option<T> + 'static,
        then: impl FnOnce(&mut App, T, &egui::Context) + Send + 'static,
    ) {
        crate::mac::ask(dialog, then);
    }

    #[cfg(target_os = "linux")]
    fn ask<T: Send + 'static>(
        &mut self,
        ctx: &egui::Context,
        dialog: impl FnOnce() -> Option<T> + Send + 'static,
        then: impl FnOnce(&mut App, T, &egui::Context) + Send + 'static,
    ) {
        crate::linux::ask(ctx, dialog, then);
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn ask<T>(&mut self, ctx: &egui::Context, dialog: impl FnOnce() -> Option<T>, then: impl FnOnce(&mut App, T, &egui::Context)) {
        if let Some(v) = dialog() {
            then(self, v, ctx);
        }
    }

    /// Switched on, for the marks in the menu.
    #[cfg(target_os = "macos")]
    fn is_on(&self, a: Action) -> bool {
        let compare = self.tab == Tab::Compare;
        match a {
            TabView => !compare,
            TabCompare => compare,
            Flip => self.camera.flip,
            Measure => self.measuring,
            Plain => !compare && !self.finished && !self.xray,
            Finished => !compare && self.finished,
            Xray => !compare && self.xray && !self.finished,
            Multiview => !compare && self.multi,
            Parts => !compare && self.prefs.parts,
            Commands => !compare && self.commands,
            Placement => self.prefs.markers,
            Differences => compare && self.mode == Mode::Differences,
            Swipe => compare && self.mode == Mode::Swipe,
            SideBySide => compare && self.mode == Mode::SideBySide,
            Blink => compare && self.mode == Mode::Blink,
            Holes => self.holes,
            Units => self.prefs.mils,
            Theme => self.prefs.dark,
            FollowSystem => self.prefs.follow_system,
            ScrollZooms => self.prefs.scroll_zooms,
            Compact => self.prefs.compact,
            _ => false,
        }
    }

    /// The menu bar, and files opened in Finder.
    #[cfg(target_os = "macos")]
    fn requests(&mut self, ctx: &egui::Context) {
        use crate::mac::{self, Request};
        for r in mac::take() {
            match r {
                // Escape belongs to the search while it is open, and so does everything else.
                Request::Run(a) if self.search.is_some() && a != Search => {}
                Request::Run(a) if self.settings && a != Settings => {}
                Request::Run(a) => self.run(a, ctx),
                Request::Open(files) => {
                    let files = packages(files);
                    let first = if files.len() == 2 { 0 } else { self.place_for_new() };
                    files.into_iter().enumerate().for_each(|(i, f)| self.load(first + i, f, ctx));
                }
                Request::Recent(i) => self.open_recent(i, ctx),
                Request::ForgetRecent => self.prefs.recent.clear(),
                Request::Then(f) => f(self, ctx),
            }
        }
        mac::update(Action::ALL.into_iter().map(|a| (a, self.enabled(a), self.is_on(a))).collect());
        if let Some(m) = &mut self.menu {
            let name = |v: &Vec<PathBuf>| {
                let (name, place) = describe_paths(v);
                format!("{name} — {place}")
            };
            m.set_recent(self.prefs.recent.iter().map(name).collect());
        }
    }

    pub fn export(&mut self, path: &Path) {
        let (Some(c), [Some(a), Some(b)]) = (&self.compared, &self.docs) else { return };
        let page = fab_diff::report::html(
            &c.c,
            (&a.pkg, &a.set),
            (&b.pkg, &b.set),
            &|x| self.decision(x),
        );
        self.message = Some(match std::fs::write(path, page) {
            Ok(()) => {
                self.saved = Some(path.to_path_buf());
                (format!("Report saved to {}", path.display()), false)
            }
            Err(e) => (format!("The report could not be saved: {e}"), true),
        });
    }

    fn keys(&mut self, ctx: &egui::Context) {
        self.keyboard.refresh();
        ctx.input_mut(|i| self.keyboard.place(i));
        if std::mem::take(&mut self.other) {
            self.run(ShowOther, ctx);
        }
        // A button reached with Tab does not need the letters.
        let typing = ctx.text_edit_focused();
        if !ctx.egui_wants_keyboard_input() && self.message.is_none() && self.search.is_none() && !self.settings {
            self.arrows(ctx);
        }
        for a in Action::ALL {
            // Longer combinations first is not needed: modifiers are matched below.
            if typing && !matches!(a, Search | Cancel) {
                continue;
            }
            // The board behind the settings stays as it is.
            if self.settings && !matches!(a, Settings | Cancel) {
                continue;
            }
            if a.only_view() && self.tab == Tab::Compare {
                continue;
            }
            if a == Open && ctx.input(|i| i.modifiers.shift) {
                continue;
            }
            if ctx.input_mut(|i| a.pressed(i)) {
                self.run(a, ctx);
            }
        }
    }

    /// Move the board with the arrow keys.
    fn arrows(&mut self, ctx: &egui::Context) {
        if self.doc().is_none() {
            return;
        }
        let count = |k: Key| ctx.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, k)) as f64;
        let x = count(Key::ArrowRight) - count(Key::ArrowLeft);
        let y = count(Key::ArrowUp) - count(Key::ArrowDown);
        if x != 0.0 || y != 0.0 {
            self.pan(egui::vec2(-60.0 * x as f32, 60.0 * y as f32));
        }
    }

    /// Move the picture by that many points.
    pub fn pan(&mut self, by: egui::Vec2) {
        let c = &mut self.camera;
        let m = if c.flip { -1.0 } else { 1.0 };
        c.centre[0] -= m * by.x as f64 / c.zoom * fab_geom::NM_PER_MM;
        c.centre[1] += by.y as f64 / c.zoom * fab_geom::NM_PER_MM;
        self.whole &= by == egui::Vec2::ZERO;
    }

    /// Where dropped files go: a package, and whether they are added to what it has.
    pub fn target(&self, files: &[PathBuf]) -> (usize, bool) {
        // Loose tables belong to the package that is open.
        let table = |p: &PathBuf| {
            let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            matches!(e.as_str(), "csv" | "xls" | "xlsx" | "mnt" | "mnb" | "pos")
        };
        let to = if self.tab == Tab::Compare && self.docs[1].is_some() { 1 } else { self.which };
        if self.docs[to].as_ref().is_some_and(|d| files.iter().all(table) && !d.pkg.layers.is_empty()) {
            return (to, true);
        }
        // The second package dropped is the one to compare with.
        let second = self.docs[0].is_some() && (self.tab == Tab::Compare || self.docs[1].is_none());
        (second as usize, false)
    }

    fn add(&mut self, which: usize, files: Vec<PathBuf>, ctx: &egui::Context) {
        let Some(d) = &self.docs[which] else { return };
        let mut paths = d.paths.clone();
        paths.extend(files.into_iter().filter(|f| !d.paths.contains(f)));
        self.load(which, paths, ctx);
    }

    fn dropped(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if files.is_empty() {
            return;
        }
        match self.target(&files) {
            (to, true) => self.add(to, files, ctx),
            (to, false) => match &packages(files)[..] {
                [a, b] => {
                    self.load(0, a.clone(), ctx);
                    self.load(1, b.clone(), ctx);
                }
                v => v.iter().for_each(|f| self.load(to, f.clone(), ctx)),
            },
        }
    }

    fn follow_system(&mut self, ctx: &egui::Context) {
        let dark = ctx.system_theme().map(|t| t == egui::Theme::Dark);
        if let Some(dark) = dark.filter(|d| self.prefs.follow_system && *d != self.prefs.dark) {
            self.prefs.dark = dark;
            theme::apply(ctx, dark);
        }
    }
}

/// Two archives are two packages to compare; anything else together is one.
pub fn packages(files: Vec<PathBuf>) -> Vec<Vec<PathBuf>> {
    let zip = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if files.len() == 2 && files.iter().all(zip) { files.into_iter().map(|f| vec![f]).collect() } else { vec![files] }
}

/// Name and folder of an opened package.
pub fn describe_paths(v: &[PathBuf]) -> (String, String) {
    let Some(first) = v.first() else { return Default::default() };
    let name = first.file_name().unwrap_or(first.as_os_str()).to_string_lossy();
    let name = match v.len() {
        1 => name.into_owned(),
        2 => format!("{name} and 1 more"),
        n => format!("{name} and {} more", n - 1),
    };
    let place = first.parent().unwrap_or(Path::new(""));
    let home = std::env::home_dir().and_then(|h| Some(Path::new("~").join(place.strip_prefix(h).ok()?)));
    (name, home.as_deref().unwrap_or(place).display().to_string())
}

/// Ask for files. The panel of macOS takes folders as well.
#[cfg(target_os = "macos")]
fn choose(title: &str) -> Option<Vec<PathBuf>> {
    // Without a filter: the extensions vary too much, and what is not listed could not be chosen.
    rfd::FileDialog::new().set_title(title).pick_files_or_folders()
}

#[cfg(not(target_os = "macos"))]
fn choose(title: &str) -> Option<Vec<PathBuf>> {
    let dialog = rfd::FileDialog::new().set_title(title).add_filter(
        "Manufacturing files",
        &["zip", "gbr", "ger", "drl", "xln", "exc", "nc", "gtl", "gbl", "gts", "gbs", "gto", "gbo", "gtp", "gbp", "gko", "gm1", "gbrjob", "art", "txt", "csv", "xls", "xlsx", "mnt", "mnb", "pos"],
    );
    dialog.add_filter("All files", &["*"]).pick_files()
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(feature = "script")]
        crate::script::step(self, &ctx);
        self.follow_system(&ctx);
        self.poll(&ctx);
        self.dropped(&ctx);
        self.keys(&ctx);
        #[cfg(target_os = "macos")]
        self.requests(&ctx);
        #[cfg(target_os = "linux")]
        if let Some(then) = crate::linux::answer() {
            then(self, &ctx);
        }
        self.lights = window_buttons(frame, &ctx);
        if self.finished && self.tab == Tab::View {
            self.doc_mut().into_iter().for_each(Doc::want_look);
        }
        crate::toolbar::show(self, ui);
        crate::panels::status(self, ui);
        match self.tab {
            Tab::View => {
                crate::parts::table(self, ui);
                crate::commands::table(self, ui);
                crate::panels::view(self, ui)
            }
            Tab::Compare => crate::panels::compare(self, ui),
        }
        crate::canvas::show(self, ui);
        crate::canvas::drop_hint(self, &ctx);
        crate::toolbar::search(self, &ctx);
        crate::settings::window(self, &ctx);
        crate::panels::message(self, &ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "prefs", &self.prefs);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        #[cfg(feature = "script")]
        self.script.feed(input);
        #[cfg(target_os = "macos")]
        input.events.extend(crate::mac::events());
        // Otherwise egui moves the focus into a text field as well, where all other keys end up.
        if self.enabled(ShowOther) && !self.settings && self.search.is_none() && self.message.is_none() && !ctx.egui_wants_keyboard_input() {
            input.events.retain(|e| {
                let egui::Event::Key { key: Key::Tab, pressed, modifiers, .. } = e else { return true };
                self.other |= *pressed && modifiers.is_none();
                !modifiers.is_none()
            });
        }
    }
}

/// Puts the window buttons into the tab row and returns the room they take.
#[cfg(target_os = "macos")]
fn window_buttons(frame: &eframe::Frame, ctx: &egui::Context) -> f32 {
    use raw_window_handle::HasWindowHandle;
    if ctx.input(|i| i.viewport().fullscreen == Some(true)) {
        return 0.0;
    }
    frame.set_traffic_lights_position(ctx, crate::toolbar::ROW, 12.0);
    let room = frame.window_handle().ok().and_then(|h| eframe::WindowChromeMetrics::from_window_handle(&h.as_raw()));
    room.map_or(78.0, |m| m.traffic_lights_size.x) / ctx.zoom_factor()
}

#[cfg(not(target_os = "macos"))]
fn window_buttons(_: &eframe::Frame, _: &egui::Context) -> f32 {
    0.0
}

#[cfg(feature = "script")]
impl App {
    pub fn script(&mut self) -> &mut crate::script::Script {
        &mut self.script
    }
}
