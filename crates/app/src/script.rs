//! Test driver: `FABVIEW_SCRIPT=file` runs one command per line through real input events.
//!
//! `click x y`, `double x y`, `ctrl on` or `ctrl off`, `shift on` or `shift off`, `move x y`, `drag x y x y`, `scroll x y amount`, `type text`, `press Key`,
//! `do ActionName`, `wait` (until idle and no panel is open), `frames n`, `shot file.png`, `report file.html`,
//! `key cmd+shift+o` and `tap x y times` (through the system, macOS only), `hover file` and `drop file` (several with `|` between),
//! `swipe x y dx dy` (two fingers), `pinch x y factor`,
//! `later ms step` (macOS only, also while a panel is open; the steps are in src/mac.rs),
//! `menu file.txt` (macOS only), `state file.txt` (adds a line), `size width height`,
//! `intro seconds` (hold the start animation there), `ribbon file.json` (what the last frame drew), `quit`

use crate::app::{Action, App};
use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use std::collections::VecDeque;

#[derive(Default)]
pub struct Script {
    lines: VecDeque<String>,
    events: VecDeque<Vec<Event>>,
    pause: u32,
    /// Keys were pressed by the script. All others are not meant for it.
    keys: bool,
    hovered: Vec<std::path::PathBuf>,
    dropped: Vec<std::path::PathBuf>,
}

impl Script {
    pub fn from_env() -> Script {
        let text = std::env::var("FABVIEW_SCRIPT").ok().and_then(|f| std::fs::read_to_string(f).ok());
        let lines = text.unwrap_or_default().lines().map(str::to_string).collect();
        Script { lines, pause: 5, ..Default::default() }
    }

    pub fn feed(&mut self, input: &mut egui::RawInput) {
        if self.lines.is_empty() && self.events.is_empty() {
            return;
        }
        // Ignore the real mouse while the script runs.
        input.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone | Event::MouseMoved(_)));
        for f in &self.hovered {
            input.hovered_files.push(egui::HoveredFile { path: Some(f.clone()), ..Default::default() });
        }
        for f in std::mem::take(&mut self.dropped) {
            self.hovered.clear();
            input.hovered_files.clear();
            input.dropped_files.push(std::sync::Arc::new(Dropped(f)));
        }
        if !self.keys {
            input.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Paste(_)));
        }
        input.events.extend(self.events.pop_front().unwrap_or_default());
    }
}

#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn button(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

