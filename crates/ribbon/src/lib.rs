//! Ribbon toolbar for egui: tabs, labelled groups and flat icon buttons with keycaps.
//! Independent of the program that uses it.

#[cfg(feature = "audit")]
pub mod audit;
pub mod icons;
pub mod keys;
pub mod theme;

pub use icons::Icon;
pub use theme::Palette;

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};

/// Height of a group's button area (large button, or three stacked small ones).
pub const BODY_H: f32 = 54.0;
const SMALL_H: f32 = 18.0;
const COMPACT_H: f32 = 23.0;

const TAB_ROUND: egui::CornerRadius = egui::CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 };

/// Row of ribbon tabs. Returns the clicked one and the place of the current one, for [`join`].
///
/// The row must end right above the ribbon, without a margin.
pub fn tabs(ui: &mut Ui, pal: &Palette, labels: &[&str], current: usize) -> (Option<usize>, Rect) {
    let (mut clicked, mut active) = (None, Rect::NOTHING);
    ui.spacing_mut().item_spacing.x = 2.0;
    for (i, label) in labels.iter().enumerate() {
        let on = i == current;
        let col = if on { ui.visuals().strong_text_color() } else { pal.icon };
        let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), col);
        let (rect, resp) = ui.allocate_exact_size(vec2((galley.size().x + 28.0).ceil(), 26.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, *label));
        #[cfg(feature = "audit")]
        audit::tab(ui, label, on, rect);
        let p = ui.painter();
        if on {
            p.rect(rect, TAB_ROUND, pal.bar, Stroke::new(1.0, pal.card_stroke), StrokeKind::Inside);
            // The accent follows the rounded corners.
            let top = Rect::from_min_size(rect.min, vec2(rect.width(), 2.0));
            p.with_clip_rect(top).rect_filled(rect, TAB_ROUND, theme::ACCENT);
            active = rect;
        } else if resp.hovered() {
            p.rect_filled(rect, TAB_ROUND, pal.hover);
        }
        if resp.has_focus() {
            p.rect_stroke(rect.shrink(4.0), 2, Stroke::new(1.0, theme::ACCENT), StrokeKind::Inside);
        }
        p.galley(rect.center() - galley.size() / 2.0 + vec2(0.0, 1.0), galley, col);
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    (clicked, active)
}

/// Opens the ribbon's top border under the current tab, so the ribbon reads as its page.
/// Call it after the ribbon is drawn.
pub fn join(ui: &Ui, pal: &Palette, tab: Rect, ribbon: Rect) {
    #[cfg(feature = "audit")]
    audit::page(ui, ribbon);
    let r = Rect::from_min_max(pos2(tab.left(), tab.bottom() - 1.0), pos2(tab.right(), ribbon.top() + 1.0));
    let p = ui.painter();
    p.rect_filled(r, 0, pal.card_stroke);
    p.rect_filled(r.shrink2(vec2(1.0, 0.0)), 0, pal.bar);
}

/// Box that opens the command search with the given shortcut.
pub fn search_box(ui: &mut Ui, pal: &Palette, key: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(240.0, 22.0), Sense::click());
    let p = ui.painter();
    let fill = if resp.hovered() {
        pal.hover
    } else {
        ui.visuals().extreme_bg_color
    };
    p.rect(
        rect,
        4,
        fill,
        Stroke::new(1.0, pal.card_stroke),
        StrokeKind::Inside,
    );
    icons::paint(
        p,
        Icon::Search,
        Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(13.0, 13.0)),
        pal.muted,
    );
    p.text(
        pos2(rect.left() + 25.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Search commands",
        FontId::proportional(12.0),
        pal.muted,
    );
    p.text(
        pos2(rect.right() - 8.0, rect.center().y),
        Align2::RIGHT_CENTER,
        key,
        FontId::proportional(11.0),
        pal.muted.gamma_multiply(0.8),
    );
    resp.on_hover_text(format!("Search every action  ({key})"))
}

/// One button spec; drawn large, small or compact depending on the slot and the mode.
pub struct Cmd<'a> {
    icon: Icon,
    label: &'a str,
    tip: &'a str,
    on: bool,
    enabled: bool,
    /// Icon color override (e.g. the red record dot).
    tint: Option<Color32>,
    /// Minimum width, so the buttons of a stack line up.
    min_w: f32,
    /// Highlight color while `on`.
    accent: Color32,
    /// Keyboard shortcut shown as a keycap on the button.
    key: Option<Key>,
    /// No keycap until the pointer is on the button.
    quiet: bool,
    /// Icon only; the label moves to the tooltip.
    bare: bool,
    /// Amber dot on the icon: the changed one of a pair.
    mark: bool,
}

