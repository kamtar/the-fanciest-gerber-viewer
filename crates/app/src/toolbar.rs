//! Tab row, ribbon and command search.

use crate::app::{Action, App, MAC, Mode, Tab};
use eframe::egui::{self, Align, Color32, FontId, Layout, Margin, RichText, Stroke, Ui, vec2};
use fab_diff::Transform;
use ribbon::{Cmd, Icon, Palette, Room, group, icons, large, stack, tabs, theme};

/// Space above the tabs. On a Mac they are in the title bar, next to the window buttons.
const TOP: i8 = if MAC { 7 } else { 3 };
/// Where the tab row is, for the window buttons.
#[cfg(target_os = "macos")]
pub const ROW: egui::Rangef = egui::Rangef { min: TOP as f32, max: TOP as f32 + 26.0 };

/// The title bar is gone, so the free space in the tab row does its work.
fn title_bar(ui: &Ui) {
    let r = ui.max_rect();
    let r = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(r.right() + 8.0, TOP as f32 + 26.0));
    let resp = ui.interact(r, ui.scope_id().with("title bar"), egui::Sense::click_and_drag());
    if resp.double_clicked() {
        let large = ui.input(|i| i.viewport().maximized == Some(true));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!large));
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

fn cmd<'a>(app: &App, icon: Icon, a: Action) -> Cmd<'a> {
    let (label, tip, key) = a.info();
    Cmd::new(icon, label, tip).key(&app.keyboard.label(key)).enabled(app.enabled(a))
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let pal = theme::palette(app.prefs.dark);
    let ctx = ui.ctx().clone();
    let mut run: Vec<Action> = Vec::new();
    let margin = |t, b| Margin { left: 6, right: 8, top: t, bottom: b };
    let mut tab = egui::Rect::NOTHING;
    egui::Panel::top("tabs")
        .frame(egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(margin(TOP, 0)))
        .show_separator_line(false)
        .show(ui, |ui| {
            if MAC {
                title_bar(ui);
            }
            ui.horizontal(|ui| {
                if app.lights > 0.0 {
                    ui.add_space(app.lights);
                }
                let (clicked, active) = tabs(ui, &pal, &["View", "Compare"], app.tab as usize);
                tab = active;
                if let Some(i) = clicked {
                    run.push([Action::TabView, Action::TabCompare][i]);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let key = |a: Action| app.keyboard.label(a.info().2);
                    let tip = format!("Settings  ({})", key(Action::Settings));
                    if icons::button(ui, Icon::Settings, pal.muted, &tip).clicked() {
                        run.push(Action::Settings);
                    }
                    let (icon, tip) = if app.prefs.compact {
                        (Icon::ChevronDown, "Show the full ribbon")
                    } else {
                        (Icon::ChevronUp, "Make the ribbon one row high")
                    };
                    let tip = format!("{tip}  ({})", key(Action::Compact));
                    if icons::button(ui, icon, pal.muted, &tip).clicked() {
                        run.push(Action::Compact);
                    }
                    if ribbon::search_box(ui, &pal, &key(Action::Search)).clicked() {
                        run.push(Action::Search);
                    }
                    let name = match (&app.docs, app.tab) {
                        ([Some(a), Some(b)], Tab::Compare) => format!("{}  →  {}", a.pkg.title, b.pkg.title),
                        _ => app.doc().map_or(String::new(), |d| d.pkg.title.clone()),
                    };
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add_space(12.0);
                        // Not selectable, or it could not be used to move the window.
                        ui.add(egui::Label::new(RichText::new(name).color(pal.muted)).truncate().selectable(false));
                    });
                });
            });
        });
    let compact = app.prefs.compact;
    let page = egui::Panel::top("ribbon")
        .frame(
            egui::Frame::new()
                .fill(pal.bar)
                .stroke(Stroke::new(1.0, pal.card_stroke))
                .inner_margin(margin(if compact { 2 } else { 3 }, if compact { 2 } else { 1 })),
        )
        .show_separator_line(false)
        .show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    let boards = app.compared.as_ref().map_or(0, |c| c.c.placements.len());
                    let content = (app.tab as u8, compact, app.docs.iter().all(Option::is_some), boards > 1);
                    ribbon::fit(ui, content, |ui, room| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let bar = Bar { pal: &pal, compact, room };
                        match app.tab {
                            Tab::View => view(app, ui, bar, &mut run),
                            Tab::Compare => compare(app, ui, bar, &mut run),
                        }
                    });
                });
        })
        .response
        .rect;
    ribbon::join(ui, &pal, tab, page);
    for a in run {
        app.run(a, &ctx);
    }
}

