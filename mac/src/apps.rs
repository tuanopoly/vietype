// Frontmost-app tracking, system events and the secure-input holder (P2).
//
// `start(on_change)` (app.rs, once, main thread):
// - observes NSWorkspaceDidActivateApplicationNotification on NSWorkspace's
//   notification center (the observer is an objc::action_target: its
//   `fire:` gets the NSNotification; no blocks) and calls `on_change` with
//   every new frontmost app, plus once at start with the current one. vietype
//   itself is skipped (its own windows: shortcuts, onboarding), like
//   features::is_ignored_window on Windows, so the per-app state stays with
//   the app the user came from. app.rs feeds `on_change` to
//   state::AppState::app_activated (per-app memory: each bundle id is its own
//   app). Every switch also resets the composer (tap::app_switched) and,
//   where Vietnamese is on, warms the Accessibility connection to the new
//   app (tap::warm).
// - observes sleep/wake and user switching (NSWorkspace) and screen
//   lock/unlock (the distributed com.apple.screenIsLocked/Unlocked, through
//   CFNotificationCenter so delivery is immediate even though an accessory
//   app is never "active") and hands them to tap::on_system.
// - runs the secure-input watch every second (`SecureWatch`): Secure Event
//   Input on for SECURE_HELD_S while the focused element is not a password
//   field means some app holds it (a password manager, Terminal's Secure
//   Keyboard Entry, a stuck browser). Its pid comes from the IORegistry
//   (IOConsoleUsers -> kCGSSessionSecureInputPID; one in-process read, at
//   most once a second, never a spawned ioreg) and goes to
//   `flags.secure_input_pid` with its name in `AppState::secure_input_app`,
//   both cleared when Secure Input ends.
//
// Test hook: VIETYPE_FAKE_WAKE_S=<n> posts NSWorkspaceDidWakeNotification to
// our own workspace center n seconds after start (no real sleep), so the live
// suite can check the wake path end to end.
#![allow(non_upper_case_globals)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::time::Instant;

use crate::ffi::*;
use crate::objc::{self, class, msg0, msg1, msg2, msg4, sel, to_string, Id, NIL};
use crate::state;
use crate::tap::{self, SystemEvent};

/// The app now in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontApp {
    /// CFBundleIdentifier, as reported (state lowercases it). For an
    /// unbundled tool, its executable's file name.
    pub bundle_id: String,
    pub name: String,
    pub pid: i32,
}

/// Seconds of Secure Input, with no password field focused, before the
/// holder is named.
pub const SECURE_HELD_S: f64 = 3.0;

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    static NSWorkspaceDidActivateApplicationNotification: Id;
    static NSWorkspaceApplicationKey: Id;
    static NSWorkspaceWillSleepNotification: Id;
    static NSWorkspaceDidWakeNotification: Id;
    static NSWorkspaceScreensDidWakeNotification: Id;
    static NSWorkspaceSessionDidBecomeActiveNotification: Id;
    static NSWorkspaceSessionDidResignActiveNotification: Id;
}

type OnChange = Box<dyn Fn(&FrontApp)>;

thread_local! {
    static FRONT: RefCell<Option<FrontApp>> = const { RefCell::new(None) };
    static ON_CHANGE: RefCell<Option<OnChange>> = const { RefCell::new(None) };
    static SECURE: RefCell<SecureWatch> = RefCell::new(SecureWatch::default());
    static NAMES: RefCell<Vec<(i32, String)>> = const { RefCell::new(Vec::new()) };
}

/// The app in front, as last reported (None before start or if unknown).
#[allow(dead_code)] // for P1 (menu) and diagnostics
pub fn front() -> Option<FrontApp> {
    FRONT.with(|f| f.borrow().clone())
}

/// Whether a reported app is passed on: not vietype itself, a real pid.
pub fn should_report(app: &FrontApp, own_pid: i32, own_bundle: &str) -> bool {
    app.pid > 0 && app.pid != own_pid && !app.bundle_id.eq_ignore_ascii_case(own_bundle)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').find(|s| !s.is_empty()).unwrap_or("")
}