/// A button's shortcut: always shown when it is a single key, while Ctrl is held when it
/// needs Ctrl (those would make the buttons much wider).
#[derive(Clone)]
struct Key {
    text: String,
    ctrl: bool,
}

impl Key {
    /// Single keys always; Ctrl combos while Ctrl is held or the button is hovered.
    fn visible(&self, ui: &Ui, hovered: bool) -> bool {
        !self.ctrl || hovered || ui.input(|i| i.modifiers.command)
    }
}

const KEY_FONT: f32 = 9.5;
/// Even, like the button heights, so that a cap can sit exactly in the middle.
const KEY_H: f32 = 14.0;
/// From a large button's corner to its keycap; clears the outline of a selected button.
const KEY_INSET: f32 = 3.0;

fn keycap_galley(ui: &Ui, text: &str) -> std::sync::Arc<egui::Galley> {
    ui.painter().layout_no_wrap(
        text.to_string(),
        FontId::proportional(KEY_FONT),
        Color32::WHITE,
    )
}

/// Width from the glyphs actually drawn (not the advance box); single keys are square.
fn keycap_width(ui: &Ui, text: &str) -> f32 {
    (keycap_galley(ui, text).mesh_bounds.width() + 8.0)
        .round()
        .max(KEY_H)
}

/// Small keycap whose right edge is at `right`, vertically centered on `cy`. Returns its place.
fn paint_keycap(ui: &Ui, pal: &Palette, right: f32, cy: f32, text: &str, strong: bool) -> Rect {
    let p = ui.painter();
    let galley = keycap_galley(ui, text);
    let w = keycap_width(ui, text);
    // Whole screen pixels, so the outline stays crisp and the inside is symmetric.
    let ppp = ui.pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let r = Rect::from_min_size(pos2(snap(right - w), snap(cy - KEY_H / 2.0)), vec2(w, KEY_H));
    let stroke = if strong { pal.muted } else { pal.card_stroke };
    p.rect(
        r,
        3,
        ui.visuals().extreme_bg_color,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    let col = if strong {
        ui.visuals().strong_text_color()
    } else {
        pal.muted
    };
    // Center the visible glyphs (mesh bounds), not the line box: the font's ascent/line gap
    // would push the letter low.
    let target = r.center();
    let pos = target - galley.mesh_bounds.center().to_vec2();
    let pos = pos2((pos.x * ppp).round() / ppp, (pos.y * ppp).round() / ppp);
    p.galley_with_override_text_color(pos, galley, col);
    r
}

impl<'a> Cmd<'a> {
    pub fn new(icon: Icon, label: &'a str, tip: &'a str) -> Self {
        Cmd {
            icon,
            label,
            tip,
            on: false,
            enabled: true,
            tint: None,
            min_w: 0.0,
            accent: theme::ACCENT,
            key: None,
            quiet: false,
            bare: false,
            mark: false,
        }
    }
    /// Show a shortcut such as `F`, `Ctrl+O` or `⌘O` on the button.
    pub fn key(mut self, text: &str) -> Self {
        self.key = (!text.is_empty())
            .then(|| Key { text: text.to_string(), ctrl: text.starts_with("Ctrl+") || text.contains('⌘') });
        self
    }
    /// Width of the small button, for lining up a column.
    pub fn small_width(&self, ui: &Ui) -> f32 {
        let text = ui
            .painter()
            .layout_no_wrap(self.label.to_string(), FontId::proportional(12.0), Color32::WHITE);
        let key = self.key.as_ref().filter(|k| !k.ctrl && !self.quiet);
        text.size().x + 28.0 + key.map_or(0.0, |k| keycap_width(ui, &k.text) + 4.0)
    }
    pub fn label(mut self, label: &'a str) -> Self {
        self.label = label;
        self
    }
    pub fn quiet(mut self, q: bool) -> Self {
        self.quiet = q;
        self
    }
    pub fn mark(mut self, m: bool) -> Self {
        self.mark = m;
        self
    }
    pub fn bare(mut self, b: bool) -> Self {
        self.bare = b;
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn tint(mut self, c: Color32) -> Self {
        self.tint = Some(c);
        self
    }
    pub fn accent(mut self, c: Color32) -> Self {
        self.accent = c;
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.min_w = w;
        self
    }
}

fn paint_bg(ui: &Ui, pal: &Palette, rect: Rect, resp: &Response, cmd: &Cmd) {
    let p = ui.painter();
    if cmd.on {
        let fill = cmd
            .accent
            .gamma_multiply(if resp.hovered() { 0.28 } else { 0.18 });
        p.rect(
            rect,
            4,
            fill,
            Stroke::new(1.0, cmd.accent.gamma_multiply(0.5)),
            StrokeKind::Inside,
        );
    } else if cmd.enabled && (resp.hovered() || resp.has_focus()) {
        p.rect_filled(
            rect,
            4,
            if resp.is_pointer_button_down_on() {
                pal.card_stroke
            } else {
                pal.hover
            },
        );
    }
}

fn colors(pal: &Palette, cmd: &Cmd) -> (Color32, Color32) {
    let dim = if cmd.enabled { 1.0 } else { 0.38 };
    let icon = cmd.tint.unwrap_or(pal.icon).gamma_multiply(dim);
    (icon, pal.icon.gamma_multiply(dim))
}

fn finish(resp: Response, cmd: &Cmd, size: &str) -> bool {
    #[cfg(feature = "audit")]
    audit::command(&resp, cmd, size);
    #[cfg(not(feature = "audit"))]
    let _ = size;
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, cmd.enabled, cmd.on, cmd.label)
    });
    let tip = if cmd.bare { format!("{}: {}", cmd.label, cmd.tip) } else { cmd.tip.to_string() };
    cmd.enabled && resp.on_hover_text(tip).clicked()
}