#[derive(Clone, Copy)]
struct Bar<'a> {
    pal: &'a Palette,
    compact: bool,
    room: Room,
}

type Item = (Icon, Action, bool);

impl Bar<'_> {
    /// Columns of up to three small buttons.
    fn small(self, app: &App, ui: &mut Ui, items: &[Item], run: &mut Vec<Action>) {
        for part in items.chunks(3) {
            self.stack(ui, part.iter().map(|&(icon, a, on)| (a, cmd(app, icon, a).on(on && app.enabled(a)))).collect(), run);
        }
    }

    /// One column.
    fn stack(self, ui: &mut Ui, items: Vec<(Action, Cmd)>, run: &mut Vec<Action>) {
        let quiet = self.room == Room::Narrow;
        // One row high, secondary commands lose their label first.
        let bare = self.compact && self.room > Room::Wide;
        let (ids, cmds): (Vec<Action>, Vec<Cmd>) =
            items.into_iter().map(|(a, c)| (a, c.quiet(quiet).bare(bare))).unzip();
        if let Some(i) = stack(ui, self.pal, self.compact, cmds) {
            run.push(ids[i]);
        }
    }

    /// Large buttons, or small ones if there is less room than `least`.
    fn large(self, app: &App, ui: &mut Ui, least: Room, items: &[Item], run: &mut Vec<Action>) {
        if self.room > least {
            return self.small(app, ui, items, run);
        }
        for &(icon, a, on) in items {
            if large(ui, self.pal, self.compact, cmd(app, icon, a).on(on && app.enabled(a))) {
                run.push(a);
            }
        }
    }
}

fn view(app: &App, ui: &mut Ui, bar: Bar, run: &mut Vec<Action>) {
    let Bar { pal, compact, .. } = bar;
    group(ui, pal, compact, "Package", |ui| {
        bar.large(app, ui, Room::Narrow, &[(Icon::Open, Action::Open, false)], run);
        let more = [
            (Icon::Folder, Action::OpenFolder, false),
            (Icon::Plus, Action::AddFiles, false),
            (Icon::Differences, Action::OpenChanged, false),
        ];
        // Open takes folders too on a Mac.
        bar.small(app, ui, &more[MAC as usize..], run);
    });
    if app.docs.iter().all(Option::is_some) {
        group(ui, pal, compact, "Shown", |ui| {
            for (i, name) in ["Original", "Changed"].into_iter().enumerate() {
                let c = Cmd::new(Icon::Layers, name, "Show this package").mark(i == 1).on(app.which == i);
                if large(ui, pal, compact, c) && app.which != i {
                    run.push(Action::ShowOther);
                }
            }
        });
    }
    group(ui, pal, compact, "Zoom", |ui| {
        bar.large(app, ui, Room::Narrow, &[(Icon::Fit, Action::Fit, false)], run);
        bar.small(app, ui, &[
            (Icon::ZoomIn, Action::ZoomIn, false),
            (Icon::ZoomOut, Action::ZoomOut, false),
            (Icon::Flip, Action::Flip, app.camera.flip),
        ], run);
    });
    // Which layers are visible is chosen in the layer panel. Here is how they are drawn.
    group(ui, pal, compact, "Show as", |ui| {
        let plain = (Icon::Layers, Action::Plain, !app.xray && !app.finished);
        let steps = [(Icon::LayerUp, Action::LayerUp, false), (Icon::LayerDown, Action::LayerDown, false)];
        if bar.room > Room::Normal {
            bar.small(app, ui, &[&[plain][..], &steps].concat(), run);
        } else {
            bar.large(app, ui, Room::Normal, &[plain], run);
            bar.small(app, ui, &steps, run);
        }
        bar.large(app, ui, Room::Normal, &[
            (Icon::Eye, Action::Xray, app.xray && !app.finished),
            (Icon::Board, Action::Finished, app.finished),
        ], run);
    });
    group(ui, pal, compact, "Arrange", |ui| {
        bar.large(app, ui, Room::Normal, &[(Icon::Grid, Action::Multiview, app.multi)], run);
    });
    group(ui, pal, compact, "Parts", |ui| {
        bar.large(app, ui, Room::Normal, &[
            (Icon::Table, Action::Parts, app.prefs.parts),
            (Icon::Chip, Action::Placement, app.prefs.markers),
        ], run);
    });
    group(ui, pal, compact, "Tools", |ui| {
        bar.large(app, ui, Room::Narrow, &[(Icon::Measure, Action::Measure, app.measuring)], run);
        bar.large(app, ui, Room::Normal, &[(Icon::List, Action::Commands, app.commands)], run);
    });
}

