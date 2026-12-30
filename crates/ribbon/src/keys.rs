//! Shortcut hints as printed on the user's keyboard, and shortcuts that work where they say.
//!
//! Letters follow the letter. Digits and brackets follow the place on the keyboard: a Czech
//! keyboard types + ě š č ř with the keys 1 to 5 and digits only with Shift, and has Ú and ) where others have [ and ].

use eframe::egui::{Event, InputState, Key};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Cap {
    scan: u32,
    plain: Option<char>,
    shifted: Option<char>,
}

pub struct Keyboard {
    layout: usize,
    /// The keys in the places of [ and ], unless this layout needs them for something else.
    brackets: Option<[char; 2]>,
    /// What the keys 1 to 9 type without Shift.
    digits: [char; 9],
    plus: String,
    minus: String,
}

const DIGITS: [char; 9] = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];
const OPEN: u32 = 0x1A;
const CLOSE: u32 = 0x1B;

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard { layout: 0, brackets: Some(['[', ']']), digits: DIGITS, plus: "+".into(), minus: "-".into() }
    }
}

impl Keyboard {
    /// Look up the active layout; cheap when it has not changed. Call once per frame.
    pub fn refresh(&mut self) {
        let layout = system::layout();
        if layout != 0 && layout != self.layout {
            *self = Self::from_caps(layout, &system::caps(layout));
        }
    }

    fn from_caps(layout: usize, caps: &[Cap]) -> Self {
        let digit_row = |scan: u32| (0x02..=0x0B).contains(&scan);
        let types = |c: char| caps.iter().any(|k| k.plain == Some(c) && !digit_row(k.scan));
        let at = |scan: u32| caps.iter().find(|k| k.scan == scan).and_then(|k| k.plain);
        let free = |c: &char| !"+-=".contains(*c) && !c.is_ascii_alphanumeric();
        let brackets = at(OPEN).filter(free).zip(at(CLOSE).filter(free));
        let upper = |c: char| c.to_uppercase().next().unwrap_or(c);
        let both = caps.iter().any(|k| k.plain == Some('=') && k.shifted == Some('+'));
        let plus = if types('+') || both { "+" } else if types('=') { "=" } else { "Num +" };
        Keyboard {
            layout,
            brackets: brackets.map(|(a, b)| [upper(a), upper(b)]),
            digits: std::array::from_fn(|i| at(0x02 + i as u32).unwrap_or(DIGITS[i])),
            plus: plus.into(),
            minus: if types('-') { "-" } else { "Num -" }.into(),
        }
    }

    /// What to show for a shortcut written for a US keyboard. `[` and `]` need PageUp and
    /// PageDown as a second shortcut, for layouts without a usable key there.
    pub fn label(&self, key: &str) -> String {
        match (key, self.brackets) {
            ("[", Some([a, _])) => a.to_string(),
            ("]", Some([_, b])) => b.to_string(),
            ("[", None) => "PgUp".into(),
            ("]", None) => "PgDn".into(),
            ("+", _) => self.plus.clone(),
            (k, _) if k.len() == 1 && matches!(k.as_bytes()[0], b'1'..=b'9') => {
                self.digits[(k.as_bytes()[0] - b'1') as usize].to_string()
            }
            ("-", _) => self.minus.clone(),
            _ if cfg!(target_os = "macos") => symbols(key),
            _ => key.into(),
        }
    }

    /// Make digits and brackets follow their place. Call before looking for shortcuts.
    pub fn place(&self, i: &mut InputState) {
        for e in &mut i.events {
            let Event::Key { key, physical_key: Some(at), .. } = e else { continue };
            // The number pad without Num Lock.
            let moves = matches!(
                key,
                Key::Home | Key::End | Key::PageUp | Key::PageDown | Key::Insert | Key::Delete
                    | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight
            );
            let digit = matches!(
                at,
                Key::Num0 | Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6
                    | Key::Num7 | Key::Num8 | Key::Num9
            );
            let bracket = self.brackets.is_some() && matches!(at, Key::OpenBracket | Key::CloseBracket);
            if digit && !moves || bracket {
                *key = *at;
            }
        }
    }
}

