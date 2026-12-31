// The menu-bar app: NSApplication with the accessory policy (no Dock icon),
// the main run loop that hosts the event tap, timers, and the main-thread
// queue. Everything here runs on the main thread except `run_on_main`.
//
// Start-up order (run):
//   crash::install, single-instance lock, settings -> state, language
//   tables, NSApplication, menu::install (+ the secure-input listener
//   that feeds menu::set_secure_input_app), tap (or the 2 s retry),
//   apps::start, onboarding::show_if_needed, update::check_in_background,
//   [NSApp run].
//
// The tap: `try_start_tap` builds a Hook from the state and calls
// tap::start. Without Accessibility, CGEventTapCreate fails: the app keeps
// running with its menu-bar item, sets flags.no_permission and tries again
// every TAP_RETRY_S, so granting permission works without a restart.
// State changes reach the Hook through a listener (apply_to_hook); a
// Ctrl+Shift toggle comes back from the tap through `defer`.
#![allow(dead_code, non_upper_case_globals)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use vietype::engine::InputMethod;
use vietype::lang_model::LangModel;

use crate::ffi::*;
use crate::hook::Hook;
use crate::objc::{self, class, msg0, msg1, sel, Id, NIL};
use crate::state::{self, AppState, Changes};
use crate::{apps, ax, crash, input_source, menu, onboarding, settings, tap, update};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const TAP_RETRY_S: f64 = 2.0;
const NSApplicationActivationPolicyAccessory: isize = 1;

/// Options from the command line. `Default` is the installed app.
#[derive(Clone, Debug)]
pub struct Options {
    /// Dev mode (`--run`): settings in memory only, CLI options win.
    pub dev: bool,
    pub method: Option<InputMethod>,
    pub filler: bool,
    pub with_model: bool,
    pub with_ax: bool,
    pub ax_edits: bool,
    pub verbose: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { dev: false, method: None, filler: true, with_model: true, with_ax: true, ax_edits: true, verbose: false }
    }
}

thread_local! {
    static OPTS: RefCell<Options> = RefCell::new(Options::default());
    static MODEL: RefCell<Option<Arc<LangModel>>> = const { RefCell::new(None) };
    static LOCAL_QUEUE: RefCell<VecDeque<Box<dyn FnOnce()>>> = const { RefCell::new(VecDeque::new()) };
    static SECURE_SINCE: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

pub fn options() -> Options {
    OPTS.with(|o| o.borrow().clone())
}

// ---------------------------------------------------------------- main-thread queue

type SendJob = Box<dyn FnOnce() + Send>;
static QUEUE: Mutex<VecDeque<SendJob>> = Mutex::new(VecDeque::new());
static SOURCE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

extern "C" fn perform_queue(_info: *mut c_void) {
    // Bounded: jobs queued by these jobs run on the next signal.
    let local: Vec<Box<dyn FnOnce()>> = LOCAL_QUEUE.with(|q| q.borrow_mut().drain(..).collect());
    for job in local {
        guarded("deferred job", job);
    }
    let jobs: Vec<SendJob> = match QUEUE.lock() {
        Ok(mut q) => q.drain(..).collect(),
        Err(_) => Vec::new(),
    };
    for job in jobs {
        guarded("main-thread job", job);
    }
}

fn signal() {
    let src = SOURCE.load(Ordering::SeqCst);
    if !src.is_null() {
        unsafe {
            CFRunLoopSourceSignal(src);
            CFRunLoopWakeUp(CFRunLoopGetMain());
        }
    }
}

fn install_queue() {
    if !SOURCE.load(Ordering::SeqCst).is_null() {
        return;
    }
    let mut ctx = CFRunLoopSourceContext {
        version: 0,
        info: std::ptr::null_mut(),
        retain: None,
        release: None,
        copy_description: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: Some(perform_queue),
    };
    unsafe {
        let src = CFRunLoopSourceCreate(kCFAllocatorDefault, 0, &mut ctx);
        CFRunLoopAddSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
        SOURCE.store(src, Ordering::SeqCst);
    }
    signal(); // run anything queued before the source existed
}

/// Runs `f` on the main thread on a later run-loop turn. Any thread.
pub fn run_on_main(f: impl FnOnce() + Send + 'static) {
    if let Ok(mut q) = QUEUE.lock() {
        q.push_back(Box::new(f));
    }
    signal();
}

/// Main thread: runs `f` on a later run-loop turn, after the current
/// callback returned (use it from the tap callback and from AppKit
/// callbacks that must not re-enter).
pub fn defer(f: impl FnOnce() + 'static) {
    LOCAL_QUEUE.with(|q| q.borrow_mut().push_back(Box::new(f)));
    signal();
}

fn guarded(what: &str, f: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
        eprintln!("vietype: {} panicked", what);
    }
}

