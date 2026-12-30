//! The commands the files are written with: over the holes on the board, and in a table with the
//! outdated ones and the slots drilled hit by hit first.

use crate::app::{App, Picked};
use crate::copper::PADS;
use crate::doc::{self, Doc};
use crate::gpu::Mesh;
use crate::parts::cell;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use fab_geom::{BBox, NM_PER_MM};
use fab_import::commands::{self, Age, Row};
use fab_import::{Format, Object, Role};
use ribbon::{Palette, theme};
use std::cmp::Ordering;
use std::collections::HashSet;

/// What the table shows and how.
#[derive(Default)]
pub struct Table {
    /// Every hole instead of every command.
    holes: bool,
    filter: String,
    /// Commands whose files are listed.
    open: HashSet<String>,
    /// Column and whether it runs downwards.
    sort: Option<(usize, bool)>,
    /// Hole the list was scrolled to last.
    at: Option<(usize, usize)>,
}

const HEIGHT: f32 = 19.0;

/// One command with all files that use it.
struct Group<'a> {
    format: Format,
    used: &'a commands::Used,
    count: usize,
    /// Layer, how often, and the first lines.
    files: Vec<(usize, usize, &'a [usize])>,
}

fn kind(f: Format) -> &'static str {
    if f == Format::Gerber { "Gerber" } else { "Drill" }
}

impl Group<'_> {
    fn key(&self) -> String {
        format!("{} {} {}", kind(self.format), self.used.code, self.used.means)
    }
}

fn groups(d: &Doc) -> Vec<Group<'_>> {
    let mut v: Vec<Group> = Vec::new();
    for i in d.layers() {
        let l = &d.pkg.layers[i];
        for u in &l.art.commands {
            let file = (i, u.count, &u.lines[..]);
            match v.iter_mut().find(|g| g.format == l.format && g.used.code == u.code && g.used.means == u.means) {
                Some(g) => {
                    g.count += u.count;
                    g.files.push(file);
                }
                None => v.push(Group { format: l.format, used: u, count: u.count, files: vec![file] }),
            }
        }
    }
    // Drills first: a mistake there cannot be repaired.
    v.sort_by_key(|g| (g.used.age, g.format == Format::Gerber));
    v
}

fn slots(d: &Doc) -> Vec<(usize, &Row)> {
    d.layers().into_iter().flat_map(|i| d.pkg.layers[i].art.rows.iter().map(move |r| (i, r))).collect()
}

fn is_drill(r: &Role) -> bool {
    r.is_drill() || *r == Role::Rout
}

/// What was clicked: a layer, a place on it and an object.
type Go = (usize, Option<BBox>, Option<usize>);

/// Panel below the board.
pub fn table(app: &mut App, ui: &mut Ui) {
    if !app.commands || app.doc().is_none() {
        return;
    }
    let pal = theme::palette(app.prefs.dark);
    let fill = ui.visuals().panel_fill;
    let mut t = std::mem::take(&mut app.command_table);
    let go = egui::Panel::bottom("commands")
        .default_size(230.0)
        .size_range(90.0..=600.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(8, 3)))
        .show(ui, |ui| content(app, &mut t, ui, &pal))
        .inner;
    if let Some((layer, place, object)) = go {
        app.show_layer(layer, place);
        t.at = object.map(|o| (layer, o));
        app.picked = object.and_then(|o| {
            let contours = &app.doc()?.pkg.layers[layer].art.objects[o].contours;
            let meshes = vec![(layer, PADS, Mesh::new(&fab_geom::union(contours)))];
            Some(Picked { which: app.which, object: Some((layer, o)), net: None, meshes })
        });
    }
    app.command_table = t;
}

