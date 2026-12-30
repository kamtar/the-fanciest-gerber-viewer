//! Side panels, status bar and messages.

use crate::app::{Action, App, Found, MAC, Tab};
use crate::doc::{self, Doc};
use crate::gpu::Camera;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use fab_diff::report::level_name;
use fab_diff::{Level, Topic};
use fab_geom::NM_PER_MM;
use fab_import::{Layer, Object, ObjectKind, Severity};
use ribbon::{Icon, Palette, icons, theme};

pub fn level_color(l: Level) -> Color32 {
    match l {
        Level::Blocking => theme::RED,
        Level::Review => theme::WARN,
        Level::Info => theme::ACCENT,
    }
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).strong().font(theme::strong(13.0)));
}

/// Heading of the layer list in the comparison, with the steps to the layer above and below.
/// The view has them in the ribbon, next to its layers button.
fn layers_heading(app: &mut App, ui: &mut Ui, pal: &Palette) {
    let steps = [(Icon::LayerDown, Action::LayerDown, "Down"), (Icon::LayerUp, Action::LayerUp, "Up")];
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Layers").strong().font(theme::strong(13.0)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let cmds = steps.map(|(icon, a, label)| {
                let (_, tip, key) = a.info();
                (a, ribbon::Cmd::new(icon, label, tip).key(&app.keyboard.label(key)).enabled(app.enabled(a)))
            });
            // In a narrow panel only the icons stay.
            let bare = cmds.iter().map(|c| c.1.small_width(ui) + 2.0).sum::<f32>() > ui.available_width();
            for (a, c) in cmds {
                if ribbon::small(ui, pal, false, c.bare(bare)) {
                    app.run(a, ui.ctx());
                }
            }
        });
    });
}

/// Which layers are visible, as one row of small buttons.
const FILTERS: [(Icon, Action); 5] = [
    (Icon::LayerTop, Action::LayersTop),
    (Icon::LayerBottom, Action::LayersBottom),
    (Icon::Copper, Action::LayersCopper),
    (Icon::Drill, Action::LayersDrills),
    (Icon::Layers, Action::LayersAll),
];

/// Lit is what the open eyes or panes amount to, also when they were opened one by one.
fn filters(app: &mut App, ui: &mut Ui, pal: &Palette) {
    let Some(d) = app.doc() else { return };
    let layers = d.layers();
    let on = FILTERS.map(|(_, a)| {
        if app.multi {
            let v = app.filter_panes(a);
            return !v.is_empty() && v.len() == d.panes.len() && v.iter().all(|i| d.panes.contains(i));
        }
        !app.finished && !layers.is_empty() && layers.iter().all(|i| d.visible[*i] == a.filter(&d.pkg.layers[*i].role))
    });
    let cmds = FILTERS.iter().zip(on).map(|((icon, a), on)| {
        let (label, tip, key) = a.info();
        ribbon::Cmd::new(*icon, label, tip).key(&app.keyboard.label(key)).on(on)
    });
    if let Some(i) = ribbon::tiles(ui, pal, cmds.collect()) {
        app.run(FILTERS[i].1, ui.ctx());
    }
    ui.add_space(4.0);
}

fn side<'a>(ui: &Ui, left: bool, id: &'static str, size: f32) -> egui::Panel {
    let p = if left { egui::Panel::left(id) } else { egui::Panel::right(id) };
    let fill = ui.visuals().panel_fill;
    p.default_size(size)
        .size_range(180.0..=560.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(8, 4)))
}

/// One line per layer: eye, colour and name. Returns (eye clicked, name clicked, double click).
fn row(
    ui: &mut Ui,
    pal: &Palette,
    color: Color32,
    name: &str,
    right: Option<(String, Color32)>,
    // Whether it is open, and what clicking it does.
    eye: Option<(bool, &str)>,
    active: bool,
    // Drawn faintly, because nothing changed on it.
    quiet: bool,
) -> (bool, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, active, name));
    if active {
        ui.painter().rect_filled(rect, 4, theme::ACCENT.gamma_multiply(0.22));
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 4, pal.hover);
    }
    let mut x = rect.left() + 4.0;
    let mut toggled = false;
    if let Some((on, tip)) = eye {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(20.0, 20.0));
        let e = ui.interact(r, resp.id.with("eye"), Sense::click());
        toggled = e.on_hover_text(tip).clicked();
        let c = if on { pal.icon } else { pal.muted.gamma_multiply(0.5) };
        icons::paint(ui.painter(), if on { Icon::Eye } else { Icon::EyeOff }, r.shrink(3.5), c);
        x += 24.0;
    }
    let dim = (quiet || eye.is_some_and(|e| !e.0)) && !active;
    let swatch = Rect::from_min_size(pos2(x, rect.center().y - 6.0), vec2(12.0, 12.0));
    ui.painter().rect_filled(swatch, 2, if dim { color.gamma_multiply(0.35) } else { color });
    x += 19.0;
    let mut end = rect.right() - 6.0;
    if let Some((t, c)) = right {
        let r = ui.painter().text(pos2(end, rect.center().y), Align2::RIGHT_CENTER, t, FontId::proportional(12.0), c);
        end = r.left() - 6.0;
    }
    let text = if dim {
        pal.muted
    } else if eye.is_none() && !quiet {
        // A layer with changes.
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let g = elided(ui, name, 13.0, text, end - x);
    let y = rect.center().y - g.size().y / 2.0;
    ui.painter().galley(pos2(x, y), g, text);
    (toggled, resp)
}