/// FrontApp from an NSRunningApplication.
unsafe fn front_of(app: Id) -> Option<FrontApp> {
    if app.is_null() {
        return None;
    }
    let pid: i32 = msg0(app, sel("processIdentifier"));
    let mut bundle_id = to_string(msg0(app, sel("bundleIdentifier")));
    let name = to_string(msg0(app, sel("localizedName")));
    if bundle_id.is_empty() {
        let url: Id = msg0(app, sel("executableURL"));
        let path = to_string(msg0(url, sel("path")));
        bundle_id = file_name(&path).to_string();
    }
    Some(FrontApp { bundle_id, name, pid })
}

fn report(app: FrontApp) {
    let own = unsafe { getpid() };
    if !should_report(&app, own, crate::settings::BUNDLE_ID) {
        return;
    }
    if crate::app::options().verbose {
        eprintln!("apps: front {} ({:?}, pid {})", app.bundle_id, app.name, app.pid);
    }
    tap::app_switched(app.pid);
    FRONT.with(|f| *f.borrow_mut() = Some(app.clone()));
    ON_CHANGE.with(|c| {
        if let Some(f) = c.borrow().as_ref() {
            f(&app);
        }
    });
    // After the app's saved state is back: an app where Vietnamese is off is
    // left alone.
    tap::warm(app.pid);
}

unsafe fn observe(center: Id, name: Id, f: impl Fn(Id) + 'static) {
    if center.is_null() || name.is_null() {
        return;
    }
    let target = objc::action_target(f);
    msg4::<(), Id, objc::Sel, Id, Id>(center, sel("addObserver:selector:name:object:"), target, objc::action_sel(), name, NIL);
}

extern "C" fn on_distributed(
    _center: CFNotificationCenterRef,
    _observer: *mut c_void,
    name: CFStringRef,
    _object: *const c_void,
    _info: CFDictionaryRef,
) {
    let _ = std::panic::catch_unwind(|| {
        let n = to_string(name as Id);
        let e = match n.as_str() {
            "com.apple.screenIsLocked" => SystemEvent::ScreenLocked,
            "com.apple.screenIsUnlocked" => SystemEvent::ScreenUnlocked,
            _ => return,
        };
        tap::on_system(e);
    });
}

fn cfstr(s: &'static str) -> CFStringRef {
    unsafe { CFStringCreateWithBytes(kCFAllocatorDefault, s.as_ptr(), s.len() as CFIndex, kCFStringEncodingUTF8, 0) }
}

/// Starts tracking; `on_change` runs on the main thread for every change.
pub fn start(on_change: Box<dyn Fn(&FrontApp)>) {
    ON_CHANGE.with(|c| *c.borrow_mut() = Some(on_change));
    objc::autoreleasepool(|| unsafe {
        let ws: Id = msg0(class("NSWorkspace"), sel("sharedWorkspace"));
        let center: Id = msg0(ws, sel("notificationCenter"));
        observe(center, NSWorkspaceDidActivateApplicationNotification, |note| {
            let info: Id = msg0(note, sel("userInfo"));
            let app: Id = msg1(info, sel("objectForKey:"), NSWorkspaceApplicationKey);
            if let Some(a) = front_of(app) {
                report(a);
            }
        });
        for (name, ev) in [
            (NSWorkspaceWillSleepNotification, SystemEvent::WillSleep),
            (NSWorkspaceDidWakeNotification, SystemEvent::DidWake),
            (NSWorkspaceScreensDidWakeNotification, SystemEvent::ScreensDidWake),
            (NSWorkspaceSessionDidResignActiveNotification, SystemEvent::SessionResigned),
            (NSWorkspaceSessionDidBecomeActiveNotification, SystemEvent::SessionActive),
        ] {
            observe(center, name, move |_| tap::on_system(ev));
        }
        let dc = CFNotificationCenterGetDistributedCenter();
        if !dc.is_null() {
            static OBSERVER: u8 = 0; // an identity for the observer
            for n in ["com.apple.screenIsLocked", "com.apple.screenIsUnlocked"] {
                let name = cfstr(n);
                CFNotificationCenterAddObserver(
                    dc,
                    &OBSERVER as *const u8 as *const c_void,
                    on_distributed,
                    name,
                    std::ptr::null(),
                    CFNotificationSuspensionBehaviorDeliverImmediately,
                );
                if !name.is_null() {
                    CFRelease(name as CFTypeRef);
                }
            }
        }
        // The app in front now. Deferred: AX messages (the warm-up) fail
        // until the run loop has spun.
        let front: Id = msg0(ws, sel("frontmostApplication"));
        if let Some(a) = front_of(front) {
            crate::app::defer(move || report(a));
        }
    });
    let _ = crate::app::every(1.0, secure_tick);
    if let Some(n) = std::env::var("VIETYPE_FAKE_WAKE_S").ok().and_then(|v| v.parse::<f64>().ok()) {
        fake_wake_after(n);
    }
}

