// The app state: one value, on the main thread, with change callbacks.
//
//   state::init(s)                 once, in app.rs
//   state::with(|s| s.enabled)     read
//   state::update(|s| s.toggle())  change; listeners run afterwards
//   state::subscribe(|s, ch| ..)   called after every update that changed something
//
// Listeners get a snapshot and the set of parts that changed. They may call
// `update` themselves (the nested change is delivered after the current
// round), but nobody may hold a `with` borrow across anything that spins
// the run loop (a modal window, NSAlert runModal): the tap callback reads
// state from the same thread and would find it borrowed.
//
// Per-app memory mirrors vietype::features::AppStateTracker (Windows): the
// on/off state is remembered per app (bundle id, lowercased) when the user
// toggles, and restored when that app comes to the front.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use vietype::engine::InputMethod;
use vietype::features::{FlipKeyMode, ShortcutMap, ToggleHotkey, WordList};

/// Problems and conditions shown by the menu (P1) and watched by app.rs/P2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// The tap could not be created: Accessibility not
    /// granted yet. app.rs retries every 2 s.
    pub no_permission: bool,
    /// The tap exists and is enabled.
    pub tap_running: bool,
    /// Secure Event Input is on right now (a password field, or an app that
    /// left it on): macOS hides keys from vietype.
    pub secure_input: bool,
    /// Secure input has been on for SECURE_STUCK_S or longer.
    pub secure_input_stuck: bool,
    /// The language tables failed to load: no English detection.
    pub tables_failed: bool,
    /// P2 (apps.rs): pid of the process holding Secure Event Input for
    /// apps::SECURE_HELD_S or longer while the focused element is not a
    /// password field (a password manager, Terminal's Secure Keyboard Entry,
    /// a stuck app); its name is `AppState::secure_input_app`. 0: none.
    /// vietype cannot see keys while it lasts.
    pub secure_input_pid: i32,
    /// A conflicting macOS Vietnamese input source (e.g. Apple Telex or VNI)
    /// is selected right now: the Hook pauses so the two never fight, and
    /// the menu offers a one-click switch back to ABC.
    pub conflict_source: bool,
}

/// Seconds of continuous secure input before `secure_input_stuck`.
pub const SECURE_STUCK_S: u64 = 30;

#[derive(Clone, Debug)]
pub struct AppState {
    // ---- settings (settings.rs saves these)
    pub enabled: bool,
    pub method: InputMethod,
    pub new_style: bool,
    pub auto_detect: bool,
    /// What flips the last word: two Shift taps (default), two Control
    /// taps, or nothing. Saved as FlipKeyMode, and as FlipKey (mode != Off)
    /// for older versions.
    pub flip_key_mode: FlipKeyMode,
    /// What switches Vietnamese on and off: Control+Shift (default) or Option+Z.
    pub toggle_hotkey: ToggleHotkey,
    pub per_app: bool,
    pub shortcuts_enabled: bool,
    pub password_check: bool,
    pub update_check: bool,
    /// Shortcuts still expand while Vietnamese is off.
    pub shortcuts_in_english: bool,
    pub shortcuts: ShortcutMap,
    /// Words that always stay English (Từ luôn giữ tiếng Anh).
    pub english_words: WordList,
    /// Saved per-app state: lowercased bundle id -> on.
    pub apps: BTreeMap<String, bool>,

    // ---- runtime only
    /// Bundle id of the frontmost app (apps.rs), lowercased. None until known.
    pub current_app: Option<String>,
    pub flags: Flags,
    /// P2 (apps.rs): the name of `flags.secure_input_pid` ("1Password",
    /// "Terminal", "loginwindow"); set and cleared with it, so a FLAGS
    /// change covers it.
    pub secure_input_app: Option<String>,
    /// Name of the active conflicting macOS Vietnamese input source ("Telex",
    /// "Simple Telex", "VNI", etc.), if any.
    pub conflict_source_name: Option<String>,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            enabled: true,
            method: InputMethod::Telex,
            new_style: false,
            auto_detect: true,
            flip_key_mode: FlipKeyMode::DoubleShift,
            toggle_hotkey: ToggleHotkey::CtrlShift,
            per_app: true,
            shortcuts_enabled: true,
            password_check: true,
            update_check: true,
            shortcuts_in_english: false,
            shortcuts: vietype::features::default_shortcuts(),
            english_words: WordList::new(),
            apps: BTreeMap::new(),
            current_app: None,
            flags: Flags::default(),
            secure_input_app: None,
            conflict_source_name: None,
        }
    }
}

/// Which parts of the state an update changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes(pub u32);

impl Changes {
    pub const NONE: Changes = Changes(0);
    pub const ENABLED: Changes = Changes(1);
    pub const METHOD: Changes = Changes(1 << 1);
    /// new_style, auto_detect, flip_key_mode, toggle_hotkey, per_app,
    /// shortcuts_enabled, shortcuts_in_english, password_check, update_check.
    pub const OPTIONS: Changes = Changes(1 << 2);
    pub const SHORTCUTS: Changes = Changes(1 << 3);
    pub const APPS: Changes = Changes(1 << 4);
    pub const CURRENT_APP: Changes = Changes(1 << 5);
    pub const FLAGS: Changes = Changes(1 << 6);
    pub const ENGLISH_WORDS: Changes = Changes(1 << 7);
    /// The parts settings.rs stores.
    pub const SAVED: Changes = Changes(0b1001_1111);