/// One line of text, cut off with an ellipsis.
pub fn elided(ui: &Ui, s: &str, size: f32, c: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), FontId::proportional(size), c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    ui.painter().layout_job(job)
}

fn set_choice(ui: &mut Ui, d: &Doc, id: &str) -> Option<String> {
    let sets = d.pkg.sets();
    if sets.len() < 2 {
        return None;
    }
    let mut set = d.set.clone();
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width() - 8.0)
        .selected_text(&set)
        .show_ui(ui, |ui| {
            for s in &sets {
                ui.selectable_value(&mut set, s.clone(), s);
            }
        });
    (set != d.set).then_some(set)
}

pub fn view(app: &mut App, ui: &mut Ui) {
    let pal = theme::palette(app.prefs.dark);
    if app.doc().is_none() {
        return;
    }
    side(ui, true, "layers", 285.0).show(ui, |ui| {
        heading(ui, "Layers");
        filters(app, ui, &pal);
        let mut refit = false;
        let dark = app.prefs.dark;
        let multi = app.multi;
        let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
        let (mut changed, mut leave, mut touched) = (false, false, false);
        let finished = app.finished;
        let mut look = (app.camera.flip, app.prefs.mask, app.prefs.tin);
        let (mut common, mut own) = (app.prefs.transparency, app.transparency_own);
        let xray = app.xray;
        let mut classes = app.prefs.xray;
        if let Some(d) = app.doc_mut() {
            if let Some(s) = set_choice(ui, d, "set") {
                d.choose_set(s);
                refit = true;
            }
            egui::Panel::bottom("transparency")
                .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
                .show(ui, |ui| if finished {
                    finish(ui, &pal, &mut look);
                } else if xray {
                    xray_sliders(ui, &mut classes);
                } else {
                    transparency(ui, &pal, d, &mut common, &mut own);
                });
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for i in d.layers() {
                    let l = &d.pkg.layers[i];
                    let warn = l.art.notes.iter().any(|n| n.severity == Severity::Warning);
                    let mark = warn.then(|| ("!".to_string(), theme::WARN));
                    let mut name = d.title(i);
                    if name == l.name && name.chars().count() > 26 {
                        // Long file names differ at the end.
                        let tail: String = name.chars().skip(name.chars().count() - 25).collect();
                        name = format!("…{tail}");
                    }
                    let tip = l.path.clone();
                    let in_pane = multi && !d.is_guide(i);
                    let chosen = d.panes.contains(&i);
                    let on = chosen || !multi && d.active == Some(i);
                    let eye = match (in_pane, if in_pane { chosen } else { d.visible[i] }) {
                        (true, true) => (true, "Close the pane of this layer"),
                        (true, false) => (false, "Open a pane for this layer"),
                        (false, true) => (true, "Hide this layer"),
                        (false, false) => (false, "Keep this layer shown"),
                    };
                    let (toggled, r) = row(ui, &pal, doc::color(&l.role, dark), &name, mark, Some(eye), on && !finished, false);
                    touched |= toggled || r.clicked();
                    if r.clicked() && !shift {
                        d.anchor = Some(i);
                    }
                    if r.clicked() && shift && !toggled {
                        d.select_range(i, ctrl);
                        changed = multi;
                    } else if toggled && in_pane {
                        d.toggle_pane(i);
                        changed = true;
                    } else if toggled {
                        d.toggle_eye(i);
                    } else if r.clicked() && ctrl && !multi {
                        // The layer selected before belongs to the selection.
                        if d.panes.is_empty() {
                            d.panes.extend(d.active.filter(|a| *a != i));
                        }
                        d.toggle_pane(i);
                    } else if r.clicked() && multi && (ctrl || !r.double_clicked()) {
                        d.toggle_pane(i);
                        changed = true;
                    } else if r.double_clicked() {
                        if multi {
                            // The first click of the two took it out or put it in.
                            d.toggle_pane(i);
                            d.before = None;
                            leave = true;
                        } else {
                            d.panes.clear();
                        }
                        d.show_only(|_| false);
                        d.visible[i] = true;
                        d.active = Some(i);
                    } else if r.clicked() {
                        d.panes.clear();
                        d.active = if d.active == Some(i) { None } else { Some(i) };
                    }
                    let help = if multi {
                        "Click to open or close its pane, double-click to show it alone.\nShift+click to open the panes of all layers in between"
                    } else if MAC {
                        "Click to show it while selected, double-click to show it alone. The eye keeps it shown.\n⌘-click or Shift-click to select several for the multiview (V)"
                    } else {
                        "Click to show it while selected, double-click to show it alone. The eye keeps it shown.\nCtrl+click or Shift+click to select several for the multiview (V)"
                    };
                    r.on_hover_text(format!("{tip}\n{help}"));
                }
            });
        }
        app.prefs.transparency = common;
        app.transparency_own = own;
        app.prefs.xray = classes;
        (app.camera.flip, app.prefs.mask, app.prefs.tin) = look;
        if touched {
            app.leave_finished();
        }
        if leave {
            // Keep the layer that is now shown alone selected.
            let active = app.doc().and_then(|d| d.active);
            app.set_multi(false);
            if let Some(d) = app.doc_mut() {
                d.active = active;
            }
        } else if changed {
            app.panes_changed();
        }
        if refit {
            app.multi = false;
            app.fit = 3;
            app.picked = None;
            app.compare_again();
        }
    });
    // A highlight does not outlive the layer it is on.
    if app.picked.as_ref().is_some_and(|q| {
        let seen = app.on_screen();
        q.which == app.which && !q.meshes.iter().any(|m| seen.contains(&m.0))
    }) {
        app.picked = None;
    }
    side(ui, false, "details", 290.0).show(ui, |ui| {
        if app.enabled(Action::Xray) {
            // In a low window the details keep some room.
            let most = (ui.available_height() - 130.0).clamp(90.0, 600.0);
            egui::Panel::bottom("nets")
                .default_size(260.0)
                .size_range(90.0..=most)
                .resizable(true)
                .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 4)))
                .show(ui, |ui| nets(app, ui, &pal));
        }
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| details(app, ui, &pal));
    });
}

