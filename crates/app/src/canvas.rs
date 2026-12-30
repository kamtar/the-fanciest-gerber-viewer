//! The drawing area: pan, zoom, pick, measure and the ways to compare.

use crate::app::{Action, App, MAC, Mode, Picked, Tab};
use crate::copper::{NO_NET, PADS, TRACKS, ZONES};
use crate::doc::{self, Doc};
use crate::gpu::{Draw, Fill, Mesh, Scene};
use crate::look;
use crate::toolbar::mix;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use fab_diff::{Topic, Transform};
use fab_geom::{BBox, NM_PER_MM, Pt};
use fab_import::Role;
use ribbon::{Icon, Palette, icons, theme};
use std::sync::Arc;

/// Points per millimetre.
pub const MIN_ZOOM: f64 = 0.05;
pub const MAX_ZOOM: f64 = 200_000.0;

pub const REMOVED: Color32 = Color32::from_rgb(232, 78, 66);
pub const ADDED: Color32 = Color32::from_rgb(52, 190, 112);

impl App {
    /// Position on the board under a point of the given part of the screen.
    fn to_board(&self, view: Rect, q: Pos2) -> Pt {
        let c = &self.camera;
        let m = if c.flip { -1.0 } else { 1.0 };
        let x = c.centre[0] + m * (q.x - view.center().x) as f64 / c.zoom * NM_PER_MM;
        let y = c.centre[1] - (q.y - view.center().y) as f64 / c.zoom * NM_PER_MM;
        let max = fab_geom::MAX_NM as f64;
        Pt::new(x.clamp(-max, max) as i32, y.clamp(-max, max) as i32)
    }

    pub fn to_screen(&self, view: Rect, q: Pt) -> Pos2 {
        let c = &self.camera;
        let m = if c.flip { -1.0 } else { 1.0 };
        let x = (q.x as f64 - c.centre[0]) / NM_PER_MM * c.zoom * m;
        let y = (c.centre[1] - q.y as f64) / NM_PER_MM * c.zoom;
        view.center() + vec2(x as f32, y as f32)
    }

    pub fn screen_box(&self, view: Rect, b: &BBox) -> Rect {
        let a = self.to_screen(view, Pt::new(b.min[0], b.min[1]));
        Rect::from_two_pos(a, self.to_screen(view, Pt::new(b.max[0], b.max[1])))
    }

    /// Where the changed package lies in the original's coordinates.
    fn placement(&self) -> Transform {
        self.compared.as_ref().map_or(Transform::IDENTITY, |c| c.c.placements[c.c.used])
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let pal = theme::palette(app.prefs.dark);
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.canvas))
        .show(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            // A fitted board stays fitted when the window or a panel changes size.
            if app.whole && app.fit == 0 && app.canvas.size() != rect.size() {
                app.fit = 1;
            }
            app.canvas = rect;
            let comparing = app.tab == Tab::Compare;
            if app.docs.iter().all(Option::is_none) || comparing && app.docs.iter().any(Option::is_none) {
                welcome(app, ui, rect, &pal);
                return;
            }
            if app.fit > 0 {
                app.fit -= 1;
                ui.ctx().request_repaint();
                let d = if comparing { app.docs[0].as_ref() } else { app.doc() };
                if let Some(b) = d.and_then(Doc::extent) {
                    app.look_at(&b);
                    app.whole = true;
                }
            }
            let resp = ui.allocate_rect(rect, Sense::click_and_drag());
            let split = comparing && app.mode == Mode::SideBySide;
            let half = rect.width() / 2.0;
            let panes = app.panes();
            let views: Vec<Rect> = if !panes.is_empty() {
                panes.iter().map(|p| p.1).collect()
            } else if split {
                vec![rect.with_max_x(rect.left() + half - 1.0), rect.with_min_x(rect.left() + half + 1.0)]
            } else {
                vec![rect]
            };
            let pointer = ui.input(|i| i.pointer.latest_pos()).filter(|q| rect.contains(*q));
            let view = *views.iter().find(|v| pointer.is_some_and(|q| v.contains(q))).unwrap_or(&views[0]);
            navigate(app, ui, &resp, view, rect);
            let over = resp.hovered() || resp.dragged();
            app.hover = pointer.filter(|_| over).map(|q| app.to_board(view, q));
            app.pane = None;
            if !panes.is_empty() {
                app.pane = panes.iter().find(|p| pointer.is_some_and(|q| p.1.contains(q))).map(|p| p.0);
                // Nothing lies in the gaps.
                app.hover = app.hover.filter(|_| app.pane.is_some());
            }

            for v in &views {
                grid(app, ui, *v, &pal);
            }
            if comparing {
                compare_scene(app, ui, rect, &views, &pal);
                crate::parts::draw_changes(app, ui, &views);
                legend(app, ui, rect, &pal);
            } else if panes.is_empty() {
                if app.finished {
                    finished_scene(app, ui, rect, &pal);
                } else {
                    view_scene(app, ui, rect, None, 0, &pal);
                }
                crate::parts::draw(app, ui, rect, None, &pal);
                crate::commands::draw(app, ui, rect, None, &pal);
            } else {
                for (k, (layer, v)) in panes.iter().enumerate() {
                    view_scene(app, ui, *v, Some(*layer), k as u32, &pal);
                    crate::parts::draw(app, ui, *v, Some(*layer), &pal);
                    crate::commands::draw(app, ui, *v, Some(*layer), &pal);
                    pane_frame(app, ui, *v, *layer, &pal);
                }
                if let Some(i) = app.pane.filter(|_| resp.double_clicked() && !app.measuring) {
                    // Continue with this layer on top in the normal view.
                    app.set_multi(false);
                    if let Some(d) = app.doc_mut() {
                        d.active = Some(i);
                    }
                    return;
                }
            }
            scale(app, ui, *views.last().unwrap_or(&rect), &pal);
            tools(app, ui, &resp, view, &views, &pal);
        });
}