/// `Ctrl+Shift+O` the way a Mac writes it: `⇧⌘O`.
fn symbols(key: &str) -> String {
    let parts: Vec<&str> = key.split('+').collect();
    let Some((last, held)) = parts.split_last().filter(|p| !p.1.is_empty()) else { return key.into() };
    let mut s: String = [("Alt", '⌥'), ("Shift", '⇧'), ("Ctrl", '⌘')]
        .into_iter()
        .filter(|(name, _)| held.contains(name))
        .map(|(_, sign)| sign)
        .collect();
    s.push_str(last);
    s
}

#[cfg(windows)]
mod system {
    use super::Cap;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetKeyboardLayout(thread: u32) -> usize;
        fn MapVirtualKeyExW(code: u32, kind: u32, layout: usize) -> u32;
        fn ToUnicodeEx(vk: u32, scan: u32, state: *const u8, out: *mut u16, len: i32, flags: u32, layout: usize) -> i32;
    }

    pub fn layout() -> usize {
        // SAFETY: takes no pointers; 0 is the current thread, the one with the window.
        unsafe { GetKeyboardLayout(0) }
    }

    pub fn caps(layout: usize) -> Vec<Cap> {
        let typed = |scan: u32, shift: bool| {
            let mut state = [0u8; 256];
            if shift {
                state[0x10] = 0x80;
            }
            let mut out = [0u16; 8];
            // SAFETY: the buffers outlive the call and have the sizes it expects. Flag 4 leaves
            // the keyboard state alone, so a waiting accent is not lost.
            let n = unsafe {
                let vk = MapVirtualKeyExW(scan, 3, layout);
                ToUnicodeEx(vk, scan, state.as_ptr(), out.as_mut_ptr(), out.len() as i32, 4, layout)
            };
            // Negative for accents, which are in the buffer all the same.
            (n != 0).then(|| char::decode_utf16([out[0]]).next()?.ok()).flatten().filter(|c| !c.is_control())
        };
        (0x02..=0x35)
            .chain([0x56])
            .map(|scan| Cap { scan, plain: typed(scan, false), shifted: typed(scan, true) })
            .collect()
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::Cap;
    use std::ffi::c_void;

    type Ref = *const c_void;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyInputSourceID: Ref;
        static kTISPropertyUnicodeKeyLayoutData: Ref;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> Ref;
        fn TISGetInputSourceProperty(source: Ref, key: Ref) -> Ref;
        fn LMGetKbdType() -> u8;
        fn UCKeyTranslate(
            layout: *const u8, key: u16, action: u16, modifiers: u32, keyboard: u32, options: u32,
            dead: *mut u32, max: usize, len: *mut usize, out: *mut u16,
        ) -> i32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(data: Ref) -> *const u8;
        fn CFHash(v: Ref) -> usize;
        fn CFRelease(v: Ref);
    }

    /// Runs `f` with the active layout. Only for the main thread, as AppKit demands.
    fn with<T>(f: impl FnOnce(Ref) -> T) -> Option<T> {
        // SAFETY: a copied reference is ours until it is released, after its last use.
        unsafe {
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return None;
            }
            let r = f(source);
            CFRelease(source);
            Some(r)
        }
    }

    pub fn layout() -> usize {
        // SAFETY: the property belongs to the source, which is alive meanwhile.
        let id = with(|s| unsafe {
            let id = TISGetInputSourceProperty(s, kTISPropertyInputSourceID);
            if id.is_null() { 0 } else { CFHash(id).max(1) }
        });
        id.unwrap_or(0)
    }

    /// Places on a PC keyboard, which the rest works with, and the same places on a Mac.
    const PLACES: [(u32, u16); 23] = [
        (0x02, 18), (0x03, 19), (0x04, 20), (0x05, 21), (0x06, 23), (0x07, 22), (0x08, 26),
        (0x09, 28), (0x0A, 25), (0x0B, 29), (0x0C, 27), (0x0D, 24), (0x1A, 33), (0x1B, 30),
        (0x27, 41), (0x28, 39), (0x29, 50), (0x2B, 42), (0x33, 43), (0x34, 47), (0x35, 44),
        (0x56, 10), (0x39, 49),
    ];

    pub fn caps(_: usize) -> Vec<Cap> {
        let read = |source: Ref| {
            // SAFETY: as above; the layout data is not kept beyond this block, and the buffer
            // has the length that is passed along.
            let typed = |key: u16, shift: bool| unsafe {
                let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
                if data.is_null() {
                    return None;
                }
                let (mut dead, mut len, mut out) = (0u32, 0usize, [0u16; 4]);
                // Key down is 0, Shift is 2, and option 1 gives accents at once.
                let failed = UCKeyTranslate(
                    CFDataGetBytePtr(data), key, 0, if shift { 2 } else { 0 }, LMGetKbdType() as u32, 1,
                    &mut dead, out.len(), &mut len, out.as_mut_ptr(),
                );
                let c = char::decode_utf16([out[0]]).next()?.ok()?;
                (failed == 0 && len > 0 && !c.is_control()).then_some(c)
            };
            PLACES.iter().map(|&(scan, key)| Cap { scan, plain: typed(key, false), shifted: typed(key, true) }).collect()
        };
        with(read).unwrap_or_default()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    pub fn layout() -> usize {
        0
    }
    pub fn caps(_: usize) -> Vec<super::Cap> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(caps: &[(u32, char, char)]) -> [String; 4] {
        let caps: Vec<Cap> =
            caps.iter().map(|&(scan, a, b)| Cap { scan, plain: Some(a), shifted: Some(b) }).collect();
        let k = Keyboard::from_caps(1, &caps);
        ["[", "]", "+", "-"].map(|s| k.label(s))
    }

    #[test]
    fn hints_match_the_keyboard() {
        let us = [(0x02, '1', '!'), (0x0C, '-', '_'), (0x0D, '=', '+'), (OPEN, '[', '{'), (CLOSE, ']', '}')];
        assert_eq!(labels(&us), ["[", "]", "+", "-"]);
        // 1 types +, and - is next to the right Shift.
        let czech = [(0x02, '+', '1'), (0x0C, '=', '%'), (0x0D, '´', 'ˇ'), (OPEN, 'ú', '/'), (CLOSE, ')', '('), (0x35, '-', '_')];
        assert_eq!(labels(&czech), ["Ú", ")", "=", "-"]);
        // + is in the place of ], so the layers move to PageUp and PageDown.
        let german = [(0x02, '1', '!'), (0x0C, 'ß', '?'), (OPEN, 'ü', 'Ü'), (CLOSE, '+', '*'), (0x35, '-', '_')];
        assert_eq!(labels(&german), ["PgUp", "PgDn", "+", "-"]);
        // 6 types -.
        let french = [(0x07, '-', '6'), (0x0D, '=', '+'), (OPEN, '^', '¨'), (CLOSE, '$', '£')];
        assert_eq!(labels(&french), ["^", "$", "+", "Num -"]);
    }

    #[test]
    fn digits_show_what_the_key_types() {
        let row = |s: &str| -> Vec<String> {
            let caps: Vec<Cap> =
                s.chars().zip(0x02..).map(|(c, scan)| Cap { scan, plain: Some(c), shifted: None }).collect();
            let k = Keyboard::from_caps(1, &caps);
            ["1", "2", "3", "4", "5", "6"].map(|d| k.label(d)).to_vec()
        };
        assert_eq!(row("+ěščřžýáí"), ["+", "ě", "š", "č", "ř", "ž"]);
        assert_eq!(row("123456789"), ["1", "2", "3", "4", "5", "6"]);
        assert_eq!(Keyboard::default().label("5"), "5");
    }

    #[test]
    fn mac_signs() {
        assert_eq!(symbols("Ctrl+Shift+O"), "⇧⌘O");
        assert_eq!(symbols("Ctrl+Alt+R"), "⌥⌘R");
        assert_eq!(symbols("Esc"), "Esc");
    }

    fn press(k: &Keyboard, key: Key, at: Key) -> Key {
        let mut i = InputState::default();
        i.events.push(Event::Key { key, physical_key: Some(at), pressed: true, repeat: false, modifiers: Default::default() });
        k.place(&mut i);
        let Event::Key { key, .. } = i.events[0] else { unreachable!() };
        key
    }

    #[test]
    fn digits_and_brackets_follow_their_place() {
        let k = Keyboard::default();
        assert_eq!(press(&k, Key::Plus, Key::Num1), Key::Num1, "Czech 1 is not zoom in");
        assert_eq!(press(&k, Key::Home, Key::Num7), Key::Home, "number pad without Num Lock");
        assert_eq!(press(&k, Key::Plus, Key::Plus), Key::Plus, "number pad plus");
        assert_eq!(press(&k, Key::Z, Key::Y), Key::Z, "letters follow the letter");
        let german = Keyboard { brackets: None, ..Default::default() };
        assert_eq!(press(&german, Key::Plus, Key::CloseBracket), Key::Plus);
    }
}
