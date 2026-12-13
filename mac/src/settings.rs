// Settings: load and save through CFPreferences under the bundle id
// com.tuanopoly.vietype (~/Library/Preferences/com.tuanopoly.vietype.plist).
// The names and defaults mirror the Windows registry values under
// HKCU\Software\vietype (tray_app.rs load_settings/save_settings), so the
// two apps document the same switches. Booleans are stored as real
// booleans; a number (Windows-style 0/1) also reads as a boolean.
//
// Main thread only. In dev mode (`--run`) `use_memory()` swaps the store
// for an in-memory one: nothing is read from or written to disk.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;

use vietype::engine::InputMethod;
use vietype::features::{self, FlipKeyMode, ShortcutMap, ToggleHotkey, WordList};

use crate::ffi::*;
use crate::state::AppState;

pub const BUNDLE_ID: &str = "com.tuanopoly.vietype";

/// Every key vietype stores. Windows name in parentheses when it differs.
pub mod keys {
    /// bool, default true: Vietnamese on.
    pub const ENABLED: &str = "Enabled";
    /// "telex" (default) or "vni".
    pub const METHOD: &str = "Method";
    /// bool, default false: oà, uý.
    pub const NEW_STYLE: &str = "NewStyle";
    /// bool, default true: automatic English/Vietnamese detection.
    pub const AUTO_RESTORE: &str = "AutoRestore";
    /// bool, default true: two Shift taps flip the last word.
    pub const FLIP_KEY: &str = "FlipKey";
    /// int 0/1/2: two Shift taps, two Control taps, off (v0.9.0). Absent:
    /// from FlipKey. Both are written.
    pub const FLIP_KEY_MODE: &str = "FlipKeyMode";
    /// int 0/1: Control+Shift (default) or Option+Z (Windows: Alt+Z) toggles (v0.9.0).
    pub const TOGGLE_HOTKEY: &str = "ToggleHotkey";
    /// bool, default false: shortcuts expand while Vietnamese is off (v0.9.0).
    pub const SHORTCUTS_IN_ENGLISH: &str = "ShortcutsInEnglish";
    /// string, one word per line: words that always stay English (v0.9.0).
    pub const ENGLISH_WORDS: &str = "EnglishWords";
    /// bool, default true: remember on/off per app.
    pub const PER_APP: &str = "PerApp";
    /// bool, default true: shortcuts (gõ tắt) on.
    pub const SHORTCUTS_ENABLED: &str = "ShortcutsEnabled";
    /// bool, default true: leave keys alone in browser password fields.
    pub const PASSWORD_CHECK: &str = "PasswordCheck";
    /// bool, default true: daily update check (P4).
    pub const UPDATE_CHECK: &str = "UpdateCheck";
    /// bool, default false: the "vietype will check for updates" notice was shown (P4).
    pub const UPDATE_NOTICE: &str = "UpdateNotice";
    /// int: Unix seconds of the last update check or notice (P4; Windows: .NET ticks).
    pub const UPDATE_LAST: &str = "UpdateLast";
    /// int: last answer, update_check.rs encoding, or 1: the newest release has no Mac build (P4).
    pub const UPDATE_RESULT: &str = "UpdateResult";
    /// int: the version already announced (P4).
    pub const UPDATE_TOLD: &str = "UpdateTold";
    /// dict bundle id -> bool (Windows: subkey Apps, exe name -> DWORD).
    pub const APPS: &str = "Apps";
    /// dict key -> expansion (Windows: subkey Shortcuts). Absent: defaults.
    pub const SHORTCUTS: &str = "Shortcuts";
    /// bool, default false: first-run window done (Mac only, P1).
    pub const WELCOME_SHOWN: &str = "WelcomeShown";
    /// bool, default false: the tap has run at least once, so Accessibility
    /// was granted before (Mac only, P1). Missing permission after that
    /// means a grant broken by an update: the guide says remove and re-add.
    pub const HAD_PERMISSION: &str = "HadPermission";
    /// int: mtime (Unix seconds) of the crash report the user was told about (Mac only, P4).
    pub const CRASH_TOLD: &str = "CrashTold";
}