fn content(app: &App, t: &mut Table, ui: &mut Ui, pal: &Palette) -> Option<Go> {
    let d = app.doc()?;
    let slots = slots(d);
    let all = groups(d);
    ui.horizontal(|ui| {
        for (holes, name) in [(false, "Commands"), (true, "Holes")] {
            let on = t.holes == holes;
            let color = if on { ui.visuals().strong_text_color() } else { pal.muted };
            let text = RichText::new(name).font(theme::strong(13.0)).color(color);
            let r = ui.add(egui::Label::new(text).selectable(false).sense(Sense::click()));
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
            if on {
                ui.painter().hline(r.rect.x_range(), r.rect.bottom(), Stroke::new(2.0, theme::ACCENT));
            }
            if r.on_hover_text(if holes { "Every hole and slot with its command" } else { "Every command and its files" }).clicked() {
                t.holes = holes;
                t.sort = None;
            }
        }
        ui.add(egui::TextEdit::singleline(&mut t.filter).hint_text("Filter").desired_width(180.0));
        let say = |ui: &mut Ui, text: String, c: Color32| ui.label(RichText::new(text).size(12.0).color(c));
        if !slots.is_empty() {
            let s = if slots.len() == 1 { "slot" } else { "slots" };
            say(ui, format!("{} {s} drilled as single hits", slots.len()), theme::WARN);
        }
        match all.iter().filter(|g| g.used.age == Age::Old).count() {
            0 if all.is_empty() => say(ui, "No gerber or drill files".into(), pal.muted),
            0 => say(ui, "No outdated commands".into(), theme::GREEN),
            1 => say(ui, "1 outdated command".into(), theme::WARN),
            n => say(ui, format!("{n} outdated commands"), theme::WARN),
        };
    });
    if t.holes { holes(app, d, t, ui, pal) } else { list(app, d, t, &slots, &all, ui, pal) }
}

/// Widths of the columns; the spare room goes to those marked.
fn widths<const N: usize>(ui: &Ui, columns: &[(&str, f32, bool); N]) -> [f32; N] {
    let total: f32 = columns.iter().map(|c| c.1).sum();
    let wide = columns.iter().filter(|c| c.2).count().max(1) as f32;
    let spare = (ui.available_width() - 14.0 - total).max(0.0) / wide;
    columns.map(|c| c.1 + if c.2 { spare } else { 0.0 })
}

fn words(filter: &str) -> Vec<String> {
    filter.to_lowercase().split_whitespace().map(str::to_string).collect()
}

/// A row of the table, clickable as a whole.
fn line<const N: usize>(ui: &mut Ui, pal: &Palette, w: &[f32; N], on: bool, cells: [(String, Color32); N]) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click());
    let name = cells.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" ");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, on, &name));
    if on {
        ui.painter().rect_filled(r, 3, theme::ACCENT.gamma_multiply(0.22));
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 3, pal.hover);
    }
    let mut x = r.left();
    for ((text, color), w) in cells.iter().zip(w) {
        cell(ui, Rect::from_min_size(pos2(x, r.top()), vec2(*w, HEIGHT)), text, *color, false);
        x += w;
    }
    resp
}

