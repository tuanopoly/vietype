// Platform-free key handling, mirroring vietype's Windows keyboard_hook.rs.
// The tap (tap.rs) and the dry run (main.rs) both go through Hook, so the
// logic here is what gets tested without any macOS permission.

use std::sync::Arc;

use vietype::composer::{Composer, Edit};
use vietype::engine::InputMethod;
use vietype::features::{self, FlipKeyMode, ToggleHotkey};
use vietype::lang_model::LangModel;

/// Typed before backspaces so an autocomplete selection (browser address bars)
/// is replaced first instead of eating a real character. Same as Windows.
pub const FILLER: char = '\u{202F}';
pub const DOUBLE_TAP_MS: u64 = 400;

// Keys whose meaning does not depend on the keyboard layout.
const KC_RETURN: u16 = 36;
const KC_TAB: u16 = 48;
const KC_DELETE: u16 = 51;
const KC_KEYPAD_ENTER: u16 = 76;
/// kVK_ANSI_Z: the physical Z key. Option+Z gives "Ω" on a US layout, so
/// the Option+Z toggle goes by keycode, not by text.
pub const KC_Z: u16 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Text(char),
    Backspace,
    Return,
    Tab,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct KeyIn {
    pub key: Key,
    /// Command, Control or Option held.
    pub shortcut: bool,
    /// Process the key goes to; a change means focus moved to another app.
    pub app: i64,
    /// IsSecureEventInputEnabled() at the time of the key.
    pub secure: bool,
    /// The virtual keycode (kVK_*).
    pub keycode: u16,
    /// Option held, and no Command, Control or Shift.
    pub alt_only: bool,
}

impl Default for KeyIn {
    fn default() -> Self {
        KeyIn { key: Key::Other, shortcut: false, app: 0, secure: false, keycode: u16::MAX, alt_only: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    Backspace,
    Char(char),
    /// Re-post the original key (word-end keys, after the edit).
    Replay,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Pass,
    Swallow(Vec<Out>),
    /// The toggle hotkey (Option+Z): the key is swallowed and Vietnamese
    /// is now on (true) or off.
    Toggled(bool),
}

/// What the focused field reported just before an edit (filled in by ax.rs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    /// Text just before the caret (before the selection, if any). None: unknown.
    pub before: Option<String>,
    /// The field can show an inline autocomplete selection (address bar,
    /// search field, combo box), so the filler is needed. None: unknown.
    pub autocomplete: Option<bool>,
    /// A Safari web-page field: the tap posts the edit as an AX selection of
    /// the old characters plus one text event (inject.rs), which replaces any
    /// selection too, so no filler.
    pub replace: bool,
    /// The field takes a password that Secure Input does not hide from
    /// vietype: an AX secure text field (AXSecureTextField), or a terminal
    /// line that ends in a password prompt (ax.rs). With `password_check`
    /// on, the edit is dropped and the key goes through as typed.
    pub password: bool,
    /// The field timed out and the edit must be abandoned.
    pub unanswered: bool,
}

/// Clear the small buffers borrowed from the active text field. A regular
/// fill immediately before deallocation can be optimized away.
pub(crate) fn wipe<T: Copy + Default>(buf: &mut [T]) {
    for slot in buf {
        // SAFETY: each slot is live, aligned and exclusively borrowed.
        unsafe { std::ptr::write_volatile(slot, T::default()) };
    }
}

pub(crate) fn wipe_text(text: String) {
    wipe(&mut text.into_bytes());
}

impl Drop for Field {
    fn drop(&mut self) {
        if let Some(text) = self.before.take() {
            wipe_text(text);
        }
    }
}

impl Field {
    /// No answer is distinct from an empty field or an unsupported probe.
    pub fn silent() -> Field {
        Field { unanswered: true, before: None, ..Field::default() }
    }
}

/// What stands right before the caret (`FieldProbe::before_caret`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Before {
    /// A space, the start of a line or only punctuation: a new word starts
    /// here. Also when the field does not say.
    #[default]
    Nothing,
    /// The probe identified a secure field or terminal password prompt.
    Password,
    /// Letters or digits that the next keys run on from but that cannot be
    /// taken up as a word: "tuoitre.", "user@host", half of a word.
    Glued,
    /// A word that ends at the caret.
    Word(String),
}

/// Asked once for each edit right before it is posted: every edit with
/// backspaces (the field check), and with `password_check` on also edits
/// without any (`want` 0: only `password` is used).
pub trait FieldProbe {
    /// `want`: characters before the caret the check needs. `agrees` is the
    /// check itself; a probe may retry while it fails, because the app can
    /// still be processing the keys that went before.
    fn field(&mut self, app: i64, want: usize, agrees: &dyn Fn(&str) -> bool) -> Field;

    /// Asked once after vietype lost track of the caret (a click, an arrow
    /// key, another app, Vietnamese just switched on, a backspace past the
    /// last known word): a forgotten tone or mark key can then edit the word
    /// there, and a shortcut does not expand inside a longer token.
    fn before_caret(&mut self, _app: i64) -> Before {
        Before::Nothing
    }
}

/// Knows nothing: the old behaviour (no check, filler always). Dry run uses it.
pub struct NoProbe;

impl FieldProbe for NoProbe {
    fn field(&mut self, _app: i64, _want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
        Field::default()
    }
}

/// Characters checked before the ones an edit deletes.
pub const CHECK_CONTEXT: usize = 3;
const SCREEN_MAX: usize = 64;

/// How many of the last characters vietype typed an edit's check compares.
pub fn check_len(screen_len: usize, backspaces: usize) -> usize {
    screen_len.min(backspaces + CHECK_CONTEXT)
}

fn same_char(a: char, b: char) -> bool {
    let single = |c| matches!(c, '\'' | '\u{2018}' | '\u{2019}');
    let double = |c| matches!(c, '"' | '\u{201C}' | '\u{201D}');
    let space = |c| matches!(c, ' ' | '\u{A0}');
    let line = |c| matches!(c, '\n' | '\r');
    a == b
        || (single(a) && single(b))
        || (double(a) && double(b))
        || (space(a) && space(b))
        || (line(a) && line(b))
        // Auto-capitalization (TextEdit) changes case behind vietype's back.
        || a.to_lowercase().eq(b.to_lowercase())
}

/// True when the text before the caret ends with `tail`, the characters
/// vietype believes it typed last. Smart quotes, case, NBSP for space and
/// CR for LF are tolerated: apps make those changes on their own.
pub fn field_agrees(tail: &[char], before: &str) -> bool {
    let mut have = before.chars().rev();
    tail.iter().rev().all(|&want| matches!(have.next(), Some(c) if same_char(c, want)))
}

/// The filler only goes where an autocomplete selection can sit after the
/// caret. Unknown fields keep it, as before. The Safari replacement path
/// never takes it: its selection already covers what the filler is for.
pub fn use_filler(enabled: bool, f: &Field) -> bool {
    enabled && !f.replace && f.autocomplete.unwrap_or(true)
}