// ---------------------------------------------------------------- timers

struct TimerBox {
    f: RefCell<Box<dyn FnMut()>>,
    timer: CFRunLoopTimerRef,
}

extern "C" fn on_timer(_t: CFRunLoopTimerRef, info: *mut c_void) {
    let b = unsafe { &*(info as *const TimerBox) };
    if let Ok(mut f) = b.f.try_borrow_mut() {
        guarded("timer", &mut **f);
    }
}

/// A repeating main-run-loop timer. Keep it to cancel it; dropping it
/// leaves the timer running.
pub struct Timer(*mut TimerBox);

impl Timer {
    pub fn cancel(self) {
        unsafe {
            CFRunLoopTimerInvalidate((*self.0).timer);
            CFRelease((*self.0).timer as CFTypeRef);
            drop(Box::from_raw(self.0));
        }
    }
}

/// Calls `f` every `seconds` on the main thread (first call after
/// `seconds`), in every run-loop mode, including while a menu is open.
/// Never cancel a timer from its own callback.
pub fn every(seconds: f64, f: impl FnMut() + 'static) -> Timer {
    let b = Box::into_raw(Box::new(TimerBox { f: RefCell::new(Box::new(f)), timer: std::ptr::null_mut() }));
    let ctx = CFRunLoopTimerContext { version: 0, info: b as *mut c_void, retain: None, release: None, copy_description: None };
    unsafe {
        let t = CFRunLoopTimerCreate(
            kCFAllocatorDefault,
            CFAbsoluteTimeGetCurrent() + seconds,
            seconds,
            0,
            0,
            on_timer,
            &ctx as *const CFRunLoopTimerContext as *mut c_void,
        );
        (*b).timer = t;
        CFRunLoopAddTimer(CFRunLoopGetMain(), t, kCFRunLoopCommonModes);
    }
    Timer(b)
}

// ---------------------------------------------------------------- single instance

extern "C" {
    fn flock(fd: i32, op: i32) -> i32;
    fn getuid() -> u32;
}
const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

/// Holds an exclusive lock for the life of the process: two taps at once
/// would both rewrite every word.
fn single_instance() -> bool {
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::io::AsRawFd;
    let path = if let Some(dir) = crate::crash::folder() {
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
        dir.join("vietype.lock")
    } else {
        std::path::PathBuf::from(format!("/tmp/vietype-{}.lock", unsafe { getuid() }))
    };
    let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path) else {
        return true; // no lock file: do not block start-up
    };
    if unsafe { flock(f.as_raw_fd(), LOCK_EX | LOCK_NB) } != 0 {
        return false;
    }
    std::mem::forget(f); // keep the descriptor (and the lock) open
    true
}

// ---------------------------------------------------------------- the hook

/// Copies the state's settings into the Hook.
pub fn apply_to_hook(h: &mut Hook, s: &AppState) {
    h.enabled = s.enabled;
    h.source_paused = s.flags.conflict_source;
    h.flip_key_mode = s.flip_key_mode;
    h.toggle_hotkey = s.toggle_hotkey;
    h.shortcuts_in_english = s.shortcuts_in_english;
    h.password_check = s.password_check;
    h.composer.method = s.method;
    h.composer.new_style = s.new_style;
    h.composer.auto_detect = s.auto_detect;
    h.composer.shortcuts_enabled = s.shortcuts_enabled;
    h.set_shortcuts(s.shortcuts.clone());
    h.composer.always_english = (!s.english_words.is_empty()).then(|| s.english_words.clone());
    h.lost_track();
}

/// Reads the active macOS input source and updates the conflict flag so the
/// Hook pauses cleanly whenever an Apple Vietnamese input source is active.
pub fn sync_input_source() {
    let conflict = input_source::current_conflict();
    // Asked every second: do not copy the whole state for the same answer.
    if state::with(|s| s.flags.conflict_source == conflict.is_some() && s.conflict_source_name == conflict) {
        return;
    }
    state::update(|s| {
        s.flags.conflict_source = conflict.is_some();
        s.conflict_source_name = conflict;
    });
}