/// Every command, and the files of those that are open.
fn list(app: &App, d: &Doc, t: &mut Table, slots: &[(usize, &Row)], all: &[Group], ui: &mut Ui, pal: &Palette) -> Option<Go> {
    const COLUMNS: [(&str, f32, bool); 7] = [
        ("Command", 110.0, false), ("Meaning", 170.0, true), ("State", 130.0, false), ("Format", 60.0, false),
        ("Times", 60.0, false), ("Where", 170.0, true), ("Write instead", 200.0, true),
    ];
    enum Item<'a> {
        Slot(usize, &'a Row),
        Command(&'a Group<'a>),
        File(&'a Group<'a>, usize),
    }
    let words = words(&t.filter);
    let fits = |s: String| {
        let s = s.to_lowercase();
        words.iter().all(|w| s.contains(w))
    };
    let mut items: Vec<Item> = Vec::new();
    for (i, r) in slots {
        if fits(format!("slot single hits {}", d.pkg.layers[*i].name)) {
            items.push(Item::Slot(*i, r));
        }
    }
    for g in all {
        let state = state(g.used.age).0;
        let names: Vec<&str> = g.files.iter().map(|f| d.pkg.layers[f.0].name.as_str()).collect();
        if fits(format!("{} {state} {} {}", g.key(), g.used.advice, names.join(" "))) {
            items.push(Item::Command(g));
            if t.open.contains(&g.key()) {
                items.extend((0..g.files.len()).map(|k| Item::File(g, k)));
            }
        }
    }
    let w = widths(ui, &COLUMNS);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ui.horizontal(|ui| {
        for (c, w) in COLUMNS.iter().zip(w) {
            let (r, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
            cell(ui, r, c.0, pal.muted, false);
        }
    });
    let mut go = None;
    egui::ScrollArea::vertical().id_salt("commands").auto_shrink([false; 2]).show_rows(ui, HEIGHT, items.len(), |ui, rows| {
        let (text, strong) = (ui.visuals().text_color(), ui.visuals().strong_text_color());
        for item in &items[rows] {
            match item {
                Item::Slot(i, r) => {
                    let l = &d.pkg.layers[*i];
                    let s = r.bbox.size_mm();
                    let code = l.art.objects.iter().find(|o| r.holds(o)).map_or("", |o| o.written);
                    let resp = line(ui, pal, &w, false, [
                        (format!("{} × {code}", r.hits), theme::WARN),
                        (format!("Slot {} × {}", app.length(s[0]), app.length(s[1])), strong),
                        ("Single hits".into(), theme::WARN),
                        (kind(l.format).into(), text),
                        (r.hits.to_string(), text),
                        (l.name.clone(), text),
                        ("One cut: G00, M15, G01, M16".into(), pal.muted),
                    ]);
                    if resp.on_hover_text("Overlapping holes in a row, where one cut should be. Click to go there").clicked() {
                        go = Some((*i, Some(r.bbox), None));
                    }
                }
                Item::Command(g) => {
                    let (state, color) = state(g.used.age);
                    let color = color.unwrap_or(pal.muted);
                    let open = t.open.contains(&g.key());
                    let place = match &g.files[..] {
                        [f] => where_in(d, *f),
                        v => format!("{} {} files", if open { "▼" } else { "▶" }, v.len()),
                    };
                    let code = if g.used.age == Age::Old { theme::WARN } else { strong };
                    let resp = line(ui, pal, &w, false, [
                        (g.used.code.clone(), code),
                        (g.used.means.into(), text),
                        (state.into(), color),
                        (kind(g.format).into(), text),
                        (g.count.to_string(), text),
                        (place, text),
                        (g.used.advice.into(), pal.muted),
                    ]);
                    let several = g.files.len() > 1;
                    let tip = if several { "Click to list the files" } else { "Click to show this layer" };
                    let tip = if g.used.advice.is_empty() { tip.into() } else { format!("{}\n{tip}", g.used.advice) };
                    if resp.on_hover_text(tip).clicked() {
                        if !several {
                            go = Some((g.files[0].0, None, None));
                        } else if !t.open.remove(&g.key()) {
                            t.open.insert(g.key());
                        }
                    }
                }
                Item::File(g, k) => {
                    let f = g.files[*k];
                    let resp = line(ui, pal, &w, d.active == Some(f.0), [
                        (String::new(), text),
                        (format!("    {}", doc::layer_name(&d.pkg.layers[f.0])), pal.muted),
                        (String::new(), text),
                        (String::new(), text),
                        (f.1.to_string(), pal.muted),
                        (where_in(d, f), text),
                        (String::new(), text),
                    ]);
                    if resp.on_hover_text(format!("{}\nClick to show this layer", d.pkg.layers[f.0].path)).clicked() {
                        go = Some((f.0, None, None));
                    }
                }
            }
        }
    });
    go
}

fn state(a: Age) -> (&'static str, Option<Color32>) {
    match a {
        Age::Old => ("Outdated", Some(theme::WARN)),
        Age::Extra => ("Not in the spec", None),
        Age::Current => ("Up to date", Some(theme::GREEN)),
    }
}

/// File and first lines.
fn where_in(d: &Doc, (i, count, lines): (usize, usize, &[usize])) -> String {
    let list: Vec<String> = lines.iter().map(usize::to_string).collect();
    let more = if count > lines.len() { ", …" } else { "" };
    let word = if lines.len() == 1 { "line" } else { "lines" };
    format!("{}, {word} {}{more}", d.pkg.layers[i].name, list.join(", "))
}

/// Every hole and slot of the drill files.
fn holes(app: &App, d: &Doc, t: &mut Table, ui: &mut Ui, pal: &Palette) -> Option<Go> {
    const COLUMNS: [(&str, f32, bool); 8] = [
        ("Command", 130.0, false), ("Line", 60.0, false), ("Tool", 60.0, false), ("Size", 150.0, false),
        ("X", 95.0, false), ("Y", 95.0, false), ("File", 170.0, true), ("Note", 170.0, true),
    ];
    let object = |q: (usize, usize)| &d.pkg.layers[q.0].art.objects[q.1];
    let hits = |q: (usize, usize)| d.pkg.layers[q.0].art.rows.iter().find(|r| r.holds(object(q))).map(|r| r.hits);
    let cells = |q: (usize, usize)| -> [String; 8] {
        let (l, o) = (&d.pkg.layers[q.0], object(q));
        let tool = o.tool.map(|t| &l.art.tools[t as usize]);
        let c = fab_diff::align::centre(&o.bbox);
        let note = match hits(q) {
            Some(n) => format!("One of {n} overlapping hits"),
            None if commands::is_old(o) => "Outdated command".into(),
            None => String::new(),
        };
        [
            o.written.into(),
            o.line.map_or(String::new(), |n| n.to_string()),
            tool.map_or(String::new(), |t| format!("{}{}", if l.format == Format::Gerber { "D" } else { "T" }, t.code)),
            size(app, o, tool.and_then(|t| t.diameter)),
            app.length(c.x as f64 / NM_PER_MM),
            app.length(c.y as f64 / NM_PER_MM),
            l.name.clone(),
            note,
        ]
    };
    let drills = d.layers().into_iter().filter(|i| is_drill(&d.pkg.layers[*i].role));
    let mut all: Vec<(usize, usize)> = drills
        .flat_map(|i| d.pkg.layers[i].art.objects.iter().enumerate().filter(|(_, o)| o.dark).map(move |(k, _)| (i, k)))
        .collect();
    let words = words(&t.filter);
    if !words.is_empty() {
        all.retain(|q| {
            let s = cells(*q).join(" ").to_lowercase();
            words.iter().all(|w| s.contains(w))
        });
    }
    if let Some((by, down)) = t.sort {
        let number = |q: (usize, usize)| -> f64 {
            let o = object(q);
            let c = fab_diff::align::centre(&o.bbox);
            match by {
                1 => o.line.unwrap_or(0) as f64,
                2 => o.tool.map_or(0, |t| d.pkg.layers[q.0].art.tools[t as usize].code) as f64,
                3 => o.bbox.size_mm().into_iter().fold(0.0, f64::max),
                4 => c.x as f64,
                5 => c.y as f64,
                // Those with a note first.
                _ => -(hits(q).unwrap_or(commands::is_old(o) as usize) as f64),
            }
        };
        match by {
            0 => all.sort_by_key(|q| object(*q).written),
            6 => all.sort_by_key(|q| &d.pkg.layers[q.0].name),
            _ => all.sort_by_cached_key(|q| Key(number(*q))),
        }
        if down {
            all.reverse();
        }
    }
    let w = widths(ui, &COLUMNS);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ui.horizontal(|ui| {
        for (i, (c, w)) in COLUMNS.iter().zip(w).enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(w, 18.0), Sense::click());
            let mark = match t.sort {
                Some((by, down)) if by == i => if down { " ▼" } else { " ▲" },
                _ => "",
            };
            cell(ui, r, &format!("{}{mark}", c.0), if resp.hovered() { pal.icon } else { pal.muted }, false);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Sort by {}", c.0)));
            if resp.on_hover_text("Sort by this column").clicked() {
                t.sort = Some((i, t.sort.is_some_and(|s| s == (i, false))));
            }
        }
    });
    let mut area = egui::ScrollArea::vertical().id_salt("holes").auto_shrink([false; 2]);
    // Follow a hole that was clicked on the board.
    let picked = app.picked.as_ref().filter(|p| p.which == app.which).and_then(|p| p.object);
    if picked != t.at {
        t.at = picked;
        if let Some(i) = all.iter().position(|q| Some(*q) == picked) {
            area = area.vertical_scroll_offset((i as f32 * HEIGHT - ui.available_height() / 2.0).max(0.0));
        }
    }
    let mut go = None;
    area.show_rows(ui, HEIGHT, all.len(), |ui, rows| {
        let (text, strong) = (ui.visuals().text_color(), ui.visuals().strong_text_color());
        for q in &all[rows] {
            let c = cells(*q);
            let warn = !c[7].is_empty();
            let mut k = 0;
            let c = c.map(|s| {
                k += 1;
                (s, match k {
                    1 | 8 if warn => theme::WARN,
                    1 => strong,
                    _ => text,
                })
            });
            if line(ui, pal, &w, picked == Some(*q), c).on_hover_text("Click to go there").clicked() {
                go = Some((q.0, Some(object(*q).bbox), Some(q.1)));
            }
        }
    });
    go
}