pub fn edit_outs_with(ed: &Edit, filler: bool) -> Vec<Out> {
    let mut v = Vec::with_capacity(ed.backspaces + ed.text.len() + 2);
    if ed.backspaces > 0 {
        let n = if filler {
            v.push(Out::Char(FILLER));
            ed.backspaces + 1
        } else {
            ed.backspaces
        };
        v.extend(std::iter::repeat_n(Out::Backspace, n));
    }
    v.extend(ed.text.chars().map(Out::Char));
    v
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    /// Command, Option or Fn.
    pub other: bool,
    pub caps: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModEvent {
    Nothing,
    Toggled(bool),
    Edit(Vec<Out>),
}

/// Turns the layout-translated text of a key-down into a Key.
pub fn classify(keycode: u16, units: &[u16]) -> Key {
    match keycode {
        KC_DELETE => return Key::Backspace,
        KC_RETURN | KC_KEYPAD_ENTER => return Key::Return,
        KC_TAB => return Key::Tab,
        _ => {}
    }
    let mut it = char::decode_utf16(units.iter().copied());
    let c = match (it.next(), it.next()) {
        (Some(Ok(c)), None) => c,
        _ => return Key::Other, // empty (dead key) or several characters
    };
    match c {
        '\u{8}' | '\u{7F}' => Key::Backspace,
        '\r' | '\n' | '\u{3}' => Key::Return,
        '\t' => Key::Tab,
        // Arrows, Home, F-keys and so on arrive as private-use characters.
        '\u{F700}'..='\u{F8FF}' => Key::Other,
        c if c >= ' ' && c != '\u{7F}' => Key::Text(c),
        _ => Key::Other,
    }
}

fn separator(c: char) -> char {
    match c {
        '.' | ',' | ';' | ':' | '?' | '!' => '.',
        '\'' => '\'',
        _ => '#',
    }
}

/// Test hook: VIETYPE_TEST_SHORTCUTS="vt=vietype;xx=..." adds shortcuts on
/// top of the configured ones, in the dry run and in `--run`, so the live
/// suite can type a long expansion without touching saved settings.
pub fn with_test_shortcuts(mut m: features::ShortcutMap) -> features::ShortcutMap {
    if let Ok(v) = std::env::var("VIETYPE_TEST_SHORTCUTS") {
        for pair in v.split(';') {
            if let Some((k, t)) = pair.split_once('=') {
                if !k.trim().is_empty() {
                    m.insert(k.trim().to_string(), t.to_string());
                }
            }
        }
    }
    m
}

pub struct Hook {
    pub enabled: bool,
    /// Set aside by one of vietype's own windows (shortcut keys, the English
    /// word list): every key passes as typed, shortcuts included.
    pub paused: bool,
    /// Set while a conflicting macOS Vietnamese input source (Apple Telex,
    /// VNI, etc.) is active: every key passes through untouched so the two
    /// never fight each other. Kept separate from `paused` so closing our
    /// own windows never clears it.
    pub source_paused: bool,
    pub flip_key_mode: FlipKeyMode,
    pub toggle_hotkey: ToggleHotkey,
    /// While Vietnamese is off, shortcuts still expand (Composer English mode).
    pub shortcuts_in_english: bool,
    pub filler: bool,
    /// Setting PasswordCheck: leave keys alone in password fields that macOS
    /// Secure Input does not cover (see Field::password).
    pub password_check: bool,
    pub composer: Composer,

    /// The app the last key went to.
    last_app: i64,
    /// The app last reported in front (`on_app_switch`).
    front: i64,
    mods: Mods,
    ctrl_down: bool,
    shift_down: bool,
    combo_armed: bool,
    combo_dirty: bool,
    /// The flip key (Shift or Control, by flip_key_mode) went down with
    /// nothing else since.
    tap_clean: bool,
    last_tap: Option<u64>,

    /// What vietype believes it put before the caret since the last reset.
    screen: Vec<char>,
    /// The field disagreed with `screen`: leave the rest of this word alone.
    blind: bool,
    /// The text before the caret is not what vietype typed last (see
    /// `lost_track`): on the next letter or punctuation, ask the probe.
    caret_moved: bool,
    /// Edits dropped because the field disagreed.
    pub rejected: u32,
    /// Edits dropped because the field takes a password.
    pub passwords: u32,
}

impl Hook {
    pub fn new(method: InputMethod, model: Option<Arc<LangModel>>) -> Self {
        let mut composer = Composer::new();
        composer.method = method;
        composer.shortcuts = Some(with_test_shortcuts(features::default_shortcuts()));
        composer.model = model;
        Self {
            enabled: true,
            paused: false,
            source_paused: false,
            flip_key_mode: FlipKeyMode::DoubleShift,
            toggle_hotkey: ToggleHotkey::CtrlShift,
            shortcuts_in_english: false,
            filler: true,
            password_check: true,
            composer,
            last_app: -1,
            front: -1,
            mods: Mods::default(),
            ctrl_down: false,
            shift_down: false,
            combo_armed: false,
            combo_dirty: false,
            tap_clean: false,
            last_tap: None,
            screen: Vec::with_capacity(SCREEN_MAX + 8),
            blind: false,
            caret_moved: false,
            rejected: 0,
            passwords: 0,
        }
    }

    /// The shortcut map (app.rs, from the state), plus any test shortcuts.
    pub fn set_shortcuts(&mut self, m: features::ShortcutMap) {
        self.composer.shortcuts = Some(with_test_shortcuts(m));
    }

    pub fn reset(&mut self) {
        self.composer.reset();
        self.last_tap = None;
        self.screen.fill('\0');
        self.screen.clear();
        self.blind = false;
        self.caret_moved = false;
    }

    /// Forgets the word, and has the probe asked what the caret stands after
    /// when the next key comes: a click, an arrow key, another app, or keys
    /// typed while vietype was off.
    pub fn lost_track(&mut self) {
        self.reset();
        self.caret_moved = true;
    }

    /// Vietnamese on or off, from the menu or the app's saved state.
    pub fn set_enabled(&mut self, on: bool) {
        if self.enabled != on {
            self.enabled = on;
            self.lost_track();
        }
    }

    /// After the tap was disabled and re-enabled: forget everything, like
    /// HookWatch::forget on Windows. Modifiers too: a release may have been
    /// missed, and one that still counts as held hides its next press.
    pub fn forget(&mut self) {
        self.reset();
        self.mods = Mods { caps: self.mods.caps, ..Mods::default() };
        self.ctrl_down = false;
        self.shift_down = false;
        self.combo_armed = false;
        self.combo_dirty = false;
        self.tap_clean = false;
    }

    pub fn on_mouse_down(&mut self) {
        if self.ctrl_down || self.shift_down {
            self.combo_dirty = true;
            self.combo_armed = false;
        }
        self.tap_clean = false;
        self.lost_track();
    }

    /// Another app came to the front (apps.rs): forget the word. The first
    /// keys typed there can arrive before this report; they already started a
    /// new word, which stays.
    pub fn on_app_switch(&mut self, app: i64) {
        let keys_came_first = self.last_app == app && self.front != app;
        self.front = app;
        if !keys_came_first {
            self.lost_track();
        }
    }

    /// An autorepeat key-down (kCGKeyboardEventAutorepeat = 1): the key is
    /// held. Cocoa text views drop repeats while press-and-hold (the accent
    /// menu) is on, which is the default; Terminal inserts them. The composer
    /// cannot know which, so it forgets the word and the tap passes the event
    /// through untouched. `moves_caret` is true for navigation/delete keys
    /// (Backspace, ForwardDelete, Arrows, Home/End, PageUp/PageDown) so a
    /// following tone/mark key can reopen the word at the caret. Windows has
    /// no such split (a low-level hook sees repeats as plain key-downs and
    /// every app inserts them), so it feeds them to the composer instead.
    pub fn on_autorepeat(&mut self, moves_caret: bool) {
        if self.ctrl_down || self.shift_down {
            self.combo_dirty = true;
            self.combo_armed = false;
        }
        self.tap_clean = false;
        self.reset();
        self.caret_moved = moves_caret;
    }

    #[cfg(test)]
    pub fn edit_outs(&self, ed: &Edit) -> Vec<Out> {
        edit_outs_with(ed, self.filler)
    }

    fn forget_character(&mut self) {
        if let Some(c) = self.screen.last_mut() {
            *c = '\0';
            self.screen.pop();
        }
    }

    /// Records the effect of a key that reaches the app unchanged.
    fn track(&mut self, key: Key) {
        match key {
            Key::Text(c) => self.screen.push(c),
            Key::Backspace => self.forget_character(),
            // A new line or a focus change (Tab in a browser): start over.
            Key::Return | Key::Tab => {
                self.screen.fill('\0');
                self.screen.clear();
            }
            Key::Other => {}
        }
        if self.screen.len() > SCREEN_MAX {
            let cut = self.screen.len() - SCREEN_MAX;
            self.screen.copy_within(cut.., 0);
            self.screen[SCREEN_MAX..].fill('\0');
            self.screen.truncate(SCREEN_MAX);
        }
    }

    fn track_outs(&mut self, key: Key, outs: &[Out]) {
        for o in outs {
            match *o {
                Out::Backspace => self.forget_character(),
                Out::Char(c) => self.screen.push(c),
                Out::Replay => self.track(key),
            }
        }
        self.track(Key::Other);
    }

    /// Checks the field, then builds the events for an edit. None: the field
    /// does not hold what vietype typed, so the edit must not be applied.
    fn edit_with(&mut self, ed: &Edit, replay: Option<Key>, p: &mut dyn FieldProbe) -> Option<Vec<Out>> {
        let mut filler = self.filler;
        if ed.backspaces > 0 || self.password_check {
            let n = if ed.backspaces > 0 { check_len(self.screen.len(), ed.backspaces) } else { 0 };
            let tail = &self.screen[self.screen.len() - n..];
            // Read at least the deleted characters: the Safari path selects them.
            let want = if ed.backspaces > 0 { n.max(ed.backspaces) } else { 0 };
            let f = p.field(self.last_app, want, &|s: &str| field_agrees(tail, s));
            if f.unanswered {
                self.rejected = self.rejected.wrapping_add(1);
                return None;
            }
            if self.password_check && f.password {
                self.passwords = self.passwords.wrapping_add(1);
                return None;
            }
            if ed.backspaces > 0 {
                if let Some(before) = &f.before {
                    if before.is_empty() || !field_agrees(tail, before) {
                        self.rejected = self.rejected.wrapping_add(1);
                        return None;
                    }
                }
                filler = use_filler(filler, &f);
            }
        }
        let mut outs = edit_outs_with(ed, filler);
        if replay.is_some() {
            outs.push(Out::Replay);
        }
        self.track_outs(replay.unwrap_or(Key::Other), &outs);
        Some(outs)
    }

    fn decide(&mut self, e: Option<Edit>, key: Key, replay: bool, p: &mut dyn FieldProbe) -> Decision {
        let Some(ed) = e else {
            self.track(key);
            return Decision::Pass;
        };
        match self.edit_with(&ed, replay.then_some(key), p) {
            Some(outs) => Decision::Swallow(outs),
            // A full maxlength field rejected the last letters, the app
            // changed the text, or the field takes a password: pass the key
            // and leave the rest of the word.
            None => {
                if replay {
                    self.lost_track();
                } else {
                    self.reset();
                    self.blind = true;
                }
                Decision::Pass
            }
        }
    }

    fn word_end(&mut self, sep: char, key: Key, p: &mut dyn FieldProbe) -> Decision {
        if self.blind {
            self.lost_track();
            return Decision::Pass;
        }
        let e = if self.enabled { self.composer.word_end(sep) } else { self.composer.english_word_end(sep) };
        self.decide(e, key, true, p)
    }

    pub fn handle_key(&mut self, k: KeyIn) -> Decision {
        self.handle_key_with(k, &mut NoProbe)
    }

    /// Is this key-down the Option+Z toggle (in that mode)? The tap also
    /// swallows its autorepeats, so a held Option+Z types no "Ω".
    pub fn is_toggle_key(&self, keycode: u16, alt_only: bool) -> bool {
        self.toggle_hotkey == ToggleHotkey::AltZ && keycode == KC_Z && alt_only
    }

    /// Vietnamese off, but shortcuts still expand.
    fn english_shortcuts(&self) -> bool {
        !self.enabled && !self.paused && !self.source_paused && self.shortcuts_in_english && self.composer.shortcuts_enabled
    }

    /// Can a key change text right now? If not, the tap asks nothing of
    /// macOS or of the app in front.
    pub fn active(&self) -> bool {
        !self.paused && !self.source_paused && (self.enabled || self.english_shortcuts())
    }

    /// The first letter or punctuation after vietype lost track of the caret:
    /// takes up the word it stands after (`reopen`), or else keeps shortcuts
    /// from expanding in what runs on from there.
    fn look_before_caret(&mut self, reopen: bool, p: &mut dyn FieldProbe) {
        let moved = std::mem::take(&mut self.caret_moved);
        if !moved || self.composer.word_length() > 0 {
            return;
        }
        match p.before_caret(self.last_app) {
            Before::Password if self.password_check => {
                self.reset();
                self.blind = true;
                self.passwords = self.passwords.wrapping_add(1);
            }
            Before::Nothing | Before::Password => {}
            Before::Word(word) => {
                if reopen && self.composer.reopen_word(&word) {
                    self.screen.fill('\0');
                    self.screen.clear();
                    self.screen.extend(word.chars());
                } else {
                    self.composer.resume_inside_token();
                }
                wipe_text(word);
            }
            Before::Glued => self.composer.resume_inside_token(),
        }
    }

    pub fn handle_key_with(&mut self, k: KeyIn, p: &mut dyn FieldProbe) -> Decision {
        if self.ctrl_down || self.shift_down {
            self.combo_dirty = true;
            self.combo_armed = false;
        }
        self.tap_clean = false;
        self.last_tap = None;

        if self.is_toggle_key(k.keycode, k.alt_only) {
            self.set_enabled(!self.enabled);
            return Decision::Toggled(self.enabled);
        }
        if !self.active() {
            return Decision::Pass;
        }
        if k.app != self.last_app {
            self.lost_track();
            self.last_app = k.app;
        }
        if k.secure {
            self.lost_track();
            return Decision::Pass;
        }
        if k.shortcut {
            self.lost_track();
            return Decision::Pass;
        }
        if let Key::Text(c) = k.key {
            if c.is_ascii_alphanumeric() || c.is_ascii_punctuation() {
                self.look_before_caret(self.enabled && c.is_ascii_alphanumeric(), p);
            }
        }
        match k.key {
            // After a password verdict, pass keys through without retaining
            // them in either the composer or the screen history.
            Key::Backspace if self.blind => Decision::Pass,
            Key::Text(c) if self.blind && c.is_ascii_alphanumeric() => Decision::Pass,
            Key::Backspace if !self.enabled => {
                self.caret_moved = self.composer.word_length() == 0;
                self.composer.english_backspace();
                self.track(k.key);
                Decision::Pass
            }
            Key::Text(c) if !self.enabled && c.is_ascii_alphanumeric() => {
                self.composer.english_letter(c);
                self.track(k.key);
                Decision::Pass
            }
            Key::Backspace => {
                let was_empty = self.composer.word_length() == 0;
                let e = self.composer.backspace();
                self.caret_moved = was_empty && self.composer.word_length() == 0;
                self.decide(e, k.key, false, p)
            }
            Key::Text(c) if c.is_ascii_alphanumeric() => {
                let e = self.composer.letter(c);
                self.decide(e, k.key, false, p)
            }
            Key::Text(' ') => {
                self.caret_moved = false;
                self.word_end(' ', k.key, p)
            }
            Key::Return => {
                self.caret_moved = false;
                self.word_end('\n', k.key, p)
            }
            Key::Tab => {
                self.caret_moved = false;
                self.word_end('\t', k.key, p)
            }
            Key::Text(c) if c.is_ascii_punctuation() => {
                self.word_end(separator(c), k.key, p)
            }
            _ => {
                self.lost_track();
                Decision::Pass
            }
        }
    }

    /// flagsChanged. Ctrl+Shift pressed and released alone toggles (in that
    /// mode); two clean taps of the flip key (Shift, or Control, by
    /// flip_key_mode) within DOUBLE_TAP_MS flip the current or last word.
    pub fn on_flags(&mut self, m: Mods, time_ms: u64, app: i64, secure: bool) -> ModEvent {
        self.on_flags_with(m, time_ms, app, secure, &mut NoProbe)
    }

    pub fn on_flags_with(&mut self, m: Mods, time_ms: u64, app: i64, secure: bool, p: &mut dyn FieldProbe) -> ModEvent {
        let old = self.mods;
        self.mods = m;
        if (m.other && !old.other) || m.caps != old.caps {
            if self.ctrl_down || self.shift_down {
                self.combo_dirty = true;
                self.combo_armed = false;
            }
            self.tap_clean = false;
            self.last_tap = None;
        }
        let mut ev = ModEvent::Nothing;
        if m.shift != old.shift {
            ev = self.modifier(false, m.shift, m, time_ms, app, secure, p);
        }
        if m.ctrl != old.ctrl {
            let e = self.modifier(true, m.ctrl, m, time_ms, app, secure, p);
            if e != ModEvent::Nothing {
                ev = e;
            }
        }
        ev
    }

    #[allow(clippy::too_many_arguments)]
    fn modifier(
        &mut self,
        is_ctrl: bool,
        down: bool,
        m: Mods,
        time: u64,
        app: i64,
        secure: bool,
        p: &mut dyn FieldProbe,
    ) -> ModEvent {
        // The modifier whose double tap flips (Control: true), if any.
        let flip_mod = match self.flip_key_mode {
            FlipKeyMode::DoubleShift => Some(false),
            FlipKeyMode::DoubleCtrl => Some(true),
            FlipKeyMode::Off => None,
        };
        let is_flip = flip_mod == Some(is_ctrl);
        if m.other {
            self.combo_dirty = true;
            self.combo_armed = false;
            self.tap_clean = false;
            self.last_tap = None;
        }
        if down {
            let was_down = if is_ctrl { self.ctrl_down } else { self.shift_down };
            if is_ctrl {
                self.ctrl_down = true;
                self.shift_down = m.shift;
            } else {
                self.shift_down = true;
                self.ctrl_down = m.ctrl;
            }
            if self.ctrl_down && self.shift_down && !self.combo_dirty {
                self.combo_armed = true;
            }
            if is_flip && !was_down {
                let other_down = if is_ctrl { self.shift_down } else { self.ctrl_down };
                self.tap_clean = !other_down && !m.other;
            } else if !is_flip {
                self.tap_clean = false;
            }
            return ModEvent::Nothing;
        }
        let mut ev = ModEvent::Nothing;
        if self.combo_armed && !self.combo_dirty && self.toggle_hotkey == ToggleHotkey::CtrlShift {
            self.combo_armed = false;
            self.combo_dirty = true;
            self.set_enabled(!self.enabled);
            ev = ModEvent::Toggled(self.enabled);
        }
        if is_flip && self.tap_clean {
            self.tap_clean = false;
            match self.last_tap {
                Some(t) if time.saturating_sub(t) <= DOUBLE_TAP_MS => {
                    self.last_tap = None;
                    if self.enabled && !self.paused && !self.source_paused {
                        if app != self.last_app {
                            self.lost_track();
                            self.last_app = app;
                        }
                        if secure {
                            self.lost_track();
                        } else if let Some(e) = self.composer.flip() {
                            match self.edit_with(&e, None, p) {
                                Some(outs) => ev = ModEvent::Edit(outs),
                                None => self.lost_track(),
                            }
                        }
                    }
                }
                _ => self.last_tap = Some(time),
            }
        } else if !is_flip {
            self.tap_clean = false;
        }
        if is_ctrl {
            self.ctrl_down = false;
        } else {
            self.shift_down = false;
        }
        if !self.ctrl_down && !self.shift_down {
            self.combo_armed = false;
            self.combo_dirty = false;
        }
        ev
    }
}

// ---------------------------------------------------------------------------
// Dry run: a text box model that applies decisions the way an app would.

#[derive(Default)]
pub struct Sim {
    pub text: Vec<char>,
    pub posted: usize,
    pub swallowed: usize,
    /// Like `<input maxlength>`: characters past it are dropped.
    pub max: Option<usize>,
}

impl Sim {
    fn push(&mut self, c: char) {
        if self.max.is_none_or(|m| self.text.len() < m) {
            self.text.push(c);
        }
    }

    fn native(&mut self, key: Key) {
        match key {
            Key::Text(c) => self.push(c),
            Key::Backspace => {
                self.text.pop();
            }
            Key::Return => self.push('\n'),
            Key::Tab => self.push('\t'),
            Key::Other => {}
        }
    }

    pub fn apply_outs(&mut self, key: Key, outs: &[Out]) {
        for o in outs {
            self.posted += 1;
            match *o {
                Out::Backspace => {
                    self.text.pop();
                }
                Out::Char(c) => self.push(c),
                Out::Replay => self.native(key),
            }
        }
    }

    pub fn apply(&mut self, key: Key, d: &Decision) {
        match d {
            Decision::Pass => self.native(key),
            Decision::Swallow(outs) => {
                self.swallowed += 1;
                self.apply_outs(key, outs);
            }
            Decision::Toggled(_) => self.swallowed += 1,
        }
    }

    pub fn string(&self) -> String {
        self.text.iter().collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Type(Key),
    Flip,
    Toggle,
    Click,
    Nav,
    Cmd(char),
    /// An autorepeat key-down of the last key, dropped by the app (press-and-hold).
    Repeat,
    SwitchApp,
    Secure(bool),
}

/// Plain characters are typed; `{bs}` `{enter}` `{tab}` `{flip}` `{toggle}`
/// `{click}` `{left}` `{app}` `{secure}` `{/secure}` `{cmd+x}` `{rep}` are special.
pub fn parse_script(s: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '{' {
            steps.push(Step::Type(match c {
                '\n' => Key::Return,
                '\t' => Key::Tab,
                c => Key::Text(c),
            }));
            continue;
        }
        let mut name = String::new();
        loop {
            match chars.next() {
                Some('}') => break,
                Some(ch) => name.push(ch),
                None => return Err(format!("unclosed {{{}", name)),
            }
        }
        let step = match name.as_str() {
            "" => Step::Type(Key::Text('{')),
            "bs" => Step::Type(Key::Backspace),
            "enter" => Step::Type(Key::Return),
            "tab" => Step::Type(Key::Tab),
            "flip" => Step::Flip,
            "toggle" => Step::Toggle,
            "click" => Step::Click,
            "left" | "right" | "up" | "down" | "esc" => Step::Nav,
            "app" => Step::SwitchApp,
            "rep" => Step::Repeat,
            "secure" => Step::Secure(true),
            "/secure" => Step::Secure(false),
            n if n.starts_with("cmd+") && n.chars().count() == 5 => {
                Step::Cmd(n.chars().nth(4).unwrap_or('a'))
            }
            n => return Err(format!("unknown key {{{}}}", n)),
        };
        steps.push(step);
    }
    Ok(steps)
}

/// Runs a script through Hook exactly as the tap would, with modifier events
/// for Shift (capitals, flip) and Ctrl+Shift (toggle).
pub fn run_script(hook: &mut Hook, steps: &[Step], trace: bool) -> Sim {
    let mut sim = Sim::default();
    let mut t: u64 = 1_000;
    let mut app: i64 = 100;
    let mut secure = false;
    let flags = |hook: &mut Hook, sim: &mut Sim, m: Mods, t: u64, app: i64, secure: bool| {
        if let ModEvent::Edit(outs) = hook.on_flags(m, t, app, secure) {
            sim.apply_outs(Key::Other, &outs);
        }
    };
    for step in steps {
        t += 120;
        let before = sim.string();
        match *step {
            Step::Type(key) => {
                let upper = matches!(key, Key::Text(c) if c.is_ascii_uppercase());
                if upper {
                    flags(hook, &mut sim, Mods { shift: true, ..Mods::default() }, t, app, secure);
                }
                let d = hook.handle_key(KeyIn { key, shortcut: false, app, secure, ..KeyIn::default() });
                if trace {
                    eprintln!("  {:?} -> {:?}", key, d);
                }
                sim.apply(key, &d);
                if upper {
                    flags(hook, &mut sim, Mods::default(), t + 30, app, secure);
                }
            }
            Step::Flip => {
                let shift = Mods { shift: true, ..Mods::default() };
                flags(hook, &mut sim, shift, t, app, secure);
                flags(hook, &mut sim, Mods::default(), t + 60, app, secure);
                flags(hook, &mut sim, shift, t + 120, app, secure);
                flags(hook, &mut sim, Mods::default(), t + 180, app, secure);
                t += 180;
            }
            Step::Toggle => {
                let ctrl = Mods { ctrl: true, ..Mods::default() };
                let both = Mods { ctrl: true, shift: true, ..Mods::default() };
                flags(hook, &mut sim, ctrl, t, app, secure);
                flags(hook, &mut sim, both, t + 40, app, secure);
                flags(hook, &mut sim, ctrl, t + 80, app, secure);
                flags(hook, &mut sim, Mods::default(), t + 120, app, secure);
                t += 120;
                if trace {
                    eprintln!("  toggle -> enabled={}", hook.enabled);
                }
            }
            Step::Click => hook.on_mouse_down(),
            Step::Nav => {
                let d = hook.handle_key(KeyIn { key: Key::Other, shortcut: false, app, secure, ..KeyIn::default() });
                sim.apply(Key::Other, &d);
            }
            Step::Cmd(c) => {
                let cmd = Mods { other: true, ..Mods::default() };
                flags(hook, &mut sim, cmd, t, app, secure);
                let d = hook.handle_key(KeyIn { key: Key::Text(c), shortcut: true, app, secure, ..KeyIn::default() });
                if d != Decision::Pass {
                    sim.apply(Key::Other, &d);
                }
                flags(hook, &mut sim, Mods::default(), t + 40, app, secure);
            }
            Step::Repeat => hook.on_autorepeat(false),
            Step::SwitchApp => app += 1,
            Step::Secure(on) => secure = on,
        }
        if trace && !matches!(step, Step::Type(_)) {
            eprintln!("  {:?}: {:?} -> {:?}", step, before, sim.string());
        }
    }
    sim
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    fn model() -> Arc<LangModel> {
        static M: OnceLock<Arc<LangModel>> = OnceLock::new();
        M.get_or_init(|| {
            #[cfg(not(feature = "external-lang-data"))]
            let m = LangModel::from_resource().expect("embedded tables");
            #[cfg(feature = "external-lang-data")]
            let m = {
                let bytes = std::fs::read("../assets/lang-data.bin.gz")
                    .or_else(|_| std::fs::read("../vietype/assets/lang-data.bin.gz"))
                    .expect("external lang-data.bin.gz");
                LangModel::from_gzip_bytes(&bytes).expect("load lang-data.bin.gz")
            };
            Arc::new(m)
        })
        .clone()
    }

    fn run(method: InputMethod, keys: &str) -> String {
        let mut h = Hook::new(method, Some(model()));
        let steps = parse_script(keys).unwrap();
        run_script(&mut h, &steps, false).string()
    }

    fn telex(keys: &str) -> String {
        run(InputMethod::Telex, keys)
    }

    #[test]
    fn edit_outs_with_and_without_filler() {
        let mut h = Hook::new(InputMethod::Telex, None);
        let ed = Edit { backspaces: 2, text: "ế".to_string() };
        assert_eq!(
            h.edit_outs(&ed),
            vec![Out::Char(FILLER), Out::Backspace, Out::Backspace, Out::Backspace, Out::Char('ế')]
        );
        h.filler = false;
        assert_eq!(h.edit_outs(&ed), vec![Out::Backspace, Out::Backspace, Out::Char('ế')]);
        // No backspaces: no filler either.
        h.filler = true;
        let add = Edit { backspaces: 0, text: "a".to_string() };
        assert_eq!(h.edit_outs(&add), vec![Out::Char('a')]);
    }

    /// A field that answers from the simulated text box, like ax.rs does
    /// from the real one.
    struct SimField<'a> {
        text: &'a [char],
        autocomplete: Option<bool>,
        lie: bool,
        asked: usize,
    }

    impl FieldProbe for SimField<'_> {
        fn field(&mut self, _app: i64, _want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
            self.asked += 1;
            let before = if self.lie { "zzz".to_string() } else { self.text.iter().collect() };
            Field { before: Some(before), autocomplete: self.autocomplete, ..Field::default() }
        }
    }

    /// Types lowercase keys into a Sim with an optional maxlength, asking the
    /// hook with a probe (or NoProbe). Returns the text and the fillers posted.
    fn type_field(keys: &str, max: Option<usize>, probe: Option<Option<bool>>, lie_first: bool) -> (String, usize) {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut sim = Sim { max, ..Sim::default() };
        let mut fillers = 0;
        let mut lie = lie_first;
        for step in parse_script(keys).unwrap() {
            let Step::Type(key) = step else { panic!("keys only") };
            let k = KeyIn { key, shortcut: false, app: 1, secure: false, ..KeyIn::default() };
            let d = match probe {
                None => h.handle_key(k),
                Some(autocomplete) => {
                    let mut p = SimField { text: &sim.text, autocomplete, lie, asked: 0 };
                    let d = h.handle_key_with(k, &mut p);
                    if p.asked > 0 {
                        lie = false;
                    }
                    d
                }
            };
            if let Decision::Swallow(outs) = &d {
                fillers += outs.iter().filter(|o| **o == Out::Char(FILLER)).count();
            }
            sim.apply(key, &d);
        }
        (sim.string(), fillers)
    }

    #[test]
    fn field_check_compares_the_tail() {
        let t = |s: &str| s.chars().collect::<Vec<char>>();
        assert!(field_agrees(&t("tie"), "abc tie"));
        assert!(field_agrees(&t(""), ""));
        assert!(field_agrees(&t(""), "anything"));
        assert!(!field_agrees(&t("tie"), "abcdefgh t"));
        assert!(!field_agrees(&t("tie"), "ie")); // shorter than the tail
        // Changes apps make on their own are tolerated.
        assert!(field_agrees(&t("tiếng vie"), "Tiếng vie")); // auto-capital
        assert!(field_agrees(&t("there's"), "there\u{2019}s")); // smart quote
        assert!(field_agrees(&t("a b"), "a\u{A0}b")); // NBSP
        assert!(!field_agrees(&t("tiê"), "tie")); // a lost edit is not tolerated
        assert_eq!(check_len(10, 1), 4);
        assert_eq!(check_len(2, 1), 2);
        assert_eq!(check_len(0, 3), 0);
    }

    #[test]
    fn filler_only_for_autocomplete_or_unknown_fields() {
        let f = |a| Field { before: None, autocomplete: a, ..Field::default() };
        assert!(use_filler(true, &f(None)));
        assert!(use_filler(true, &f(Some(true))));
        assert!(!use_filler(true, &f(Some(false))));
        assert!(!use_filler(false, &f(Some(true))));
        // Through the hook: a plain field gets no filler, an address bar does.
        let keys = "tieengs vieejt ";
        assert_eq!(type_field(keys, None, Some(Some(false)), false), ("tiếng việt ".to_string(), 0));
        let (text, fillers) = type_field(keys, None, Some(Some(true)), false);
        assert_eq!(text, "tiếng việt ");
        assert!(fillers > 0);
        let (_, unknown) = type_field(keys, None, Some(None), false);
        assert_eq!(unknown, fillers);
    }

    /// A Safari web field as ax.rs reports it on the Replace path: the text
    /// before the caret, replace set, and (here) an autocomplete selection.
    struct SafariField<'a> {
        text: &'a [char],
        /// (want, backspaces of the edit) for each call.
        asked: Vec<usize>,
    }

    impl FieldProbe for SafariField<'_> {
        fn field(&mut self, _app: i64, want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
            self.asked.push(want);
            Field { before: Some(self.text.iter().collect()), autocomplete: Some(true), replace: true, ..Field::default() }
        }
    }

    fn type_safari(keys: &str, max: Option<usize>) -> (String, usize, Vec<(usize, usize)>) {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut sim = Sim { max, ..Sim::default() };
        let mut fillers = 0;
        let mut asked = Vec::new();
        for step in parse_script(keys).unwrap() {
            let Step::Type(key) = step else { panic!("keys only") };
            let k = KeyIn { key, shortcut: false, app: 1, secure: false, ..KeyIn::default() };
            let mut p = SafariField { text: &sim.text, asked: Vec::new() };
            let d = h.handle_key_with(k, &mut p);
            let wants = p.asked;
            if let Decision::Swallow(outs) = &d {
                fillers += outs.iter().filter(|o| **o == Out::Char(FILLER)).count();
                let bs = outs.iter().filter(|o| **o == Out::Backspace).count();
                asked.extend(wants.iter().map(|&w| (w, bs)));
            }
            sim.apply(key, &d);
        }
        (sim.string(), fillers, asked)
    }

    #[test]
    fn safari_replace_path_gets_no_filler() {
        // Even where the field says autocomplete: the selection covers it.
        let f = |ac| Field { before: None, autocomplete: ac, replace: true, ..Field::default() };
        assert!(!use_filler(true, &f(Some(true))));
        assert!(!use_filler(true, &f(None)));
        let (text, fillers, asked) = type_safari("tieengs vieejt ", None);
        assert_eq!(text, "tiếng việt ");
        assert_eq!(fillers, 0);
        // One probe per edit, reading at least the characters it deletes
        // (the tap selects exactly those from the same read).
        assert!(!asked.is_empty());
        for (want, bs) in asked {
            assert!(want >= bs, "want {} < backspaces {}", want, bs);
        }
    }

    #[test]
    fn safari_replace_path_keeps_the_field_check() {
        // A full maxlength Safari field: the check still drops the edit.
        assert_eq!(type_safari("abcdefgh tieengs", Some(10)).0, "abcdefgh t");
        assert_eq!(type_safari("abcdefghitieengs", Some(10)).0, "abcdefghit");
        assert_eq!(type_safari("ab tieengs", Some(10)).0, "ab tiếng");
    }

    #[test]
    fn full_maxlength_field_keeps_its_text() {
        let full = |keys| type_field(keys, Some(10), Some(Some(false)), false).0;
        assert_eq!(full("abcdefgh tieengs"), "abcdefgh t");
        assert_eq!(full("abcdefg tieengs"), "abcdefg ti");
        assert_eq!(full("abcdefghitieengs"), "abcdefghit");
        // Room left: edits still work, and a full field after a finished word.
        assert_eq!(full("ab tieengs"), "ab tiếng");
        assert_eq!(full("tieengs vieejt "), "tiếng việt"); // the space does not fit
        // Without the check the field loses real characters (phase 2 bug B).
        let old = type_field("abcdefgh tieengs", Some(10), None, false).0;
        assert_ne!(old, "abcdefgh t");
    }

    #[test]
    fn disagreeing_field_leaves_the_word_alone() {
        // The first check fails: that word is typed as keys, the next is Vietnamese.
        let (text, _) = type_field("tieengs vieejt ", None, Some(Some(false)), true);
        assert_eq!(text, "tieengs việt ");
        // Backspace inside the abandoned word still works natively.
        let (text, _) = type_field("tieeng{bs}s vieejt ", None, Some(Some(false)), true);
        assert_eq!(text, "tieens việt ");
    }

    /// A password field as ax.rs reports it (secure text field, or a
    /// terminal password prompt): the text before the caret is unknown.
    struct PasswordField {
        password: bool,
        asked: Vec<usize>,
    }

    impl FieldProbe for PasswordField {
        fn field(&mut self, _app: i64, want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
            self.asked.push(want);
            Field { password: self.password, before: None, ..Field::default() }
        }
    }

    fn type_password(keys: &str, check: bool, password: bool) -> (String, u32, Vec<usize>) {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.password_check = check;
        let mut sim = Sim::default();
        let mut p = PasswordField { password, asked: Vec::new() };
        for step in parse_script(keys).unwrap() {
            let d = match step {
                Step::Type(key) => {
                    let d = h.handle_key_with(KeyIn { key, shortcut: false, app: 1, secure: false, ..KeyIn::default() }, &mut p);
                    sim.apply(key, &d);
                    continue;
                }
                Step::Flip => h.on_flags_with(Mods { shift: true, ..Mods::default() }, 0, 1, false, &mut p),
                _ => panic!("keys and flips only"),
            };
            assert_eq!(d, ModEvent::Nothing);
            let d = h.on_flags_with(Mods::default(), 10, 1, false, &mut p);
            let d2 = h.on_flags_with(Mods { shift: true, ..Mods::default() }, 20, 1, false, &mut p);
            let d3 = h.on_flags_with(Mods::default(), 30, 1, false, &mut p);
            for e in [d, d2, d3] {
                if let ModEvent::Edit(outs) = e {
                    sim.apply_outs(Key::Other, &outs);
                }
            }
        }
        (sim.string(), h.passwords, p.asked)
    }

    #[test]
    fn password_verdict_stops_both_history_buffers() {
        struct Secure;
        impl FieldProbe for Secure {
            fn before_caret(&mut self, _app: i64) -> Before {
                Before::Password
            }
            fn field(&mut self, _app: i64, _want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
                panic!("no edit should reach the field")
            }
        }

        let mut h = Hook::new(InputMethod::Telex, None);
        let key = |c| KeyIn { app: 1, key: Key::Text(c), ..KeyIn::default() };
        for c in "tieengs ko.abc ".chars() {
            assert_eq!(h.handle_key_with(key(c), &mut Secure), Decision::Pass);
            assert_eq!(h.composer.word_length(), 0);
            assert!(h.screen.is_empty());
        }
        // A field that only reports its role at the first attempted edit.
        let mut late = PasswordField { password: true, asked: Vec::new() };
        for c in "aa123".chars() {
            assert_eq!(h.handle_key_with(key(c), &mut late), Decision::Pass);
        }
        assert!(!late.asked.is_empty());
        assert_eq!(h.composer.word_length(), 0);
        assert!(h.screen.is_empty());
        h.on_mouse_down();
        assert_eq!(h.handle_key(key('a')), Decision::Pass);
        assert!(matches!(h.handle_key(key('a')), Decision::Swallow(_)));
    }

    #[test]
    fn password_fields_get_the_keys_as_typed() {
        // Every edit, with or without backspaces (w -> ư has none), shortcut
        // expansions at the word end and the double-Shift flip: all dropped.
        let keys = "tieengs w ko dc aa{flip} 123 ";
        let (text, dropped, asked) = type_password(keys, true, true);
        assert_eq!(text, "tieengs w ko dc aa 123 ");
        assert!(dropped >= 5, "dropped {}", dropped);
        assert!(asked.contains(&0), "edits without backspaces ask too: {:?}", asked);
        // A normal field: Vietnamese as usual, and the check costs nothing extra.
        let (text, dropped, _) = type_password(keys, true, false);
        assert_eq!(text, telex(keys));
        assert_eq!(dropped, 0);
        // PasswordCheck off: the field's answer is ignored, and edits
        // without backspaces do not ask at all.
        let (text, dropped, asked) = type_password("tieengs w ", false, true);
        assert_eq!(text, telex("tieengs w "));
        assert_eq!(dropped, 0);
        assert!(!asked.contains(&0));
    }

    #[test]
    fn probe_matches_dry_run_for_phase2_cases() {
        for keys in ["tieengs vieejt ", "hello world ", "Vieejt Nam laf nuwowcs tooi ", "ko dc ", "hocj{bs}c ", "tieengs{bs}{bs}s "] {
            if keys.chars().any(|c| c.is_ascii_uppercase()) {
                continue; // type_field has no Shift
            }
            let want = telex(keys);
            for ac in [Some(false), Some(true), None] {
                assert_eq!(type_field(keys, None, Some(ac), false).0, want, "{:?} {:?}", keys, ac);
            }
        }
    }

    #[test]
    fn sim_applies_filler_backspaces_and_replay() {
        let mut sim = Sim { text: "tie".chars().collect(), ..Sim::default() };
        let outs = vec![Out::Char(FILLER), Out::Backspace, Out::Backspace, Out::Char('ê'), Out::Replay];
        sim.apply(Key::Text(' '), &Decision::Swallow(outs));
        assert_eq!(sim.string(), "tiê ");
        assert_eq!(sim.posted, 5);
        assert_eq!(sim.swallowed, 1);
    }

    #[test]
    fn classify_is_by_text_not_keycode() {
        let u = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(classify(0, &u("a")), Key::Text('a'));
        // Same physical key, AZERTY gives 'q': we follow the text.
        assert_eq!(classify(0, &u("q")), Key::Text('q'));
        assert_eq!(classify(51, &[]), Key::Backspace);
        assert_eq!(classify(36, &u("\r")), Key::Return);
        assert_eq!(classify(76, &[3]), Key::Return);
        assert_eq!(classify(48, &u("\t")), Key::Tab);
        assert_eq!(classify(123, &[0xF702]), Key::Other); // left arrow
        assert_eq!(classify(53, &[0x1B]), Key::Other); // escape
        assert_eq!(classify(14, &[]), Key::Other); // dead key
        assert_eq!(classify(14, &u("é")), Key::Text('é'));
    }

    #[test]
    fn telex_words_and_english_words() {
        assert_eq!(telex("tieengs vieejt "), "tiếng việt ");
        assert_eq!(telex("hello world "), "hello world ");
        assert_eq!(telex("I want to hats "), "I want to hats ");
        assert_eq!(telex("Vieejt Nam "), "Việt Nam ");
    }

    #[test]
    fn vni_words() {
        assert_eq!(run(InputMethod::Vni, "tie61ng vie65t "), "tiếng việt ");
    }

    #[test]
    fn letter_edits_are_swallowed_and_word_end_replays_key() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let k = |key| KeyIn { key, shortcut: false, app: 1, secure: false, ..KeyIn::default() };
        assert_eq!(h.handle_key(k(Key::Text('a'))), Decision::Pass);
        match h.handle_key(k(Key::Text('a'))) {
            Decision::Swallow(outs) => {
                assert_eq!(outs.first(), Some(&Out::Char(FILLER)));
                assert_eq!(outs.last(), Some(&Out::Char('â')));
                assert!(!outs.contains(&Out::Replay));
            }
            d => panic!("expected swallow, got {:?}", d),
        }
        if let Decision::Swallow(outs) = h.handle_key(k(Key::Text(' '))) {
            assert_eq!(outs.last(), Some(&Out::Replay));
        }
    }

    #[test]
    fn resets_on_click_nav_cmd_and_app_switch() {
        // Without a reset, "ee" after "ti" makes "tiê"; after one, the second
        // "e" still doubles but the tone key "s" cannot reach back into "ti".
        assert_eq!(telex("tieeng{click}s "), "tiêngs ");
        assert_eq!(telex("tieeng{left}s "), "tiêngs ");
        assert_eq!(telex("tieeng{app}s "), "tiêngs ");
        assert_eq!(telex("tieeng{cmd+s}s "), "tiêngs ");
        assert_eq!(telex("tieengs "), "tiếng ");
    }

    #[test]
    fn autorepeat_forgets_the_word_and_passes() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let k = |key| KeyIn { key, shortcut: false, app: 1, secure: false, ..KeyIn::default() };
        assert_eq!(h.handle_key(k(Key::Text('a'))), Decision::Pass);
        h.on_autorepeat(false);
        // Without the reset this second "a" would make "â".
        assert_eq!(h.handle_key(k(Key::Text('a'))), Decision::Pass);
        assert_eq!(h.handle_key(k(Key::Text(' '))), Decision::Pass);
    }

    #[test]
    fn held_key_gives_the_same_text_as_without_vietype() {
        // Phase 2: holding "a" about 1 s (1 + 10 key-downs) then space gave
        // "aaa " in TextEdit; with press-and-hold the app drops the repeats.
        let hold = format!("a{} ", "{rep}".repeat(10));
        assert_eq!(telex(&hold), "a ");
        assert_eq!(run(InputMethod::Vni, &hold), "a ");
        // The word is forgotten, so later keys cannot reach back into it.
        assert_eq!(telex("tiee{rep}ngs "), telex("tiee{click}ngs "));
        assert_eq!(telex("tieengs {rep}vieejt "), "tiếng việt ");
    }

    #[test]
    fn autorepeat_while_ctrl_shift_held_is_not_a_toggle() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let both = Mods { ctrl: true, shift: true, ..Mods::default() };
        assert_eq!(h.on_flags(ctrl, 0, 1, false), ModEvent::Nothing);
        assert_eq!(h.on_flags(both, 40, 1, false), ModEvent::Nothing);
        h.on_autorepeat(false);
        assert_eq!(h.on_flags(ctrl, 80, 1, false), ModEvent::Nothing);
        assert_eq!(h.on_flags(Mods::default(), 120, 1, false), ModEvent::Nothing);
        assert!(h.enabled);
    }

    #[test]
    fn secure_input_passes_everything_through() {
        assert_eq!(telex("{secure}tieengs vieejt {/secure}"), "tieengs vieejt ");
        assert_eq!(telex("{secure}tieengs {/secure}vieejt "), "tieengs việt ");
    }

    #[test]
    fn toggle_and_flip() {
        assert_eq!(telex("{toggle}tieengs {toggle}tieengs "), "tieengs tiếng ");
        // Flip the word being typed back to its keys, and the last word too.
        assert_eq!(telex("tieengs{flip}"), "tieengs");
        assert_eq!(telex("tieengs {flip}"), "tieengs ");
        assert_eq!(telex("tieengs {flip}{flip}"), "tiếng ");
        // Capitals press Shift but must not count as a double tap.
        assert_eq!(telex("Tieengs VIEEJT "), "Tiếng VIỆT ");
    }

    // The core's own test driver (rust/tests/vietype_tests.rs::type_keys):
    // applies each Edit directly to a char buffer.
    fn core_type_keys(c: &mut Composer, keys: &str) -> String {
        fn apply(text: &mut Vec<char>, e: Option<Edit>) {
            if let Some(ed) = e {
                let n = text.len().saturating_sub(ed.backspaces);
                text.truncate(n);
                text.extend(ed.text.chars());
            }
        }
        let mut text: Vec<char> = Vec::new();
        for k in keys.chars() {
            if matches!(k, ' ' | '\n' | '.' | '\'' | ',' | '?' | '-') {
                let sep = match k {
                    ',' | '?' => '.',
                    '-' => '#',
                    k => k,
                };
                let e = c.word_end(sep);
                apply(&mut text, e);
                text.push(k);
            } else if k == '<' {
                let e = c.backspace();
                if e.is_some() {
                    apply(&mut text, e);
                } else {
                    text.pop();
                }
            } else {
                let e = c.letter(k);
                if e.is_some() {
                    apply(&mut text, e);
                } else {
                    text.push(k);
                }
            }
        }
        text.into_iter().collect()
    }

    #[test]
    fn hook_path_matches_core_driver() {
        let cases = [
            "tieengs vieejt ",
            "hello world ",
            "hair ",
            "list ",
            "I want to hast ",
            "I want to hats ",
            "Vieejt Nam laf nuwowcs tooi ",
            "ko dc, vn. ",
            "the approach is good. ",
            "em cos 2dduwas ",
            "zoo ",
            "there's ",
            "hocj<c ",
            "tieengs<<s ",
            "well-known ",
            "nguowif dduwowcj ",
        ];
        for method in [InputMethod::Telex, InputMethod::Vni] {
            for filler in [true, false] {
                for keys in cases {
                    let mut c = Composer::new();
                    c.method = method;
                    c.shortcuts = Some(features::default_shortcuts());
                    c.model = Some(model());
                    let want = core_type_keys(&mut c, keys);
                    let mut h = Hook::new(method, Some(model()));
                    h.filler = filler;
                    let script = keys.replace('<', "{bs}");
                    let got = run_script(&mut h, &parse_script(&script).unwrap(), false).string();
                    assert_eq!(got, want, "{:?} filler={} keys={:?}", method, filler, keys);
                }
            }
        }
    }

    fn key(c: char) -> KeyIn {
        KeyIn { key: Key::Text(c), app: 1, ..KeyIn::default() }
    }

    /// Option+Z as the tap reports it: keycode 6, Option alone, and the
    /// text a US layout gives for it ("Ω").
    fn option_z() -> KeyIn {
        KeyIn { key: Key::Text('Ω'), shortcut: true, app: 1, keycode: KC_Z, alt_only: true, ..KeyIn::default() }
    }

    fn ctrl_shift(h: &mut Hook, t: u64) -> Vec<ModEvent> {
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let both = Mods { ctrl: true, shift: true, ..Mods::default() };
        vec![
            h.on_flags(ctrl, t, 1, false),
            h.on_flags(both, t + 40, 1, false),
            h.on_flags(ctrl, t + 80, 1, false),
            h.on_flags(Mods::default(), t + 120, 1, false),
        ]
    }

    #[test]
    fn option_z_toggles_by_keycode_in_that_mode() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        // Control+Shift mode (default): Option+Z is just a key.
        assert_eq!(h.handle_key(option_z()), Decision::Pass);
        assert!(h.enabled);
        h.toggle_hotkey = ToggleHotkey::AltZ;
        assert!(h.is_toggle_key(KC_Z, true));
        assert!(!h.is_toggle_key(KC_Z, false), "Option+Shift+Z, Cmd+Option+Z: no");
        assert!(!h.is_toggle_key(0, true), "Option+A: no");
        assert_eq!(h.handle_key(option_z()), Decision::Toggled(false));
        assert!(!h.enabled);
        // Off: keys pass. Option+Z turns it back on even then.
        assert_eq!(h.handle_key(key('a')), Decision::Pass);
        assert_eq!(h.handle_key(option_z()), Decision::Toggled(true));
        assert!(h.enabled);
        // The text does not matter, the keycode does (another layout).
        let azerty = KeyIn { key: Key::Text('Å'), ..option_z() };
        assert_eq!(h.handle_key(azerty), Decision::Toggled(false));
        // Not without Option alone, and not other keys with Option.
        let cmd_opt_z = KeyIn { alt_only: false, ..option_z() };
        assert_eq!(h.handle_key(cmd_opt_z), Decision::Pass);
        let opt_x = KeyIn { keycode: 7, ..option_z() };
        assert_eq!(h.handle_key(opt_x), Decision::Pass);
        // Sim: the key is swallowed, nothing is typed.
        let mut sim = Sim::default();
        sim.apply(Key::Text('Ω'), &h.handle_key(option_z()));
        assert_eq!(sim.string(), "");
        assert_eq!(sim.swallowed, 1);
    }

    #[test]
    fn ctrl_shift_does_not_toggle_in_option_z_mode() {
        let mut h = Hook::new(InputMethod::Telex, None);
        assert!(ctrl_shift(&mut h, 0).contains(&ModEvent::Toggled(false)));
        assert!(!h.enabled);
        h.enabled = true;
        h.toggle_hotkey = ToggleHotkey::AltZ;
        assert!(ctrl_shift(&mut h, 1000).iter().all(|e| *e == ModEvent::Nothing));
        assert!(h.enabled);
    }

    fn taps(h: &mut Hook, m: Mods, t: u64) -> Vec<ModEvent> {
        vec![
            h.on_flags(m, t, 1, false),
            h.on_flags(Mods::default(), t + 60, 1, false),
            h.on_flags(m, t + 120, 1, false),
            h.on_flags(Mods::default(), t + 180, 1, false),
        ]
    }

    fn typed(h: &mut Hook, keys: &str) -> Sim {
        let mut sim = Sim::default();
        for c in keys.chars() {
            let k = if c == ' ' { Key::Text(' ') } else { Key::Text(c) };
            let d = h.handle_key(KeyIn { key: k, app: 1, ..KeyIn::default() });
            sim.apply(k, &d);
        }
        sim
    }

    fn flipped(ev: &[ModEvent], sim: &mut Sim) -> bool {
        let mut any = false;
        for e in ev {
            if let ModEvent::Edit(outs) = e {
                sim.apply_outs(Key::Other, outs);
                any = true;
            }
        }
        any
    }

    #[test]
    fn flip_by_double_ctrl_and_off() {
        let shift = Mods { shift: true, ..Mods::default() };
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        // Double Shift (default) as before; Control taps do nothing.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut sim = typed(&mut h, "tieengs ");
        assert!(!flipped(&taps(&mut h, ctrl, 0), &mut sim));
        assert!(flipped(&taps(&mut h, shift, 1000), &mut sim));
        assert_eq!(sim.string(), "tieengs ");
        // Double Control.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.flip_key_mode = FlipKeyMode::DoubleCtrl;
        let mut sim = typed(&mut h, "tieengs ");
        assert!(!flipped(&taps(&mut h, shift, 0), &mut sim), "Shift no longer flips");
        assert!(flipped(&taps(&mut h, ctrl, 1000), &mut sim));
        assert_eq!(sim.string(), "tieengs ");
        assert!(flipped(&taps(&mut h, ctrl, 2000), &mut sim));
        assert_eq!(sim.string(), "tiếng ");
        // Too slow, or with a key, Shift or a click in between: no flip.
        let mut sim = typed(&mut h, "vieejt ");
        let slow = [
            h.on_flags(ctrl, 3000, 1, false),
            h.on_flags(Mods::default(), 3050, 1, false),
            h.on_flags(ctrl, 3000 + DOUBLE_TAP_MS + 100, 1, false),
            h.on_flags(Mods::default(), 3000 + DOUBLE_TAP_MS + 150, 1, false),
        ];
        assert!(!flipped(&slow, &mut sim));
        h.on_flags(ctrl, 5000, 1, false);
        h.on_flags(Mods::default(), 5050, 1, false);
        h.on_mouse_down();
        h.on_flags(ctrl, 5100, 1, false);
        assert_eq!(h.on_flags(Mods::default(), 5150, 1, false), ModEvent::Nothing);
        let ctrl_shift_m = Mods { ctrl: true, shift: true, ..Mods::default() };
        let mixed = [
            h.on_flags(ctrl, 6000, 1, false),
            h.on_flags(ctrl_shift_m, 6020, 1, false),
            h.on_flags(ctrl, 6040, 1, false),
            h.on_flags(Mods::default(), 6060, 1, false),
            h.on_flags(ctrl, 6100, 1, false),
            h.on_flags(Mods::default(), 6150, 1, false),
        ];
        // That was a Control+Shift toggle, then a single Control tap.
        assert!(!flipped(&mixed, &mut sim));
        assert!(!h.enabled);
        // Off: neither key flips.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.flip_key_mode = FlipKeyMode::Off;
        let mut sim = typed(&mut h, "tieengs ");
        assert!(!flipped(&taps(&mut h, shift, 0), &mut sim));
        assert!(!flipped(&taps(&mut h, ctrl, 1000), &mut sim));
        assert_eq!(sim.string(), "tiếng ");
        // Ctrl+Shift still toggles in every flip mode.
        for m in [FlipKeyMode::DoubleShift, FlipKeyMode::DoubleCtrl, FlipKeyMode::Off] {
            let mut h = Hook::new(InputMethod::Telex, None);
            h.flip_key_mode = m;
            assert!(ctrl_shift(&mut h, 0).contains(&ModEvent::Toggled(false)), "{:?}", m);
        }
    }

    #[test]
    fn shortcuts_while_vietnamese_is_off() {
        let run_off = |in_english: bool, keys: &str| {
            let mut h = Hook::new(InputMethod::Telex, Some(model()));
            h.enabled = false;
            h.shortcuts_in_english = in_english;
            run_script(&mut h, &parse_script(keys).unwrap(), false).string()
        };
        assert_eq!(run_off(false, "ko tieengs "), "ko tieengs ");
        assert_eq!(run_off(true, "ko tieengs Dc VN. "), "không tieengs Được VIỆT NAM. ");
        assert_eq!(run_off(true, "kox{bs} ab{bs}{bs}dc "), "không được ");
        // Glued after punctuation, or inside a word: no expansion.
        assert_eq!(run_off(true, "a.ko x-dc "), "a.ko x-dc ");
        // Secure input and Command keys still pass untouched.
        assert_eq!(run_off(true, "{secure}ko {/secure}"), "ko ");
        assert_eq!(run_off(true, "k{cmd+v}o "), "ko ");
        // Shortcuts switched off: nothing expands, whatever the option says.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.enabled = false;
        h.shortcuts_in_english = true;
        h.composer.shortcuts_enabled = false;
        assert_eq!(run_script(&mut h, &parse_script("ko ").unwrap(), false).string(), "ko ");
        // Paused by vietype's own window: nothing expands either.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.enabled = false;
        h.paused = true;
        h.shortcuts_in_english = true;
        assert_eq!(run_script(&mut h, &parse_script("ko ").unwrap(), false).string(), "ko ");
        // A password field gets the keys as typed.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.enabled = false;
        h.shortcuts_in_english = true;
        let mut p = PasswordField { password: true, asked: Vec::new() };
        let mut sim = Sim::default();
        for c in "ko ".chars() {
            let d = h.handle_key_with(KeyIn { key: Key::Text(c), app: 1, ..KeyIn::default() }, &mut p);
            sim.apply(Key::Text(c), &d);
        }
        assert_eq!(sim.string(), "ko ");
        assert_eq!(h.passwords, 1);
    }

    #[test]
    fn always_english_words_through_the_hook() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let base = run_script(&mut h, &parse_script("tooi ").unwrap(), false).string();
        assert_eq!(base, "tôi ");
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.composer.always_english = Some(features::WordList::parse("tooi"));
        assert_eq!(run_script(&mut h, &parse_script("tooi Tooi vieejt ").unwrap(), false).string(), "tooi Tooi việt ");
        // Two Shift taps still turn it into Vietnamese.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.composer.always_english = Some(features::WordList::parse("tooi"));
        assert_eq!(run_script(&mut h, &parse_script("tooi {flip}").unwrap(), false).string(), "tôi ");
    }

    #[test]
    fn paused_hook_passes_everything() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.paused = true;
        assert_eq!(run_script(&mut h, &parse_script("tieengs ko ").unwrap(), false).string(), "tieengs ko ");
        assert_eq!(run_script(&mut h, &parse_script("aa{flip}").unwrap(), false).string(), "aa");
        h.paused = false;
        assert_eq!(run_script(&mut h, &parse_script("tieengs ").unwrap(), false).string(), "tiếng ");
    }

    #[test]
    fn source_paused_hook_passes_everything_independently_of_paused() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.shortcuts_in_english = true;
        h.source_paused = true;
        assert_eq!(run_script(&mut h, &parse_script("tieengs ko ").unwrap(), false).string(), "tieengs ko ");
        assert_eq!(run_script(&mut h, &parse_script("aa{flip}").unwrap(), false).string(), "aa");
        // Closing a vietype window clears `paused`, not `source_paused`.
        h.paused = true;
        h.paused = false;
        assert_eq!(run_script(&mut h, &parse_script("tieengs ").unwrap(), false).string(), "tieengs ");
        // Clearing `source_paused` resumes typing immediately.
        h.source_paused = false;
        assert_eq!(run_script(&mut h, &parse_script("tieengs ").unwrap(), false).string(), "tiếng ");
    }

    #[test]
    fn ctrl_shift_click_does_not_toggle() {
        let mut h = Hook::new(InputMethod::Telex, None);
        assert!(h.enabled);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        let both = Mods { ctrl: true, shift: true, ..Mods::default() };
        let shift = Mods { shift: true, ..Mods::default() };
        let none = Mods::default();
        assert_eq!(h.on_flags(ctrl, 10, 1, false), ModEvent::Nothing);
        assert_eq!(h.on_flags(both, 20, 1, false), ModEvent::Nothing);
        h.on_mouse_down();
        assert_eq!(h.on_flags(shift, 30, 1, false), ModEvent::Nothing);
        assert_eq!(h.on_flags(none, 40, 1, false), ModEvent::Nothing);
        assert!(h.enabled, "Ctrl+Shift+Click must not toggle Vietnamese");
    }

    #[test]
    fn reopen_word_after_click_or_arrow_and_backspace_across_space() {
        // Backspace across space works even without a FieldProbe.
        assert_eq!(telex("dduowc {bs}j "), "được ");

        // Clicking or arrowing back to the end of "đươc" re-opens it via FieldProbe.
        struct CaretProbe {
            before: String,
            reopen: Option<String>,
        }
        impl FieldProbe for CaretProbe {
            fn field(&mut self, _app: i64, _want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
                Field { before: Some(self.before.clone()), autocomplete: Some(false), ..Field::default() }
            }
            fn before_caret(&mut self, _app: i64) -> Before {
                self.reopen.clone().map_or(Before::Nothing, Before::Word)
            }
        }

        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut p = CaretProbe { before: "được vs đươc".into(), reopen: Some("đươc".into()) };
        h.on_mouse_down();
        let d = h.handle_key_with(KeyIn { key: Key::Text('j'), app: 1, ..KeyIn::default() }, &mut p);
        assert_eq!(d, Decision::Swallow(vec![Out::Backspace, Out::Backspace, Out::Char('ợ'), Out::Char('c')]));

        // Arrowing to a mid-word position gives no word: untouched.
        let mut p_mid = CaretProbe { before: "ti".into(), reopen: None };
        let _ = h.handle_key_with(KeyIn { key: Key::Other, app: 1, ..KeyIn::default() }, &mut p_mid);
        let d = h.handle_key_with(KeyIn { key: Key::Text('s'), app: 1, ..KeyIn::default() }, &mut p_mid);
        assert_eq!(d, Decision::Pass);
    }

    #[test]
    fn autorepeat_nav_shortcut_and_app_switch_preserve_caret_moved() {
        struct ReopenProbe {
            before: String,
            word: String,
            asked: usize,
        }
        impl FieldProbe for ReopenProbe {
            fn field(&mut self, _app: i64, _want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
                Field { before: Some(self.before.clone()), autocomplete: Some(false), ..Field::default() }
            }
            fn before_caret(&mut self, _app: i64) -> Before {
                self.asked += 1;
                Before::Word(self.word.clone())
            }
        }

        // Autorepeat of a letter (its first key-down came before) must NOT reopen the word.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut p = ReopenProbe { before: "đươc".into(), word: "đươc".into(), asked: 0 };
        let _ = h.handle_key(KeyIn { key: Key::Text('c'), app: 1, ..KeyIn::default() });
        h.on_autorepeat(false);
        assert_eq!(h.handle_key_with(KeyIn { key: Key::Text('j'), app: 1, ..KeyIn::default() }, &mut p), Decision::Pass);
        assert_eq!(p.asked, 0);

        // Autorepeat of a navigation/delete key (e.g. held Left arrow or Backspace) DOES reopen.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut p = ReopenProbe { before: "đươc".into(), word: "đươc".into(), asked: 0 };
        h.on_autorepeat(true);
        let d = h.handle_key_with(KeyIn { key: Key::Text('j'), app: 1, ..KeyIn::default() }, &mut p);
        assert_eq!(p.asked, 1);
        assert_eq!(d, Decision::Swallow(vec![Out::Backspace, Out::Backspace, Out::Char('ợ'), Out::Char('c')]));

        // Shortcut navigation (Option+Left, Cmd+Right, Option+Backspace, Ctrl+E) preserves caret_moved.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut p = ReopenProbe { before: "đươc".into(), word: "đươc".into(), asked: 0 };
        let nav_shortcut = KeyIn { key: Key::Other, shortcut: true, app: 1, ..KeyIn::default() };
        assert_eq!(h.handle_key_with(nav_shortcut, &mut p), Decision::Pass);
        let d = h.handle_key_with(KeyIn { key: Key::Text('j'), app: 1, ..KeyIn::default() }, &mut p);
        assert_eq!(p.asked, 1);
        assert_eq!(d, Decision::Swallow(vec![Out::Backspace, Out::Backspace, Out::Char('ợ'), Out::Char('c')]));

        // App switch sets caret_moved and keeps it across the new app's first key.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let _ = h.handle_key(KeyIn { key: Key::Text('a'), app: 1, ..KeyIn::default() });
        h.on_app_switch(2);
        let mut p = ReopenProbe { before: "đươc".into(), word: "đươc".into(), asked: 0 };
        let d = h.handle_key_with(KeyIn { key: Key::Text('j'), app: 2, ..KeyIn::default() }, &mut p);
        assert_eq!(p.asked, 1);
        assert_eq!(d, Decision::Swallow(vec![Out::Backspace, Out::Backspace, Out::Char('ợ'), Out::Char('c')]));
    }

    /// A field that answers both questions from its own text, with the caret
    /// at the end (ax.rs reads the real one the same way).
    struct TextField {
        text: String,
        asked: usize,
    }

    impl FieldProbe for TextField {
        fn field(&mut self, _app: i64, _want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
            Field { before: Some(self.text.clone()), autocomplete: Some(false), ..Field::default() }
        }
        fn before_caret(&mut self, _app: i64) -> Before {
            self.asked += 1;
            crate::ax::before_of(&self.text, Some(false))
        }
    }

    /// Runs `keys` ({bs} {click} {cmd+v} {toggle} {app}) in a field that
    /// already holds `text`, then says how often it was asked about the caret.
    fn continue_in(h: &mut Hook, text: &str, keys: &str) -> (String, usize) {
        let mut sim = Sim { text: text.chars().collect(), ..Sim::default() };
        let (mut asked, mut app) = (0, 1);
        for step in parse_script(keys).unwrap() {
            let (key, shortcut) = match step {
                Step::Type(key) => (key, false),
                Step::Cmd(c) => (Key::Text(c), true),
                Step::Click => {
                    h.on_mouse_down();
                    continue;
                }
                Step::Toggle => {
                    ctrl_shift(h, 0);
                    continue;
                }
                Step::SwitchApp => {
                    app += 1;
                    h.on_app_switch(app);
                    continue;
                }
                s => panic!("{:?}", s),
            };
            let mut p = TextField { text: sim.string(), asked: 0 };
            let d = h.handle_key_with(KeyIn { key, shortcut, app, ..KeyIn::default() }, &mut p);
            asked += p.asked;
            if !shortcut {
                sim.apply(key, &d);
            }
        }
        (sim.string(), asked)
    }

    #[test]
    fn shortcuts_stay_out_of_a_token_the_caret_was_moved_into() {
        for english in [false, true] {
            let run = |text: &str, keys: &str| {
                let mut h = Hook::new(InputMethod::Telex, Some(model()));
                h.enabled = !english;
                h.shortcuts_in_english = english;
                continue_in(&mut h, text, keys).0
            };
            // As when the whole token is typed in one go.
            assert_eq!(run("", "tuoitre.vn "), "tuoitre.vn ");
            // A click at its end, a paste, another app: still one token.
            assert_eq!(run("tuoitre", "{click}.vn "), "tuoitre.vn ", "english {}", english);
            assert_eq!(run("tuoitre.", "{click}vn "), "tuoitre.vn ", "english {}", english);
            assert_eq!(run("https://example.com/", "{cmd+v}vn "), "https://example.com/vn ", "english {}", english);
            assert_eq!(run("user@host", "{app}ko "), "user@hostko ", "english {}", english);
            assert_eq!(run("tuoitre.vn", "{click}{bs}{bs}vn "), "tuoitre.vn ", "english {}", english);
            // Backspace over a line end: what follows runs on from "anh".
            assert_eq!(run("", "anh{enter}{bs}vn "), "anhvn ", "english {}", english);
            // Only the token: the next word expands, and so does a word that
            // stands on its own.
            assert_eq!(run("tuoitre", "{click}.vn ko "), "tuoitre.vn không ", "english {}", english);
            assert_eq!(run("anh ", "{click}ko "), "anh không ", "english {}", english);
            assert_eq!(run("anh (", "{click}ko "), "anh (không ", "english {}", english);
            assert_eq!(run("anh\n", "{click}ko "), "anh\nkhông ", "english {}", english);
        }
    }

    #[test]
    fn the_caret_is_asked_about_once_after_each_move() {
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        assert_eq!(continue_in(&mut h, "", "{click}xin chaof, banj. "), ("xin chào, bạn. ".into(), 1));
        // Space, Return and Tab end a word whatever stands before them.
        assert_eq!(continue_in(&mut h, "anh", "{click} {enter}{tab}").1, 0);
        // Punctuation asks, but never takes up a word it would then change.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        assert_eq!(continue_in(&mut h, "hats", "{click}. "), ("hats. ".into(), 1));
    }

    #[test]
    fn switching_vietnamese_on_leaves_the_word_at_the_caret_editable() {
        // Click after "đươc", see that Vietnamese is off, switch it on: the
        // tone key still lands on the word.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.enabled = false;
        assert_eq!(continue_in(&mut h, "đươc", "{click}{toggle}j").0, "được");
        // Also with no click, where vietype typed before it was switched off.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        assert_eq!(continue_in(&mut h, "", "anh ").0, "anh ");
        h.set_enabled(false);
        assert_eq!(continue_in(&mut h, "anh đươc", "{toggle}j").0, "anh được");
        // The same when the app's saved state switches it (app.rs), which
        // comes after the app switch itself.
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.enabled = false;
        h.on_app_switch(1);
        h.set_enabled(true);
        assert_eq!(continue_in(&mut h, "đươc", "j").0, "được");
    }

    #[test]
    fn a_flip_given_up_asks_about_the_caret_at_the_next_letter() {
        let shift = Mods { shift: true, ..Mods::default() };
        let a = KeyIn { key: Key::Text('a'), app: 1, ..KeyIn::default() };
        // Under Secure Input, and where the field no longer holds the word.
        for secure in [true, false] {
            let mut h = Hook::new(InputMethod::Telex, Some(model()));
            assert_eq!(typed(&mut h, "tieengs ").string(), "tiếng ");
            let mut p = TextField { text: "changed ".into(), asked: 0 };
            for (i, m) in [shift, Mods::default(), shift, Mods::default()].into_iter().enumerate() {
                assert_eq!(h.on_flags_with(m, 1000 + 60 * i as u64, 1, secure, &mut p), ModEvent::Nothing);
            }
            assert_eq!((h.rejected, p.asked), (u32::from(!secure), 0));
            assert_eq!(h.handle_key_with(a, &mut p), Decision::Pass);
            assert_eq!(p.asked, 1, "secure {}", secure);
        }
    }

    #[test]
    fn first_keys_in_an_app_survive_its_late_activation_report() {
        let key_in = |app, c| KeyIn { key: Key::Text(c), app, ..KeyIn::default() };
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        h.on_app_switch(1);
        assert_eq!(h.handle_key(key_in(1, 'a')), Decision::Pass);
        // The first "d" reaches app 2 before the report that it is in front.
        assert_eq!(h.handle_key(key_in(2, 'd')), Decision::Pass);
        h.on_app_switch(2);
        assert!(matches!(h.handle_key(key_in(2, 'd')), Decision::Swallow(_)), "dd must still give đ");
        // Reported again with no other app in between (a vietype window was
        // open): that is a switch.
        assert_eq!(h.handle_key(key_in(2, ' ')), Decision::Pass);
        assert_eq!(h.handle_key(key_in(2, 'd')), Decision::Pass);
        h.on_app_switch(2);
        assert_eq!(h.handle_key(key_in(2, 'd')), Decision::Pass);
        // Away and back without a key in between: also a switch.
        assert_eq!(h.handle_key(key_in(2, ' ')), Decision::Pass);
        assert_eq!(h.handle_key(key_in(2, 'd')), Decision::Pass);
        h.on_app_switch(1);
        h.on_app_switch(2);
        assert_eq!(h.handle_key(key_in(2, 'd')), Decision::Pass);
    }

    #[test]
    fn a_modifier_release_missed_in_an_outage_does_not_stick() {
        let shift = Mods { shift: true, ..Mods::default() };
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        assert_eq!(h.on_flags(shift, 0, 1, false), ModEvent::Nothing);
        // The tap was off when Shift came up again.
        h.forget();
        let mut sim = typed(&mut h, "tieengs ");
        assert!(flipped(&taps(&mut h, shift, 1000), &mut sim), "the first of two taps was lost");
        assert_eq!(sim.string(), "tieengs ");
    }

    #[test]
    fn a_field_that_does_not_answer_keeps_the_word_as_typed() {
        struct Silent;
        impl FieldProbe for Silent {
            fn field(&mut self, _app: i64, _want: usize, _agrees: &dyn Fn(&str) -> bool) -> Field {
                Field::silent()
            }
        }
        let mut h = Hook::new(InputMethod::Telex, Some(model()));
        let mut sim = Sim::default();
        for c in "tieengs vieejt ".chars() {
            let d = h.handle_key_with(key(c), &mut Silent);
            assert_eq!(d, Decision::Pass, "{:?}", c);
            sim.apply(Key::Text(c), &d);
        }
        assert_eq!(sim.string(), "tieengs vieejt ");
        // Even when the hook has no tail to compare, a silent field must
        // never authorize a deletion.
        let mut empty = Hook::new(InputMethod::Telex, None);
        let edit = Edit { backspaces: 1, text: "â".to_owned() };
        assert!(empty.edit_with(&edit, None, &mut Silent).is_none());
        // A stand-alone Telex "w" can insert "ư" without deleting anything.
        let insert = Edit { backspaces: 0, text: "ư".to_owned() };
        assert!(empty.edit_with(&insert, None, &mut Silent).is_none());
        assert_eq!(h.rejected, 2);
    }

    #[test]
    fn active_only_while_a_key_can_change_text() {
        let with = |enabled, english, shortcuts, paused, source| {
            let mut h = Hook::new(InputMethod::Telex, None);
            h.enabled = enabled;
            h.shortcuts_in_english = english;
            h.composer.shortcuts_enabled = shortcuts;
            h.paused = paused;
            h.source_paused = source;
            h.active()
        };
        assert!(with(true, false, true, false, false));
        assert!(with(true, false, false, false, false));
        assert!(with(false, true, true, false, false));
        assert!(!with(false, true, false, false, false), "off, and no shortcuts to expand");
        assert!(!with(false, false, true, false, false));
        assert!(!with(true, true, true, true, false));
        assert!(!with(true, true, true, false, true));
    }
}
