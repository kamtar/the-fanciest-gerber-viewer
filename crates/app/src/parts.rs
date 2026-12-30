//! Parts of the open package: the table below the board and the markers on it.

use crate::app::{App, Found, Tab};
use crate::doc::Doc;
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use fab_diff::parts::{self, Finding};
use fab_diff::{Topic, Transform};
use fab_geom::{BBox, NM_PER_MM, Pt};
use fab_import::tables::sort_key;
use fab_import::{Package, Role, Side, TableKind};
use ribbon::{Palette, theme};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Default)]
pub struct Row {
    pub name: String,
    pub value: String,
    pub footprint: String,
    pub number: String,
    pub side: Option<Side>,
    /// Position from the placement file, on the board.
    pub at: Option<Pt>,
    pub rotation: Option<f64>,
    pub fitted: bool,
    pub placed: bool,
    pub listed: bool,
    /// Extents of its pads.
    pub pads: Option<BBox>,
    /// Box around its pads, turned like them.
    pub outline: Option<[Pt; 4]>,
    /// Index into [`Parts::findings`].
    pub finding: Option<usize>,
}

impl Row {
    /// Whether its outline goes around a place on the board.
    pub fn covers(&self, q: Pt) -> bool {
        self.outline.is_some_and(|o| fab_geom::contains(&[o.to_vec()], q))
    }

    /// Where to look for it.
    pub fn bbox(&self) -> Option<BBox> {
        let mut b = self.pads.unwrap_or(BBox::EMPTY);
        if let Some(q) = self.at {
            let r = if self.pads.is_some() { 0 } else { 600_000 };
            b.add(Pt::new(q.x.saturating_sub(r), q.y.saturating_sub(r)));
            b.add(Pt::new(q.x.saturating_add(r), q.y.saturating_add(r)));
        }
        (!b.is_empty()).then_some(b)
    }
}

/// Outer pads of every part that the gerbers name: where they are and their shapes.
fn shapes<'a>(k: &'a Package, set: &str) -> HashMap<&'a str, (Option<Side>, Vec<&'a [Pt]>)> {
    let mut v: HashMap<&str, (Option<Side>, Vec<&[Pt]>)> = HashMap::new();
    for l in k.layers.iter().filter(|l| l.set == set) {
        let Role::Copper(side) = l.role else { continue };
        for o in l.art.objects.iter().filter(|o| o.dark) {
            let Some((part, _)) = o.pin.and_then(|i| l.art.pins[i as usize].split_once(" pin ")) else { continue };
            let e = v.entry(part).or_insert((Some(side), Vec::new()));
            // Through-hole parts have pads on both.
            e.0 = e.0.filter(|s| *s == side);
            e.1.extend(o.contours.iter().map(Vec::as_slice));
        }
    }
    v
}

/// The smallest box around pads that is turned like they are.
fn outline(pads: &[&[Pt]]) -> Option<[Pt; 4]> {
    const MARGIN: f64 = 100_000.0;
    let f = |q: &Pt| (q.x as f64, q.y as f64);
    // The longest straight edge tells the direction. Round pads have only short ones.
    let mut best = (0.0, 0.0f64);
    for c in pads.iter().filter(|c| c.len() > 2) {
        let mut b = BBox::EMPTY;
        c.iter().for_each(|q| b.add(*q));
        let [w, h] = b.size_mm();
        let least = 0.15 * w.hypot(h) * NM_PER_MM;
        for (i, q) in c.iter().enumerate() {
            let (a, b) = (f(q), f(&c[(i + 1) % c.len()]));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.hypot(dy);
            if len > least && len > best.0 {
                best = (len, dy.atan2(dx));
            }
        }
    }
    let (sin, cos) = best.1.sin_cos();
    let (mut min, mut max) = ([f64::MAX; 2], [f64::MIN; 2]);
    for q in pads.iter().copied().flatten() {
        let (x, y) = f(q);
        for (i, v) in [x * cos + y * sin, y * cos - x * sin].into_iter().enumerate() {
            min[i] = min[i].min(v);
            max[i] = max[i].max(v);
        }
    }
    let ([l, b], [r, t]) = (min.map(|v| v - MARGIN), max.map(|v| v + MARGIN));
    let back = |(u, v): (f64, f64)| Pt::new((u * cos - v * sin).round() as i32, (u * sin + v * cos).round() as i32);
    (min[0] <= max[0]).then(|| [(l, b), (r, b), (r, t), (l, t)].map(back))
}