/// If a conflicting Apple Vietnamese input source is currently selected,
/// switches macOS to ABC / U.S. (or another enabled ASCII layout) and updates
/// state. Called at start-up (when Vietnamese is on), when the user turns
/// Vietnamese on, and when the user clicks the menu's conflict status line.
pub fn switch_away_from_vietnamese_im() {
    match input_source::switch_to_safe_layout() {
        Ok(Some(name)) => {
            if options().verbose {
                eprintln!("vietype: switched macOS input source away from Vietnamese IM to {}", name);
            }
        }
        Ok(None) => {}
        Err(e) => {
            eprintln!("vietype: could not switch macOS input source: {}", e);
        }
    }
    sync_input_source();
}

/// The tap's Ctrl+Shift (or Option+Z) report. Runs inside the tap callback: defer.
fn on_hotkey_toggle(on: bool) {
    defer(move || {
        state::update(|s| s.set_enabled_by_user(on));
        if on {
            switch_away_from_vietnamese_im();
        }
    });
}

/// Test hook: VIETYPE_DENY_TAP_S=<n> makes tap creation fail for the first
/// n seconds, as if Accessibility were not granted yet (for checking the
/// no-permission path without touching System Settings).
fn tap_denied() -> bool {
    thread_local! {
        static UNTIL: Option<Instant> = std::env::var("VIETYPE_DENY_TAP_S")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .and_then(|n| Instant::now().checked_add(std::time::Duration::from_secs(n)));
    }
    UNTIL.with(|u| u.is_some_and(|t| Instant::now() < t))
}

fn try_start_tap() {
    if tap::is_running() {
        return;
    }
    if tap_denied() || !ax_trusted_no_prompt() {
        state::update_flags(|f| {
            f.no_permission = true;
            f.tap_running = false;
        });
        return;
    }
    let o = options();
    let model = MODEL.with(|m| m.borrow().clone());
    let mut hook = Hook::new(state::with(|s| s.method), model);
    hook.filler = o.filler;
    hook.paused = tap::is_window_paused();
    state::with(|s| apply_to_hook(&mut hook, s));
    // 30 ms per Accessibility message, then fall back. Warmed up from a
    // run-loop timer in tap.rs.
    let axs = ax::Ax::new(o.with_ax, o.ax_edits, o.verbose, 0.030);
    let ok = match tap::start(hook, o.verbose, axs, on_hotkey_toggle) {
        Ok(()) => true,
        Err(e) => {
            if o.verbose {
                eprintln!("{}", e);
            }
            false
        }
    };
    state::update(|s| {
        s.flags.no_permission = !ok;
        s.flags.tap_running = ok;
    });
}

/// Every second: tap health, runtime Accessibility revocation, secure input,
/// and input-source fallback check.
fn tick() {
    sync_input_source();
    if !tap::is_running() {
        return;
    }
    // A tap without its permission can hold up every key and click on the
    // Mac: it goes at once, and comes back with the permission.
    let ok = if tap_denied() || !ax_trusted_no_prompt() {
        tap::suspend();
        false
    } else {
        !tap::is_suspended() || tap::recreate()
    };
    let was_trusted = state::with(|s| !s.flags.no_permission);
    if was_trusted != ok {
        eprintln!(
            "vietype: Accessibility permission {}",
            if ok { "restored: tap re-created" } else { "revoked while running: tap dropped" }
        );
    }
    if !ok {
        state::update_flags(|f| {
            f.no_permission = true;
            f.tap_running = false;
        });
        return;
    }
    let secure = secure_input();
    let stuck = SECURE_SINCE.with(|c| {
        let mut c = c.borrow_mut();
        match (secure, *c) {
            (false, _) => {
                *c = None;
                false
            }
            (true, None) => {
                *c = Some(Instant::now());
                false
            }
            (true, Some(t)) => t.elapsed().as_secs() >= state::SECURE_STUCK_S,
        }
    });
    let running = tap::is_enabled();
    state::update_flags(|f| {
        f.no_permission = false;
        f.secure_input = secure;
        f.secure_input_stuck = stuck;
        f.tap_running = running;
    });
}

// ---------------------------------------------------------------- run

pub fn load_lang_model() -> Result<LangModel, String> {
    #[cfg(feature = "external-lang-data")]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let res = exe
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("Resources").join("lang-data.bin.gz"))
            .ok_or_else(|| "missing bundle Resources path".to_string())?;
        let bytes = std::fs::read(&res).map_err(|e| format!("{}: {}", res.display(), e))?;
        LangModel::from_gzip_bytes(&bytes)
    }
    #[cfg(not(feature = "external-lang-data"))]
    {
        LangModel::from_resource()
    }
}