/// Equal panes, arranged so that a board of the given size appears as large as possible. When
/// that leaves a choice, the panes themselves are, so that no place stays empty needlessly.
pub fn tile(rect: Rect, n: usize, board: [f64; 2]) -> Vec<Rect> {
    const GAP: f32 = 2.0;
    let size = |cols: usize| {
        let rows = n.div_ceil(cols);
        let one = |all: f32, n: usize| ((all - GAP * (n - 1) as f32) / n as f32).max(1.0);
        vec2(one(rect.width(), cols), one(rect.height(), rows))
    };
    let zoom = |cols: &usize| {
        let s = size(*cols);
        (s.x as f64 / board[0]).min(s.y as f64 / board[1])
    };
    let area = |cols: &usize| size(*cols).x * size(*cols).y;
    let best = (1..=n).max_by(|a, b| zoom(a).total_cmp(&zoom(b)).then(area(a).total_cmp(&area(b))));
    let Some(cols) = best else { return Vec::new() };
    let s = size(cols);
    let at = |i: usize| rect.min + vec2((i % cols) as f32 * (s.x + GAP), (i / cols) as f32 * (s.y + GAP));
    (0..n).map(|i| Rect::from_min_size(at(i), s)).collect()
}

/// Border and name of a pane, and the pointer's place in the others.
fn pane_frame(app: &App, ui: &Ui, view: Rect, layer: usize, pal: &Palette) {
    let Some(d) = app.doc() else { return };
    let p = ui.painter().with_clip_rect(view.expand(2.0));
    p.rect_stroke(view, 0, Stroke::new(2.0, pal.card_stroke), StrokeKind::Outside);
    let p = p.with_clip_rect(view);
    let g = p.layout_no_wrap(d.title(layer), FontId::proportional(13.0), pal.icon);
    let r = Rect::from_min_size(view.min + vec2(8.0, 8.0), g.size() + vec2(35.0, 8.0));
    let edge = if d.active == Some(layer) { theme::ACCENT } else { pal.card_stroke };
    p.rect(r, 4, pal.card.gamma_multiply(0.93), Stroke::new(1.0, edge), StrokeKind::Inside);
    let swatch = Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), vec2(12.0, 12.0));
    p.rect_filled(swatch, 2, doc::color(&d.pkg.layers[layer].role, app.prefs.dark));
    p.galley(r.min + vec2(27.0, 4.0), g, pal.icon);
    if let Some(q) = app.hover.filter(|_| app.pane != Some(layer)) {
        p.circle_stroke(app.to_screen(view, q), 5.0, Stroke::new(1.0, theme::ACCENT));
    }
}

/// Something takes a moment.
fn waiting(ui: &Ui, rect: Rect, text: &str, pal: &Palette) {
    let p = ui.painter().with_clip_rect(rect);
    p.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(17.0), pal.icon);
    let at = rect.center() + vec2(0.0, 40.0);
    egui::Spinner::new().paint_at(ui, Rect::from_center_size(at, vec2(26.0, 26.0)));
}