/// Test hook: VIETYPE_SETTINGS_ID=com.tuanopoly.vietype.<name> keeps the
/// app's settings in another CFPreferences domain (live checks), so a test
/// run never reads or writes the real ones. Other values are ignored.
pub fn app_id() -> String {
    std::env::var("VIETYPE_SETTINGS_ID")
        .ok()
        .filter(|v| v.starts_with("com.tuanopoly.vietype.") && v.len() > "com.tuanopoly.vietype.".len())
        .unwrap_or_else(|| BUNDLE_ID.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Str(String),
    /// Sorted by key on read.
    Dict(Vec<(String, Value)>),
}

/// Where settings live. `CfStore` in the app, `MemStore` in tests and dev mode.
pub trait Store {
    fn get(&self, key: &str) -> Option<Value>;
    /// None removes the key.
    fn set(&mut self, key: &str, value: Option<Value>);
    /// Writes pending changes to disk.
    fn sync(&mut self) {}
}

#[derive(Default)]
pub struct MemStore {
    pub map: HashMap<String, Value>,
}

impl Store for MemStore {
    fn get(&self, key: &str) -> Option<Value> {
        self.map.get(key).cloned()
    }
    fn set(&mut self, key: &str, value: Option<Value>) {
        match value {
            Some(v) => self.map.insert(key.to_string(), v),
            None => self.map.remove(key),
        };
    }
}

/// CFPreferences for one application id.
pub struct CfStore {
    app: CfString,
}

impl CfStore {
    pub fn new(app_id: &str) -> Self {
        CfStore { app: CfString::new(app_id) }
    }
}

impl Store for CfStore {
    fn get(&self, key: &str) -> Option<Value> {
        let k = CfString::new(key);
        let v = unsafe { CFPreferencesCopyAppValue(k.0, self.app.0) };
        if v.is_null() {
            return None;
        }
        let out = unsafe { from_cf(v) };
        unsafe { CFRelease(v) };
        out
    }

    fn set(&mut self, key: &str, value: Option<Value>) {
        let k = CfString::new(key);
        unsafe {
            match value {
                Some(v) => {
                    let cf = to_cf(&v);
                    CFPreferencesSetAppValue(k.0, cf, self.app.0);
                    if !cf.is_null() {
                        CFRelease(cf);
                    }
                }
                None => CFPreferencesSetAppValue(k.0, std::ptr::null(), self.app.0),
            }
        }
    }

    fn sync(&mut self) {
        unsafe { CFPreferencesAppSynchronize(self.app.0) };
    }
}

// ---------------------------------------------------------------- CF values

/// An owned CFString.
pub struct CfString(pub CFStringRef);

impl CfString {
    pub fn new(s: &str) -> Self {
        let r = unsafe {
            CFStringCreateWithBytes(kCFAllocatorDefault, s.as_ptr(), s.len() as CFIndex, kCFStringEncodingUTF8, 0)
        };
        CfString(r)
    }
}

impl Drop for CfString {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}

/// A CFString's text (not owned, not released).
pub unsafe fn cf_string_text(s: CFStringRef) -> Option<String> {
    if s.is_null() || CFGetTypeID(s) != CFStringGetTypeID() {
        return None;
    }
    let n = CFStringGetMaximumSizeForEncoding(CFStringGetLength(s), kCFStringEncodingUTF8) + 1;
    let mut buf = vec![0u8; n.max(1) as usize];
    if CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as CFIndex, kCFStringEncodingUTF8) == 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    buf.truncate(end);
    String::from_utf8(buf).ok()
}