/// Large button: 24 px icon over a label.
pub fn large(ui: &mut Ui, pal: &Palette, compact: bool, cmd: Cmd) -> bool {
    if compact {
        return small_h(ui, pal, cmd, COMPACT_H);
    }
    let font = FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(cmd.label.to_string(), font, Color32::WHITE);
    // Room for a corner keycap next to the 24 px icon.
    let key_w = cmd
        .key
        .as_ref()
        .filter(|k| !k.ctrl)
        .map_or(0.0, |k| keycap_width(ui, &k.text));
    let w = (galley.size().x + 8.0).max(42.0).max(2.0 * (key_w + KEY_INSET + 12.0)).ceil();
    let (rect, resp) = ui.allocate_exact_size(
        vec2(w, BODY_H),
        if cmd.enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    paint_bg(ui, pal, rect, &resp, &cmd);
    let (ic, tc) = colors(pal, &cmd);
    let p = ui.painter();
    icons::paint_accent(
        p,
        cmd.icon,
        cmd.mark,
        Rect::from_center_size(pos2(rect.center().x, rect.top() + 18.0), vec2(24.0, 24.0)),
        ic,
        cmd.tint.unwrap_or(pal.tone(cmd.icon.hue())),
    );
    p.galley_with_override_text_color(
        pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 35.0),
        galley,
        tc,
    );
    if let Some(k) = cmd
        .key
        .as_ref()
        .filter(|k| cmd.enabled && k.visible(ui, resp.hovered()))
    {
        let _cap = paint_keycap(
            ui,
            pal,
            rect.right() - KEY_INSET,
            rect.top() + KEY_INSET + KEY_H / 2.0,
            &k.text,
            resp.hovered(),
        );
        #[cfg(feature = "audit")]
        audit::keycap(ui, &k.text, _cap, rect, "large");
    }
    finish(resp, &cmd, "large")
}

pub fn small(ui: &mut Ui, pal: &Palette, compact: bool, cmd: Cmd) -> bool {
    small_h(ui, pal, cmd, if compact { COMPACT_H } else { SMALL_H })
}