pub fn step(app: &mut App, ctx: &egui::Context) {
    let ribbon = ribbon::audit::take(ctx);
    let busy = app.busy().is_some();
    #[cfg(target_os = "macos")]
    let busy = busy || crate::mac::panel_open();
    #[cfg(target_os = "linux")]
    let busy = busy || crate::linux::dialog_open();
    let s = app.script();
    if s.lines.is_empty() {
        return;
    }
    ctx.request_repaint();
    if !s.events.is_empty() {
        return;
    }
    if s.pause > 0 {
        s.pause -= 1;
        return;
    }
    let Some(line) = s.lines.pop_front() else { return };
    let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
    let n: Vec<f32> = rest.split(' ').filter_map(|v| v.parse().ok()).collect();
    let at = |i: usize| pos2(n[i], n[i + 1]);
    s.pause = 3;
    s.keys = word == "key";
    match word {
        "wait" if busy => s.lines.push_front(line.clone()),
        "frames" => s.pause = n[0] as u32,
        "move" => s.events.push_back(vec![Event::PointerMoved(at(0))]),
        "click" => {
            s.events.push_back(vec![Event::PointerMoved(at(0))]);
            s.events.push_back(vec![button(at(0), true)]);
            s.events.push_back(vec![button(at(0), false)]);
        }
        "double" => {
            s.events.push_back(vec![Event::PointerMoved(at(0))]);
            for down in [true, false, true, false] {
                s.events.push_back(vec![button(at(0), down)]);
            }
        }
        "ctrl" => {
            let m = if rest == "on" { Modifiers::COMMAND.plus(Modifiers::CTRL) } else { Modifiers::NONE };
            s.events.push_back(vec![Event::ModifiersChanged(m)]);
        }
        "shift" => {
            let m = if rest == "on" { Modifiers::SHIFT } else { Modifiers::NONE };
            s.events.push_back(vec![Event::ModifiersChanged(m)]);
        }
        "drag" => {
            s.events.push_back(vec![Event::PointerMoved(at(0))]);
            s.events.push_back(vec![button(at(0), true)]);
            for i in 1..=8 {
                s.events.push_back(vec![Event::PointerMoved(at(0).lerp(at(2), i as f32 / 8.0))]);
            }
            s.events.push_back(vec![button(at(2), false)]);
        }
        "scroll" => {
            s.events.push_back(vec![Event::PointerMoved(at(0))]);
            s.events.push_back(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, n[2]),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }]);
            s.pause = 12;
        }
        "hover" => s.hovered = rest.split('|').map(Into::into).collect(),
        "drop" => s.dropped = rest.split('|').map(Into::into).collect(),
        "swipe" => {
            s.events.push_back(vec![Event::PointerMoved(at(0))]);
            let wheel = |phase, delta| Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase,
                source: egui::MouseWheelSource::Trackpad,
                modifiers: Modifiers::NONE,
            };
            s.events.push_back(vec![wheel(egui::TouchPhase::Start, egui::Vec2::ZERO)]);
            for _ in 0..8 {
                s.events.push_back(vec![wheel(egui::TouchPhase::Move, vec2(n[2], n[3]) / 8.0)]);
            }
            s.events.push_back(vec![wheel(egui::TouchPhase::End, egui::Vec2::ZERO)]);
            s.pause = 12;
        }
        "pinch" => {
            s.events.push_back(vec![Event::PointerMoved(at(0))]);
            s.events.push_back(vec![Event::Zoom(n[2])]);
        }
        "state" => {
            use std::io::Write;
            let App { tab, which, multi, xray, finished, measuring, camera, prefs, search, fit, whole, part, picked, .. } = &*app;
            let net = picked.as_ref().and_then(|p| p.net);
            let focus = ctx.memory(|m| m.focused()).is_some();
            let line = format!(
                "{tab:?} max={:?} which={which} multi={multi} xray={xray} finished={finished} measuring={measuring} compact={} dark={} \
                 mils={} zoom={:.3} centre={:.0},{:.0} flip={} whole={whole} fit={fit} search={search:?} focus={focus} part={part:?} net={net:?}",
                ctx.input(|i| i.viewport().maximized), prefs.compact, prefs.dark, prefs.mils, camera.zoom, camera.centre[0], camera.centre[1], camera.flip,
            );
            let f = std::fs::OpenOptions::new().create(true).append(true).open(rest);
            f.and_then(|mut f| writeln!(f, "{line}")).expect("state file");
        }
        #[cfg(target_os = "macos")]
        "tap" => crate::mac::tap(n[0] as f64, n[1] as f64, n[2] as isize),
        #[cfg(target_os = "macos")]
        "later" => {
            let (ms, step) = rest.split_once(' ').expect("time and step");
            crate::mac::later(ms.parse().expect("time"), step);
            s.pause = 0;
        }
        #[cfg(target_os = "macos")]
        "menu" => std::fs::write(rest, crate::mac::describe_menu()).expect("menu file"),
        #[cfg(target_os = "macos")]
        "key" => crate::mac::press(rest),
        "press" => {
            let key = egui::Key::from_name(rest).expect("key name");
            for pressed in [true, false] {
                s.events.push_back(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
            }
        }
        "type" => s.events.push_back(vec![Event::Text(rest.to_string())]),
        "do" => match Action::ALL.iter().find(|a| format!("{a:?}") == rest) {
            Some(a) => app.run(*a, ctx),
            None => eprintln!("unknown action {rest}"),
        },
        "size" => {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(n[0], n[1])));
            s.pause = 15;
        }
        "ribbon" => {
            let text = format!("{{\"width\": {}, \"commands\": {ribbon}}}", ctx.content_rect().width());
            std::fs::write(rest, text).expect("ribbon file");
        }
        "intro" => {
            app.intro = crate::intro::Intro::from(n[0]);
            app.intro.hold = true;
        }
        "report" => app.export(std::path::Path::new(rest)),
        "shot" => {
            let file = rest.to_string();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
                move |image| {
                    let f = std::fs::File::create(&file).expect("screenshot file");
                    let mut e = png::Encoder::new(std::io::BufWriter::new(f), image.width() as u32, image.height() as u32);
                    e.set_color(png::ColorType::Rgba);
                    let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    e.write_header().and_then(|mut w| w.write_image_data(&bytes)).expect("screenshot");
                },
            )));
            s.pause = 6;
        }
        "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        _ => {}
    }
}