#[derive(Default)]
pub struct Parts {
    pub rows: Vec<Row>,
    pub findings: Vec<Finding>,
    pub bom: Option<String>,
    pub placement: Option<String>,
    pub notes: Vec<String>,
}

impl Parts {
    pub fn new(k: &Package, set: &str) -> Parts {
        let pads = parts::pads(k, set, &Transform::IDENTITY);
        let (bom, table) = (k.table(set, TableKind::Bom), k.table(set, TableKind::Placement));
        let placed = table.map(|t| parts::place(t, &pads, &Transform::IDENTITY));
        let mut rows: BTreeMap<(String, u64, String), Row> = BTreeMap::new();
        let mut row = |name: &str, f: &dyn Fn(&mut Row)| {
            let r = rows.entry(sort_key(name)).or_insert_with(|| Row { name: name.into(), fitted: true, ..Row::default() });
            f(r);
        };
        for (t, is_bom) in [(table, false), (bom, true)] {
            for p in t.iter().flat_map(|t| &t.parts) {
                row(&p.name, &|r| {
                    let set = |to: &mut String, s: &str| if !s.is_empty() { *to = s.to_string() };
                    set(&mut r.value, &p.value);
                    set(&mut r.footprint, &p.footprint);
                    let n: Vec<&str> = p.numbers.iter().map(|n| n.1.as_str()).collect();
                    set(&mut r.number, &n.join(", "));
                    r.fitted &= p.fitted;
                    if is_bom { r.listed = true } else { r.placed = true }
                });
            }
        }
        for p in placed.iter().flat_map(|p| &p.0) {
            row(&p.name, &|r| {
                r.at = Some(p.at);
                r.rotation = p.rotation;
                r.side = p.side;
            });
        }
        let any = bom.is_some() || table.is_some();
        let shapes = shapes(k, set);
        for name in pads.keys() {
            // Without tables the gerbers themselves still name the parts.
            if any && !rows.contains_key(&sort_key(name)) {
                continue;
            }
            let Some((side, shapes)) = shapes.get(name.as_str()) else { continue };
            let r = rows.entry(sort_key(name)).or_insert_with(|| Row { name: name.clone(), fitted: true, ..Row::default() });
            let mut b = BBox::EMPTY;
            shapes.iter().copied().flatten().for_each(|q| b.add(*q));
            r.pads = Some(b);
            r.outline = outline(shapes);
            r.side = r.side.or(*side);
        }
        let findings = parts::check(bom, placed.as_ref().map(|p| &p.0[..]), &pads);
        for (i, f) in findings.iter().enumerate() {
            for n in &f.parts {
                if let Some(r) = rows.get_mut(&sort_key(n)) {
                    r.finding = r.finding.or(Some(i));
                }
            }
        }
        let mut notes: Vec<String> = placed.and_then(|p| p.1).into_iter().collect();
        notes.extend([bom, table].into_iter().flatten().flat_map(|t| t.notes.iter().map(|n| format!("{}: {}", t.name, n.text))));
        Parts {
            rows: rows.into_values().collect(),
            findings,
            bom: bom.map(|t| t.name.clone()),
            placement: table.map(|t| t.name.clone()),
            notes,
        }
    }

    pub fn find(&self, name: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.name == name)
    }
}

const COLUMNS: [(&str, f32); 9] = [
    ("Part", 62.0),
    ("Value", 170.0),
    ("Footprint", 150.0),
    ("Part number", 150.0),
    ("Side", 54.0),
    ("X", 100.0),
    ("Y", 100.0),
    ("Rotation", 62.0),
    ("Check", 200.0),
];

fn cells(app: &App, d: &Doc, r: &Row) -> [String; 9] {
    let mm = |v: i32| app.length(v as f64 / NM_PER_MM);
    let check = match r.finding {
        Some(i) => {
            let t = &d.parts.findings[i].title;
            // The names are in the first column already.
            if d.parts.findings[i].parts.len() > 1 { t.split(':').next().unwrap_or(t).to_string() } else { t.clone() }
        }
        None if !r.fitted => "Not fitted".into(),
        None => String::new(),
    };
    [
        r.name.clone(),
        r.value.clone(),
        r.footprint.clone(),
        r.number.clone(),
        r.side.map_or(String::new(), |s| s.label().into()),
        r.at.map_or(String::new(), |q| mm(q.x)),
        r.at.map_or(String::new(), |q| mm(q.y)),
        r.rotation.map_or(String::new(), |a| format!("{a:.0}°").replace("-0°", "0°")),
        check,
    ]
}