fn compare(app: &mut App, ui: &mut Ui, bar: Bar, run: &mut Vec<Action>) {
    let Bar { pal, compact, room } = bar;
    group(ui, pal, compact, "Packages", |ui| {
        let open = [(Action::Open, "Original"), (Action::OpenChanged, "Changed")]
            .map(|(a, label)| (a, cmd(app, Icon::Open, a).label(label).mark(a == Action::OpenChanged)));
        if room == Room::Narrow {
            bar.stack(ui, open.into(), run);
        } else {
            for (a, c) in open {
                if large(ui, pal, compact, c) {
                    run.push(a);
                }
            }
        }
        let more = [(Icon::Folder, Action::OpenChangedFolder), (Icon::Swap, Action::Swap)]
            .map(|(icon, a)| (a, cmd(app, icon, a).mark(a == Action::OpenChangedFolder)));
        if MAC {
            // The buttons before take folders as well, so this one is left alone.
            bar.large(app, ui, Room::Normal, &[(Icon::Swap, Action::Swap, false)], run);
        } else {
            bar.stack(ui, more.into(), run);
        }
    });
    group(ui, pal, compact, "Show", |ui| {
        let modes = [
            (Icon::Differences, Action::Differences, app.mode == Mode::Differences),
            (Icon::Swipe, Action::Swipe, app.mode == Mode::Swipe),
            (Icon::SideBySide, Action::SideBySide, app.mode == Mode::SideBySide),
            (Icon::Blink, Action::Blink, app.mode == Mode::Blink),
        ];
        bar.large(app, ui, Room::Normal, &modes, run);
    });
    // On top of any of these.
    group(ui, pal, compact, "Overlays", |ui| {
        bar.small(app, ui, &[
            (Icon::Drill, Action::Holes, app.holes),
            (Icon::Chip, Action::Placement, app.prefs.markers),
        ], run);
    });
    group(ui, pal, compact, "Changes", |ui| {
        bar.large(app, ui, Room::Tight, &[
            (Icon::ArrowLeft, Action::PreviousChange, false),
            (Icon::ArrowRight, Action::NextChange, false),
        ], run);
        let decide = [(Icon::Accept, Action::Accept, theme::GREEN), (Icon::Reject, Action::Reject, theme::RED)];
        if room == Room::Narrow {
            bar.stack(ui, decide.map(|(icon, a, c)| (a, cmd(app, icon, a).tint(c))).into(), run);
        } else {
            for (icon, a, c) in decide {
                if large(ui, pal, compact, cmd(app, icon, a).tint(c)) {
                    run.push(a);
                }
            }
        }
    });
    group(ui, pal, compact, "Settings", |ui| {
        settings(app, ui, pal, compact);
    });
    group(ui, pal, compact, "Tools", |ui| {
        bar.large(app, ui, Room::Normal, &[
            (Icon::Fit, Action::Fit, false),
            (Icon::Measure, Action::Measure, app.measuring),
            (Icon::Report, Action::ExportReport, false),
        ], run);
    });
}

