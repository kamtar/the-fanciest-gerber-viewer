//! What macOS expects of an app: a menu bar, and opening what is double-clicked in Finder or
//! dropped on the Dock icon.
//!
//! AppKit calls in here outside of a frame, so requests wait in a queue until [`take`] is called
//! from the next one.

use crate::app::{Action, App};
use eframe::egui::{self, Event, Key, Modifiers};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, NSObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationWillFinishLaunchingNotification, NSControlStateValueOff,
    NSControlStateValueOn, NSEventModifierFlags, NSMenu, NSMenuItem, NSPasteboard,
    NSPasteboardTypeString, NSWorkspace,
};
use objc2_foundation::{NSArray, NSNotification, NSNotificationCenter, NSString, NSURL};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

type Answer = Box<dyn FnOnce(&mut App, &egui::Context) + Send>;

pub enum Request {
    Run(Action),
    Open(Vec<PathBuf>),
    /// Entry of the recent list.
    Recent(usize),
    ForgetRecent,
    /// Something was chosen in a panel.
    Then(Answer),
}

static QUEUE: Mutex<Vec<Request>> = Mutex::new(Vec::new());
/// What the Edit menu means to egui.
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static CONTEXT: OnceLock<egui::Context> = OnceLock::new();
/// For every action whether it can be used and whether it is switched on.
static STATE: Mutex<Vec<(Action, bool, bool)>> = Mutex::new(Vec::new());

fn push(r: Request) {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push(r);
    if let Some(c) = CONTEXT.get() {
        c.request_repaint();
    }
}

/// An open or save panel is on screen.
pub fn panel_open() -> bool {
    MainThreadMarker::new().is_some_and(|m| NSApplication::sharedApplication(m).modalWindow().is_some())
}

/// What the menu, panels and Finder asked for since the last call. Waits while a panel is open.
pub fn take() -> Vec<Request> {
    if panel_open() {
        return Vec::new();
    }
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Input from the Edit menu since the last call.
pub fn events() -> Vec<Event> {
    std::mem::take(&mut *EVENTS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Selectors of the Edit menu; the items are tagged with their place in here.
fn edits() -> [Sel; 6] {
    [sel!(undo:), sel!(redo:), sel!(cut:), sel!(copy:), sel!(paste:), sel!(selectAll:)]
}

fn edit_event(tag: usize) -> Option<Event> {
    let press = |key, shift| {
        let modifiers = Modifiers { shift, mac_cmd: true, command: true, ..Modifiers::NONE };
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    };
    Some(match tag {
        0 => press(Key::Z, false),
        1 => press(Key::Z, true),
        2 => Event::Cut,
        3 => Event::Copy,
        // SAFETY: a constant string of AppKit.
        4 => Event::Paste(NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString })?.to_string()),
        _ => press(Key::A, false),
    })
}

/// Tell the menu what is possible at the moment.
pub fn update(state: Vec<(Action, bool, bool)>) {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = state;
}

define_class!(
    // SAFETY: NSObject has no requirements for subclasses, and there is no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GerberViewerMenuTarget"]
    struct Target;

    impl Target {
        #[unsafe(method(runAction:))]
        fn run_action(&self, item: &NSMenuItem) {
            if let Some(a) = Action::ALL.get(item.tag() as usize) {
                push(Request::Run(*a));
            }
        }

        #[unsafe(method(openRecent:))]
        fn open_recent(&self, item: &NSMenuItem) {
            push(Request::Recent(item.tag() as usize));
        }

        #[unsafe(method(forgetRecent:))]
        fn forget_recent(&self, _: &NSMenuItem) {
            push(Request::ForgetRecent);
        }

        /// The text fields of our window belong to egui, which AppKit knows nothing about. Those
        /// of open and save panels are left to AppKit.
        #[unsafe(method(edit:))]
        fn edit(&self, item: &NSMenuItem) {
            let (tag, app) = (item.tag() as usize, NSApplication::sharedApplication(self.mtm()));
            if app.modalWindow().is_some() {
                // SAFETY: these take the sender, whoever answers them.
                unsafe { app.sendAction_to_from(edits()[tag.min(5)], None, Some(item)) };
            } else if let Some(e) = edit_event(tag) {
                EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(e);
                CONTEXT.get().into_iter().for_each(egui::Context::request_repaint);
            }
        }

        /// Greys out what cannot be used and ticks what is on, each time a menu opens.
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, item: &NSMenuItem) -> Bool {
            if item.action() == Some(sel!(edit:)) {
                return Bool::YES;
            }
            // An open panel is on screen: it must be answered first.
            if NSApplication::sharedApplication(self.mtm()).modalWindow().is_some() {
                return Bool::NO;
            }
            if item.action() != Some(sel!(runAction:)) {
                return Bool::YES;
            }
            let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let a = Action::ALL.get(item.tag() as usize);
            let Some((_, enabled, on)) = state.iter().find(|s| Some(&s.0) == a) else { return Bool::NO };
            item.setState(if *on { NSControlStateValueOn } else { NSControlStateValueOff });
            Bool::new(*enabled)
        }

        #[unsafe(method(showPanel:))]
        fn show_panel(&self, _: Option<&AnyObject>) {
            if let Some(f) = PANEL.take() {
                f();
                // Requests may have waited for this.
                CONTEXT.get().into_iter().for_each(egui::Context::request_repaint);
            }
        }

        #[cfg(feature = "script")]
        #[unsafe(method(testStep:))]
        fn test_step(&self, step: &NSString) {
            test_step(self.mtm(), &step.to_string());
        }

        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _: &NSNotification) {
            accept_files(self.mtm());
        }
    }
);