/// Side and colours of the finished board.
fn finish(ui: &mut Ui, pal: &Palette, (flip, mask, tin): &mut (bool, usize, bool)) {
    ui.label(RichText::new("Finished board").size(12.5));
    *flip = choice(ui, pal, ["Top side", "Bottom side"], *flip as usize) == 1;
    *tin = choice(ui, pal, ["Gold", "Tin"], *tin as usize) == 1;
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for (i, m) in crate::look::MASKS.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
            let name = format!("{} solder mask", m.name);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, i == *mask, &name));
            let p = ui.painter();
            p.circle(r.center(), 7.5, m.base.lerp_to_gamma(m.raised, 0.5), Stroke::new(1.0, pal.muted.gamma_multiply(0.6)));
            if i == *mask || resp.has_focus() {
                p.circle_stroke(r.center(), 10.0, Stroke::new(1.5, theme::ACCENT));
            }
            if resp.on_hover_text(name).clicked() {
                *mask = i;
            }
        }
    });
}

/// Two words of which one is chosen.
fn choice(ui: &mut Ui, pal: &Palette, names: [&str; 2], mut at: usize) -> usize {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        for (i, text) in names.into_iter().enumerate() {
            let on = at == i;
            let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(12.5), pal.muted);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x, 21.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, text));
            let c = if on || resp.hovered() || resp.has_focus() { ui.visuals().strong_text_color() } else { pal.muted };
            ui.painter().galley_with_override_text_color(pos2(r.left(), r.center().y - g.size().y / 2.0), g, c);
            if on {
                ui.painter().hline(r.x_range(), r.bottom() - 1.0, Stroke::new(2.0, theme::ACCENT));
            }
            if resp.clicked() {
                at = i;
            }
        }
    });
    at
}

fn xray_sliders(ui: &mut Ui, v: &mut [f32; 3]) {
    use crate::copper::{PADS, TRACKS, ZONES};
    ui.label(RichText::new("X-ray transparency").size(12.5));
    ui.spacing_mut().slider_width = (ui.available_width() - 112.0).max(60.0);
    for (name, k) in [("Tracks", TRACKS), ("Zones", ZONES), ("Pads", PADS)] {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(44.0, 21.0), Sense::hover());
            let c = ui.visuals().text_color();
            ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(12.5), c);
            let r = ui.add(egui::Slider::new(&mut v[k], 0.0..=100.0).step_by(5.0).fixed_decimals(0).suffix(" %"));
            r.widget_info(|| egui::WidgetInfo::slider(true, v[k] as f64, format!("{name} transparency")));
        });
    }
}

/// Text field above a list. Returns whether something was typed, and whether Enter was pressed.
pub fn filter_box(ui: &mut Ui, text: &mut String, width: f32) -> (bool, bool) {
    let r = ui.add(egui::TextEdit::singleline(text).hint_text("Filter").desired_width(width));
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if enter {
        // To go on typing.
        r.request_focus();
    }
    let typed = r.changed();
    r.on_hover_text("The only match is highlighted on the board. Enter moves the view to it");
    (typed, enter)
}

/// The entry that a filter means: the only one left, or the one with exactly this name (R1 among R1, R10 and R11).
pub fn only_match<'a, T>(filter: &str, list: &'a [T], named: impl Fn(&T, &str) -> bool) -> Option<&'a T> {
    let filter = filter.trim();
    match list {
        _ if filter.is_empty() => None,
        [one] => Some(one),
        _ => list.iter().find(|x| named(x, &filter.to_lowercase())),
    }
}