/// Table of all parts below the board.
pub fn table(app: &mut App, ui: &mut Ui) {
    if !app.prefs.parts || app.tab != Tab::View || app.doc().is_none() {
        return;
    }
    let pal = theme::palette(app.prefs.dark);
    let fill = ui.visuals().panel_fill;
    egui::Panel::bottom("parts")
        .default_size(210.0)
        .size_range(90.0..=600.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(8, 3)))
        .show(ui, |ui| content(app, ui, &pal));
}

/// Rows that match the filter, in the order of the chosen column.
fn listed(app: &App, d: &Doc, filter: &str) -> Vec<(usize, [String; 9])> {
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_string).collect();
    let mut list: Vec<(usize, [String; 9])> = d
        .parts
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (i, cells(app, d, r)))
        .filter(|(_, c)| {
            let all = c.join(" ").to_lowercase();
            words.iter().all(|w| all.contains(w))
        })
        .collect();
    let (by, down) = app.part_sort;
    if by > 0 {
        let key = |i: usize| {
            let r = &d.parts.rows[i];
            match by {
                5 => r.at.map(|q| q.x as f64),
                6 => r.at.map(|q| q.y as f64),
                7 => r.rotation,
                _ => None,
            }
        };
        list.sort_by(|a, b| match by {
            5..=7 => key(a.0).partial_cmp(&key(b.0)).unwrap_or(std::cmp::Ordering::Equal),
            // Empty cells last.
            _ => (a.1[by].is_empty(), sort_key(&a.1[by])).cmp(&(b.1[by].is_empty(), sort_key(&b.1[by]))),
        });
    }
    if down {
        list.reverse();
    }
    list
}