/// Called by AppKit with the files to open.
extern "C-unwind" fn open_urls(_: &AnyObject, _: Sel, _: &NSApplication, urls: &NSArray<NSURL>) {
    let v: Vec<PathBuf> = urls.iter().filter_map(|u| Some(PathBuf::from(u.path()?.to_string()))).collect();
    if !v.is_empty() {
        push(Request::Open(v));
    }
}

/// winit's application delegate cannot open files, so it is taught to.
fn accept_files(mtm: MainThreadMarker) {
    let Some(d) = NSApplication::sharedApplication(mtm).delegate() else { return };
    // SAFETY: every delegate is an object, and the function has the signature AppKit calls
    // `application:openURLs:` with: nothing returned, then self, selector and two objects.
    unsafe {
        let d: *const AnyObject = Retained::as_ptr(&d).cast();
        let class: *const AnyClass = (*d).class();
        let f: extern "C-unwind" fn(&AnyObject, Sel, &NSApplication, &NSArray<NSURL>) = open_urls;
        let f: Imp = std::mem::transmute(f);
        objc2::ffi::class_addMethod(class.cast_mut(), sel!(application:openURLs:), f, c"v@:@@".as_ptr());
    }
}

thread_local! {
    /// AppKit does not keep the objects that menu items and notifications call.
    static TARGET: std::cell::OnceCell<Retained<Target>> = const { std::cell::OnceCell::new() };
    /// The panel to show after the current frame.
    static PANEL: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

/// Shows a panel once the current frame is done, and hands its answer to a later one.
///
/// While a panel is open AppKit goes on calling winit, when the panel is resized for example, and
/// winit aborts the program if that happens inside of a frame.
pub fn ask<T: Send + 'static>(
    panel: impl FnOnce() -> Option<T> + 'static,
    then: impl FnOnce(&mut App, T, &egui::Context) + Send + 'static,
) {
    // One at a time.
    let Some(mtm) = MainThreadMarker::new().filter(|_| !panel_open()) else { return };
    PANEL.set(Some(Box::new(move || {
        if let Some(v) = panel() {
            push(Request::Then(Box::new(move |app, ctx| then(app, v, ctx))));
        }
    })));
    // SAFETY: the selector exists on the target and takes an object, which may be nil.
    unsafe {
        let none: Option<&AnyObject> = None;
        let _: () = msg_send![&target(mtm), performSelector: sel!(showPanel:), withObject: none, afterDelay: 0.0f64];
    }
}

fn target(mtm: MainThreadMarker) -> Retained<Target> {
    // SAFETY: plain `init` of a class without instance variables.
    TARGET.with(|t| t.get_or_init(|| unsafe { msg_send![Target::alloc(mtm), init] }).clone())
}