/// List of all nets below the details.
fn nets(app: &mut App, ui: &mut Ui, pal: &Palette) {
    // Hold the height, or it stays as low as it was while there was no list yet.
    ui.set_min_height(ui.available_height());
    let Some(d) = app.docs[app.which].as_ref() else { return };
    let mut filter = app.net_filter.clone();
    let (typed, enter) = ui.horizontal(|ui| {
        ui.label(RichText::new("Nets").strong().font(theme::strong(13.0)));
        filter_box(ui, &mut filter, f32::INFINITY)
    })
    .inner;
    let Some(c) = d.copper.get() else {
        ui.label(RichText::new("Following the copper…").size(12.5).color(pal.muted));
        app.net_filter = filter;
        return;
    };
    let words: Vec<String> = filter.to_lowercase().split_whitespace().map(str::to_string).collect();
    let hit = |i: &&u32| {
        let n = c.nets[**i as usize].name.to_lowercase();
        words.iter().all(|w| n.contains(w))
    };
    let list: Vec<u32> = c.order.iter().filter(hit).copied().collect();
    let on = app.picked.as_ref().filter(|q| q.which == app.which).and_then(|q| q.net);
    let height = 20.0;
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut area = egui::ScrollArea::vertical().auto_shrink([false; 2]);
    if std::mem::take(&mut app.scroll_to_net) {
        if let Some(i) = list.iter().position(|i| Some(*i) == on) {
            area = area.vertical_scroll_offset((i as f32 * height - ui.available_height() / 2.0).max(0.0));
        }
    }
    let named = |i: &u32, s: &str| c.nets[*i as usize].name.to_lowercase() == s;
    let only = only_match(&filter, &list, named).copied();
    let mut run = None;
    if enter && !words.is_empty() {
        run = only.or(list.first().copied()).map(|i| (i, true));
    }
    if list.is_empty() {
        let text = if c.order.is_empty() { "No connected copper found" } else { "No net with this name" };
        ui.label(RichText::new(text).size(12.5).color(pal.muted));
    }
    area.show_rows(ui, height, list.len(), |ui, rows| {
        for &i in &list[rows] {
            let n = &c.nets[i as usize];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, on == Some(i), &n.name));
            if on == Some(i) {
                ui.painter().rect_filled(r, 4, theme::ACCENT.gamma_multiply(0.22));
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 4, pal.hover);
            }
            let pads = if n.pads == 1 { "1 pad".into() } else { format!("{} pads", n.pads) };
            let at = pos2(r.right() - 6.0, r.center().y);
            let right = ui.painter().text(at, Align2::RIGHT_CENTER, pads, FontId::proportional(12.0), pal.muted);
            let color = ui.visuals().text_color();
            let g = elided(ui, &n.name, 13.0, color, right.left() - r.left() - 12.0);
            ui.painter().galley(pos2(r.left() + 6.0, r.center().y - g.size().y / 2.0), g, color);
            if resp.double_clicked() {
                run = Some((i, true));
            } else if resp.clicked() {
                run = Some((i, false));
            }
            let layers: Vec<String> = n.layers.iter().map(|i| d.title(*i)).collect();
            resp.on_hover_text(format!("{}\n{}\nClick to highlight, double-click to zoom to it", n.name, layers.join(", ")));
        }
    });
    app.net_filter = filter;
    if typed {
        app.find(only.map(Found::Net));
    }
    if let Some((i, look)) = run {
        app.pick_net(i, look);
    }
}

/// Slider for all layers or for the selected one.
fn transparency(ui: &mut Ui, pal: &Palette, d: &mut Doc, common: &mut f32, own: &mut bool) {
    ui.label(RichText::new("Transparency").size(12.5));
    *own = choice(ui, pal, ["All layers", "Selected layer"], *own as usize) == 1;
    if *own && d.active.is_none() {
        ui.horizontal(|ui| {
            // As high as the slider, so that nothing jumps.
            ui.set_min_height(21.0);
            ui.label(RichText::new("Select a layer in the list").size(12.0).color(pal.muted));
        });
        return;
    }
    let layer = d.active.filter(|_| *own);
    let mut v = layer.and_then(|i| d.transparency[i]).unwrap_or(*common);
    // Leave room for the number behind the slider.
    ui.spacing_mut().slider_width = (ui.available_width() - 60.0).max(60.0);
    let r = ui.add(egui::Slider::new(&mut v, 0.0..=90.0).step_by(5.0).fixed_decimals(0).suffix(" %"));
    r.widget_info(|| egui::WidgetInfo::slider(true, v as f64, "Transparency"));
    if r.changed() {
        match layer {
            Some(i) => d.transparency[i] = Some(v),
            None => {
                *common = v;
                d.transparency.fill(None);
            }
        }
    }
}

fn pair(ui: &mut Ui, pal: &Palette, name: &str, value: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // Both start at the top, or the name sits lower than the value.
        let g = ui.painter().layout_no_wrap(name.into(), FontId::proportional(12.5), pal.muted);
        let (r, _) = ui.allocate_exact_size(vec2(82.0, g.size().y), Sense::hover());
        ui.painter().galley(r.min, g, pal.muted);
        ui.add(egui::Label::new(RichText::new(value).size(12.5)).wrap());
    });
}

fn describe(app: &App, l: &Layer, o: &Object) -> Vec<(&'static str, String)> {
    let mut v = vec![("Layer", doc::layer_name(l))];
    let what = match o.kind {
        ObjectKind::Flash => "Pad",
        ObjectKind::Line => "Line",
        ObjectKind::Arc => "Arc",
        ObjectKind::Region => "Filled area",
        ObjectKind::Hole => "Hole",
        ObjectKind::Slot => "Slot",
    };
    v.push(("Object", what.into()));
    if let Some(p) = o.pin {
        let name = &l.art.pins[p as usize];
        // Print and paste know their part, but no pin of it.
        v.push((if name.contains(" pin ") { "Pin" } else { "Part" }, name.clone()));
    }
    if let Some(n) = o.net {
        v.push(("Net", l.art.nets[n as usize].clone()));
    }
    if let Some(t) = o.tool.map(|t| &l.art.tools[t as usize]) {
        let size = t.diameter.map_or(String::new(), |d| format!(", {}", app.length(d)));
        v.push(("Tool", format!("{}{size}", t.name)));
    }
    let line = o.line.map_or(String::new(), |n| format!(", line {n}"));
    v.push(("Command", format!("{}{line}", o.written)));
    let s = o.bbox.size_mm();
    v.push(("Size", format!("{} × {}", app.length(s[0]), app.length(s[1]))));
    let c = fab_diff::align::centre(&o.bbox);
    v.push(("Centre", format!("{}, {}", app.length(c.x as f64 / NM_PER_MM), app.length(c.y as f64 / NM_PER_MM))));
    v
}