    pub const fn all() -> Changes {
        Changes(0xFF)
    }
    pub fn has(self, c: Changes) -> bool {
        self.0 & c.0 != 0
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Changes {
    type Output = Changes;
    fn bitor(self, o: Changes) -> Changes {
        Changes(self.0 | o.0)
    }
}
impl std::ops::BitOrAssign for Changes {
    fn bitor_assign(&mut self, o: Changes) {
        self.0 |= o.0;
    }
}
impl std::ops::BitAnd for Changes {
    type Output = Changes;
    fn bitand(self, o: Changes) -> Changes {
        Changes(self.0 & o.0)
    }
}

fn same_shortcuts(a: &ShortcutMap, b: &ShortcutMap) -> bool {
    a.len() == b.len() && a.sorted_entries() == b.sorted_entries()
}

/// What differs between two states.
pub fn diff(a: &AppState, b: &AppState) -> Changes {
    let mut c = Changes::NONE;
    if a.enabled != b.enabled {
        c |= Changes::ENABLED;
    }
    if a.method != b.method {
        c |= Changes::METHOD;
    }
    let opts = |s: &AppState| {
        (
            s.new_style,
            s.auto_detect,
            s.flip_key_mode,
            s.toggle_hotkey,
            s.per_app,
            s.shortcuts_enabled,
            s.shortcuts_in_english,
            s.password_check,
            s.update_check,
        )
    };
    if opts(a) != opts(b) {
        c |= Changes::OPTIONS;
    }
    if !same_shortcuts(&a.shortcuts, &b.shortcuts) {
        c |= Changes::SHORTCUTS;
    }
    if a.english_words != b.english_words {
        c |= Changes::ENGLISH_WORDS;
    }
    if a.apps != b.apps {
        c |= Changes::APPS;
    }
    if a.current_app != b.current_app {
        c |= Changes::CURRENT_APP;
    }
    if a.flags != b.flags || a.conflict_source_name != b.conflict_source_name {
        c |= Changes::FLAGS;
    }
    c
}

impl AppState {
    /// The user switched Vietnamese on or off (menu or Ctrl+Shift): like
    /// TrayApp::toggle on Windows, remembered for the current app.
    pub fn set_enabled_by_user(&mut self, on: bool) {
        self.enabled = on;
        if self.per_app {
            if let Some(app) = self.current_app.clone() {
                self.apps.insert(app, on);
            }
        }
    }

    pub fn toggle(&mut self) {
        self.set_enabled_by_user(!self.enabled);
    }

    /// A new frontmost app (apps.rs): restores its saved state, like
    /// AppStateTracker::on_app_activated.
    pub fn app_activated(&mut self, bundle_id: &str) {
        if bundle_id.is_empty() {
            return;
        }
        let key = bundle_id.to_lowercase();
        if self.per_app {
            if let Some(&on) = self.apps.get(&key) {
                self.enabled = on;
            }
        }
        self.current_app = Some(key);
    }
}

// ---------------------------------------------------------------- the one state

type Listener = Rc<dyn Fn(&AppState, Changes)>;

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
    static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
    static PENDING: Cell<Changes> = const { Cell::new(Changes::NONE) };
    static NOTIFYING: Cell<bool> = const { Cell::new(false) };
}

/// Sets the state (app.rs, once at start). No listener runs.
pub fn init(s: AppState) {
    STATE.with(|c| *c.borrow_mut() = Some(s));
}

pub fn is_ready() -> bool {
    STATE.with(|c| c.borrow().is_some())
}

/// Reads the state. Panics before `init`.
pub fn with<R>(f: impl FnOnce(&AppState) -> R) -> R {
    STATE.with(|c| f(c.borrow().as_ref().expect("state::init not called")))
}

/// A copy of the state.
pub fn get() -> AppState {
    with(|s| s.clone())
}

/// Registers a listener for every later change.
pub fn subscribe(f: impl Fn(&AppState, Changes) + 'static) {
    LISTENERS.with(|l| l.borrow_mut().push(Rc::new(f)));
}

/// `update` for the flags alone, for the timers that report them every
/// second: when nothing changed it costs a comparison. `update` copies and
/// compares the whole state, shortcuts and word list included.
pub fn update_flags(f: impl FnOnce(&mut Flags)) -> Changes {
    let now = with(|s| s.flags);
    let mut next = now;
    f(&mut next);
    if next == now {
        return Changes::NONE;
    }
    update(|s| s.flags = next)
}

/// Changes the state, then runs the listeners with what changed. Returns
/// the changes (empty if `f` changed nothing).
pub fn update(f: impl FnOnce(&mut AppState)) -> Changes {
    let ch = STATE.with(|c| {
        let mut b = c.borrow_mut();
        let s = b.as_mut().expect("state::init not called");
        let before = s.clone();
        f(s);
        diff(&before, s)
    });
    if ch.is_empty() {
        return ch;
    }
    PENDING.with(|p| p.set(p.get() | ch));
    if NOTIFYING.with(|n| n.replace(true)) {
        // A listener changed the state: the loop below delivers it next.
        return ch;
    }
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            NOTIFYING.with(|n| n.set(false));
        }
    }
    let _done = Done;
    loop {
        let pending = PENDING.with(|p| p.replace(Changes::NONE));
        if pending.is_empty() {
            break;
        }
        let snap = get();
        let ls: Vec<Listener> = LISTENERS.with(|l| l.borrow().clone());
        for l in ls {
            l(&snap, pending);
        }
    }
    ch
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_names_the_changed_parts() {
        let a = AppState::default();
        let mut b = a.clone();
        assert!(diff(&a, &b).is_empty());
        b.method = InputMethod::Vni;
        b.flags.no_permission = true;
        let d = diff(&a, &b);
        assert!(d.has(Changes::METHOD) && d.has(Changes::FLAGS));
        assert!(!d.has(Changes::ENABLED) && !d.has(Changes::OPTIONS));
        let mut c = a.clone();
        c.shortcuts.insert("hn".into(), "Hà Nội".into());
        assert_eq!(diff(&a, &c), Changes::SHORTCUTS);
        let mut e = a.clone();
        e.update_check = false;
        assert_eq!(diff(&a, &e), Changes::OPTIONS);
        assert!(Changes::SAVED.has(Changes::APPS) && !Changes::SAVED.has(Changes::FLAGS));
        let mut f = a.clone();
        f.flip_key_mode = FlipKeyMode::DoubleCtrl;
        f.toggle_hotkey = ToggleHotkey::AltZ;
        f.shortcuts_in_english = true;
        assert_eq!(diff(&a, &f), Changes::OPTIONS);
        let mut w = a.clone();
        w.english_words.insert("list".into());
        assert_eq!(diff(&a, &w), Changes::ENGLISH_WORDS);
        assert!(Changes::SAVED.has(Changes::ENGLISH_WORDS));
        assert!(!Changes::SAVED.has(Changes::CURRENT_APP));
        let mut cf = a.clone();
        cf.flags.conflict_source = true;
        cf.conflict_source_name = Some("Telex".into());
        assert_eq!(diff(&a, &cf), Changes::FLAGS);
        assert!(!Changes::SAVED.has(Changes::FLAGS));
        let mut cf2 = cf.clone();
        cf2.conflict_source_name = Some("VNI".into());
        assert_eq!(diff(&cf, &cf2), Changes::FLAGS);
    }

    #[test]
    fn per_app_memory_like_windows() {
        let mut s = AppState::default();
        // No current app yet: nothing remembered.
        s.toggle();
        assert!(!s.enabled && s.apps.is_empty());
        s.app_activated("com.apple.TextEdit");
        assert!(!s.enabled, "unknown app keeps the current state");
        s.toggle();
        assert!(s.enabled);
        assert_eq!(s.apps.get("com.apple.textedit"), Some(&true));
        s.app_activated("com.apple.Terminal");
        s.toggle();
        assert!(!s.enabled);
        s.app_activated("COM.APPLE.TEXTEDIT");
        assert!(s.enabled, "restored");
        s.app_activated("com.apple.Terminal");
        assert!(!s.enabled, "restored");
        s.app_activated("");
        assert_eq!(s.current_app.as_deref(), Some("com.apple.terminal"));
        // Per-app off: neither recorded nor restored.
        s.per_app = false;
        s.toggle();
        assert!(s.enabled);
        assert_eq!(s.apps.get("com.apple.terminal"), Some(&false));
        s.app_activated("com.apple.TextEdit");
        s.app_activated("com.apple.Terminal");
        assert!(s.enabled);
    }

    #[test]
    fn listeners_see_changes_and_may_update() {
        init(AppState::default());
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s2 = seen.clone();
        subscribe(move |st, ch| {
            s2.borrow_mut().push((st.enabled, st.method, ch));
            // A listener reacting with another change: delivered next round.
            if ch.has(Changes::METHOD) && st.enabled {
                update(|s| s.enabled = false);
            }
        });
        assert!(update(|_| {}).is_empty());
        assert!(seen.borrow().is_empty());
        let ch = update(|s| s.method = InputMethod::Vni);
        assert_eq!(ch, Changes::METHOD);
        let v = seen.borrow().clone();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], (true, InputMethod::Vni, Changes::METHOD));
        assert_eq!(v[1], (false, InputMethod::Vni, Changes::ENABLED));
        assert!(!with(|s| s.enabled));
        // The timers' reports: a listener hears only of a change.
        seen.borrow_mut().clear();
        assert!(update_flags(|f| f.tap_running = false).is_empty());
        assert!(seen.borrow().is_empty());
        assert_eq!(update_flags(|f| f.tap_running = true), Changes::FLAGS);
        assert_eq!(seen.borrow().len(), 1);
        assert!(with(|s| s.flags.tap_running));
    }
}