/// Call before the window is created: files given at launch arrive before that.
pub fn prepare() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: the selector exists on the target, which lives as long as the program.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &target(mtm),
            sel!(willFinishLaunching:),
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
        );
    }
}

pub struct Menu {
    mtm: MainThreadMarker,
    recent: Retained<NSMenu>,
    shown: Option<Vec<String>>,
}

/// One line of a menu.
enum Line {
    /// Title and key with ⌘; a capital needs ⇧ as well.
    Do(Action, &'static str, &'static str),
    /// Handled by AppKit itself: title, selector, key and its modifiers.
    System(&'static str, Sel, &'static str, NSEventModifierFlags),
    /// Title, place in [`edits`] and key.
    Edit(&'static str, isize, &'static str),
    Recent,
    Gap,
}

impl Menu {
    pub fn install(ctx: &egui::Context) -> Option<Menu> {
        let _ = CONTEXT.set(ctx.clone());
        let mtm = MainThreadMarker::new()?;
        let app = NSApplication::sharedApplication(mtm);
        let mut menu = Menu { mtm, recent: NSMenu::new(mtm), shown: None };
        let bar = NSMenu::new(mtm);
        use Action::*;
        use Line::*;
        let cmd = NSEventModifierFlags::Command;
        let name = "Gerber Viewer";
        let app_menu = menu.menu(&bar, name, vec![
            System("About Gerber Viewer", sel!(orderFrontStandardAboutPanel:), "", cmd),
            Gap,
            Do(Settings, "Settings…", ","),
            Gap,
            System("Hide Gerber Viewer", sel!(hide:), "h", cmd),
            System("Hide Others", sel!(hideOtherApplications:), "h", cmd | NSEventModifierFlags::Option),
            System("Show All", sel!(unhideAllApplications:), "", cmd),
            Gap,
            System("Quit Gerber Viewer", sel!(terminate:), "q", cmd),
        ]);
        let services = NSMenu::new(mtm);
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str("Services"));
        item.setSubmenu(Some(&services));
        app_menu.insertItem_atIndex(&item, 4);
        app_menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 5);
        app.setServicesMenu(Some(&services));
        menu.menu(&bar, "File", vec![
            Do(Open, "Open…", "o"),
            Recent,
            Do(AddFiles, "Add Files…", ""),
            Gap,
            Do(OpenChanged, "Open Changed Package…", "O"),
            Do(Swap, "Swap Packages", ""),
            Gap,
            Do(ExportReport, "Export Report…", "e"),
            Gap,
            System("Close Window", sel!(performClose:), "w", cmd),
        ]);
        // Without these the shortcuts do nothing in the text fields of open and save panels.
        menu.menu(&bar, "Edit", vec![
            Edit("Undo", 0, "z"),
            Edit("Redo", 1, "Z"),
            Gap,
            Edit("Cut", 2, "x"),
            Edit("Copy", 3, "c"),
            Edit("Paste", 4, "v"),
            Edit("Select All", 5, "a"),
        ]);
        menu.menu(&bar, "View", vec![
            Do(TabView, "One Package", ""),
            Do(TabCompare, "Compare Packages", ""),
            Gap,
            Do(Fit, "Fit Board", ""),
            Do(ZoomIn, "Zoom In", ""),
            Do(ZoomOut, "Zoom Out", ""),
            Do(Flip, "From Below", ""),
            Gap,
            Do(Plain, "As Layers", ""),
            Do(Xray, "X-ray", ""),
            Do(Finished, "Finished Board", ""),
            Gap,
            Do(Multiview, "Multiview", ""),
            Do(Parts, "Parts List", ""),
            Do(Placement, "Placement", ""),
            Gap,
            Do(Measure, "Measure", ""),
            Do(Units, "Show Mils", ""),
            Do(ScrollZooms, "Zoom by Scrolling on the Trackpad", ""),
            Gap,
            Do(Compact, "Compact Ribbon", ""),
            Do(FollowSystem, "Match System Appearance", ""),
            Do(Theme, "Dark Appearance", ""),
            System(
                "Enter Full Screen",
                sel!(toggleFullScreen:),
                "f",
                cmd | NSEventModifierFlags::Control,
            ),
        ]);
        menu.menu(&bar, "Layers", vec![
            Do(LayersTop, "Top Side", ""),
            Do(LayersBottom, "Bottom Side", ""),
            Do(LayersCopper, "Copper", ""),
            Do(LayersDrills, "Drills and Outline", ""),
            Do(LayersAll, "All Layers", ""),
            Gap,
            Do(LayerUp, "Layer Above", ""),
            Do(LayerDown, "Layer Below", ""),
        ]);
        menu.menu(&bar, "Compare", vec![
            Do(Differences, "Differences", ""),
            Do(Swipe, "Swipe", ""),
            Do(SideBySide, "Side by Side", ""),
            Do(Blink, "Blink", ""),
            Do(Holes, "Holes", ""),
            Gap,
            Do(NextChange, "Next Change", ""),
            Do(PreviousChange, "Previous Change", ""),
            Do(Accept, "Accept Change", ""),
            Do(Reject, "Reject Change", ""),
            Gap,
            Do(ShowOther, "Show Other Package", ""),
        ]);
        let window = menu.menu(&bar, "Window", vec![
            System("Minimize", sel!(performMiniaturize:), "m", cmd),
            System("Zoom", sel!(performZoom:), "", cmd),
            Gap,
            System("Bring All to Front", sel!(arrangeInFront:), "", cmd),
        ]);
        let help = menu.menu(&bar, "Help", vec![Do(Search, "Search Commands…", "k")]);
        app.setMainMenu(Some(&bar));
        app.setWindowsMenu(Some(&window));
        app.setHelpMenu(Some(&help));
        Some(menu)
    }

    fn menu(&mut self, bar: &NSMenu, title: &str, lines: Vec<Line>) -> Retained<NSMenu> {
        let mtm = self.mtm;
        let m = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
        for l in lines {
            match l {
                Line::Gap => m.addItem(&NSMenuItem::separatorItem(mtm)),
                Line::System(title, action, key, flags) => {
                    let i = self.item(title, action, key);
                    i.setKeyEquivalentModifierMask(flags);
                    m.addItem(&i);
                }
                Line::Edit(title, tag, key) => {
                    let i = self.item(title, sel!(edit:), key);
                    i.setTag(tag);
                    self.aim(&i);
                    m.addItem(&i);
                }
                Line::Do(a, title, key) => {
                    let i = self.item(title, sel!(runAction:), key);
                    i.setTag(Action::ALL.iter().position(|b| *b == a).map_or(-1, |i| i as isize));
                    i.setToolTip(Some(&NSString::from_str(a.info().1)));
                    self.aim(&i);
                    m.addItem(&i);
                }
                Line::Recent => {
                    let i = NSMenuItem::new(mtm);
                    i.setTitle(&NSString::from_str("Open Recent"));
                    self.recent = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Open Recent"));
                    i.setSubmenu(Some(&self.recent));
                    m.addItem(&i);
                }
            }
        }
        let i = NSMenuItem::new(mtm);
        i.setTitle(&NSString::from_str(title));
        i.setSubmenu(Some(&m));
        bar.addItem(&i);
        m
    }

    fn item(&self, title: &str, action: Sel, key: &str) -> Retained<NSMenuItem> {
        let (title, key) = (NSString::from_str(title), NSString::from_str(key));
        // SAFETY: the selectors used here all exist and take the sender.
        unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(self.mtm), &title, Some(action), &key)
        }
    }

    /// Send the item's action to our target instead of to whatever has the focus.
    fn aim(&self, i: &NSMenuItem) {
        // SAFETY: the target answers all selectors used with it and is never freed.
        unsafe { i.setTarget(Some(&target(self.mtm))) };
    }

    /// Fill the `Open Recent` menu; cheap when nothing changed.
    pub fn set_recent(&mut self, names: Vec<String>) {
        if self.shown.as_ref() == Some(&names) {
            return;
        }
        self.recent.removeAllItems();
        for (k, n) in names.iter().enumerate() {
            let i = self.item(n, sel!(openRecent:), "");
            i.setTag(k as isize);
            self.aim(&i);
            self.recent.addItem(&i);
        }
        if !names.is_empty() {
            self.recent.addItem(&NSMenuItem::separatorItem(self.mtm));
        }
        let clear = self.item("Clear Menu", sel!(forgetRecent:), "");
        if !names.is_empty() {
            self.aim(&clear);
        }
        self.recent.addItem(&clear);
        self.shown = Some(names);
    }
}