fn details(app: &App, ui: &mut Ui, pal: &Palette) {
    let Some(d) = app.doc() else { return };
    if let Some(q) = app.picked.as_ref().filter(|q| q.which == app.which) {
        heading(ui, "Selected");
        let net = q.net.and_then(|n| d.copper.get().map(|c| &c.nets[n as usize]));
        let mut told = false;
        if let Some((i, o)) = q.object {
            let l = &d.pkg.layers[i];
            for (n, v) in describe(app, l, &l.art.objects[o]) {
                told |= n == "Net" && net.is_some_and(|n| n.name == v);
                if n != "Net" || net.is_none() || told {
                    pair(ui, pal, n, &v);
                }
            }
        }
        if let Some(n) = net {
            if !told {
                pair(ui, pal, "Net", if n.name.is_empty() { "Not connected" } else { &n.name });
            }
            pair(ui, pal, "Pads on net", &n.pads.to_string());
            let v: Vec<String> = n.layers.iter().map(|i| d.title(*i)).collect();
            pair(ui, pal, "Net is on", &v.join(", "));
        }
    }
    if let Some(r) = app.part.as_ref().and_then(|n| d.parts.find(n)) {
        heading(ui, &r.name);
        let at = r.at.map(|q| format!("{}, {}", app.length(q.x as f64 / NM_PER_MM), app.length(q.y as f64 / NM_PER_MM)));
        for (n, v) in [
            ("Value", r.value.clone()),
            ("Footprint", r.footprint.clone()),
            ("Number", r.number.clone()),
            ("Side", r.side.map_or(String::new(), |s| s.label().into())),
            ("Placed at", at.unwrap_or_default()),
            ("Rotation", r.rotation.map_or(String::new(), |a| format!("{a}°"))),
            ("Fitted", if r.fitted { String::new() } else { "No".into() }),
        ] {
            if !v.is_empty() {
                pair(ui, pal, n, &v);
            }
        }
    }
    heading(ui, "Board");
    if let Some(b) = d.pkg.board_box(&d.set) {
        let s = b.size_mm();
        let how = if d.pkg.has_outline(&d.set) { "" } else { " (no outline file)" };
        pair(ui, pal, "Size", &format!("{} × {}{how}", app.length(s[0]), app.length(s[1])));
    }
    let layers = d.layers();
    let copper = layers.iter().filter(|i| d.pkg.layers[**i].role.is_copper()).count();
    pair(ui, pal, "Copper", &format!("{copper} layers"));
    let holes: usize = layers
        .iter()
        .map(|i| &d.pkg.layers[*i])
        .filter(|l| l.role.is_drill())
        .map(|l| l.art.objects.len())
        .sum();
    pair(ui, pal, "Holes", &holes.to_string());

    if d.parts.bom.is_some() || d.parts.placement.is_some() {
        heading(ui, "Parts");
        let n = |f: &dyn Fn(&crate::parts::Row) -> bool| d.parts.rows.iter().filter(|r| f(r)).count();
        if let Some(f) = &d.parts.bom {
            pair(ui, pal, "Parts list", &format!("{} in {f}", n(&|r| r.listed)));
        }
        if let Some(f) = &d.parts.placement {
            pair(ui, pal, "Placement", &format!("{} in {f}", n(&|r| r.placed)));
        }
        for t in &d.parts.notes {
            note(ui, pal, Severity::Info, t);
        }
        if d.parts.findings.is_empty() {
            let pads = d.parts.rows.iter().any(|r| r.pads.is_some());
            let sources = [d.parts.bom.is_some(), d.parts.placement.is_some(), pads];
            let text = if sources.iter().filter(|s| **s).count() < 2 {
                "Nothing to check it against: needs a BOM, a placement file or gerbers with part names"
            } else {
                "No contradictions found between the parts files and the board"
            };
            note(ui, pal, Severity::Info, text);
        }
        for f in &d.parts.findings {
            note(ui, pal, Severity::Warning, &format!("{}. {}", f.title, f.detail));
        }
    }

    if let Some(l) = d.active.map(|i| &d.pkg.layers[i]) {
        heading(ui, &doc::layer_name(l));
        pair(ui, pal, "File", &l.path);
        if let Some(g) = &l.art.generator {
            pair(ui, pal, "Made with", g);
        }
        pair(ui, pal, "Objects", &l.art.objects.len().to_string());
        let old = l.art.commands.iter().filter(|u| u.age == fab_import::commands::Age::Old);
        let old: Vec<&str> = old.map(|u| u.code.as_str()).collect();
        if !old.is_empty() {
            pair(ui, pal, "Outdated", &old.join(", "));
        }
        for n in &l.art.notes {
            note(ui, pal, n.severity, &n.text);
        }
        ui.add_space(4.0);
        egui::Grid::new("tools").num_columns(4).striped(true).spacing([10.0, 2.0]).show(ui, |ui| {
            for t in ["Tool", "Size", "Hits", "Lines"] {
                ui.label(RichText::new(t).size(12.0).color(pal.muted));
            }
            ui.end_row();
            for t in l.art.tools.iter().filter(|t| t.flashes + t.strokes > 0).take(300) {
                ui.label(RichText::new(format!("{}", t.code)).size(12.0));
                let size = t.diameter.map_or(t.name.clone(), |d| format!("⌀ {}", app.length(d)));
                ui.label(RichText::new(size).size(12.0));
                ui.label(RichText::new(t.flashes.to_string()).size(12.0));
                ui.label(RichText::new(t.strokes.to_string()).size(12.0));
                ui.end_row();
            }
        });
    }
    if !d.pkg.notes.is_empty() {
        heading(ui, "Notes about the files");
        for (file, n) in &d.pkg.notes {
            let text = if file.is_empty() { n.text.clone() } else { format!("{file}: {}", n.text) };
            note(ui, pal, n.severity, &text);
        }
    }
    if !d.pkg.others.is_empty() {
        egui::CollapsingHeader::new(format!("Other files ({})", d.pkg.others.len())).show(ui, |ui| {
            for o in &d.pkg.others {
                ui.label(RichText::new(format!("{}  ({}, {} kB)", o.path, o.kind, o.size.div_ceil(1024))).size(12.0));
            }
        });
    }
}