/// A new (+1) CF property list object for `v`.
unsafe fn to_cf(v: &Value) -> CFTypeRef {
    match v {
        Value::Bool(b) => CFRetain(if *b { kCFBooleanTrue } else { kCFBooleanFalse }),
        Value::Int(i) => CFNumberCreate(kCFAllocatorDefault, kCFNumberSInt64Type, i as *const i64 as *const c_void),
        Value::Str(s) => {
            let c = CfString::new(s);
            let r = c.0;
            std::mem::forget(c);
            r
        }
        Value::Dict(items) => {
            let keys: Vec<CfString> = items.iter().map(|(k, _)| CfString::new(k)).collect();
            let vals: Vec<CFTypeRef> = items.iter().map(|(_, v)| to_cf(v)).collect();
            let kp: Vec<*const c_void> = keys.iter().map(|k| k.0).collect();
            let d = CFDictionaryCreate(
                kCFAllocatorDefault,
                kp.as_ptr(),
                vals.as_ptr(),
                items.len() as CFIndex,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            for v in vals {
                if !v.is_null() {
                    CFRelease(v);
                }
            }
            d
        }
    }
}

/// Reads a CF property list object (not released here).
unsafe fn from_cf(v: CFTypeRef) -> Option<Value> {
    let t = CFGetTypeID(v);
    if t == CFBooleanGetTypeID() {
        Some(Value::Bool(CFBooleanGetValue(v) != 0))
    } else if t == CFNumberGetTypeID() {
        let mut i: i64 = 0;
        if CFNumberGetValue(v, kCFNumberSInt64Type, &mut i as *mut i64 as *mut c_void) != 0 {
            Some(Value::Int(i))
        } else {
            let mut d: f64 = 0.0;
            CFNumberGetValue(v, kCFNumberDoubleType, &mut d as *mut f64 as *mut c_void);
            Some(Value::Int(d as i64))
        }
    } else if t == CFStringGetTypeID() {
        cf_string_text(v).map(Value::Str)
    } else if t == CFDictionaryGetTypeID() {
        let n = CFDictionaryGetCount(v).max(0) as usize;
        let mut ks = vec![std::ptr::null(); n];
        let mut vs = vec![std::ptr::null(); n];
        CFDictionaryGetKeysAndValues(v, ks.as_mut_ptr(), vs.as_mut_ptr());
        let mut items: Vec<(String, Value)> = Vec::with_capacity(n);
        for (k, val) in ks.into_iter().zip(vs) {
            if let (Some(k), Some(val)) = (cf_string_text(k), from_cf(val)) {
                items.push((k, val));
            }
        }
        items.sort_by(|a, b| a.0.cmp(&b.0));
        Some(Value::Dict(items))
    } else {
        None
    }
}

// ---------------------------------------------------------------- typed reads

pub fn read_bool(s: &dyn Store, key: &str, default: bool) -> bool {
    match s.get(key) {
        Some(Value::Bool(b)) => b,
        Some(Value::Int(i)) => i != 0,
        _ => default,
    }
}

pub fn read_int(s: &dyn Store, key: &str) -> Option<i64> {
    match s.get(key) {
        Some(Value::Int(i)) => Some(i),
        Some(Value::Bool(b)) => Some(b as i64),
        _ => None,
    }
}

pub fn read_string(s: &dyn Store, key: &str) -> Option<String> {
    match s.get(key) {
        Some(Value::Str(v)) => Some(v),
        _ => None,
    }
}

/// True when vietype has never saved settings on this Mac.
pub fn is_first_run(s: &dyn Store) -> bool {
    s.get(keys::METHOD).is_none() && s.get(keys::ENABLED).is_none()
}

/// The settings part of the app state, with Windows defaults for missing keys.
pub fn load(s: &dyn Store) -> AppState {
    let method = if read_string(s, keys::METHOD).as_deref() == Some("vni") {
        InputMethod::Vni
    } else {
        InputMethod::Telex
    };
    let mut st = AppState {
        enabled: read_bool(s, keys::ENABLED, true),
        method,
        new_style: read_bool(s, keys::NEW_STYLE, false),
        auto_detect: read_bool(s, keys::AUTO_RESTORE, true),
        flip_key_mode: match read_int(s, keys::FLIP_KEY_MODE) {
            Some(m) => FlipKeyMode::from_i32(m.clamp(i32::MIN as i64, i32::MAX as i64) as i32),
            None if read_bool(s, keys::FLIP_KEY, true) => FlipKeyMode::DoubleShift,
            None => FlipKeyMode::Off,
        },
        toggle_hotkey: ToggleHotkey::from_i32(
            read_int(s, keys::TOGGLE_HOTKEY).unwrap_or(0).clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        ),
        shortcuts_in_english: read_bool(s, keys::SHORTCUTS_IN_ENGLISH, false),
        english_words: read_string(s, keys::ENGLISH_WORDS).map(|t| WordList::parse(&t)).unwrap_or_default(),
        per_app: read_bool(s, keys::PER_APP, true),
        shortcuts_enabled: read_bool(s, keys::SHORTCUTS_ENABLED, true),
        password_check: read_bool(s, keys::PASSWORD_CHECK, true),
        update_check: read_bool(s, keys::UPDATE_CHECK, true),
        ..AppState::default()
    };
    if let Some(Value::Dict(items)) = s.get(keys::APPS) {
        for (k, v) in items {
            let on = match v {
                Value::Bool(b) => b,
                Value::Int(i) => i != 0,
                _ => continue,
            };
            if !k.is_empty() {
                st.apps.insert(k.to_lowercase(), on);
            }
        }
    }
    st.shortcuts = match s.get(keys::SHORTCUTS) {
        Some(Value::Dict(items)) => {
            let mut m = ShortcutMap::new();
            for (k, v) in items {
                if let Value::Str(v) = v {
                    let v = features::clean_expansion(&v);
                    if features::is_shortcut_key(&k) && !v.is_empty() && m.len() < features::MAX_SHORTCUTS {
                        m.insert(k, v);
                    }
                }
            }
            m
        }
        _ => features::default_shortcuts(),
    };
    st
}

/// Writes the settings named by `what` (state::Changes bits); `all()` writes every one.
pub fn save(s: &mut dyn Store, st: &AppState, what: crate::state::Changes) {
    use crate::state::Changes;
    if what.has(Changes::ENABLED) {
        s.set(keys::ENABLED, Some(Value::Bool(st.enabled)));
    }
    if what.has(Changes::METHOD) {
        let m = if st.method == InputMethod::Vni { "vni" } else { "telex" };
        s.set(keys::METHOD, Some(Value::Str(m.into())));
    }
    if what.has(Changes::OPTIONS) {
        s.set(keys::NEW_STYLE, Some(Value::Bool(st.new_style)));
        s.set(keys::AUTO_RESTORE, Some(Value::Bool(st.auto_detect)));
        s.set(keys::FLIP_KEY, Some(Value::Bool(st.flip_key_mode != FlipKeyMode::Off)));
        s.set(keys::FLIP_KEY_MODE, Some(Value::Int(st.flip_key_mode.as_i32() as i64)));
        s.set(keys::TOGGLE_HOTKEY, Some(Value::Int(st.toggle_hotkey.as_i32() as i64)));
        s.set(keys::SHORTCUTS_IN_ENGLISH, Some(Value::Bool(st.shortcuts_in_english)));
        s.set(keys::PER_APP, Some(Value::Bool(st.per_app)));
        s.set(keys::SHORTCUTS_ENABLED, Some(Value::Bool(st.shortcuts_enabled)));
        s.set(keys::PASSWORD_CHECK, Some(Value::Bool(st.password_check)));
        s.set(keys::UPDATE_CHECK, Some(Value::Bool(st.update_check)));
    }
    if what.has(Changes::ENGLISH_WORDS) {
        s.set(keys::ENGLISH_WORDS, Some(Value::Str(st.english_words.format())));
    }
    if what.has(Changes::APPS) {
        let items = st.apps.iter().map(|(k, v)| (k.clone(), Value::Bool(*v))).collect();
        s.set(keys::APPS, Some(Value::Dict(items)));
    }
    if what.has(Changes::SHORTCUTS) {
        let items = st.shortcuts.sorted_entries().into_iter().map(|(k, v)| (k, Value::Str(v))).collect();
        s.set(keys::SHORTCUTS, Some(Value::Dict(items)));
    }
    s.sync();
}

// ---------------------------------------------------------------- the app's store

thread_local! {
    static STORE: RefCell<Box<dyn Store>> = RefCell::new(Box::new(CfStore::new(&app_id())));
}

/// Dev mode: forget the disk, keep everything in memory from now on.
pub fn use_memory() {
    STORE.with(|s| *s.borrow_mut() = Box::new(MemStore::default()));
}

/// Runs `f` with the app's store. Do not call back into `with_store` from `f`.
pub fn with_store<R>(f: impl FnOnce(&mut dyn Store) -> R) -> R {
    STORE.with(|s| f(s.borrow_mut().as_mut()))
}

pub fn get_bool(key: &str, default: bool) -> bool {
    with_store(|s| read_bool(s, key, default))
}

pub fn set_bool(key: &str, v: bool) {
    with_store(|s| {
        s.set(key, Some(Value::Bool(v)));
        s.sync();
    })
}

pub fn get_int(key: &str) -> Option<i64> {
    with_store(|s| read_int(s, key))
}

pub fn set_int(key: &str, v: i64) {
    with_store(|s| {
        s.set(key, Some(Value::Int(v)));
        s.sync();
    })
}

pub fn get_string(key: &str) -> Option<String> {
    with_store(|s| read_string(s, key))
}

pub fn set_string(key: &str, v: &str) {
    with_store(|s| {
        s.set(key, Some(Value::Str(v.to_string())));
        s.sync();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Changes;

    #[test]
    fn defaults_match_windows() {
        let s = MemStore::default();
        assert!(is_first_run(&s));
        let st = load(&s);
        assert!(st.enabled);
        assert_eq!(st.method, InputMethod::Telex);
        assert!(!st.new_style);
        assert!(st.auto_detect && st.per_app && st.shortcuts_enabled);
        assert_eq!(st.flip_key_mode, FlipKeyMode::DoubleShift);
        assert_eq!(st.toggle_hotkey, ToggleHotkey::CtrlShift);
        assert!(!st.shortcuts_in_english && st.english_words.is_empty());
        assert!(st.password_check && st.update_check);
        assert!(st.apps.is_empty());
        assert_eq!(st.shortcuts.get("ko"), Some("không"));
        assert_eq!(st.shortcuts.len(), features::default_shortcuts().len());
    }

    #[test]
    fn save_then_load() {
        let mut s = MemStore::default();
        let mut st = load(&s);
        st.enabled = false;
        st.method = InputMethod::Vni;
        st.new_style = true;
        st.update_check = false;
        st.apps.insert("com.apple.terminal".into(), false);
        let mut m = ShortcutMap::new();
        m.insert("Hn".into(), "Hà Nội".into());
        st.shortcuts = m;
        save(&mut s, &st, Changes::all());
        assert!(!is_first_run(&s));
        assert_eq!(s.get(keys::METHOD), Some(Value::Str("vni".into())));
        let back = load(&s);
        assert!(!back.enabled);
        assert_eq!(back.method, InputMethod::Vni);
        assert!(back.new_style && !back.update_check);
        assert_eq!(back.apps.get("com.apple.terminal"), Some(&false));
        assert_eq!(back.shortcuts.get("hn"), Some("Hà Nội"));
        assert_eq!(back.shortcuts.len(), 1);
    }

    #[test]
    fn only_named_parts_are_written() {
        let mut s = MemStore::default();
        let st = load(&s);
        save(&mut s, &st, Changes::METHOD);
        assert!(s.get(keys::METHOD).is_some());
        assert!(s.get(keys::ENABLED).is_none());
        assert!(s.get(keys::SHORTCUTS).is_none());
    }

    #[test]
    fn windows_style_numbers_and_bad_entries() {
        let mut s = MemStore::default();
        s.set(keys::ENABLED, Some(Value::Int(0)));
        s.set(keys::FLIP_KEY, Some(Value::Str("yes".into()))); // wrong type: default
        s.set(
            keys::SHORTCUTS,
            Some(Value::Dict(vec![
                ("ok".into(), Value::Str("  được  ".into())),
                ("has space".into(), Value::Str("x".into())),
                ("empty".into(), Value::Str("   ".into())),
                ("num".into(), Value::Int(3)),
            ])),
        );
        s.set(keys::APPS, Some(Value::Dict(vec![("Com.Apple.Safari".into(), Value::Int(1))])));
        let st = load(&s);
        assert!(!st.enabled);
        assert_eq!(st.flip_key_mode, FlipKeyMode::DoubleShift);
        assert_eq!(st.shortcuts.len(), 1);
        assert_eq!(st.shortcuts.get("ok"), Some("được"));
        assert_eq!(st.apps.get("com.apple.safari"), Some(&true));
    }

    #[test]
    fn v090_options_round_trip() {
        let mut s = MemStore::default();
        let mut st = load(&s);
        st.flip_key_mode = FlipKeyMode::DoubleCtrl;
        st.toggle_hotkey = ToggleHotkey::AltZ;
        st.shortcuts_in_english = true;
        st.english_words = WordList::parse("list host\nMix");
        save(&mut s, &st, Changes::all());
        assert_eq!(s.get(keys::FLIP_KEY_MODE), Some(Value::Int(1)));
        assert_eq!(s.get(keys::FLIP_KEY), Some(Value::Bool(true)));
        assert_eq!(s.get(keys::TOGGLE_HOTKEY), Some(Value::Int(1)));
        assert_eq!(s.get(keys::SHORTCUTS_IN_ENGLISH), Some(Value::Bool(true)));
        assert_eq!(s.get(keys::ENGLISH_WORDS), Some(Value::Str("host\nlist\nMix".into())));
        let back = load(&s);
        assert_eq!(back.flip_key_mode, FlipKeyMode::DoubleCtrl);
        assert_eq!(back.toggle_hotkey, ToggleHotkey::AltZ);
        assert!(back.shortcuts_in_english);
        assert_eq!(back.english_words, st.english_words);
        st.flip_key_mode = FlipKeyMode::Off;
        save(&mut s, &st, Changes::OPTIONS);
        assert_eq!(s.get(keys::FLIP_KEY), Some(Value::Bool(false)));
        assert_eq!(load(&s).flip_key_mode, FlipKeyMode::Off);
        // Only the word list: nothing else written.
        let mut w = MemStore::default();
        save(&mut w, &st, Changes::ENGLISH_WORDS);
        assert!(w.get(keys::ENGLISH_WORDS).is_some() && w.get(keys::FLIP_KEY_MODE).is_none());
    }

    #[test]
    fn flip_key_mode_falls_back_to_flip_key() {
        let mut s = MemStore::default();
        s.set(keys::FLIP_KEY, Some(Value::Bool(false)));
        assert_eq!(load(&s).flip_key_mode, FlipKeyMode::Off);
        s.set(keys::FLIP_KEY, Some(Value::Int(1))); // Windows-style DWORD
        assert_eq!(load(&s).flip_key_mode, FlipKeyMode::DoubleShift);
        // FlipKeyMode wins over FlipKey; unknown numbers mean the default.
        s.set(keys::FLIP_KEY_MODE, Some(Value::Int(2)));
        assert_eq!(load(&s).flip_key_mode, FlipKeyMode::Off);
        s.set(keys::FLIP_KEY_MODE, Some(Value::Int(9)));
        assert_eq!(load(&s).flip_key_mode, FlipKeyMode::DoubleShift);
        s.set(keys::TOGGLE_HOTKEY, Some(Value::Int(1)));
        assert_eq!(load(&s).toggle_hotkey, ToggleHotkey::AltZ);
        s.set(keys::TOGGLE_HOTKEY, Some(Value::Str("altz".into())));
        assert_eq!(load(&s).toggle_hotkey, ToggleHotkey::CtrlShift);
        s.set(keys::ENGLISH_WORDS, Some(Value::Str("\u{FEFF}list, two words\n\n".into())));
        assert_eq!(load(&s).english_words.sorted_words(), ["list", "two", "words"]);
    }

    /// One round trip through the real CFPreferences, in a throwaway domain:
    /// an absolute path names a plist file there instead of a domain in
    /// ~/Library/Preferences.
    #[test]
    fn cfpreferences_round_trip() {
        let base = std::env::temp_dir().join(format!("vietype-settings-test-{}", std::process::id()));
        let mut s = CfStore::new(base.to_str().unwrap());
        let dict = Value::Dict(vec![("a".into(), Value::Bool(true)), ("b".into(), Value::Str("Việt".into()))]);
        let cases = [
            ("B", Value::Bool(false)),
            ("I", Value::Int(-1234567890123)),
            ("S", Value::Str("tiếng Việt ⌃⇧".into())),
            ("D", dict),
        ];
        for (k, v) in &cases {
            s.set(k, Some(v.clone()));
        }
        for (k, v) in &cases {
            assert_eq!(s.get(k).as_ref(), Some(v), "key {}", k);
        }
        s.sync();
        let file = base.with_extension("plist");
        let written = file.exists();
        for (k, _) in &cases {
            s.set(k, None);
            assert_eq!(s.get(k), None);
        }
        s.sync();
        let _ = std::fs::remove_file(&file);
        assert!(written, "no plist at {}", file.display());
    }
}