/// Numbers in order, for sorting.
#[derive(PartialEq)]
struct Key(f64);
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Key) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Key {
    fn cmp(&self, o: &Key) -> Ordering {
        self.0.total_cmp(&o.0)
    }
}

fn size(app: &App, o: &Object, diameter: Option<f64>) -> String {
    let s = o.bbox.size_mm();
    match diameter {
        Some(d) if (s[0] - d).abs().max((s[1] - d).abs()) < 0.01 => format!("⌀ {}", app.length(d)),
        _ => format!("{} × {}", app.length(s[0]), app.length(s[1])),
    }
}

/// The commands over the holes of the visible drill files and the objects of the selected layer.
pub fn draw(app: &App, ui: &Ui, rect: Rect, pane: Option<usize>, pal: &Palette) {
    /// More would only be noise.
    const MOST: usize = 500;
    if !app.commands {
        return;
    }
    let Some(d) = app.doc() else { return };
    let p = ui.painter().with_clip_rect(rect);
    let main = if app.prefs.dark { Color32::from_rgb(120, 220, 255) } else { Color32::from_rgb(0, 78, 150) };
    let chosen = pane.or(d.active);
    let mut layers: Vec<usize> = d.layers();
    layers.retain(|i| app.drawn(d, pane, *i) && (is_drill(&d.pkg.layers[*i].role) || chosen == Some(*i)));
    layers.sort_by_key(|i| chosen != Some(*i));
    let mut taken: Vec<Rect> = Vec::new();
    let mut write = |at: Rect, text: &str, color: Color32, strong: bool| {
        if taken.len() >= MOST {
            return;
        }
        let g = p.layout_no_wrap(text.to_string(), FontId::proportional(11.0), color);
        let size = g.size() + vec2(6.0, 2.0);
        // On the hole if it is large enough, else beside it.
        let r = if at.width() > size.x && at.height() > size.y {
            Align2::CENTER_CENTER.anchor_size(at.center(), size)
        } else {
            Align2::CENTER_BOTTOM.anchor_size(at.center_top() - vec2(0.0, 2.0), size)
        };
        if taken.iter().any(|t| t.intersects(r)) {
            return;
        }
        p.rect_filled(r, 3, pal.canvas.gamma_multiply(0.85));
        if strong {
            p.rect_stroke(r, CornerRadius::same(3), Stroke::new(1.0, color), StrokeKind::Inside);
        }
        p.galley(r.min + vec2(3.0, 1.0), g, color);
        taken.push(r);
    };
    // The bad slots come first, at any size.
    for &i in &layers {
        let art = &d.pkg.layers[i].art;
        for r in &art.rows {
            let at = app.screen_box(rect, &r.bbox);
            if !rect.intersects(at) {
                continue;
            }
            let mut code = "";
            for o in art.objects.iter().filter(|o| r.holds(o)) {
                code = o.written;
                let c = app.screen_box(rect, &o.bbox);
                if c.width() > 6.0 {
                    p.circle_stroke(c.center(), c.width() / 2.0, Stroke::new(1.5, theme::WARN));
                }
            }
            write(at.expand(2.0), &format!("{} × {code}, not one cut", r.hits), theme::WARN, true);
        }
    }
    for &i in &layers {
        let l = &d.pkg.layers[i];
        let least = if is_drill(&l.role) { 12.0 } else { 26.0 };
        for o in l.art.objects.iter().filter(|o| o.dark) {
            let at = app.screen_box(rect, &o.bbox);
            let old = commands::is_old(o);
            if at.width().max(at.height()) < if old { 5.0 } else { least } || !rect.intersects(at) {
                continue;
            }
            if l.art.rows.iter().any(|r| r.holds(o)) {
                continue;
            }
            // The middle of a long track may be far outside.
            if !rect.contains(at.center()) {
                continue;
            }
            let tool = o.tool.map(|t| &l.art.tools[t as usize]);
            let mut text = o.written.to_string();
            if let Some(t) = tool.filter(|_| at.width().max(at.height()) > 44.0) {
                text = format!("{}{}\n{text}", if l.format == Format::Gerber { "D" } else { "T" }, t.code);
                if let Some(n) = o.line {
                    text += &format!("\nline {n}");
                }
            }
            write(at, &text, if old { theme::WARN } else { main }, false);
        }
    }
}