fn note(ui: &mut Ui, pal: &Palette, s: Severity, text: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(vec2(14.0, 15.0), Sense::hover());
        let (icon, c) = match s {
            Severity::Warning => (Icon::Warning, theme::WARN),
            Severity::Info => (Icon::Info, pal.muted),
        };
        icons::paint(ui.painter(), icon, Rect::from_center_size(r.center(), vec2(13.0, 13.0)), c);
        ui.add(egui::Label::new(RichText::new(text).size(12.5)).wrap());
    });
}

pub fn compare(app: &mut App, ui: &mut Ui) {
    let pal = theme::palette(app.prefs.dark);
    if app.docs.iter().any(Option::is_none) {
        return;
    }
    side(ui, true, "pairs", 215.0).show(ui, |ui| {
        // Hold the width while there is nothing in it yet.
        ui.set_min_width(ui.available_width());
        let mut again = false;
        for (i, title) in ["Original set", "Changed set"].into_iter().enumerate() {
            let Some(d) = app.docs[i].as_mut() else { continue };
            if d.pkg.sets().len() > 1 {
                heading(ui, title);
                if let Some(s) = set_choice(ui, d, title) {
                    d.choose_set(s);
                    again = true;
                }
            }
        }
        if again {
            app.fit = 3;
            app.compare_again();
        }
        layers_heading(app, ui, &pal);
        let Some(c) = &app.compared else { return };
        let dark = app.prefs.dark;
        let mut choose = None;
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, l) in c.c.layers.iter().enumerate() {
                let own = || c.c.changes.iter().filter(|x| x.layer == Some(i));
                let worst = own().map(|x| x.level).min();
                let n = own().count();
                let mark = worst.map(|w| (n.to_string(), level_color(w))).unwrap_or(("=".into(), pal.muted));
                let file = |d: &Option<Doc>, i: Option<usize>| {
                    d.as_ref().zip(i).map_or("not present".to_string(), |(d, i)| d.pkg.layers[i].name.clone())
                };
                let tip = format!(
                    "Original: {}\nChanged: {}",
                    file(&app.docs[0], l.old),
                    file(&app.docs[1], l.new)
                );
                let mut name = l.role.label();
                if c.c.layers.iter().filter(|x| x.role == l.role).count() > 1 {
                    let first = |i: usize, k: Option<usize>| {
                        app.docs[i].as_ref().zip(k).map(|(d, k)| doc::stem(&d.pkg.layers[k].name).to_string())
                    };
                    if let Some(f) = first(1, l.new).or_else(|| first(0, l.old)) {
                        name = format!("{name} {f}");
                    }
                }
                let (_, r) = row(ui, &pal, doc::color(&l.role, dark), &name, Some(mark), None, app.pair == i, n == 0);
                if r.clicked() {
                    choose = Some(i);
                }
                r.on_hover_text(tip);
            }
        });
        if let Some(i) = choose {
            app.pair = i;
        }
    });
    side(ui, false, "changes", 320.0).size_range(320.0..=560.0).show(ui, |ui| {
        // Hold the width whatever is listed.
        ui.set_min_width(ui.available_width());
        changes(app, ui, &pal)
    });
}

fn topic_name(t: Topic) -> &'static str {
    match t {
        Topic::Nets => "Connections",
        Topic::Layers => "Layers",
        Topic::Outline => "Outline",
        Topic::Drills => "Holes",
        Topic::Placement => "Placement",
        Topic::Bom => "Parts list",
        Topic::Parts => "Parts",
        Topic::Artwork => "Artwork",
    }
}

/// Marks and texts in the changes panel line up in two columns.
const MARK_X: f32 = 8.0;
const TEXT_X: f32 = 20.0;

/// Shape as well as colour tells the level: square, dot or ring.
fn level_mark(p: &egui::Painter, at: egui::Pos2, l: Level, color: Option<Color32>) {
    let c = color.unwrap_or(level_color(l));
    match l {
        Level::Blocking => {
            p.rect_filled(Rect::from_center_size(at, vec2(8.0, 8.0)), 1, c);
        }
        Level::Review => {
            p.circle_filled(at, 3.5, c);
        }
        Level::Info => {
            p.circle_stroke(at, 3.0, Stroke::new(1.3, c));
        }
    }
}