/// VIETYPE_FAKE_WAKE_S: one NSWorkspaceDidWakeNotification, posted to our
/// own process's workspace center (other processes never see it).
fn fake_wake_after(seconds: f64) {
    let t0 = Instant::now();
    let done = std::cell::Cell::new(false);
    let _ = crate::app::every(0.25, move || {
        if done.get() || t0.elapsed().as_secs_f64() < seconds {
            return;
        }
        done.set(true);
        eprintln!("vietype: posting a fake NSWorkspaceDidWakeNotification (VIETYPE_FAKE_WAKE_S)");
        objc::autoreleasepool(|| unsafe {
            let ws: Id = msg0(class("NSWorkspace"), sel("sharedWorkspace"));
            let center: Id = msg0(ws, sel("notificationCenter"));
            msg2::<(), Id, Id>(center, sel("postNotificationName:object:"), NSWorkspaceDidWakeNotification, ws);
        });
    });
}

// ---------------------------------------------------------------- secure input

/// Decides when to name the process holding Secure Event Input.
#[derive(Debug, Default)]
pub struct SecureWatch {
    since: Option<f64>,
    last_read: Option<f64>,
    held: Option<i32>,
}

impl SecureWatch {
    /// Called about once a second. `on`: IsSecureEventInputEnabled();
    /// `focus_password`: the focused element is a password field (asked only
    /// once Secure Input has lasted SECURE_HELD_S); `read_pid`: the holder
    /// from the IORegistry (asked at most once a second). Returns the pid to
    /// show, or None.
    pub fn tick(
        &mut self,
        now: f64,
        on: bool,
        focus_password: impl FnOnce() -> Option<bool>,
        read_pid: impl FnOnce() -> Option<i32>,
    ) -> Option<i32> {
        if !on {
            *self = SecureWatch::default();
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if now - since < SECURE_HELD_S {
            return None;
        }
        // A password field in front: Secure Input is doing its job.
        if focus_password() == Some(true) {
            self.held = None;
            return None;
        }
        if self.last_read.is_none_or(|t| now - t >= 1.0) {
            self.last_read = Some(now);
            self.held = read_pid().filter(|&p| p > 0);
        }
        self.held
    }
}

fn number_of(v: *const c_void) -> Option<i64> {
    if v.is_null() || unsafe { CFGetTypeID(v) != CFNumberGetTypeID() } {
        return None;
    }
    let mut n: i64 = 0;
    let ok = unsafe { CFNumberGetValue(v, kCFNumberSInt64Type, &mut n as *mut i64 as *mut c_void) };
    (ok != 0).then_some(n)
}

/// The pid in kCGSSessionSecureInputPID of this user's console session
/// (IORegistry root, IOConsoleUsers). In process: no ioreg spawned.
pub fn secure_input_pid() -> Option<i32> {
    thread_local! {
        static KEYS: (CFStringRef, CFStringRef, CFStringRef) = (
            cfstr("IOConsoleUsers"),
            cfstr("kCGSSessionUserIDKey"),
            cfstr("kCGSSessionSecureInputPID"),
        );
    }
    KEYS.with(|&(users, uid_key, pid_key)| unsafe {
        let root = IORegistryGetRootEntry(0);
        if root == 0 {
            return None;
        }
        let arr = IORegistryEntryCreateCFProperty(root, users, kCFAllocatorDefault, 0);
        IOObjectRelease(root);
        if arr.is_null() {
            return None;
        }
        let mut found = None;
        if CFGetTypeID(arr) == CFArrayGetTypeID() {
            let me = i64::from(getuid());
            for i in 0..CFArrayGetCount(arr) {
                let d = CFArrayGetValueAtIndex(arr, i);
                if d.is_null() || CFGetTypeID(d) != CFDictionaryGetTypeID() {
                    continue;
                }
                if number_of(CFDictionaryGetValue(d, uid_key)) != Some(me) {
                    continue;
                }
                found = number_of(CFDictionaryGetValue(d, pid_key)).and_then(|p| i32::try_from(p).ok());
                if found.is_some() {
                    break;
                }
            }
        }
        CFRelease(arr);
        found
    })
}

extern "C" {
    fn getuid() -> u32;
}

/// A process's name for the menu: its app name, or its executable's.
fn name_of(pid: i32) -> String {
    if let Some(n) = NAMES.with(|c| c.borrow().iter().find(|(p, _)| *p == pid).map(|(_, n)| n.clone())) {
        return n;
    }
    let mut n = objc::autoreleasepool(|| unsafe {
        let app: Id = msg1(class("NSRunningApplication"), sel("runningApplicationWithProcessIdentifier:"), pid);
        to_string(msg0(app, sel("localizedName")))
    });
    if n.is_empty() {
        n = pid_path(pid).map(|p| file_name(&p).to_string()).unwrap_or_else(|| format!("pid {}", pid));
    }
    NAMES.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= 16 {
            c.remove(0);
        }
        c.push((pid, n.clone()));
    });
    n
}