fn welcome(app: &mut App, ui: &mut Ui, rect: Rect, pal: &Palette) {
    const WIDTH: f32 = 440.0;
    const ROW: f32 = 38.0;
    let ctx = ui.ctx().clone();
    let second = app.tab == Tab::Compare && app.docs[0].is_some();
    let busy = app.busy();
    // The big icon and the name take more room.
    let top = if second { 190.0 } else { 364.0 };
    // What is open already is no choice for comparing with it.
    let open = |v: &Vec<_>| app.docs.iter().flatten().any(|d| d.paths == *v);
    let mut recent: Vec<(usize, (String, String))> =
        app.prefs.recent.iter().enumerate().filter(|r| !open(r.1)).map(|(i, v)| (i, crate::app::describe_paths(v))).collect();
    recent.truncate(if busy.is_some() { 0 } else { ((rect.height() - 90.0 - top) / ROW).max(0.0) as usize });
    let height = top + if recent.is_empty() { 0.0 } else { 44.0 + recent.len() as f32 * ROW };
    let (mut run, mut chosen, mut forget) = (None, None, false);
    let column = Rect::from_center_size(rect.center(), vec2(WIDTH, height)).translate(vec2(0.0, -rect.height() * 0.03));
    ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
        ui.vertical_centered(|ui| {
            if second {
                let (r, _) = ui.allocate_exact_size(vec2(60.0, 60.0), Sense::hover());
                icons::paint_accent(ui.painter(), Icon::Board, false, r, pal.muted, pal.tone(Icon::Board.hue()));
                ui.add_space(8.0);
            } else {
                crate::intro::show(&mut app.intro, ui, pal);
                ui.add_space(16.0);
            }
            if let Some((text, share)) = busy {
                ui.label(egui::RichText::new(text).size(17.0));
                ui.add_space(8.0);
                ui.add(egui::ProgressBar::new(share.unwrap_or(0.0)).desired_width(260.0));
                return;
            }
            let (title, text) = if second {
                ("Now open the changed package", "For example the one the manufacturer sent back")
            } else {
                ("Open a manufacturing package", "Drop a zip, a folder or single gerber, drill, BOM and placement files here")
            };
            ui.label(egui::RichText::new(title).font(theme::strong(if second { 20.0 } else { 16.0 })).color(ui.visuals().strong_text_color()));
            ui.add_space(1.0);
            ui.label(egui::RichText::new(text).size(12.5).color(pal.muted));
            ui.add_space(12.0);
            let files = if second { Action::OpenChanged } else { Action::Open };
            let folder = if second { Action::OpenChangedFolder } else { Action::OpenFolder };
            // One panel asks for both on a Mac.
            let buttons: &[(Action, &str)] = if MAC { &[(files, "Open…")] } else { &[(files, "Open files"), (folder, "Open folder")] };
            let w = 116.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.add_space((WIDTH - buttons.len() as f32 * (w + 8.0) + 8.0) / 2.0);
                for (a, name) in buttons {
                    let key = app.keyboard.label(a.info().2);
                    let r = ui.add_sized([w, 28.0], egui::Button::new(*name));
                    if if key.is_empty() { r } else { r.on_hover_text(key) }.clicked() {
                        run = Some(*a);
                    }
                }
            });
            if recent.is_empty() {
                return;
            }
            ui.add_space(22.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new("Recent").font(theme::strong(12.5)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let clear = egui::Button::new(egui::RichText::new("Clear").size(12.0).color(pal.muted)).frame(false);
                    forget = ui.add(clear).on_hover_text("Empty this list").clicked();
                });
            });
            for (i, (name, place)) in recent {
                let (r, resp) = ui.allocate_exact_size(vec2(WIDTH, ROW), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                if resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(r, 5, pal.hover);
                }
                let line = |text: &str, size: f32, c: Color32, y: f32| {
                    let g = crate::panels::elided(ui, text, size, c, WIDTH - 16.0);
                    ui.painter().galley(r.min + vec2(8.0, y), g, c);
                };
                line(&name, 13.0, ui.visuals().strong_text_color(), 3.0);
                line(&place, 11.5, pal.muted, 19.5);
                if resp.clicked() {
                    chosen = Some(i);
                }
            }
        });
    });
    if !second && app.busy().is_none() {
        let below = Rect::from_min_size(column.left_bottom() + vec2(0.0, 12.0), vec2(WIDTH, 22.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(below), |ui| {
            ui.vertical_centered(|ui| {
                let text = egui::RichText::new("Play the animation at start").color(pal.muted);
                if ui.checkbox(&mut app.prefs.intro, text).changed() && !app.prefs.intro {
                    app.intro = crate::intro::Intro::new(false);
                }
            });
        });
    }
    if let Some(a) = run {
        app.run(a, &ctx);
    }
    if let Some(i) = chosen {
        app.open_recent(i, &ctx);
    }
    if forget {
        app.prefs.recent.clear();
    }
}

/// While files are held over the window: what happens when they are let go.
pub fn drop_hint(app: &App, ctx: &egui::Context) {
    let files: Vec<_> = ctx.input(|i| i.raw.hovered_files.iter().filter_map(|f| f.path.clone()).collect());
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    // Two archives take both places, whatever is open.
    let two = crate::app::packages(files.clone()).len() == 2;
    let text = match app.target(&files) {
        (_, true) => "Add to the open package",
        _ if two && app.docs.iter().any(Option::is_some) => "Open these two instead and compare them",
        _ if two => "Compare these two packages",
        (0, _) if app.docs[0].is_some() => "Open instead of the original package",
        (0, _) => "Open the package",
        _ if app.docs[1].is_some() => "Open instead of the changed package",
        _ => "Compare with the open package",
    };
    let pal = theme::palette(app.prefs.dark);
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop")));
    let r = app.canvas.shrink(8.0);
    p.rect(r, 10, pal.canvas.gamma_multiply(0.85), Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
    p.rect_filled(r, 10, theme::ACCENT.gamma_multiply(0.10));
    icons::paint_accent(&p, Icon::Import, false, Rect::from_center_size(r.center() - vec2(0.0, 34.0), vec2(44.0, 44.0)), pal.icon, theme::ACCENT);
    p.text(r.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, text, theme::strong(17.0), pal.icon);
}

fn navigate(app: &mut App, ui: &Ui, resp: &egui::Response, view: Rect, rect: Rect) {
    let line = rect.left() + app.swipe * rect.width();
    let swiping = app.tab == Tab::Compare && app.mode == Mode::Swipe;
    let near = |q: Pos2| swiping && (q.x - line).abs() < 8.0;
    let id = ui.scope_id().with("swipe");
    if resp.drag_started() {
        let on = ui.input(|i| i.pointer.press_origin()).is_some_and(near);
        ui.data_mut(|d| d.insert_temp(id, on));
    }
    let on_line = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if resp.dragged() && on_line {
        if let Some(q) = resp.interact_pointer_pos() {
            app.swipe = ((q.x - rect.left()) / rect.width()).clamp(0.02, 0.98);
        }
    } else if resp.dragged() {
        app.pan(resp.drag_delta());
    }
    if resp.hovered() {
        let q = ui.input(|i| i.pointer.hover_pos());
        // With Ctrl or ⌘ held, egui reports scrolling as zooming.
        let (scroll, pinch, source) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.scroll_source()));
        if let Some(s) = source {
            use egui::MouseWheelSource::{Momentum, Trackpad};
            app.trackpad = matches!(s, Trackpad | Momentum);
        }
        // Two fingers move the board like everywhere else on a trackpad, a wheel zooms.
        let moves = app.trackpad && !app.prefs.scroll_zooms;
        app.pan(if moves { scroll } else { vec2(scroll.x, 0.0) });
        let by = if moves { 1.0 } else { (scroll.y as f64 / 240.0).exp() } * pinch as f64;
        let by = by.powf(app.prefs.zoom_speed);
        if let Some(q) = q.filter(|_| by != 1.0) {
            app.whole = false;
            // Keep the point under the pointer in place.
            let before = app.to_board(view, q);
            app.camera.zoom = (app.camera.zoom * by).clamp(MIN_ZOOM, MAX_ZOOM);
            let after = app.to_board(view, q);
            app.camera.centre[0] += before.x as f64 - after.x as f64;
            app.camera.centre[1] += before.y as f64 - after.y as f64;
        }
        let icon = if q.is_some_and(near) {
            CursorIcon::ResizeHorizontal
        } else if app.measuring {
            CursorIcon::Crosshair
        } else if resp.dragged() {
            CursorIcon::Grabbing
        } else {
            CursorIcon::Default
        };
        ui.ctx().set_cursor_icon(icon);
    }
    for c in &mut app.camera.centre {
        *c = c.clamp(-(fab_geom::MAX_NM as f64), fab_geom::MAX_NM as f64);
    }
}

