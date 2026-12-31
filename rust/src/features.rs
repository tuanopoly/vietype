// Pure decision logic for word-end rules (auto-restore, shortcuts), per-app state
// tracking and the hook check. No Win32 or registry I/O.

use std::collections::HashMap;

use crate::engine::to_lower_invariant;

// Fold a char slice into a stack UTF-8 buffer (zero heap allocation for typical keys).
#[inline]
fn fold_chars_stack<'a>(chars: &[char], buf: &'a mut [u8; 128]) -> Option<&'a str> {
    let mut p = 0usize;
    for &c in chars {
        if c.is_ascii() {
            if p >= buf.len() {
                return None;
            }
            buf[p] = c.to_ascii_lowercase() as u8;
            p += 1;
        } else {
            let lc = to_lower_invariant(c);
            let n = lc.len_utf8();
            if p + n > buf.len() {
                return None;
            }
            lc.encode_utf8(&mut buf[p..p + n]);
            p += n;
        }
    }
    // SAFETY: we only wrote valid ASCII bytes and char::encode_utf8 output.
    Some(unsafe { std::str::from_utf8_unchecked(&buf[..p]) })
}

#[inline(always)]
fn len_bit(char_len: usize) -> u64 {
    if char_len < 63 {
        1u64 << char_len
    } else {
        1u64 << 63
    }
}

// Case-insensitive shortcut map that preserves the original display key string.
#[derive(Debug, Clone, Default)]
pub struct ShortcutMap {
    // lowercase key -> (original key, expansion)
    inner: HashMap<String, (String, String)>,
    // Bitmask of key char-lengths present in `inner` (bit 63 = length >= 63).
    len_mask: u64,
}

impl ShortcutMap {
    pub fn new() -> Self {
        Self {
            inner: HashMap::new(),
            len_mask: 0,
        }
    }

    fn fold_key(k: &str) -> String {
        k.chars().map(to_lower_invariant).collect()
    }

    pub fn insert(&mut self, key: String, val: String) {
        let folded = Self::fold_key(&key);
        let clen = folded.chars().count();
        self.len_mask |= len_bit(clen);
        self.inner.insert(folded, (key, val));
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.inner.contains_key(&Self::fold_key(key))
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.inner.get(&Self::fold_key(key)).map(|(_, v)| v.as_str())
    }