thread_local! {
    static T0: Instant = Instant::now();
}

/// The holder to name in the menu. vietype never turns Secure Input on (it
/// has no secure field), but the IORegistry can give its pid when the real
/// holder has no window of its own (seen live: a helper process holding it
/// while a vietype window was in front). Then the holder is unknown: the
/// menu says "Một ứng dụng".
pub fn named_holder(held: Option<i32>, own_pid: i32) -> Option<i32> {
    held.filter(|&p| p > 0 && p != own_pid)
}

/// System auth processes that legitimately hold Secure Input for Touch ID,
/// sudo, or keychain dialogs without becoming the activated front app.
fn is_system_auth_process(pid: i32) -> bool {
    let Some(path) = pid_path(pid) else { return false };
    matches!(file_name(&path), "SecurityAgent" | "coreautha" | "loginwindow")
}

fn secure_tick() {
    let now = T0.with(|t| t.elapsed().as_secs_f64());
    let on = secure_input();
    let front_pid = FRONT.with(|f| f.borrow().as_ref().map(|a| a.pid)).unwrap_or(0);
    let held = SECURE.with(|w| {
        w.borrow_mut().tick(
            now,
            on,
            || {
                if secure_input_pid().is_some_and(is_system_auth_process) {
                    return Some(true);
                }
                tap::focused_is_password(front_pid)
            },
            secure_input_pid,
        )
    });
    let pid = held.unwrap_or(0);
    if state::with(|s| s.flags.secure_input_pid) == pid {
        return;
    }
    let name = named_holder(held, unsafe { getpid() }).map(name_of);
    eprintln!(
        "vietype: {}",
        match (&name, pid) {
            (_, 0) => "secure input released".to_string(),
            (Some(n), _) => format!("secure input held by {} (pid {})", n, pid),
            (None, _) => format!("secure input held, holder unknown (pid {} is vietype)", pid),
        }
    );
    state::update(|s| {
        s.flags.secure_input_pid = pid;
        s.secure_input_app = name.clone();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_pid_is_not_named_as_the_holder() {
        assert_eq!(named_holder(Some(500), 99), Some(500));
        assert_eq!(named_holder(Some(99), 99), None, "vietype itself: unknown holder");
        assert_eq!(named_holder(None, 99), None);
        assert_eq!(named_holder(Some(0), 99), None);
    }

    #[test]
    fn skips_vietype_itself() {
        let a = |b: &str, pid| FrontApp { bundle_id: b.into(), name: String::new(), pid };
        assert!(should_report(&a("com.apple.TextEdit", 10), 99, "com.tuanopoly.vietype"));
        assert!(!should_report(&a("com.apple.TextEdit", 99), 99, "com.tuanopoly.vietype"));
        assert!(!should_report(&a("COM.TUANOPOLY.VIETYPE", 10), 99, "com.tuanopoly.vietype"));
        assert!(!should_report(&a("com.apple.TextEdit", 0), 99, "com.tuanopoly.vietype"));
        // Unbundled tools are reported by executable name.
        assert!(should_report(&a("python3", 10), 99, "com.tuanopoly.vietype"));
        assert_eq!(file_name("/usr/bin/python3"), "python3");
        assert_eq!(file_name("/Applications/X.app/"), "X.app");
    }

    #[test]
    fn secure_holder_named_after_a_while_unless_a_password_field_is_focused() {
        let mut w = SecureWatch::default();
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Some(177)
        };
        assert_eq!(w.tick(0.0, false, || panic!("no AX while off"), || panic!("no read while off")), None);
        assert_eq!(w.tick(1.0, true, || panic!("too early"), || panic!("too early")), None);
        assert_eq!(w.tick(3.5, true, || Some(false), read), None, "2.5 s is not yet held");
        assert_eq!(w.tick(4.0, true, || Some(false), read), Some(177));
        // At most one read a second.
        assert_eq!(w.tick(4.5, true, || Some(false), || panic!("read twice in a second")), Some(177));
        assert_eq!(w.tick(5.0, true, || Some(false), read), Some(177));
        assert_eq!(reads.get(), 2);
        // The user clicks into a password field: not "held" any more.
        assert_eq!(w.tick(6.0, true, || Some(true), || panic!("no read for a password field")), None);
        // Unknown focus (no AX answer) still names the holder.
        assert_eq!(w.tick(7.0, true, || None, read), Some(177));
        // Secure Input ends: cleared, and the clock starts again.
        assert_eq!(w.tick(8.0, false, || None, read), None);
        assert_eq!(w.tick(9.0, true, || Some(false), read), None);
        // A pid of 0 or no answer shows nothing.
        let mut w = SecureWatch::default();
        assert_eq!(w.tick(0.0, true, || None, || Some(0)), None);
        assert_eq!(w.tick(5.0, true, || None, || Some(0)), None);
        assert_eq!(w.tick(7.0, true, || None, || None), None);
    }

    #[test]
    fn front_app_from_a_running_application() {
        // Any running app (the Dock, Finder, ...): pid and bundle id come through.
        objc::autoreleasepool(|| unsafe {
            let ws: Id = msg0(class("NSWorkspace"), sel("sharedWorkspace"));
            let apps: Id = msg0(ws, sel("runningApplications"));
            let n: usize = msg0(apps, sel("count"));
            let mut seen = 0;
            for i in 0..n {
                let app: Id = msg1(apps, sel("objectAtIndex:"), i);
                let pid: i32 = msg0(app, sel("processIdentifier"));
                let a = front_of(app).expect("app");
                assert_eq!(a.pid, pid);
                if pid > 0 {
                    assert!(!a.bundle_id.is_empty(), "{:?}", a);
                    seen += 1;
                }
            }
            assert!(seen > 0);
            assert!(front_of(NIL).is_none());
        });
    }

    #[test]
    fn secure_input_pid_reads_the_registry() {
        // Whatever the machine's state: no crash, and when Secure Input is on
        // its holder is in the registry (loginwindow while the screen is locked).
        let pid = secure_input_pid();
        if secure_input() {
            assert!(pid.is_some_and(|p| p > 0), "secure input on but no holder: {:?}", pid);
        }
    }
}