fn grid(app: &App, ui: &Ui, view: Rect, pal: &Palette) {
    let p = ui.painter().with_clip_rect(view);
    let step = theme::nice_step(view.width() as f64 / app.camera.zoom, view.width() as f64 / 90.0);
    let nm = step * NM_PER_MM;
    for axis in 0..2 {
        let span = if axis == 0 { view.width() } else { view.height() } as f64 / app.camera.zoom * NM_PER_MM;
        let first = ((app.camera.centre[axis] - span / 2.0) / nm).ceil() as i64;
        let last = ((app.camera.centre[axis] + span / 2.0) / nm).floor() as i64;
        for k in first..=last.min(first + 400) {
            let v = (k as f64 * nm) as i32;
            let s = Stroke::new(1.0, if k == 0 { pal.grid_strong } else { pal.grid });
            if axis == 0 {
                p.vline(app.to_screen(view, Pt::new(v, 0)).x, view.y_range(), s);
            } else {
                p.hline(view.x_range(), app.to_screen(view, Pt::new(0, v)).y, s);
            }
        }
    }
}

/// A length to compare with, bottom right.
fn scale(app: &App, ui: &Ui, view: Rect, pal: &Palette) {
    let unit = if app.prefs.mils { 0.0254 } else { 1.0 };
    let step = theme::nice_step(110.0 / app.camera.zoom / unit, 1.0);
    let width = (step * unit * app.camera.zoom) as f32;
    let short = |v: f64, unit: &str| format!("{} {unit}", (v * 1e6).round() / 1e6);
    let text = match (app.prefs.mils, step) {
        (true, s) if s >= 1000.0 => short(s / 1000.0, "in"),
        (true, s) => short(s, "mil"),
        (false, s) if s < 0.1 => short(s * 1000.0, "µm"),
        (false, s) => short(s, "mm"),
    };
    let p = ui.painter().with_clip_rect(view);
    let g = p.layout_no_wrap(text, FontId::proportional(11.5), pal.icon);
    let size = vec2(width.max(g.size().x) + 16.0, 27.0);
    let r = Align2::RIGHT_BOTTOM.anchor_size(view.max - vec2(8.0, 8.0), size);
    p.rect_filled(r, 4, pal.canvas.gamma_multiply(0.8));
    p.galley(pos2(r.center().x - g.size().x / 2.0, r.top() + 2.0), g, pal.icon);
    let (y, s) = (r.bottom() - 6.0, Stroke::new(1.0, pal.icon));
    let x = r.center().x - width / 2.0..=r.center().x + width / 2.0;
    p.vline(*x.start(), y - 4.0..=y, s);
    p.vline(*x.end(), y - 4.0..=y, s);
    p.hline(x, y, s);
}

fn finished_scene(app: &App, ui: &Ui, rect: Rect, pal: &Palette) {
    let Some(d) = app.doc() else { return };
    let Some(all) = d.look.get() else { return waiting(ui, rect, "Making the board", pal) };
    let face = all.face(app.facing());
    let mask = &look::MASKS[app.prefs.mask];
    let picked = app.picked.iter().filter(|q| q.which == app.which).flat_map(|q| &q.meshes);
    let picked = picked.filter(|m| app.drawn(d, None, m.0)).map(|(_, class, mesh)| {
        // A zone is nearly the whole board, which should still be seen.
        let c = Color32::from_rgb(96, 208, 255);
        (mesh.clone(), if *class == ZONES { c.gamma_multiply(0.4) } else { c })
    });
    let parts = [
        (face.board.clone(), look::LAMINATE),
        (face.mask.clone(), mask.base),
        (face.covered.clone(), mask.raised),
        (face.plated.clone(), if app.prefs.tin { look::TIN } else { look::GOLD }),
    ];
    let parts = parts.into_iter().chain(picked).chain([(face.print.clone(), mask.print)]);
    let draw = |(mesh, color)| Draw { mesh, color, fill: Fill::Solid, place: Transform::IDENTITY, clip: rect };
    let draws = parts.map(draw).collect();
    Scene { rect, camera: app.camera, draws, slot: 0 }.show(&ui.painter().with_clip_rect(rect));
}