fn content(app: &mut App, ui: &mut Ui, pal: &Palette) {
    let Some(d) = app.docs[app.which].as_ref() else { return };
    let mut filter = app.part_filter.clone();
    let (mut typed, mut enter, mut grown) = (false, false, false);
    let mut picked = None;
    let mut sort = app.part_sort;
    let (by, down) = sort;
    let list = ui.horizontal(|ui| {
        ui.label(RichText::new("Parts").strong().font(theme::strong(13.0)));
        (typed, enter) = crate::panels::filter_box(ui, &mut filter, 180.0);
        let mut list = listed(app, d, &filter);
        // A part that was clicked on the board must not stay hidden by the filter.
        let hidden = |n: &String| d.parts.find(n).is_some() && !list.iter().any(|x| d.parts.rows[x.0].name == *n);
        if app.scroll_to_part && !typed && app.part.as_ref().is_some_and(hidden) {
            filter.clear();
            grown = true;
            list = listed(app, d, &filter);
        }
        let n = d.parts.rows.len();
        let shown = if list.len() == n { format!("{n} parts") } else { format!("{} of {n} parts", list.len()) };
        ui.label(RichText::new(shown).size(12.0).color(pal.muted));
        let from: Vec<&str> = [&d.parts.bom, &d.parts.placement].into_iter().flatten().map(String::as_str).collect();
        let from = if !from.is_empty() {
            from.join(", ")
        } else if n > 0 {
            "Names from the gerbers. Add a BOM or placement file for values and positions".into()
        } else {
            "No BOM or placement file. Use Add files, or drop them here".into()
        };
        ui.add(egui::Label::new(RichText::new(from).size(12.0).color(pal.muted)).truncate());
        list
    })
    .inner;
    let only = crate::panels::only_match(&filter, &list, |x, s| d.parts.rows[x.0].name.to_lowercase() == s);
    let only = only.map(|x| d.parts.rows[x.0].name.clone());
    let first = list.first().map(|x| d.parts.rows[x.0].name.clone());
    // Spare width goes to the columns with long texts.
    let total: f32 = COLUMNS.iter().map(|c| c.1).sum();
    let spare = (ui.available_width() - 14.0 - total).max(0.0) / 4.0;
    let widths: Vec<f32> =
        COLUMNS.iter().enumerate().map(|(i, c)| c.1 + if matches!(i, 1 | 2 | 3 | 8) { spare } else { 0.0 }).collect();
    let right = |i: usize| matches!(i, 5..=7);
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ui.horizontal(|ui| {
        for (i, (name, _)) in COLUMNS.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(widths[i], 18.0), Sense::click());
            let mark = if i != by { "" } else if down { " ▼" } else { " ▲" };
            let c = if resp.hovered() { pal.icon } else { pal.muted };
            cell(ui, r, &format!("{name}{mark}"), c, right(i));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Sort by {name}")));
            if resp.on_hover_text("Sort by this column").clicked() {
                sort = (i, if i == by { !down } else { false });
            }
        }
    });
    let height = 19.0;
    let mut area = egui::ScrollArea::vertical().auto_shrink([false; 2]);
    if grown {
        // The scroll area goes by its old, shorter length until the next frame, and would spring back.
        ui.ctx().request_repaint();
    } else if std::mem::take(&mut app.scroll_to_part) {
        if let Some(i) = list.iter().position(|(i, _)| Some(&d.parts.rows[*i].name) == app.part.as_ref()) {
            area = area.vertical_scroll_offset((i as f32 * height - ui.available_height() / 2.0).max(0.0));
        }
    }
    area.show_rows(ui, height, list.len(), |ui, rows| {
        for (i, c) in &list[rows] {
            let row = &d.parts.rows[*i];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
            let on = app.part.as_ref() == Some(&row.name);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, on, &row.name));
            if on {
                ui.painter().rect_filled(r, 3, theme::ACCENT.gamma_multiply(0.22));
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 3, pal.hover);
            }
            let mut x = r.left();
            for (k, text) in c.iter().enumerate() {
                let q = Rect::from_min_size(pos2(x, r.top()), vec2(widths[k], height));
                x += widths[k];
                let color = match k {
                    8 if row.finding.is_some() => theme::WARN,
                    _ if !row.fitted => pal.muted,
                    0 => ui.visuals().strong_text_color(),
                    _ => ui.visuals().text_color(),
                };
                cell(ui, q, text, color, right(k));
            }
            let tip = row.finding.map(|f| &d.parts.findings[f]);
            let resp = match tip {
                Some(f) => resp.on_hover_text(format!("{}\n{}", f.title, f.detail)),
                None => resp,
            };
            if resp.clicked() {
                picked = Some(row.name.clone());
            }
        }
    });
    app.part_filter = filter;
    app.part_sort = sort;
    if enter && !app.part_filter.trim().is_empty() {
        if let Some(n) = only.or(first) {
            app.show_part(&n, true);
        }
    } else if typed {
        app.find(only.map(Found::Part));
    }
    if let Some(n) = picked {
        app.show_part(&n, false);
    }
}

pub fn cell(ui: &Ui, r: Rect, text: &str, color: Color32, right: bool) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(12.5), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 10.0);
    let g = ui.painter().layout_job(job);
    let x = if right { r.right() - 14.0 - g.size().x } else { r.left() + 4.0 };
    ui.painter().galley(pos2(x, r.center().y - g.size().y / 2.0), g, color);
}

/// A cross at the position with a longer arm that points along the part's 0° direction.
fn marker(p: &Painter, at: Pos2, turn: Option<f64>, flip: bool, size: f32, s: Stroke) {
    let a = turn.unwrap_or(0.0).to_radians() as f32;
    let m = if flip { -1.0 } else { 1.0 };
    let along = vec2(a.cos() * m, -a.sin());
    let across = vec2(-along.y, along.x);
    p.line_segment([at - along * size * 0.6, at + along * size * if turn.is_some() { 1.7 } else { 0.6 }], s);
    p.line_segment([at - across * size * 0.6, at + across * size * 0.6], s);
    if turn.is_some() {
        p.circle_filled(at + along * size * 1.7, s.width * 1.3, s.color);
    }
}

pub fn label(p: &Painter, at: Pos2, text: &str, color: Color32, back: Color32) {
    let g = p.layout_no_wrap(text.to_string(), FontId::proportional(11.0), color);
    let r = Align2::LEFT_BOTTOM.anchor_size(at + vec2(4.0, -3.0), g.size() + vec2(4.0, 0.0));
    p.rect_filled(r, 2, back.gamma_multiply(0.8));
    p.galley(r.min + vec2(2.0, 0.0), g, color);
}