    #[inline]
    pub fn get_chars(&self, key: &[char]) -> Option<&str> {
        if (self.len_mask & len_bit(key.len())) == 0 {
            return None;
        }
        let mut buf = [0u8; 128];
        if let Some(s) = fold_chars_stack(key, &mut buf) {
            return self.inner.get(s).map(|(_, v)| v.as_str());
        }
        let folded: String = key.iter().copied().map(to_lower_invariant).collect();
        self.inner.get(&folded).map(|(_, v)| v.as_str())
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.inner.values().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn sorted_entries(&self) -> Vec<(String, String)> {
        // The map already owns the folded sort keys.
        let mut rows: Vec<_> = self.inner.iter().collect();
        rows.sort_unstable_by(|a, b| a.0.cmp(b.0));
        rows.into_iter().map(|(_, pair)| pair.clone()).collect()
    }
}

pub fn default_shortcuts() -> ShortcutMap {
    let mut m = ShortcutMap::new();
    for (k, v) in [
        ("ko", "không"),
        ("dc", "được"),
        ("vn", "Việt Nam"),
        ("ng", "người"),
        ("bn", "bạn"),
        ("mn", "mọi người"),
    ] {
        m.insert(k.to_string(), v.to_string());
    }
    m
}

pub const SMALL_BOX_LIMIT: i64 = 29999;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxSize {
    pub limit: i64,
    pub len: i64,
    pub selected: i64,
}

impl BoxSize {
    pub fn full(self) -> bool {
        box_drops_text(self.limit, self.len, 0, self.selected)
    }
}

pub fn box_drops_text(limit: i64, length: i64, selection_start: i64, selection_end: i64) -> bool {
    limit > 0 && limit <= SMALL_BOX_LIMIT && length >= limit && selection_start == selection_end
}

pub fn box_overflows(limit: i64, length: i64, selected: i64, backspaces: i32, added: i32) -> bool {
    if limit <= 0 || limit > SMALL_BOX_LIMIT {
        return false;
    }
    length - selected - (backspaces as i64) + (added as i64) > limit
}

pub fn takes_messages(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("RichEditD2DPT")
}

pub fn separates_backspaces(window_class: &str) -> bool {
    window_class == "Photoshop"
}

pub const SEPARATOR: u16 = 0xFF;

pub const KEY_AS_IT_IS: i32 = 0;
pub const KEY_AS_CHARACTER: i32 = 1;
pub const KEY_AS_BACKSPACE: i32 = 2;
pub const KEY_AS_ENTER: i32 = 3;

pub fn message_kind(vk: u32, shift: bool, translated: i32, first: char) -> i32 {
    if vk == 0x08 {
        return KEY_AS_BACKSPACE;
    }
    if vk == 0x0D {
        return KEY_AS_ENTER;
    }
    if vk == 0x09 {
        return if shift { KEY_AS_IT_IS } else { KEY_AS_CHARACTER };
    }
    if translated != 1 {
        return KEY_AS_IT_IS;
    }
    if first >= ' ' && first != '\u{007F}' {
        KEY_AS_CHARACTER
    } else {
        KEY_AS_IT_IS
    }
}

pub fn alt_gr_as_character(
    ctrl: bool,
    alt: bool,
    win: bool,
    translated: i32,
    first: char,
    plain: char,
) -> bool {
    if !ctrl || !alt || win || translated != 1 {
        return false;
    }
    first >= ' ' && first != '\u{007F}' && first != plain
}

pub fn keys_hidden(own_level: i32, front_level: i32) -> bool {
    own_level > 0 && front_level > own_level
}

pub fn admin_notice_due(vietnamese_on: bool, shown_before: bool) -> bool {
    vietnamese_on && !shown_before
}

pub fn asks_about_password(vk: u32, ch: char, shift: bool, word_length: usize) -> bool {
    if ch != '\0' {
        return true;
    }
    word_length > 0 && (vk == 0x08 || is_word_end_key(vk, shift))
}

pub fn is_word_end_key(vk: u32, shift: bool) -> bool {
    if vk == 0x20 || vk == 0x0D || vk == 0x09 {
        return true;
    }
    if shift && (0x30..=0x39).contains(&vk) {
        return true;
    }
    if (0xBA..=0xC0).contains(&vk) {
        return true;
    }
    if (0xDB..=0xDE).contains(&vk) {
        return true;
    }
    if vk == 0xE2 {
        return true;
    }
    matches!(vk, 0x6A | 0x6B | 0x6D | 0x6E | 0x6F)
}

pub fn is_sentence_mark(vk: u32, shift: bool) -> bool {
    if vk == 0xBE || vk == 0xBC || vk == 0x6E {
        return !shift;
    }
    if vk == 0xBA {
        return true;
    }
    if vk == 0xBF || vk == 0x31 {
        return shift;
    }
    false
}

pub const MAX_SHORTCUT_KEY: usize = 32;
pub const MAX_EXPANSION: usize = 200;
pub const MAX_SHORTCUTS: usize = 500;

pub fn is_shortcut_key(key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    let mut len = 0usize;
    for c in key.chars() {
        len += c.len_utf16();
        if len > MAX_SHORTCUT_KEY || c.is_whitespace() || c.is_control() {
            return false;
        }
    }
    true
}

pub fn clean_expansion(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len().min(MAX_EXPANSION));
    let mut utf16_len = 0usize;
    for c in text.chars() {
        if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
            continue;
        }
        if utf16_len + c.len_utf16() > MAX_EXPANSION {
            break;
        }
        out.push(c);
        utf16_len += c.len_utf16();
    }
    out.trim().to_string()
}

pub const MAX_ENGLISH_WORDS: usize = 500;

// Words the user wants kept in English at word end ("Từ luôn giữ tiếng Anh").
// Keys are folded with to_lower_invariant; the value is the word as the user wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WordList {
    inner: HashMap<String, String>,
    len_mask: u64,
}

impl WordList {
    pub fn new() -> Self {
        Self {
            inner: HashMap::new(),
            len_mask: 0,
        }
    }

    fn fold(w: &str) -> String {
        w.chars().map(to_lower_invariant).collect()
    }

    // True when the word is stored (new, or a new spelling of a word already there).
    pub fn insert(&mut self, word: String) -> bool {
        let w = word.trim().trim_start_matches('\u{FEFF}').trim();
        if w.is_empty() {
            return false;
        }
        let mut len = 0usize;
        for c in w.chars() {
            len += c.len_utf16();
            if len > MAX_SHORTCUT_KEY || c.is_whitespace() || c.is_control() {
                return false;
            }
        }
        let key = Self::fold(w);
        if !self.inner.contains_key(&key) && self.inner.len() >= MAX_ENGLISH_WORDS {
            return false;
        }
        self.len_mask |= len_bit(key.chars().count());
        self.inner.insert(key, w.to_string());
        true
    }

    pub fn contains(&self, word: &str) -> bool {
        self.inner.contains_key(&Self::fold(word))
    }