fn view_scene(app: &App, ui: &Ui, rect: Rect, pane: Option<usize>, slot: u32, pal: &Palette) {
    let Some(d) = app.doc() else { return };
    let dark = app.prefs.dark;
    let mut order = d.layers();
    order.retain(|i| d.drawn(pane, *i));
    // In the multiview the selected layer has a pane of its own instead of the top place.
    let active = d.active.filter(|_| pane.is_none());
    // The nearest side is drawn last; outline and drills stay above everything.
    let front = |r: &Role| *r == Role::Outline || r.is_drill() || *r == Role::Rout;
    order.sort_by_key(|i| {
        let r = &d.pkg.layers[*i].role;
        let at = r.order();
        let depth = if app.camera.flip { (at.0 as i64, at.1 as i64) } else { (-(at.0 as i64), -(at.1 as i64)) };
        (active == Some(*i), front(r), depth)
    });
    let see = |percent: f32| 1.0 - percent.clamp(0.0, 100.0) / 100.0;
    let picked: Vec<(usize, Arc<Mesh>)> = app.picked.iter().filter(|q| q.which == app.which).flat_map(|q| &q.meshes)
        .filter(|m| d.drawn(pane, m.0)).map(|m| (m.1, m.2.clone())).collect();
    let copper = d.copper.get().filter(|_| app.xray);
    let mut draws: Vec<Draw> = order
        .iter()
        .flat_map(|&i| {
            let mut c = doc::color(&d.pkg.layers[i].role, dark);
            // Step back while something is highlighted.
            let faded = !picked.is_empty() || active.is_some_and(|a| a != i);
            c = mix(c, pal.canvas, if faded { 0.62 } else { 0.0 });
            let draw = |mesh: &Arc<Mesh>, alpha: f32| Draw {
                mesh: mesh.clone(),
                color: c.gamma_multiply(alpha),
                fill: Fill::Solid,
                place: Transform::IDENTITY,
                clip: rect,
            };
            match copper.and_then(|c| c.layers.get(&i)) {
                Some(p) => [ZONES, TRACKS, PADS]
                    .into_iter()
                    .map(|k| draw(&p.meshes[k], see(app.prefs.xray[k]) * see(d.transparency[i].unwrap_or(0.0))))
                    .filter(|d| d.color.a() > 0)
                    .collect::<Vec<_>>(),
                None => vec![draw(&d.meshes[i], see(d.transparency[i].unwrap_or(app.prefs.transparency)))],
            }
        })
        .collect();
    for (class, mesh) in picked {
        let color = if dark { Color32::from_rgb(255, 226, 90) } else { Color32::from_rgb(214, 120, 0) };
        // A highlighted zone must not cover everything either.
        let color = if app.xray && class == ZONES { color.gamma_multiply(see(app.prefs.xray[ZONES])) } else { color };
        draws.push(Draw { mesh, color, fill: Fill::Solid, place: Transform::IDENTITY, clip: rect });
    }
    Scene { rect, camera: app.camera, draws, slot }.show(&ui.painter().with_clip_rect(rect));
}

/// Text on a small card.
fn tag(p: &egui::Painter, pal: &Palette, at: Pos2, align: Align2, text: &str) {
    let g = p.layout_no_wrap(text.to_string(), FontId::proportional(13.0), pal.icon);
    let r = align.anchor_size(at, g.size() + vec2(16.0, 8.0));
    p.rect(r, 4, pal.card.gamma_multiply(0.93), Stroke::new(1.0, pal.card_stroke), StrokeKind::Inside);
    p.galley(r.min + vec2(8.0, 4.0), g, pal.icon);
}