/// Small button: 16 px icon left of the label.
fn small_h(ui: &mut Ui, pal: &Palette, cmd: Cmd, h: f32) -> bool {
    let font = FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(cmd.label.to_string(), font, Color32::WHITE);
    // Compact bar: keycaps only on hover, so the single row stays short.
    let compact = h == COMPACT_H;
    let quiet = compact || cmd.quiet;
    let key_w = cmd
        .key
        .as_ref()
        .filter(|k| !k.ctrl && !quiet)
        .map_or(0.0, |k| keycap_width(ui, &k.text) + 4.0);
    let label_w = if cmd.bare { -2.0 } else { galley.size().x + 4.0 };
    let (rect, resp) = ui.allocate_exact_size(
        vec2((label_w + 24.0 + key_w).max(cmd.min_w).ceil(), h),
        if cmd.enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    paint_bg(ui, pal, rect, &resp, &cmd);
    let (ic, tc) = colors(pal, &cmd);
    let p = ui.painter();
    icons::paint_accent(
        p,
        cmd.icon,
        cmd.mark,
        Rect::from_center_size(pos2(rect.left() + 11.0, rect.center().y), vec2(16.0, 16.0)),
        ic,
        cmd.tint.unwrap_or(pal.small_tone(cmd.icon.hue())),
    );
    if !cmd.bare {
        let at = pos2(rect.left() + 23.0, rect.center().y - galley.size().y / 2.0);
        p.galley_with_override_text_color(at, galley, tc);
    }
    let hovered = resp.hovered();
    if let Some(k) = cmd
        .key
        .as_ref()
        .filter(|k| cmd.enabled && !cmd.bare && k.visible(ui, hovered) && (!quiet || hovered || k.ctrl))
    {
        let _cap = paint_keycap(
            ui,
            pal,
            rect.right() - 4.0,
            rect.center().y,
            &k.text,
            hovered,
        );
        #[cfg(feature = "audit")]
        audit::keycap(ui, &k.text, _cap, rect, if compact { "compact" } else { "small" });
    }
    finish(resp, &cmd, if compact { "compact" } else { "small" })
}

/// Row of equal buttons as wide as the space, for a side panel: 20 px icon over a label, and a keycap in the corner.
/// Without room for every label or keycap they are all left out. Returns the clicked one.
pub fn tiles(ui: &mut Ui, pal: &Palette, items: Vec<Cmd>) -> Option<usize> {
    const GAP: f32 = 2.0;
    let n = items.len() as f32;
    let w = ((ui.available_width() - GAP * (n - 1.0)) / n).floor();
    let labels = |size: f32| -> Vec<_> {
        let font = FontId::proportional(size);
        items.iter().map(|c| ui.painter().layout_no_wrap(c.label.to_string(), font.clone(), Color32::WHITE)).collect()
    };
    let fits = |l: &[std::sync::Arc<egui::Galley>]| l.iter().all(|g| g.size().x + 2.0 <= w);
    let mut names = labels(12.0);
    if !fits(&names) {
        names = labels(11.0);
    }
    let bare = !fits(&names);
    // From the right edge to the icon.
    let caps = items.iter().filter_map(|c| c.key.as_ref()).map(|k| keycap_width(ui, &k.text)).fold(0.0, f32::max) + 2.0;
    let capped = w >= caps + 22.0;
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for (i, (cmd, label)) in items.into_iter().zip(names).enumerate() {
            let sense = if cmd.enabled { Sense::click() } else { Sense::hover() };
            let (rect, resp) = ui.allocate_exact_size(vec2(w, if bare { 28.0 } else { 45.0 }), sense);
            paint_bg(ui, pal, rect, &resp, &cmd);
            let (ic, tc) = colors(pal, &cmd);
            // In the middle, or as close to it as the keycap allows.
            let x = if capped { rect.center().x.min(rect.right() - caps - 10.0) } else { rect.center().x };
            icons::paint_accent(
                ui.painter(),
                cmd.icon,
                cmd.mark,
                Rect::from_center_size(pos2(x, rect.top() + 14.0), vec2(20.0, 20.0)),
                ic,
                cmd.tint.unwrap_or(pal.small_tone(cmd.icon.hue())),
            );
            if !bare {
                let at = pos2(rect.center().x - label.size().x / 2.0, rect.top() + 27.0);
                ui.painter().galley_with_override_text_color(at, label, tc);
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, cmd.enabled, cmd.on, cmd.label));
            let mut tip = if bare { format!("{}: {}", cmd.label, cmd.tip) } else { cmd.tip.to_string() };
            if let (true, Some(k)) = (capped && cmd.enabled, &cmd.key) {
                paint_keycap(ui, pal, rect.right() - 2.0, rect.top() + 2.0 + KEY_H / 2.0, &k.text, resp.hovered());
            } else if let Some(k) = &cmd.key {
                tip += &format!("  ({})", k.text);
            }
            if resp.on_hover_text(tip).clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// Column of up to three small buttons, as wide as the widest (a single row in compact mode).
/// Returns the clicked one.
pub fn stack(ui: &mut Ui, pal: &Palette, compact: bool, items: Vec<Cmd>) -> Option<usize> {
    let mut clicked = None;
    let w = if compact { 0.0 } else { items.iter().map(|c| c.small_width(ui)).fold(0.0, f32::max).ceil() };
    let add = |ui: &mut Ui| {
        for (i, c) in items.into_iter().enumerate() {
            if small(ui, pal, compact, Cmd { min_w: w, ..c }) {
                clicked = Some(i);
            }
        }
    };
    if compact {
        add(ui);
        return clicked;
    }
    ui.allocate_ui_with_layout(vec2(w, BODY_H), Layout::top_down(Align::LEFT), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Also with fewer than three, or the group title would move up.
        ui.set_min_height(BODY_H);
        add(ui)
    });
    clicked
}

/// Sizes the ribbon can take, widest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Room {
    /// Space to spare: everything used often is large.
    Wide,
    /// Secondary commands are small.
    Normal,
    /// Only what matters most is large.
    Tight,
    /// Everything is small and shortcuts appear on hover, so that nothing is cut off.
    Narrow,
}