    #[inline]
    pub fn contains_chars(&self, chars: &[char]) -> bool {
        if chars.is_empty() || (self.len_mask & len_bit(chars.len())) == 0 {
            return false;
        }
        let mut buf = [0u8; 128];
        if let Some(s) = fold_chars_stack(chars, &mut buf) {
            return self.inner.contains_key(s);
        }
        let folded: String = chars.iter().copied().map(to_lower_invariant).collect();
        self.inner.contains_key(&folded)
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn sorted_words(&self) -> Vec<String> {
        let mut rows: Vec<(&String, &String)> = self.inner.iter().collect();
        rows.sort_by(|a, b| a.0.cmp(b.0));
        rows.into_iter().map(|(_, v)| v.clone()).collect()
    }

    // Reads words split by new lines, commas, semicolons and spaces; skips the bad ones.
    pub fn parse(text: &str) -> Self {
        let mut list = Self::new();
        for token in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
            if !token.is_empty() {
                list.insert(token.to_string());
            }
        }
        list
    }

    pub fn format(&self) -> String {
        self.sorted_words().join("\n")
    }
}

// The key that turns Vietnamese on and off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToggleHotkey {
    #[default]
    CtrlShift = 0,
    AltZ = 1,
}

impl ToggleHotkey {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::AltZ,
            _ => Self::CtrlShift,
        }
    }

    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

// The key tapped twice to flip the word just typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlipKeyMode {
    #[default]
    DoubleShift = 0,
    DoubleCtrl = 1,
    Off = 2,
}

impl FlipKeyMode {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::DoubleCtrl,
            2 => Self::Off,
            _ => Self::DoubleShift,
        }
    }

    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

// Gives a shortcut's text the case of what was typed: KO -> KHÔNG, Ko -> Không, ko -> không.
pub fn apply_shortcut_case(typed: &[char], expansion: &str) -> String {
    if typed.is_empty() || expansion.is_empty() {
        return expansion.to_string();
    }
    let letters = typed.iter().filter(|c| c.is_alphabetic()).count();
    if letters == 0 {
        return expansion.to_string();
    }
    let all_upper = typed
        .iter()
        .filter(|c| c.is_alphabetic())
        .all(|c| c.is_uppercase());
    if typed.len() >= 2 && all_upper {
        return expansion.chars().flat_map(|c| c.to_uppercase()).collect();
    }
    let rest_lower = typed[1..]
        .iter()
        .filter(|c| c.is_alphabetic())
        .all(|c| c.is_lowercase());
    if typed[0].is_uppercase() && rest_lower {
        let mut it = expansion.chars();
        let mut out = String::with_capacity(expansion.len() + 2);
        if let Some(first) = it.next() {
            out.extend(first.to_uppercase());
        }
        out.extend(it);
        return out;
    }
    expansion.to_string()
}

pub fn draws_own_controls(window_class: &str) -> bool {
    if window_class.is_empty() {
        return false;
    }
    window_class.starts_with("Chrome_")
        || window_class == "MozillaWindowClass"
        || window_class.starts_with("HwndWrapper[")
        || window_class == "ApplicationFrameWindow"
        || window_class == "Windows.UI.Core.CoreWindow"
        || window_class == "WinUIDesktopWin32WindowClass"
        || window_class == "Credential Dialog Xaml Host"
        || window_class == "Internet Explorer_Server"
        || (window_class.starts_with("Qt")
            && window_class.find("QWindow").map(|i| i > 0).unwrap_or(false))
}

pub fn is_ignored_window(exe_name: &str, class_name: &str, own_exe_name: &str) -> bool {
    if exe_name.is_empty() {
        return true;
    }
    if !own_exe_name.is_empty() && exe_name.eq_ignore_ascii_case(own_exe_name) {
        return true;
    }
    if exe_name.eq_ignore_ascii_case("explorer.exe") {
        let is_file_explorer = class_name.eq_ignore_ascii_case("CabinetWClass")
            || class_name.eq_ignore_ascii_case("#32770");
        return !is_file_explorer;
    }
    false
}

pub struct AppStateTracker {
    pub enabled: bool,
    states: HashMap<String, bool>,
    current_app: Option<String>,
}

impl Default for AppStateTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl AppStateTracker {
    pub fn new() -> Self {
        Self {
            enabled: true,
            states: HashMap::new(),
            current_app: None,
        }
    }

    fn key(name: &str) -> String {
        name.chars().map(to_lower_invariant).collect()
    }

    pub fn load(&mut self, saved: &[(String, bool)]) {
        self.states.clear();
        for (k, v) in saved {
            if !k.is_empty() {
                self.states.insert(Self::key(k), *v);
            }
        }
    }