fn compare_scene(app: &mut App, ui: &Ui, rect: Rect, views: &[Rect], pal: &Palette) {
    let [Some(old), Some(new)] = &app.docs else { return };
    let painter = ui.painter().with_clip_rect(rect);
    let Some(c) = &app.compared else {
        if let Some((text, _)) = app.busy() {
            waiting(ui, rect, &text, pal);
        }
        return;
    };
    let Some(l) = c.c.layers.get(app.pair) else {
        let text = "No gerbers to show. The changes in the parts are listed on the right";
        painter.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(15.0), pal.muted);
        return;
    };
    let dark = app.prefs.dark;
    let place = app.placement();
    let one = |d: &Doc, i: usize, color: Color32, fill, place, clip| Draw {
        mesh: d.meshes[i].clone(),
        color,
        fill,
        place,
        clip,
    };
    let holes = |out: &mut Vec<Draw>, which: usize, clip: Rect| {
        let (d, t) = if which == 0 { (old, Transform::IDENTITY) } else { (new, place) };
        for i in d.layers() {
            if d.pkg.layers[i].role.is_drill() {
                let c = doc::color(&d.pkg.layers[i].role, dark);
                out.push(one(d, i, mix(c, pal.canvas, 0.25).gamma_multiply(0.85), Fill::Solid, t, clip));
            }
        }
    };
    let side = |out: &mut Vec<Draw>, which: usize, clip: Rect| {
        let (d, i, t) = if which == 0 { (old, l.old, Transform::IDENTITY) } else { (new, l.new, place) };
        if let Some(i) = i {
            out.push(one(d, i, doc::color(&l.role, dark).gamma_multiply(0.9), Fill::Solid, t, clip));
        }
        if app.holes {
            holes(out, which, clip);
        }
    };
    let tag = |at: Pos2, align: Align2, text: &str| tag(&painter, pal, at, align, text);
    let (tl, tr) = (Align2::LEFT_TOP, Align2::RIGHT_TOP);
    let camera = app.camera;
    match app.mode {
        Mode::Differences => {
            let grey = mix(pal.icon, pal.canvas, 0.58);
            let mut draws = Vec::new();
            match (l.old, l.new) {
                (_, Some(i)) if l.old.is_some() => draws.push(one(new, i, grey, Fill::Solid, place, rect)),
                (None, Some(i)) => draws.push(one(new, i, ADDED, Fill::Added, place, rect)),
                (Some(i), _) => draws.push(one(old, i, REMOVED, Fill::Removed, Transform::IDENTITY, rect)),
                _ => {}
            }
            if app.holes {
                // Enlarged holes show a green rim, lost ones are red.
                let looks = [
                    (mix(pal.icon, pal.canvas, 0.2), Fill::Solid),
                    (REMOVED, Fill::Removed),
                    (ADDED, Fill::Added),
                ];
                for (mesh, (color, fill)) in c.holes.iter().zip(looks) {
                    draws.push(Draw { mesh: mesh.clone(), color, fill, place: Transform::IDENTITY, clip: rect });
                }
            }
            for (m, color, fill) in [(0, REMOVED, Fill::Removed), (1, ADDED, Fill::Added)] {
                let mesh = c.meshes[app.pair][m].clone();
                draws.push(Draw { mesh, color, fill, place: Transform::IDENTITY, clip: rect });
            }
            Scene { rect, camera, draws, slot: 0 }.show(&painter);
        }
        Mode::Swipe => {
            let x = rect.left() + app.swipe * rect.width();
            let mut draws = Vec::new();
            side(&mut draws, 0, rect.with_max_x(x));
            side(&mut draws, 1, rect.with_min_x(x));
            Scene { rect, camera, draws, slot: 0 }.show(&painter);
            painter.vline(x, rect.y_range(), Stroke::new(2.0, theme::ACCENT));
            let knob = Rect::from_center_size(pos2(x, rect.center().y), vec2(10.0, 44.0));
            painter.rect_filled(knob, 5, theme::ACCENT);
            tag(pos2(x - 10.0, rect.top() + 10.0), tr, "Original");
            tag(pos2(x + 10.0, rect.top() + 10.0), tl, "Changed");
        }
        Mode::SideBySide => {
            for (which, v) in views.iter().enumerate() {
                let mut draws = Vec::new();
                side(&mut draws, which, *v);
                Scene { rect: *v, camera, draws, slot: which as u32 }.show(&painter);
                tag(v.min + vec2(10.0, 10.0), tl, ["Original", "Changed"][which]);
            }
            painter.vline(rect.center().x, rect.y_range(), Stroke::new(2.0, pal.card_stroke));
            // The same spot in the other half.
            if let Some(q) = app.hover {
                for v in views {
                    let s = app.to_screen(*v, q);
                    if v.contains(s) {
                        painter.circle_stroke(s, 5.0, Stroke::new(1.0, theme::ACCENT));
                    }
                }
            }
        }
        Mode::Blink => {
            let t = ui.input(|i| i.time);
            const TIME: f64 = 0.7;
            let which = (t / TIME) as usize % 2;
            let mut draws = Vec::new();
            side(&mut draws, which, rect);
            Scene { rect, camera, draws, slot: 0 }.show(&painter);
            tag(rect.min + vec2(10.0, 10.0), tl, ["Original", "Changed"][which]);
            // Nothing changes before the next turn; a little later, so that it has come.
            ui.ctx().request_repaint_after_secs((TIME - t % TIME) as f32 + 0.005);
        }
    }

    // Rings around the selected change, so a speck can be found.
    if let Some(x) = app.change.and_then(|i| c.c.changes.get(i)) {
        let level = crate::panels::level_color(x.level);
        for v in views {
            let p = painter.with_clip_rect(*v);
            for b in x.at.iter().take(3000) {
                let r = app.screen_box(*v, b).expand(5.0);
                let r = Rect::from_center_size(r.center(), r.size().max(vec2(14.0, 14.0)));
                if r.intersects(*v) {
                    p.rect_stroke(r, if x.topic == Topic::Drills { 255 } else { 4 }, Stroke::new(1.6, level), StrokeKind::Outside);
                }
            }
        }
    }
}

/// What the colours mean, and whether the layer is missing in one package. Drawn last, above the markers.
fn legend(app: &App, ui: &Ui, rect: Rect, pal: &Palette) {
    let Some(l) = app.compared.as_ref().and_then(|c| c.c.layers.get(app.pair)) else { return };
    let painter = ui.painter().with_clip_rect(rect);
    if app.mode == Mode::Differences {
        // Legend, bottom left.
        let entries = [("Unchanged", mix(pal.icon, pal.canvas, 0.58), 0), ("Removed", REMOVED, 1), ("Added", ADDED, 2)];
        let mut x = rect.left() + 12.0;
        let y = rect.bottom() - 18.0;
        let back = Rect::from_min_max(pos2(rect.left() + 4.0, y - 12.0), pos2(rect.left() + 262.0, y + 12.0));
        painter.rect_filled(back, 4, pal.canvas.gamma_multiply(0.85));
        for (name, color, stripes) in entries {
            let r = Rect::from_center_size(pos2(x + 7.0, y), vec2(14.0, 12.0));
            let p = painter.with_clip_rect(r);
            p.rect_filled(r, 0, if stripes == 0 { color } else { color.gamma_multiply(0.45) });
            for k in 0..5 {
                let o = k as f32 * 6.0;
                let (a, b) = match stripes {
                    1 => (pos2(r.left() + o - 12.0, r.top()), pos2(r.left() + o, r.bottom())),
                    2 => (pos2(r.left() + o, r.top()), pos2(r.left() + o - 12.0, r.bottom())),
                    _ => break,
                };
                p.line_segment([a, b], Stroke::new(2.5, color));
            }
            let t = painter.text(pos2(x + 20.0, y), Align2::LEFT_CENTER, name, FontId::proportional(12.0), pal.icon);
            x = t.right() + 16.0;
        }
    }
    if l.old.is_none() || l.new.is_none() {
        let which = if l.old.is_none() { "original" } else { "changed" };
        let text = format!("{} is not in the {which} package", l.role.label());
        tag(&painter, pal, pos2(rect.center().x, rect.bottom() - 12.0), Align2::CENTER_BOTTOM, &text);
    }
}