/// Select a file in Finder.
pub fn reveal(path: &Path) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
}

/// Open a file with the program meant for it.
pub fn show(path: &Path) {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    NSWorkspace::sharedWorkspace().openURL(&url);
}

/// For tests: presses a key the way the keyboard does, so that menu shortcuts take part.
/// `cmd+shift+o` or a single character.
#[cfg(feature = "script")]
pub fn press(keys: &str) {
    use objc2_app_kit::{NSEvent, NSEventType};
    use objc2_foundation::{NSPoint, NSProcessInfo};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let mut flags = NSEventModifierFlags::empty();
    let mut key = "";
    for k in keys.split('+') {
        match k {
            "cmd" => flags |= NSEventModifierFlags::Command,
            "shift" => flags |= NSEventModifierFlags::Shift,
            "alt" => flags |= NSEventModifierFlags::Option,
            "ctrl" => flags |= NSEventModifierFlags::Control,
            k => key = k,
        }
    }
    // Places on the keyboard, for the few keys that tests need.
    let (text, code) = match key {
        "tab" => ("\t", 48),
        "esc" => ("\u{1b}", 53),
        "enter" => ("\r", 36),
        "left" => ("\u{f702}", 123),
        "right" => ("\u{f703}", 124),
        "down" => ("\u{f701}", 125),
        "up" => ("\u{f700}", 126),
        k => {
            const PLACES: [(&str, u16); 24] = [
                ("a", 0), ("s", 1), ("d", 2), ("f", 3), ("h", 4), ("x", 7), ("c", 8), ("v", 9),
                ("b", 11), ("q", 12), ("e", 14), ("r", 15), ("t", 17), ("1", 18), ("2", 19),
                ("3", 20), ("5", 23), ("o", 31), ("u", 32), ("l", 37), ("k", 40), ("n", 45),
                ("m", 46), ("w", 13),
            ];
            let Some(p) = PLACES.iter().find(|p| p.0 == k) else { return eprintln!("unknown key {k}") };
            (k, p.1)
        }
    };
    let shifted = if flags.contains(NSEventModifierFlags::Shift) { text.to_uppercase() } else { text.into() };
    let window = app.keyWindow().map_or(0, |w| w.windowNumber());
    let now = NSProcessInfo::processInfo().systemUptime();
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let (a, b) = (NSString::from_str(&shifted), NSString::from_str(text));
        let e = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind, NSPoint::new(0.0, 0.0), flags, now, window, None, &a, &b, false, code,
        );
        if let Some(e) = e {
            app.postEvent_atStart(&e, false);
        }
    }
}

