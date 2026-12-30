//! Settings window. Every change applies at once and is saved with the other preferences.

use crate::app::{App, MAC, Prefs};
use eframe::egui::{self, Align, FontId, Layout, Margin, Response, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use ribbon::{Icon, Palette, icons, theme};
use std::ops::RangeInclusive;

pub const ZOOM_SPEED: RangeInclusive<f64> = 0.25..=4.0;

const WIDTH: f32 = 460.0;
const PAD: i8 = 16;

pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.settings {
        return;
    }
    let pal = theme::palette(app.prefs.dark);
    let round = ctx.global_style().visuals.window_corner_radius;
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(0);
    let r = egui::Modal::new(egui::Id::unique("settings")).frame(frame).show(ctx, |ui| {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 0.0;
        // Like the ribbon: a lifted bar with a line below.
        let top = egui::CornerRadius { sw: 0, se: 0, ..round };
        let bar = egui::Frame::new().fill(pal.bar).corner_radius(top).inner_margin(Margin::symmetric(PAD, 8));
        let head = bar.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Settings").strong().font(theme::strong(16.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    icons::button(ui, Icon::Close, pal.muted, "Close  (Esc)").clicked()
                })
                .inner
            })
            .inner
        });
        let line = head.response.rect;
        ui.painter().hline(line.x_range(), line.bottom(), Stroke::new(1.0, pal.card_stroke));
        egui::Frame::new().inner_margin(Margin { left: PAD, right: PAD, top: 4, bottom: 12 }).show(ui, |ui| {
            // Settles for less on a low window.
            let room = (ctx.content_rect().height() - 120.0).max(120.0);
            egui::ScrollArea::vertical().max_height(room).show(ui, |ui| content(app, ui, &pal));
        });
        head.inner
    });
    if r.inner || r.should_close() {
        app.settings = false;
    }
}

fn content(app: &mut App, ui: &mut Ui, pal: &Palette) {
    let before = (app.prefs.dark, app.prefs.intro);

    heading(ui, "Appearance");
    row(ui, pal, "Theme", "", |ui| {
        // Following the system comes first where the system says what it uses.
        let all = [(None, "System"), (Some(false), "Light"), (Some(true), "Dark")];
        let known = &all[cfg!(target_os = "linux") as usize..];
        let mut now = (!app.prefs.follow_system || known.len() < 3).then_some(app.prefs.dark);
        if choice(ui, pal, "Theme", &mut now, known) {
            app.prefs.follow_system = now.is_none();
            app.prefs.dark = now.unwrap_or(app.prefs.dark);
        }
    });
    row(ui, pal, "Ribbon", "", |ui| {
        choice(ui, pal, "Ribbon", &mut app.prefs.compact, &[(false, "Full"), (true, "Compact")]);
    });
    row(ui, pal, "Start animation", "Plays when no package is open", |ui| {
        choice(ui, pal, "Start animation", &mut app.prefs.intro, &[(true, "On"), (false, "Off")]);
    });

    heading(ui, "Board");
    row(ui, pal, "Units", "", |ui| {
        choice(ui, pal, "Units", &mut app.prefs.mils, &[(false, "mm"), (true, "mil")]);
    });
    let zoom = if MAC { "For the mouse wheel and pinching" } else { "For the mouse wheel and touchpad" };
    row(ui, pal, "Zoom speed", zoom, |ui| {
        let mut percent = app.prefs.zoom_speed * 100.0;
        let range = ZOOM_SPEED.start() * 100.0..=ZOOM_SPEED.end() * 100.0;
        // Logarithmic, so the normal speed is in the middle.
        let slider = egui::Slider::new(&mut percent, range).logarithmic(true).step_by(5.0).suffix(" %");
        ui.spacing_mut().slider_width = 150.0;
        if ui.add(slider).changed() {
            app.prefs.zoom_speed = (percent / 100.0).clamp(*ZOOM_SPEED.start(), *ZOOM_SPEED.end());
        }
    });
    // Windows reports a touchpad as a wheel, which always zooms.
    if !cfg!(windows) {
        row(ui, pal, "Two fingers on the trackpad", "", |ui| {
            choice(ui, pal, "Trackpad", &mut app.prefs.scroll_zooms, &[(false, "Move"), (true, "Zoom")]);
        });
    }

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        // Can be selected, to be copied into a report.
        let version = concat!("Gerber viewer ", env!("CARGO_PKG_VERSION"));
        ui.label(RichText::new(version).size(11.5).color(pal.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Reset to defaults").on_hover_text("Resets the settings in this window").clicked() {
                reset(&mut app.prefs);
            }
        });
    });

    if app.prefs.dark != before.0 {
        theme::apply(ui.ctx(), app.prefs.dark);
    }
    if before.1 && !app.prefs.intro {
        app.intro = crate::intro::Intro::new(false);
    }
}

/// Only what this window shows. Decisions, recent packages and colours are not its business.
fn reset(p: &mut Prefs) {
    let Prefs { dark, follow_system, compact, intro, mils, zoom_speed, scroll_zooms, .. } = Prefs::default();
    *p = Prefs { dark, follow_system, compact, intro, mils, zoom_speed, scroll_zooms, ..std::mem::take(p) };
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(text).strong().font(theme::strong(13.0)));
    ui.add_space(4.0);
}

/// Name and explanation on the left, the control on the right.
fn row(ui: &mut Ui, pal: &Palette, name: &str, help: &str, add: impl FnOnce(&mut Ui)) {
    let height = if help.is_empty() { 32.0 } else { 42.0 };
    ui.allocate_ui_with_layout(vec2(ui.available_width(), height), Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(height);
        add(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.vertical(|ui| {
                let text = if help.is_empty() { 17.0 } else { 33.0 };
                ui.add_space(((height - text) / 2.0).round());
                ui.add(egui::Label::new(RichText::new(name).size(13.0)).selectable(false));
                if !help.is_empty() {
                    ui.add(egui::Label::new(RichText::new(help).size(11.5).color(pal.muted)).selectable(false));
                }
            });
        });
    });
}

/// Choices in one box, the current one lit like a ribbon button. Returns whether it changed.
fn choice<T: PartialEq + Copy>(ui: &mut Ui, pal: &Palette, name: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    const W: f32 = 68.0;
    let (rect, _) = ui.allocate_exact_size(vec2(W * options.len() as f32, 24.0), Sense::hover());
    let edge = Stroke::new(1.0, pal.card_stroke);
    ui.painter().rect(rect, 4, ui.visuals().extreme_bg_color, edge, StrokeKind::Inside);
    let mut changed = false;
    for (i, &(v, text)) in options.iter().enumerate() {
        let cell = egui::Rect::from_min_size(rect.min + vec2(W * i as f32, 0.0), vec2(W, rect.height()));
        let resp: Response = ui.interact(cell, ui.scope_id().with((name, i)), Sense::click());
        if resp.clicked() && *value != v {
            *value = v;
            changed = true;
        }
        let on = *value == v;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, format!("{name}: {text}")));
        let p = ui.painter();
        if on {
            let line = Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.5));
            p.rect(cell, 4, theme::ACCENT.gamma_multiply(0.18), line, StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(cell.shrink(1.0), 3, pal.hover);
        }
        if resp.has_focus() {
            p.rect_stroke(cell.shrink(3.0), 2, Stroke::new(1.0, theme::ACCENT), StrokeKind::Inside);
        }
        let color = if on { ui.visuals().strong_text_color() } else { pal.icon };
        p.text(cell.center(), egui::Align2::CENTER_CENTER, text, FontId::proportional(12.0), color);
    }
    changed
}