fn tools(app: &mut App, ui: &Ui, resp: &egui::Response, view: Rect, views: &[Rect], pal: &Palette) {
    let p = ui.painter().with_clip_rect(view);
    if app.measuring {
        let free = ui.input(|i| i.modifiers.alt);
        let point = app.hover.map(|q| {
            if free {
                return q;
            }
            let reach = 9.0 / app.camera.zoom * NM_PER_MM;
            snap(app, view, q, reach).unwrap_or(q)
        });
        if let (true, Some(q)) = (resp.clicked(), point) {
            if app.measured.len() >= 2 {
                app.measured.clear();
            }
            app.measured.push(q);
        }
        let line = Stroke::new(1.5, theme::WARN);
        let end = app.measured.get(1).copied().or(point);
        // The same place in every pane, the numbers only where the pointer is.
        for v in views {
            let p = ui.painter().with_clip_rect(*v);
            let dot = |q: Pt| p.circle(app.to_screen(*v, q), 3.5, pal.canvas, line);
            if let Some(q) = point.filter(|_| app.measured.len() != 2) {
                dot(q);
            }
            if let (Some(a), Some(b)) = (app.measured.first().copied(), end) {
                p.line_segment([app.to_screen(*v, a), app.to_screen(*v, b)], line);
                dot(a);
                dot(b);
            }
        }
        if let (Some(a), Some(b)) = (app.measured.first().copied(), end) {
            let (dx, dy) = ((b.x as f64 - a.x as f64) / NM_PER_MM, (b.y as f64 - a.y as f64) / NM_PER_MM);
            let text = format!(
                "{}\nΔx {}   Δy {}",
                app.length(dx.hypot(dy)),
                app.length(dx.abs()),
                app.length(dy.abs())
            );
            let g = p.layout_no_wrap(text, FontId::proportional(13.0), pal.icon);
            let mid = app.to_screen(view, a).lerp(app.to_screen(view, b), 0.5);
            let mut r = Rect::from_min_size(mid + vec2(12.0, 12.0), g.size() + vec2(14.0, 8.0));
            let inner = view.shrink(6.0);
            r = r.translate(vec2((inner.right() - r.right()).min(0.0), (inner.bottom() - r.bottom()).min(0.0)));
            r = r.translate(vec2((inner.left() - r.left()).max(0.0), (inner.top() - r.top()).max(0.0)));
            p.rect(r, 4, pal.card, Stroke::new(1.0, pal.card_stroke), StrokeKind::Inside);
            p.galley(r.min + vec2(7.0, 4.0), g, pal.icon);
        }
        return;
    }
    if !resp.clicked() {
        return;
    }
    let Some(q) = app.hover else { return };
    if app.tab == Tab::Compare {
        // Clicking a change on the board selects it in the list.
        let reach = (7.0 / app.camera.zoom * NM_PER_MM) as i32;
        let hit = app.compared.as_ref().and_then(|c| {
            app.listed()
                .into_iter()
                .filter(|i| {
                    let x = &c.c.changes[*i];
                    let here = x.layer == Some(app.pair) || app.holes && x.topic == Topic::Drills;
                    here && x.at.iter().any(|b| {
                        let mut b = *b;
                        for i in 0..2 {
                            b.min[i] = b.min[i].saturating_sub(reach);
                            b.max[i] = b.max[i].saturating_add(reach);
                        }
                        b.contains(q)
                    })
                })
                // The smallest one: a large change may surround it.
                .min_by(|a, b| {
                    let size = |i: &usize| {
                        let hit = c.c.changes[*i].at.iter().map(|b| b.size_mm()).map(|s| s[0] * s[1]);
                        hit.fold(f64::INFINITY, f64::min)
                    };
                    size(a).total_cmp(&size(b))
                })
        });
        app.change = hit;
        app.scroll_to_change = hit.is_some();
        return;
    }
    let which = app.which;
    let part = app.doc().and_then(|d| {
        let pin = object_under(app, d, q).and_then(|(l, o)| {
            let art = &d.pkg.layers[l].art;
            art.objects[o].pin.map(|i| art.pins[i as usize].split(" pin ").next().unwrap_or("").to_string())
        });
        let reach = 10.0 / app.camera.zoom * NM_PER_MM;
        let far = |a: Pt| (a.x as f64 - q.x as f64).hypot(a.y as f64 - q.y as f64);
        let near = || {
            let v = d.parts.rows.iter().filter(|_| app.prefs.markers).filter_map(|r| Some((far(r.at?), &r.name)));
            v.filter(|v| v.0 < reach).min_by(|a, b| a.0.total_cmp(&b.0)).map(|v| v.1.clone())
        };
        // Between the pads, while it is about parts. Copper below is selected as well.
        let inside = || {
            let parts = app.prefs.markers || app.prefs.parts;
            let v = d.parts.rows.iter().filter(|r| parts && r.covers(q) && crate::parts::seen(app, d, app.pane, r));
            let size = |r: &&crate::parts::Row| r.pads.map_or(f64::MAX, |b| b.size_mm()[0] * b.size_mm()[1]);
            v.min_by(|a, b| size(a).total_cmp(&size(b))).map(|r| r.name.clone())
        };
        pin.or_else(near).or_else(inside).filter(|n| d.parts.find(n).is_some())
    });
    app.scroll_to_part = part.is_some();
    app.part = part;
    app.picked = app.doc().and_then(|d| {
        let (layer, object) = object_under(app, d, q)?;
        let l = &d.pkg.layers[layer];
        let o = &l.art.objects[object];
        let copper = d.copper.get();
        let mut net = copper.and_then(|c| c.layers.get(&layer)).map(|p| p.net[object]).filter(|n| *n != NO_NET);
        if let (Some(c), true) = (copper, matches!(l.role, Role::Drill { plated, .. } if plated != Some(false))) {
            // A hole belongs to the net of the pad around it.
            let at = fab_diff::align::centre(&o.bbox);
            net = c.layers.iter().find_map(|(i, p)| {
                let art = &d.pkg.layers[*i].art;
                let pad = art.object_at(at)?;
                let k = art.objects.iter().position(|x| std::ptr::eq(x, pad))?;
                Some(p.net[k]).filter(|n| *n != NO_NET)
            });
        }
        let meshes = match (copper, net) {
            (Some(c), Some(n)) => c.highlight(&d.pkg, n),
            _ => vec![(layer, PADS, Mesh::new(&fab_geom::union(&o.contours)))],
        };
        Some(Picked { which, object: Some((layer, object)), net, meshes })
    });
    app.scroll_to_net = true;
    // Details and transparency follow the pane clicked last.
    if let (Some(i), Some(d)) = (app.pane, app.doc_mut()) {
        d.active = Some(i);
    }
}