/// For tests: the whole menu as text, with what can be used and what is ticked.
#[cfg(feature = "script")]
pub fn describe_menu() -> String {
    fn walk(m: &NSMenu, depth: usize, out: &mut String) {
        m.update();
        for i in m.itemArray().iter() {
            let flags = i.keyEquivalentModifierMask();
            let key = i.keyEquivalent().to_string();
            let held = [(NSEventModifierFlags::Control, "ctrl+"), (NSEventModifierFlags::Option, "alt+"),
                (NSEventModifierFlags::Shift, "shift+"), (NSEventModifierFlags::Command, "cmd+")];
            let held: String = held.iter().filter(|h| !key.is_empty() && flags.contains(h.0)).map(|h| h.1).collect();
            let sub = i.submenu();
            let state = if sub.is_some() || i.isSeparatorItem() || i.isEnabled() { "" } else { " (off)" };
            let tick = if i.state() == NSControlStateValueOn { " [x]" } else { "" };
            let name = if i.isSeparatorItem() { "---".into() } else { i.title().to_string() };
            *out += &format!("{}{name}{tick}{state}  {held}{key}\n", "    ".repeat(depth));
            if let Some(s) = sub {
                walk(&s, depth + 1, out);
            }
        }
    }
    let mut out = String::new();
    let Some(mtm) = MainThreadMarker::new() else { return out };
    if let Some(m) = NSApplication::sharedApplication(mtm).mainMenu() {
        walk(&m, 0, &mut out);
    }
    out
}