fn settings(app: &mut App, ui: &mut Ui, pal: &Palette, compact: bool) {
    let boards: Vec<String> = app.compared.as_ref().map_or(Vec::new(), |c| {
        let name = |(i, t): (usize, &Transform)| format!("Board {}: {}", i + 1, t.describe());
        c.c.placements.iter().enumerate().map(name).collect()
    });
    let mut again = false;
    let several = boards.len() > 1;
    ribbon::fields(ui, compact, 1 + several as usize, |ui| {
        let r = ribbon::field(ui, pal, "Ignore up to", |ui| {
            let v = &mut app.prefs.tolerance_um;
            ui.add(egui::DragValue::new(v).range(0.5..=200.0).speed(0.2).suffix(" µm").max_decimals(1))
                .on_hover_text("Edges closer together than this count as equal")
        });
        again |= r.drag_stopped() || r.lost_focus() && !r.dragged();
        if several {
            egui::ComboBox::from_id_salt("board")
                .width(130.0)
                .selected_text(format!("Board {} of {}", app.placement + 1, boards.len()))
                .show_ui(ui, |ui| {
                    for (i, b) in boards.iter().enumerate() {
                        again |= ui.selectable_value(&mut app.placement, i, b).changed();
                    }
                });
        }
    });
    if again && app.docs.iter().all(Option::is_some) {
        app.compare_again();
    }
}

/// Command search.
pub fn search(app: &mut App, ctx: &egui::Context) {
    let Some((mut text, mut at)) = app.search.take() else { return };
    let pal = theme::palette(app.prefs.dark);
    let words: Vec<String> = text.to_lowercase().split_whitespace().map(str::to_string).collect();
    let hits: Vec<Action> = Action::ALL
        .into_iter()
        .filter(|a| !matches!(a, Action::Search | Action::Cancel) && app.enabled(*a))
        .filter(|a| {
            let (n, t, _) = a.info();
            let all = format!("{n} {t}").to_lowercase();
            words.iter().all(|w| all.contains(w))
        })
        .collect();
    let mut chosen = None;
    let (up, down, enter) = ctx.input_mut(|i| {
        let mut k = |k| i.consume_key(egui::Modifiers::NONE, k);
        (k(egui::Key::ArrowUp), k(egui::Key::ArrowDown), k(egui::Key::Enter))
    });
    if !hits.is_empty() {
        at = (at + down as usize + if up { hits.len() - 1 } else { 0 }) % hits.len();
        if enter {
            chosen = Some(hits[at]);
        }
    }
    let r = egui::Modal::new(egui::Id::unique("search")).show(ctx, |ui| {
        ui.set_width(430.0);
        let hint = RichText::new("Search commands").size(16.0);
        let e = egui::TextEdit::singleline(&mut text).hint_text(hint).desired_width(f32::INFINITY);
        let r = ui.add(e.font(FontId::proportional(16.0)));
        r.request_focus();
        if r.changed() {
            at = 0;
        }
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for (i, a) in hits.iter().enumerate() {
                let (name, tip, key) = a.info();
                let key = app.keyboard.label(key);
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), egui::Sense::click());
                let p = ui.painter().with_clip_rect(rect);
                if i == at || resp.hovered() {
                    p.rect_filled(rect, 4, pal.hover);
                }
                let strong = ui.visuals().strong_text_color();
                let (l, c) = (rect.left() + 8.0, rect.top());
                let left = egui::Align2::LEFT_CENTER;
                p.text(egui::pos2(l, c + 12.0), left, name, FontId::proportional(13.5), strong);
                let g = crate::panels::elided(ui, tip, 11.5, pal.muted, rect.width() - 16.0);
                p.galley(egui::pos2(l, c + 28.0 - g.size().y / 2.0), g, pal.muted);
                let right = egui::pos2(rect.right() - 8.0, c + 12.0);
                p.text(right, egui::Align2::RIGHT_CENTER, key, FontId::proportional(12.0), pal.muted);
                if i == at && (up || down) {
                    ui.scroll_to_rect(rect, None);
                }
                if resp.clicked() {
                    chosen = Some(*a);
                }
            }
            if hits.is_empty() {
                ui.colored_label(pal.muted, "No matching command");
            }
        });
    });
    if let Some(a) = chosen {
        app.run(a, ctx);
    } else if !r.should_close() {
        app.search = Some((text, at));
    }
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}