/// The outline of a part on the screen, quiet unless something is `odd` about it.
/// Returns where its name goes, if it is large enough for one.
fn frame(p: &Painter, corners: [Pos2; 4], color: Color32, odd: bool) -> Option<Pos2> {
    let s = Stroke::new(1.0, color.gamma_multiply(if odd { 0.8 } else { 0.4 }));
    p.add(egui::Shape::closed_line(corners.to_vec(), s));
    let r = Rect::from_points(&corners);
    (r.width().max(r.height()) > 36.0).then(|| r.left_top() - vec2(4.0, 0.0))
}

/// Whether the side a part is on is on the screen.
pub fn seen(app: &App, d: &Doc, pane: Option<usize>, r: &Row) -> bool {
    let layers = d.layers();
    let on = |i: &usize| app.drawn(d, pane, *i) && d.pkg.layers[*i].role.side() == r.side;
    layers.is_empty() || r.side.is_none() || layers.iter().any(on)
}

/// Outlines and markers in the View tab.
pub fn draw(app: &App, ui: &Ui, rect: Rect, pane: Option<usize>, pal: &Palette) {
    let Some(d) = app.doc() else { return };
    let p = ui.painter().with_clip_rect(rect);
    let dark = app.prefs.dark;
    let main = if dark { Color32::from_rgb(120, 220, 255) } else { Color32::from_rgb(0, 78, 150) };
    let size = (app.camera.zoom as f32 * 0.45).clamp(3.0, 9.0);
    if app.prefs.markers {
        let sides = [None, Some(Side::Top), Some(Side::Bottom)];
        let open = sides.map(|side| seen(app, d, pane, &Row { side, ..Row::default() }));
        let is_open = |s: Option<Side>| sides.iter().zip(open).any(|(x, on)| on && *x == s);
        for r in d.parts.rows.iter().filter(|r| is_open(r.side)) {
            if r.bbox().is_none_or(|b| !rect.expand(20.0).intersects(app.screen_box(rect, &b))) {
                continue;
            }
            let c = if r.finding.is_some() { theme::RED } else if r.fitted { main } else { pal.muted };
            let corners = r.outline.map(|o| o.map(|q| app.to_screen(rect, q)));
            let name = corners.and_then(|o| frame(&p, o, c, r.finding.is_some()));
            if let Some(q) = r.at.map(|q| app.to_screen(rect, q)) {
                marker(&p, q, r.rotation, app.camera.flip, size, Stroke::new(1.5, c));
                if app.camera.zoom > 9.0 {
                    label(&p, q, &r.name, c, pal.canvas);
                }
            } else if let Some(q) = name {
                label(&p, q, &r.name, pal.muted, pal.canvas);
            }
        }
    }
    if let Some(r) = app.part.as_ref().and_then(|n| d.parts.find(n)) {
        let Some(b) = r.bbox() else { return };
        let s = app.screen_box(rect, &b).expand(4.0);
        p.rect_stroke(s, 4, Stroke::new(2.0, theme::ACCENT), StrokeKind::Outside);
        if let Some(q) = r.at {
            marker(&p, app.to_screen(rect, q), r.rotation, app.camera.flip, size.max(6.0), Stroke::new(2.0, main));
        }
        label(&p, s.right_top(), &r.name, main, pal.canvas);
    }
}

/// Outlines of the parts of both packages, on the side of the layer that is compared.
fn outline_changes(app: &App, ui: &Ui, views: &[Rect], c: &crate::doc::Compared, pal: &Palette) {
    let side = c.c.layers.get(app.pair).and_then(|l| l.role.side());
    let t = [Transform::IDENTITY, c.c.placements.get(c.c.used).cloned().unwrap_or(Transform::IDENTITY)];
    let of = |i: usize| -> BTreeMap<&str, [Pt; 4]> {
        let rows = app.docs[i].iter().flat_map(|d| &d.parts.rows);
        let rows = rows.filter(|r| side.is_none() || r.side.is_none() || r.side == side);
        rows.filter_map(|r| Some((r.name.as_str(), r.outline?.map(|q| t[i].apply(q))))).collect()
    };
    let both = [of(0), of(1)];
    let same = |n: &str| {
        let [a, b] = [0, 1].map(|i| both[i].get(n).map(|o| BBox::of(&[o.to_vec()])));
        let near = |a: [i32; 2], b: [i32; 2]| (0..2).all(|i| a[i].abs_diff(b[i]) < 20_000);
        a.zip(b).is_some_and(|(a, b)| near(a.min, b.min) && near(a.max, b.max))
    };
    // The markers bring the name where there is a placement file.
    let marked = |i: usize| c.c.placed[i].iter().map(|p| p.name.as_str()).collect::<std::collections::HashSet<_>>();
    let marked = [marked(0), marked(1)];
    for (which, v) in views.iter().enumerate() {
        let p = ui.painter().with_clip_rect(*v);
        for i in 0..2 {
            for (n, o) in &both[i] {
                let same = same(n);
                if if views.len() > 1 { which != i } else { same && i == 0 } {
                    continue;
                }
                let corners = o.map(|q| app.to_screen(*v, q));
                if !v.expand(20.0).intersects(Rect::from_points(&corners)) {
                    continue;
                }
                let color = if same { pal.icon } else { [crate::canvas::REMOVED, crate::canvas::ADDED][i] };
                let at = frame(&p, corners, color, !same).filter(|_| !marked[i].contains(n));
                if let Some(at) = at {
                    label(&p, at, n, if same { pal.muted } else { color }, pal.canvas);
                }
            }
        }
    }
}