    pub fn set_current_app(&mut self, exe_name: &str) {
        if !exe_name.is_empty() {
            self.current_app = Some(exe_name.to_string());
        }
    }

    pub fn on_app_activated(&mut self, exe_name: &str) -> Option<bool> {
        if exe_name.is_empty() {
            return None;
        }
        self.current_app = Some(exe_name.to_string());
        if !self.enabled {
            return None;
        }
        self.states.get(&Self::key(exe_name)).copied()
    }

    pub fn record_toggle(&mut self, new_enabled: bool) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let app = self.current_app.as_ref()?;
        if app.is_empty() {
            return None;
        }
        self.states.insert(Self::key(app), new_enabled);
        Some(app.clone())
    }
}

pub struct HookWatch {
    last_tick: i32,
    has_tick: bool,
    noted: i32,
    has_noted: bool,
    false_alarms: i32,
    not_before: i32,
    waiting: bool,
    installed_at: i32,
}

impl Default for HookWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl HookWatch {
    pub const TICK_MS: i32 = 1000;
    pub const LATE_MS: i32 = 250;
    pub const SLACK_MS: i32 = 100;
    pub const FIRST_WAIT_MS: i32 = 2000;
    pub const MAX_WAIT_MS: i32 = 30000;
    pub const REFRESH_MS: i32 = 30 * 60 * 1000;
    pub const QUIET_MS: i32 = 5000;

    pub const NONE: i32 = 0;
    pub const STALLED: i32 = 1;
    pub const UNSEEN: i32 = 2;
    pub const REFRESH: i32 = 3;

    pub fn new() -> Self {
        Self {
            last_tick: 0,
            has_tick: false,
            noted: 0,
            has_noted: false,
            false_alarms: 0,
            not_before: 0,
            waiting: false,
            installed_at: 0,
        }
    }

    pub fn false_alarms(&self) -> i32 {
        self.false_alarms
    }

    pub fn started(&mut self, now: i32) {
        self.last_tick = now;
        self.has_tick = true;
        self.has_noted = false;
        self.false_alarms = 0;
        self.waiting = false;
        self.installed_at = now;
    }

    pub fn tick(&mut self, now: i32, last_input: i32, last_key: i32, last_mouse: i32) -> i32 {
        let late = self.has_tick && now.wrapping_sub(self.last_tick) > Self::TICK_MS + Self::LATE_MS;
        self.last_tick = now;
        self.has_tick = true;
        if self.waiting && now.wrapping_sub(self.not_before) >= 0 {
            self.waiting = false;
        }
        let seen = if last_key.wrapping_sub(last_mouse) > 0 {
            last_key
        } else {
            last_mouse
        };
        if self.false_alarms > 0 && seen.wrapping_sub(self.installed_at) > 0 {
            self.false_alarms = 0;
        }
        if late {
            self.has_noted = false;
            return Self::STALLED;
        }
        if last_input.wrapping_sub(seen) <= Self::SLACK_MS {
            self.has_noted = false;
            return self.old(now, last_input);
        }
        if self.has_noted && self.noted.wrapping_sub(seen) > Self::SLACK_MS {
            if self.false_alarms > 0 && self.waiting {
                self.noted = last_input;
                return self.old(now, last_input);
            }
            self.has_noted = false;
            return Self::UNSEEN;
        }
        self.noted = last_input;
        self.has_noted = true;
        self.old(now, last_input)
    }

    fn old(&self, now: i32, last_input: i32) -> i32 {
        if now.wrapping_sub(self.installed_at) >= Self::REFRESH_MS
            && now.wrapping_sub(last_input) >= Self::QUIET_MS
        {
            Self::REFRESH
        } else {
            Self::NONE
        }
    }

    pub fn installed(&mut self, now: i32, why: i32, was_gone: bool) {
        self.installed_at = now;
        self.has_noted = false;
        if was_gone {
            self.false_alarms = 0;
        } else if why == Self::UNSEEN {
            if self.false_alarms < 30 {
                self.false_alarms += 1;
            }
            let mut wait = Self::FIRST_WAIT_MS;
            let mut i = 1;
            while i < self.false_alarms && wait < Self::MAX_WAIT_MS {
                wait *= 2;
                i += 1;
            }
            if wait > Self::MAX_WAIT_MS {
                wait = Self::MAX_WAIT_MS;
            }
            self.not_before = now.wrapping_add(wait);
            self.waiting = true;
        }
    }

    pub fn forget(why: i32, was_gone: bool, unseen: bool) -> bool {
        was_gone || unseen || why == Self::UNSEEN
    }
}