fn changes(app: &mut App, ui: &mut Ui, pal: &Palette) {
    let Some(c) = &app.compared else {
        heading(ui, "Changes");
        ui.colored_label(pal.muted, "Comparing the packages…");
        return;
    };
    heading(ui, if c.c.changes.is_empty() { "No differences found" } else { "Changes" });

    let id = ui.scope_id().with("how compared");
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    let label = if open { "Hide how it was compared" } else { "How it was compared" };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let g = ui.painter().layout_no_wrap(label.into(), FontId::proportional(12.0), pal.muted);
        let (r, resp) = ui.allocate_exact_size(g.size(), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let c = if resp.hovered() || resp.has_focus() { pal.icon } else { pal.muted };
        ui.painter().galley_with_override_text_color(r.min, g, c);
        if resp.hovered() || resp.has_focus() {
            ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, c));
        }
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            open = !open;
        }
    });
    ui.data_mut(|d| d.insert_temp(id, open));
    if open {
        for n in &c.c.notes {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add(egui::Label::new(RichText::new(n).size(12.0).color(pal.icon)).wrap());
            });
        }
    }
    let counts = [Level::Blocking, Level::Review, Level::Info]
        .map(|l| (l, c.c.changes.iter().filter(|x| x.level == l).count()));
    if !c.c.changes.is_empty() {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for (i, (l, n)) in counts.into_iter().enumerate().filter(|(_, c)| c.1 > 0) {
                let name = ["Blocking", "Review", "Info"][i];
                let on = app.levels[i];
                let g = ui.painter().layout_no_wrap(format!("{n} {}", name.to_lowercase()), FontId::proportional(12.5), pal.icon);
                let (r, resp) = ui.allocate_exact_size(vec2(TEXT_X - 2.0 + g.size().x, 21.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
                let c = match (on, resp.hovered() || resp.has_focus()) {
                    (_, true) => ui.visuals().strong_text_color(),
                    (true, _) => pal.icon,
                    (false, _) => pal.muted,
                };
                level_mark(ui.painter(), pos2(r.left() + MARK_X, r.center().y), l, (!on).then_some(pal.muted));
                let at = pos2(r.left() + TEXT_X - 2.0, r.center().y - g.size().y / 2.0);
                let w = g.size().x;
                ui.painter().galley_with_override_text_color(at, g, c);
                if !on {
                    ui.painter().hline(at.x..=at.x + w, r.center().y + 1.0, Stroke::new(1.0, pal.muted));
                }
                let tip = if on { "Click to hide these" } else { "Click to show these" };
                if resp.on_hover_text(tip).clicked() {
                    app.levels[i] = !on;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.checkbox(&mut app.this_layer_only, RichText::new("This layer").size(12.5))
                    .on_hover_text("Only changes on the layer being shown");
            });
        });
        ui.add_space(1.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(r, 0, pal.card_stroke);
    }
    let list = app.listed();
    let mut go = None;

    // Details of the selected change below the list.
    let mut decide = None;
    let mut accept_all = false;
    egui::Panel::bottom("change")
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 6)))
        .show(ui, |ui| {
            let Some((i, x)) = app.change.and_then(|i| Some((i, app.compared.as_ref()?.c.changes.get(i)?))) else {
                ui.horizontal(|ui| {
                    ui.colored_label(pal.muted, "Select a change to see it");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Accept all listed").on_hover_text("Accepts every change in the filtered list that has no decision yet").clicked() {
                            accept_all = true;
                        }
                    });
                });
                return;
            };
            ui.add(egui::Label::new(RichText::new(&x.title).strong().font(theme::strong(14.0))).wrap());
            if !x.detail.is_empty() {
                ui.add(egui::Label::new(RichText::new(&x.detail).size(12.5)).wrap());
            }
            let place = x.at.first().map(|b| {
                let q = fab_diff::align::centre(b);
                let more = if x.at.len() > 1 { format!(", and {} more places", x.at.len() - 1) } else { String::new() };
                format!("At {}, {}{more}", app.length(q.x as f64 / NM_PER_MM), app.length(q.y as f64 / NM_PER_MM))
            });
            if let Some(t) = place {
                ui.label(RichText::new(t).size(12.0).color(pal.muted));
            }
            let mut d = app.decision(x);
            let before = d.clone();
            ui.add(egui::TextEdit::singleline(&mut d.note).hint_text("Note for the report").desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                for (name, want, c) in [("Accept", true, theme::GREEN), ("Reject", false, theme::RED)] {
                    let on = d.accepted == Some(want);
                    if ui.add(egui::Button::selectable(on, RichText::new(name).color(c))).clicked() {
                        d.accepted = if on { None } else { Some(want) };
                    }
                }
                ui.label(RichText::new(format!("{} · {}", level_name(x.level), topic_name(x.topic))).size(12.0).color(pal.muted));
            });
            if d != before {
                decide = Some((i, d));
            }
        });

    let height = 35.0;
    let scroll = std::mem::take(&mut app.scroll_to_change);
    let mut area = egui::ScrollArea::vertical().auto_shrink([false; 2]).id_salt("change list");
    if scroll {
        if let Some(i) = app.change.and_then(|c| list.iter().position(|x| *x == c)) {
            let y = i as f32 * height;
            // Only move when it is out of sight.
            let id = ui.scope_id().with("list offset");
            let (top, h) = ui.data(|d| d.get_temp::<(f32, f32)>(id)).unwrap_or((0.0, 0.0));
            if y < top || y + height > top + h {
                area = area.vertical_scroll_offset((y - h / 2.0).max(0.0));
            }
        }
    }
    let id = ui.scope_id().with("list offset");
    ui.spacing_mut().item_spacing.y = 0.0;
    let out = area.show_rows(ui, height, list.len(), |ui, rows| {
        let Some(c) = &app.compared else { return };
        for &i in &list[rows] {
            let x = &c.c.changes[i];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, app.change == Some(i), &x.title));
            if app.change == Some(i) {
                ui.painter().rect_filled(r, 4, theme::ACCENT.gamma_multiply(0.22));
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 4, pal.hover);
            }
            level_mark(ui.painter(), pos2(r.left() + MARK_X, r.top() + 11.0), x.level, None);
            let d = app.decision(x);
            let mut end = r.right() - 8.0;
            if let Some(ok) = d.accepted {
                let m = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(14.0, 14.0));
                let (icon, c) = if ok { (Icon::Check, theme::GREEN) } else { (Icon::Close, theme::RED) };
                icons::paint(ui.painter(), icon, m, c);
                end -= 20.0;
            }
            let left = r.left() + TEXT_X;
            let text = if d.accepted == Some(true) { pal.muted } else { ui.visuals().strong_text_color() };
            let g = elided(ui, &x.title, 13.0, text, end - left);
            ui.painter().galley(pos2(left, r.top() + 2.0), g, text);
            let place = x.layer.map_or(topic_name(x.topic).to_string(), |l| c.c.layers[l].role.label());
            let under = if x.detail.is_empty() { place } else { format!("{place} · {}", x.detail) };
            let g = elided(ui, &under, 11.5, pal.muted, end - left);
            ui.painter().galley(pos2(left, r.top() + 17.0), g, pal.muted);
            if resp.clicked() {
                go = Some(i);
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, (out.state.clamped_offset().y, out.inner_rect.height())));
    if list.is_empty() {
        ui.colored_label(pal.muted, "No changes with these filters");
    }
    if let Some((i, d)) = decide {
        app.decide(i, d);
    }
    if accept_all {
        for i in list {
            let Some(mut d) = app.compared.as_ref().map(|c| app.decision(&c.c.changes[i])) else { break };
            if d.accepted.is_none() {
                d.accepted = Some(true);
                app.decide(i, d);
            }
        }
    }
    if let Some(i) = go {
        app.go_to(i);
    }
}