/// Old and new placement in the Compare tab: red and green where they differ.
pub fn draw_changes(app: &App, ui: &Ui, views: &[Rect]) {
    let Some(c) = &app.compared else { return };
    let chosen = app.change.and_then(|i| c.c.changes.get(i)).filter(|x| x.topic == Topic::Placement);
    if !app.prefs.markers && chosen.is_none() {
        return;
    }
    let pal = theme::palette(app.prefs.dark);
    let size = (app.camera.zoom as f32 * 0.45).clamp(3.0, 10.0);
    if app.prefs.markers {
        outline_changes(app, ui, views, c, &pal);
    }
    let [old, new] = &c.c.placed;
    let find = |v: &[parts::Placed], n: &str| v.iter().find(|q| q.name == n).cloned();
    let mut names: Vec<&str> = old.iter().chain(new).map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let both: Vec<_> = names.into_iter().map(|n| (n, find(old, n), find(new, n))).collect();
    let split = views.len() > 1;
    for (which, v) in views.iter().enumerate() {
        let p = ui.painter().with_clip_rect(*v);
        for (n, a, b) in &both {
            let same = a.as_ref().zip(b.as_ref()).is_some_and(|(a, b)| {
                let d = (a.at.x as f64 - b.at.x as f64).hypot(a.at.y as f64 - b.at.y as f64);
                d < 20_000.0 && a.side == b.side && a.rotation.zip(b.rotation).is_none_or(|(a, b)| (a - b).abs() < 0.5)
            });
            let wanted = |q: &parts::Placed| chosen.is_some_and(|x| x.at.iter().any(|b| b.contains(q.at)));
            let one = |q: &Option<parts::Placed>, color: Color32| {
                let Some(q) = q else { return };
                if !(app.prefs.markers || !same && wanted(q)) {
                    return;
                }
                let at = app.to_screen(*v, q.at);
                if v.expand(20.0).contains(at) {
                    marker(&p, at, q.rotation, app.camera.flip, size, Stroke::new(1.8, color));
                    if app.camera.zoom > 9.0 {
                        label(&p, at, n, color, pal.canvas);
                    }
                }
            };
            if same {
                one(b, pal.icon);
                continue;
            }
            if !split || which == 0 {
                one(a, crate::canvas::REMOVED);
            }
            if !split || which == 1 {
                one(b, crate::canvas::ADDED);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_turns_with_the_pads() {
        // Two pads of 1 x 2 mm, 4 mm apart, turned by 30 degrees.
        let (sin, cos) = 30f64.to_radians().sin_cos();
        let pad = |x: f64| -> Vec<Pt> {
            let c = [(x - 0.5, -1.0), (x + 0.5, -1.0), (x + 0.5, 1.0), (x - 0.5, 1.0)];
            c.map(|(x, y)| fab_geom::p(x * cos - y * sin, x * sin + y * cos).to_nm()).to_vec()
        };
        let (a, b) = (pad(-2.0), pad(2.0));
        let o = outline(&[&a, &b]).unwrap();
        let len = |a: Pt, b: Pt| ((a.x - b.x) as f64).hypot((a.y - b.y) as f64) / NM_PER_MM;
        let mut size = [len(o[0], o[1]), len(o[1], o[2])];
        size.sort_by(f64::total_cmp);
        assert!((size[0] - 2.2).abs() < 0.001 && (size[1] - 5.2).abs() < 0.001, "{size:?}");
        assert!(outline(&[]).is_none());
    }
}