/// Draw the content at the widest size that fits. `content` must change whenever other commands
/// are shown, because the widths are remembered for it.
pub fn fit(ui: &mut Ui, content: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui, Room)) {
    let id = ui.scope_id().with(("ribbon widths", content, ui.pixels_per_point().to_bits()));
    let mut widths: [Option<f32>; 4] = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let space = ui.available_width();
    let rooms = [Room::Wide, Room::Normal, Room::Tight, Room::Narrow];
    let pick = |w: &[Option<f32>; 4]| (0..3).find(|&i| w[i].is_none_or(|w| w <= space)).unwrap_or(3);
    let i = pick(&widths);
    let used = ui.horizontal(|ui| add(ui, rooms[i])).response.rect.width();
    widths[i] = Some(used);
    ui.data_mut(|d| d.insert_temp(id, widths));
    if pick(&widths) != i {
        // Try the next size before anything reaches the screen.
        ui.ctx().request_discard("ribbon size");
    }
}

/// Space beside a control that is not a flat button; those bring their own.
pub const FIELD_PAD: f32 = 10.0;
const FIELD_GAP: f32 = 8.0;

/// Labels with an input each, in the middle of a group with space around them.
pub fn fields<R>(ui: &mut Ui, compact: bool, rows: usize, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(FIELD_PAD);
    let r = if compact {
        add(ui)
    } else {
        ui.vertical(|ui| {
            ui.set_min_height(BODY_H);
            let gap = 4.0;
            let h = rows as f32 * (ui.spacing().interact_size.y + gap) - gap;
            ui.spacing_mut().item_spacing.y = gap;
            ui.add_space(((BODY_H - h) / 2.0).round());
            add(ui)
        })
        .inner
    };
    // Back onto whole pixels: text is any width, and what follows would be blurred.
    let x = ui.cursor().left();
    ui.add_space(FIELD_PAD + x.ceil() - x);
    r
}

/// One label and its input.
pub fn field(ui: &mut Ui, pal: &Palette, label: &str, input: impl FnOnce(&mut Ui) -> Response) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = FIELD_GAP;
        let _l = ui.label(egui::RichText::new(label).size(12.0).color(pal.icon));
        let r = input(ui);
        #[cfg(feature = "audit")]
        audit::field(ui, label, _l.rect, r.rect);
        r
    })
    .inner
}

/// Labeled group with a divider on its right.
pub fn group(ui: &mut Ui, pal: &Palette, compact: bool, title: &str, add: impl FnOnce(&mut Ui)) {
    #[cfg(feature = "audit")]
    audit::group(ui, title);
    if compact {
        add(ui);
    } else {
        let font = FontId::proportional(10.5);
        let title_w = ui
            .painter()
            .layout_no_wrap(title.to_string(), font.clone(), pal.muted)
            .size()
            .x;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let row = ui.horizontal(|ui| {
                ui.set_min_width(title_w + 4.0);
                add(ui)
            });
            let (lab, _) =
                ui.allocate_exact_size(vec2(row.response.rect.width(), 13.0), Sense::hover());
            #[cfg(feature = "audit")]
            audit::title(ui, title, lab);
            ui.painter().text(
                pos2(lab.center().x, lab.bottom() - 1.0),
                Align2::CENTER_BOTTOM,
                title,
                font,
                pal.muted,
            );
        });
    }
    ui.add_space(1.0);
    let (sep, _) = ui.allocate_exact_size(
        vec2(
            1.0,
            if compact {
                COMPACT_H - 4.0
            } else {
                BODY_H + 9.0
            },
        ),
        Sense::hover(),
    );
    #[cfg(feature = "audit")]
    audit::end(ui, sep.center().x);
    ui.painter().line_segment(
        [sep.center_top(), sep.center_bottom()],
        Stroke::new(1.0, pal.card_stroke),
    );
    ui.add_space(1.0);
}