fn load_model(o: &Options) -> bool {
    if !o.with_model {
        return true;
    }
    match load_lang_model() {
        Ok(m) => {
            MODEL.with(|c| *c.borrow_mut() = Some(Arc::new(m)));
            true
        }
        Err(e) => {
            eprintln!("language tables failed to load: {}", e);
            false
        }
    }
}

fn initial_state(o: &Options) -> AppState {
    let mut s = settings::with_store(|st| settings::load(st));
    if let Some(m) = o.method {
        s.method = m;
    }
    s
}

/// Starts the menu-bar app and runs it until Quit. Returns an exit code.
pub fn run(o: Options) -> i32 {
    crash::install();
    if !single_instance() {
        eprintln!("vietype đang chạy rồi: tìm chữ VI hoặc EN trên thanh menu, góc trên bên phải.");
        return 1;
    }
    OPTS.with(|c| *c.borrow_mut() = o.clone());
    if o.dev {
        settings::use_memory();
    }
    let first_run = settings::with_store(|s| settings::is_first_run(s));
    let mut st = initial_state(&o);
    st.flags.tables_failed = !load_model(&o);
    state::init(st);
    if first_run && !o.dev {
        settings::with_store(|s| state::with(|st| settings::save(s, st, Changes::SAVED)));
    }

    // Saved settings follow the state; the Hook follows the settings.
    state::subscribe(|s, ch| {
        if ch.has(Changes::SAVED) {
            settings::with_store(|st| settings::save(st, s, ch & Changes::SAVED));
        }
        const HOOK_SETTINGS: Changes =
            Changes(Changes::METHOD.0 | Changes::OPTIONS.0 | Changes::SHORTCUTS.0 | Changes::ENGLISH_WORDS.0);
        if ch.has(HOOK_SETTINGS) {
            tap::with_hook(|h| apply_to_hook(h, s));
        } else {
            if ch.has(Changes::ENABLED) {
                tap::with_hook(|h| h.set_enabled(s.enabled));
            }
            if ch.has(Changes::FLAGS) {
                tap::with_hook(|h| {
                    if h.source_paused != s.flags.conflict_source {
                        h.source_paused = s.flags.conflict_source;
                        h.lost_track();
                    }
                });
            }
        }
        // Just switched on: get the app in front ready for its first edit.
        if ch.has(HOOK_SETTINGS | Changes::ENABLED | Changes::FLAGS) {
            if let Some(front) = apps::front() {
                tap::warm(front.pid);
            }
        }
    });

    objc::autoreleasepool(|| unsafe {
        let app: Id = msg0(class("NSApplication"), sel("sharedApplication"));
        msg1::<objc::Bool, isize>(app, sel("setActivationPolicy:"), NSApplicationActivationPolicyAccessory);
        install_queue();
        menu::install();
    });
    // P2 -> P1: the app holding Secure Input names the menu's status lines.
    state::subscribe(|s, ch| {
        if ch.has(Changes::FLAGS) {
            let name = if s.flags.secure_input_pid != 0 { s.secure_input_app.clone() } else { None };
            if menu::secure_input_app() != name {
                menu::set_secure_input_app(name.as_deref());
            }
        }
    });

    if !o.dev && state::with(|s| s.enabled) {
        switch_away_from_vietnamese_im();
    } else {
        sync_input_source();
    }
    input_source::start_watching(sync_input_source);

    try_start_tap();
    if !tap::is_running() {
        eprintln!("vietype: no event tap yet (Accessibility not granted?); retrying every {} s", TAP_RETRY_S);
    }
    // Never cancelled: these run for the life of the app (dropping a Timer
    // does not stop it).
    let _ = every(TAP_RETRY_S, || {
        if !tap::is_running() {
            try_start_tap();
        }
    });
    let _ = every(1.0, tick);

    apps::start(Box::new(|front: &apps::FrontApp| {
        let id = front.bundle_id.clone();
        state::update(|s| s.app_activated(&id));
    }));
    if !o.dev {
        objc::autoreleasepool(|| {
            onboarding::show_if_needed();
        });
        if state::with(|s| s.update_check) {
            update::check_in_background();
        }
    }
    unsafe {
        let app: Id = msg0(class("NSApplication"), sel("sharedApplication"));
        msg0::<()>(app, sel("run"));
    }
    0
}

/// Saves and quits (menu "Thoát").
pub fn quit() {
    update::cancel();
    settings::with_store(|s| s.sync());
    unsafe {
        let app: Id = msg0(class("NSApplication"), sel("sharedApplication"));
        msg1::<(), Id>(app, sel("terminate:"), NIL);
    }
}