pub fn status(app: &mut App, ui: &mut Ui) {
    let pal = theme::palette(app.prefs.dark);
    let mut units = false;
    egui::Panel::bottom("status")
        .frame(egui::Frame::new().fill(pal.bar).inner_margin(egui::Margin::symmetric(8, 3)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let t = |s: String| RichText::new(s).size(12.0);
                let pos = app.hover.map_or("–".into(), |q| {
                    format!("{}, {}", app.length(q.x as f64 / NM_PER_MM), app.length(q.y as f64 / NM_PER_MM))
                });
                ui.allocate_ui_with_layout(vec2(170.0, 16.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(170.0);
                    ui.add(egui::Label::new(t(pos)).truncate());
                });
                ui.separator();
                let under = app.hover.filter(|_| app.tab == Tab::View).and_then(|q| {
                    let d = app.doc()?;
                    let (l, o) = crate::canvas::object_under(app, d, q)?;
                    let l = &d.pkg.layers[l];
                    let v = describe(app, l, &l.art.objects[o]);
                    let want = ["Layer", "Pin", "Part", "Net", "Tool"];
                    let v: Vec<String> = v.into_iter().filter(|e| want.contains(&e.0)).map(|e| e.1).collect();
                    Some(v.join("  ·  "))
                });
                let left = under.unwrap_or_else(|| {
                    let free = if MAC { "⌥" } else { "Alt" };
                    if app.measuring { format!("Click two points to measure. Hold {free} to place freely") } else { String::new() }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let name = if app.prefs.mils { "mil" } else { "mm" };
                    if ui.small_button(name).on_hover_text("Switch between millimetres and mils  (U)").clicked() {
                        units = true;
                    }
                    let Camera { zoom, flip, .. } = app.camera;
                    ui.label(t(format!("{zoom:.1} px/mm{}", if flip { ", from below" } else { "" })).color(pal.muted));
                    if let Some((text, share)) = app.busy() {
                        ui.separator();
                        if let Some(s) = share {
                            ui.add(egui::ProgressBar::new(s).desired_width(90.0).desired_height(8.0));
                        } else {
                            ui.add(egui::Spinner::new().size(13.0));
                        }
                        ui.label(t(text));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(t(left)).truncate());
                    });
                });
            });
        });
    if units {
        let ctx = ui.ctx().clone();
        app.run(Action::Units, &ctx);
    }
}

#[cfg(target_os = "linux")]
use crate::linux as system;
#[cfg(target_os = "macos")]
use crate::mac as system;

/// Error or confirmation that waits for the user.
pub fn message(app: &mut App, ctx: &egui::Context) {
    let Some((text, bad)) = app.message.clone() else { return };
    let r = egui::Modal::new(egui::Id::unique("message")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.label(RichText::new(if bad { "That did not work" } else { "Done" }).strong().font(theme::strong(16.0)));
        ui.add_space(4.0);
        ui.add(egui::Label::new(text).wrap());
        ui.add_space(8.0);
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(f) = app.saved.as_ref().filter(|_| !bad) {
            return ui.columns(3, |c| {
                let button = |ui: &mut Ui, name: &str| ui.vertical_centered_justified(|ui| ui.button(name).clicked()).inner;
                let (show, find) = (button(&mut c[0], "Open"), button(&mut c[1], if MAC { "Show in Finder" } else { "Show folder" }));
                if show {
                    system::show(f);
                } else if find {
                    system::reveal(f);
                }
                button(&mut c[2], "OK") || show || find
            });
        }
        ui.vertical_centered_justified(|ui| ui.button("OK").clicked()).inner
    });
    if r.inner || r.should_close() {
        app.message = None;
        app.saved = None;
    }
}