/// Where to measure from near `q`, on what can be seen there.
fn snap(app: &App, view: Rect, q: Pt, reach: f64) -> Option<Pt> {
    if app.tab == Tab::View {
        let d = app.doc()?;
        let shown = d.layers().into_iter().filter(|i| app.drawn(d, app.pane, *i));
        return doc::snap(shown.map(|i| &d.pkg.layers[i]), q, reach).map(|c| c.at);
    }
    let l = app.compared.as_ref()?.c.layers.get(app.pair)?;
    let line = app.canvas.left() + app.swipe * app.canvas.width();
    let seen = |which: usize| match app.mode {
        Mode::Swipe => (app.to_screen(view, q).x < line) == (which == 0),
        Mode::SideBySide => (view.left() > app.canvas.left() + 1.0) == (which == 1),
        Mode::Differences | Mode::Blink => true,
    };
    let from = |which: usize| {
        let d = app.docs[which].as_ref().filter(|_| seen(which))?;
        let (t, layer) = if which == 0 { (Transform::IDENTITY, l.old) } else { (app.placement(), l.new) };
        let holes = d.layers().into_iter().filter(|i| app.holes && d.pkg.layers[*i].role.is_drill());
        let c = doc::snap(layer.into_iter().chain(holes).map(|i| &d.pkg.layers[i]), t.undo(q), reach)?;
        Some((c.rank, t.apply(c.at)))
    };
    let best = [0, 1].into_iter().filter_map(from);
    best.min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)).map(|c| c.1)
}

/// Topmost visible object at a point, as layer and object index.
pub fn object_under(app: &App, d: &Doc, q: Pt) -> Option<(usize, usize)> {
    let mut v: Vec<usize> = d.layers().into_iter().filter(|i| app.drawn(d, app.pane, *i)).collect();
    if app.camera.flip {
        v.reverse();
    }
    let front = |i: &usize| {
        let r = &d.pkg.layers[*i].role;
        (app.pane.is_some() || app.finished || d.active != Some(*i), !r.is_drill(), *r == Role::Outline)
    };
    if let Some(c) = d.copper.get().filter(|_| app.xray && !app.finished) {
        // Looking through everything, a zone must not get in the way of a track or pad.
        let mut best: Option<(usize, usize, usize)> = None;
        for i in v {
            let (l, parts) = (&d.pkg.layers[i], c.layers.get(&i));
            let hits = l.art.objects.iter().enumerate().rev().filter(|(_, o)| o.bbox.contains(q) && fab_geom::contains(&o.contours, q));
            for (k, _) in hits.take_while(|(_, o)| o.dark) {
                let class = match parts {
                    Some(p) if app.prefs.xray[p.class[k]] >= 100.0 => continue,
                    Some(p) => p.class[k],
                    None => ZONES + 1 + (l.role == Role::Outline) as usize,
                };
                if best.is_none_or(|b| class < b.0) {
                    best = Some((class, i, k));
                }
            }
        }
        return best.map(|b| (b.1, b.2));
    }
    v.sort_by_key(front);
    v.into_iter().find_map(|i| {
        let art = &d.pkg.layers[i].art;
        let o = art.object_at(q)?;
        let at = art.objects.iter().position(|x| std::ptr::eq(x, o))?;
        Some((i, at))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Columns and rows for a number of panes.
    fn grid_of(size: egui::Vec2, n: usize, board: [f64; 2]) -> (usize, usize) {
        let v = tile(Rect::from_min_size(pos2(140.0, 80.0), size), n, board);
        assert_eq!(v.len(), n);
        let cols = v.iter().filter(|r| r.top() == v[0].top()).count();
        (cols, n.div_ceil(cols))
    }

    #[test]
    fn wide_windows_are_filled() {
        let on = |w, h, n| grid_of(vec2(w, h), n, [100.0, 80.0]);
        // Three columns show the board just as large, but leave two places empty.
        assert_eq!([on(1680.0, 742.0, 4), on(2240.0, 1000.0, 4)], [(2, 2); 2]);
        assert_eq!(on(2240.0, 700.0, 4), (4, 1));
        // And here five columns would leave four.
        assert_eq!(on(2240.0, 700.0, 6), (3, 2));
        assert_eq!([on(1680.0, 742.0, 2), on(1680.0, 742.0, 3)], [(2, 1), (3, 1)]);
    }

    #[test]
    fn a_row_never_has_more_places_than_needed() {
        for n in 1..=16 {
            for w in (200..4000).step_by(100) {
                for board in [[100.0, 80.0], [80.0, 100.0], [300.0, 20.0], [20.0, 300.0]] {
                    let (cols, rows) = grid_of(vec2(w as f32, 800.0), n, board);
                    assert!(n.div_ceil(rows) == cols, "{n} panes in {cols} x {rows}, {w} wide, {board:?}");
                }
            }
        }
    }
}