/// For tests: a click as the mouse makes it, so that the title bar gets its say. In points from
/// the top left corner of the window.
#[cfg(feature = "script")]
pub fn tap(x: f64, y: f64, times: isize) {
    use objc2_app_kit::{NSEvent, NSEventType};
    use objc2_foundation::{NSPoint, NSProcessInfo};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let Some(w) = app.keyWindow() else { return eprintln!("the window is not in front") };
    let at = NSPoint::new(x, w.frame().size.height - y);
    let now = NSProcessInfo::processInfo().systemUptime();
    for count in 1..=times {
        for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind, at, NSEventModifierFlags::empty(), now, w.windowNumber(), None, 0, count, 1.0,
            );
            if let Some(e) = e {
                app.postEvent_atStart(&e, false);
            }
        }
    }
}

/// For tests: does something after so many milliseconds, even while a panel keeps the script waiting.
#[cfg(feature = "script")]
pub fn later(ms: f64, step: &str) {
    use objc2_foundation::NSRunLoopCommonModes;
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: the selector exists on the target and takes a string; the modes are a constant of Foundation.
    unsafe {
        let modes = NSArray::from_slice(&[NSRunLoopCommonModes]);
        let due = objc2_foundation::NSProcessInfo::processInfo().systemUptime() + ms / 1000.0;
        let step = NSString::from_str(&format!("{due} {step}"));
        let _: () = msg_send![&target(mtm), performSelector: sel!(testStep:), withObject: &*step, afterDelay: ms / 1000.0, inModes: &*modes];
    }
}

/// `key cmd+a`, `drag dx dy` (the lower right corner of the panel, with the mouse), `frame w h` (of
/// the panel), `main w h` (the window behind it), `cancel` (what the button of the panel calls) or
/// `stall ms` (nothing reacts for that long). macOS wants a person to confirm a panel.
#[cfg(feature = "script")]
fn test_step(mtm: MainThreadMarker, step: &str) {
    use objc2_app_kit::{NSEvent, NSEventType};
    use objc2_foundation::{NSPoint, NSProcessInfo, NSSize};
    let app = NSApplication::sharedApplication(mtm);
    let panel = app.modalWindow();
    let (due, step) = step.split_once(' ').unwrap_or(("0", step));
    let late = NSProcessInfo::processInfo().systemUptime() - due.parse().unwrap_or(0.0);
    let size = |w: &objc2_app_kit::NSWindow| (w.frame().size.width, w.frame().size.height);
    let frames = CONTEXT.get().map_or(0, egui::Context::cumulative_pass_nr);
    eprintln!("{step}: {:.0} ms late, frame {frames}, panel {:?}", late * 1000.0, panel.as_deref().map(size));
    let (word, rest) = step.split_once(' ').unwrap_or((step, ""));
    let n: Vec<f64> = rest.split(' ').filter_map(|v| v.parse().ok()).collect();
    let main = app.windows().iter().find(|w| panel.as_ref() != Some(w) && w.isVisible());
    match (word, panel, main) {
        ("key", ..) => press(rest),
        ("stall", ..) => std::thread::sleep(std::time::Duration::from_millis(n[0] as u64)),
        // SAFETY: open and save panels have this method, and it takes the sender.
        ("cancel", Some(w), _) => unsafe { msg_send![&w, cancel: None::<&AnyObject>] },
        ("frame", Some(w), _) | ("main", _, Some(w)) => {
            let mut f = w.frame();
            f.size = NSSize::new(n[0], n[1]);
            w.setFrame_display(f, true);
        }
        ("drag", Some(w), _) => {
            let (from, now) = (NSPoint::new(w.frame().size.width - 2.0, 2.0), NSProcessInfo::processInfo().systemUptime());
            for i in 0..=10 {
                let kind = match i {
                    0 => NSEventType::LeftMouseDown,
                    10 => NSEventType::LeftMouseUp,
                    _ => NSEventType::LeftMouseDragged,
                };
                let at = NSPoint::new(from.x + n[0] * i as f64 / 10.0, from.y - n[1] * i as f64 / 10.0);
                let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    kind, at, NSEventModifierFlags::empty(), now + i as f64 * 0.02, w.windowNumber(), None, 0, 1, 1.0,
                );
                e.into_iter().for_each(|e| app.postEvent_atStart(&e, false));
            }
        }
        _ => {}
    }
}
