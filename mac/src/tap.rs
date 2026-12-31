// CGEventTap glue: turns CoreGraphics events into Hook calls and posts edits.
//
// The tap lives on the main run loop (app.rs runs it under NSApplication).
// Its state is reachable from other main-thread code only through
// `with_hook`, never from inside the tap callback; the callback reports a
// Ctrl+Shift toggle through the `on_toggle` function given to `start`,
// which must defer its work (app::defer) rather than call back in here.
//
// Health (P2): the tap is re-enabled when macOS disables it (in the callback
// and from a 1 s watch timer), re-created when its port is no longer valid,
// when it stops seeing keys the system saw (`DeafWatch`), and after wake,
// screen unlock and a return to this user session (`on_system`, fed by
// apps.rs). Re-creating makes the new tap first and only then drops the old
// one.
//
// Permission: an active tap whose Accessibility permission is taken away
// can hold up every key and click on the Mac, and macOS does not tell the
// app (developer.apple.com/forums/thread/844416). app.rs checks the
// permission every second and calls `suspend`, which drops the tap. Nothing
// in here enables a tap without the permission, and a tap that cannot be
// re-created is dropped too: a refused CGEventTapCreate is the surest sign
// that the permission is gone (AXIsProcessTrusted can stay true after the
// app was removed from the list). `recreate` brings the tap back.
#![allow(non_upper_case_globals)]

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;
use std::time::Instant;

use crate::ax::{Ax, Selection};
use crate::ffi::*;
use crate::hook::{classify, Decision, Hook, Key, KeyIn, ModEvent, Mods, Out};
use crate::inject::{after_select, as_replace, web_range, Post};

/// Written to kCGEventSourceUserData on every event we post ("VTYP").
pub const OWN_TAG: i64 = 0x5654_5950;
/// Unassigned macOS virtual keycode used when posting Unicode strings.
/// Using keycode 0 (`kVK_ANSI_A`) collides with a physically held `'a'` key
/// during rollover (e.g. typing `a` then `w` -> `ă` while `a` is still down),
/// causing macOS/Electron to drop the first synthetic keyDown.
pub const UNICODE_KEYCODE: u16 = 0x6C;
const WATCH_SECONDS: f64 = 1.0;

/// Something the system did that matters to the tap (apps.rs reports them
/// from NSWorkspace and distributed notifications).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemEvent {
    WillSleep,
    DidWake,
    ScreensDidWake,
    ScreenLocked,
    ScreenUnlocked,
    /// Fast user switching: another user's session came to the front.
    SessionResigned,
    /// Fast user switching: this session is back.
    SessionActive,
}

/// What the tap does about a SystemEvent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemAction {
    /// Forget the word being typed (nothing typed before it may be edited
    /// afterwards).
    Forget,
    /// Forget, and re-create the tap: after sleep, a screen lock or a user
    /// switch the old tap may be disabled or deaf.
    Refresh,
}

pub fn system_action(e: SystemEvent) -> SystemAction {
    match e {
        SystemEvent::WillSleep | SystemEvent::ScreenLocked | SystemEvent::SessionResigned => SystemAction::Forget,
        SystemEvent::DidWake | SystemEvent::ScreensDidWake | SystemEvent::ScreenUnlocked | SystemEvent::SessionActive => {
            SystemAction::Refresh
        }
    }
}

/// A key the system saw at most this long ago, and the tap did not see,
/// means the tap is deaf.
pub const DEAF_RECENT_S: f64 = 5.0;
/// How much later than the system the tap may have seen its last key.
pub const DEAF_SLACK_S: f64 = 2.0;
/// No deaf check this long after Secure Input was on (it hides keys from
/// every tap) or this session was inactive.
pub const DEAF_EXCUSE_S: f64 = 8.0;
const DEAF_BACKOFF_S: f64 = 10.0;
const DEAF_BACKOFF_MAX_S: f64 = 300.0;

/// The tap-health check that catches a tap macOS still calls enabled but
/// that no longer gets keys (like HookWatch's "unseen" case on Windows):
/// the HID system saw a key-down recently and the tap did not. Re-creating
/// fixes it; when it does not (another tap swallowing keys first), the next
/// re-creation waits longer each time, up to DEAF_BACKOFF_MAX_S.
#[derive(Debug, Default)]
pub struct DeafWatch {
    pub alarms: u32,
    next_s: f64,
}

impl DeafWatch {
    /// `system_age`: seconds since the system's last key-down; `tap_age`:
    /// since the tap's; `excused`: Secure Input or an inactive session in
    /// the last DEAF_EXCUSE_S. True: re-create the tap now.
    pub fn check(&mut self, now: f64, system_age: f64, tap_age: f64, excused: bool) -> bool {
        let unseen = !excused && (0.0..DEAF_RECENT_S).contains(&system_age) && tap_age > system_age + DEAF_SLACK_S;
        if !unseen {
            if !excused && tap_age <= system_age + DEAF_SLACK_S {
                self.alarms = 0; // keys arrive again
            }
            return false;
        }
        if now < self.next_s {
            return false;
        }
        self.alarms += 1;
        let wait = DEAF_BACKOFF_S * f64::from(1u32 << (self.alarms - 1).min(5));
        self.next_s = now + wait.min(DEAF_BACKOFF_MAX_S);
        true
    }
}

/// What the watch does about the tap's port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortAction {
    /// It works, or it was dropped on purpose (`suspend`).
    Leave,
    /// macOS disabled it: enable it again.
    Enable,
    /// The port is dead: make a new tap.
    Recreate,
    /// The permission is gone: drop the tap.
    Suspend,
}

/// `trusted` is asked only when something needs repair: a tap must never be
/// enabled again without the permission.
pub fn port_action(suspended: bool, valid: bool, enabled: bool, trusted: impl FnOnce() -> bool) -> PortAction {
    if suspended || (valid && enabled) {
        PortAction::Leave
    } else if !trusted() {
        PortAction::Suspend
    } else if valid {
        PortAction::Enable
    } else {
        PortAction::Recreate
    }
}

struct TapState {
    hook: Hook,
    /// Null while suspended.
    port: CFMachPortRef,
    /// The port's run-loop source (removed when the tap is re-created).
    src: CFRunLoopSourceRef,
    source: CGEventSourceRef,
    verbose: bool,
    reenabled: u32,
    recreated: u32,
    /// The tap was dropped because the permission is gone. app.rs asks for
    /// a new one (`recreate`) when it is back.
    suspended: bool,
    started: Instant,
    /// The last key-down the callback saw (not our own).
    last_key: Instant,
    /// The last time Secure Input was on, or the session inactive.
    excuse_at: Option<Instant>,
    session_active: bool,
    deaf: DeafWatch,
    /// Field probe (fix-field) and the Safari replacement path (fix-safari).
    ax: Ax,
    /// Called (inside the callback) when Ctrl+Shift or Option+Z toggled the hook.
    on_toggle: fn(bool),
}

/// Window-pause bitmask slots for vietype's own editor windows.
pub const PAUSE_SHORTCUTS: u8 = 1;
pub const PAUSE_ENGLISH_WORDS: u8 = 2;

thread_local! {
    /// The running tap (main thread). Null until `start` succeeded.
    static TAP: Cell<*mut TapState> = const { Cell::new(ptr::null_mut()) };
    /// True while on_event runs: `with_hook` refuses re-entry.
    static IN_CALLBACK: Cell<bool> = const { Cell::new(false) };
    /// Bitmask of vietype's own windows currently pausing the Hook.
    static WINDOW_PAUSED: Cell<u8> = const { Cell::new(0) };
}

/// True if any of vietype's own editor windows currently pauses the Hook.
pub fn is_window_paused() -> bool {
    WINDOW_PAUSED.with(|w| w.get() != 0)
}

/// Sets or clears a window-pause slot (`PAUSE_SHORTCUTS`, `PAUSE_ENGLISH_WORDS`).
/// Updates `hook.paused` and resets the composer on transition without ever
/// modifying `hook.enabled`.
pub fn set_window_paused(slot: u8, on: bool) {
    let (prev, next) = WINDOW_PAUSED.with(|w| {
        let prev = w.get();
        let next = if on { prev | slot } else { prev & !slot };
        w.set(next);
        (prev, next)
    });
    let was_paused = prev != 0;
    let paused = next != 0;
    if was_paused != paused {
        with_hook(|h| {
            h.paused = paused;
            h.lost_track();
        });
    }
}

/// True once `start` succeeded.
pub fn is_running() -> bool {
    TAP.with(|t| !t.get().is_null())
}

/// True if the tap exists and macOS has it enabled right now.
pub fn is_enabled() -> bool {
    let p = TAP.with(|t| t.get());
    !p.is_null() && unsafe { !(*p).port.is_null() && CGEventTapIsEnabled((*p).port) }
}

/// True while the tap is dropped for want of the permission.
pub fn is_suspended() -> bool {
    let p = TAP.with(|t| t.get());
    !p.is_null() && unsafe { (*p).suspended }
}

/// Runs `f` on the tap's Hook (to apply settings). None if there is no tap
/// yet, or if called from inside the tap callback (a bug: defer instead).
pub fn with_hook<R>(f: impl FnOnce(&mut Hook) -> R) -> Option<R> {
    if IN_CALLBACK.with(|c| c.get()) {
        eprintln!("vietype: tap::with_hook called from the tap callback; ignored");
        return None;
    }
    let p = TAP.with(|t| t.get());
    if p.is_null() {
        return None;
    }
    Some(f(unsafe { &mut (*p).hook }))
}

/// How many times the tap was disabled by macOS and re-enabled.
#[allow(dead_code)] // for about.rs (P1)
pub fn reenabled_count() -> u32 {
    let p = TAP.with(|t| t.get());
    if p.is_null() {
        0
    } else {
        unsafe { (*p).reenabled }
    }
}

/// How many times the tap was re-created (wake, unlock, user switch, an
/// invalid port, a deaf tap).
#[allow(dead_code)] // for about.rs (P1)
pub fn recreated_count() -> u32 {
    let p = TAP.with(|t| t.get());
    if p.is_null() {
        0
    } else {
        unsafe { (*p).recreated }
    }
}

/// The running tap's state, outside the callback (main thread).
fn with_state<R>(f: impl FnOnce(&mut TapState) -> R) -> Option<R> {
    if IN_CALLBACK.with(|c| c.get()) {
        return None;
    }
    let p = TAP.with(|t| t.get());
    if p.is_null() {
        return None;
    }
    Some(f(unsafe { &mut *p }))
}

/// A new app came to the front (apps.rs): forget the word and what was
/// known about the focused element.
pub fn app_switched(pid: i32) {
    with_state(|st| {
        st.hook.on_app_switch(i64::from(pid));
        st.ax.invalidate_cache();
    });
}

/// Opens the Accessibility connection to the app in front (apps.rs, app.rs)
/// now rather than on its first edit. Not while no key can change text:
/// Chromium and Electron apps build their whole accessibility tree as soon
/// as someone asks.
pub fn warm(pid: i32) {
    with_state(|st| {
        if st.suspended || !st.hook.active() {
            return;
        }
        if let Some(us) = st.ax.warm_app(pid) {
            if st.verbose {
                eprintln!("AX warm-up: pid {} in {} us", pid, us);
            }
        }
    });
}

/// Is the focused element of `pid` a secure text field (apps.rs, for the
/// secure-input watch)? None without a tap or an answer.
pub fn focused_is_password(pid: i32) -> Option<bool> {
    with_state(|st| if st.suspended { None } else { st.ax.focused_is_password(pid) }).flatten()
}

/// Sleep, wake, screen lock and user switching (apps.rs).
pub fn on_system(e: SystemEvent) {
    with_state(|st| {
        st.hook.forget();
        match e {
            SystemEvent::SessionResigned => {
                st.session_active = false;
                st.excuse_at = Some(Instant::now());
            }
            SystemEvent::SessionActive => {
                st.session_active = true;
                st.excuse_at = Some(Instant::now());
            }
            _ => {}
        }
    });
    let action = system_action(e);
    let ok = if action == SystemAction::Refresh { recreate() } else { true };
    eprintln!(
        "vietype: {:?}: {}",
        e,
        match (action, ok) {
            (SystemAction::Forget, _) => "word forgotten",
            (SystemAction::Refresh, true) => "tap re-created",
            (SystemAction::Refresh, false) => "tap re-creation failed, tap dropped",
        }
    );
}

/// Makes a new event tap for the running state and drops the old one. When
/// macOS refuses (no permission), the old tap is dropped as well and the
/// tap is suspended: call again later. False if there is no tap or it could
/// not be re-created.
pub fn recreate() -> bool {
    with_state(|st| unsafe { recreate_state(st) }).unwrap_or(false)
}

/// The Accessibility permission is gone (app.rs): drops the tap, so keys and
/// clicks no longer wait for it. `recreate` ends it.
pub fn suspend() {
    with_state(|st| unsafe { suspend_state(st) });
}

unsafe fn suspend_state(st: &mut TapState) {
    if !st.suspended {
        st.hook.forget();
        st.ax.invalidate_cache();
        st.ax.web = None;
        drop_port(st);
        st.suspended = true;
    }
}

unsafe fn recreate_state(st: &mut TapState) -> bool {
    if !ax_trusted_no_prompt() {
        suspend_state(st);
        return false;
    }
    let state = st as *mut TapState;
    st.hook.forget();
    st.ax.invalidate_cache();
    st.ax.web = None;
    let new = create_port(state);
    drop_port(st);
    st.suspended = new.is_none();
    let Some((port, src)) = new else {
        return false;
    };
    st.port = port;
    st.src = src;
    st.recreated += 1;
    st.last_key = Instant::now();
    true
}

/// Turns the tap off and lets go of it.
unsafe fn drop_port(st: &mut TapState) {
    let port = std::mem::replace(&mut st.port, ptr::null_mut());
    let src = std::mem::replace(&mut st.src, ptr::null_mut());
    if !port.is_null() {
        CGEventTapEnable(port, false);
    }
    if !src.is_null() {
        CFRunLoopRemoveSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
        CFRunLoopSourceInvalidate(src);
        CFRelease(src as CFTypeRef);
    }
    if !port.is_null() {
        CFMachPortInvalidate(port);
        CFRelease(port as CFTypeRef);
    }
}

const EVENTS: CGEventMask = mask(kCGEventKeyDown)
    | mask(kCGEventFlagsChanged)
    | mask(kCGEventLeftMouseDown)
    | mask(kCGEventRightMouseDown)
    | mask(kCGEventOtherMouseDown);

/// A new enabled tap on the main run loop, calling on_event with `state`.
unsafe fn create_port(state: *mut TapState) -> Option<(CFMachPortRef, CFRunLoopSourceRef)> {
    let port = CGEventTapCreate(
        kCGSessionEventTap,
        kCGHeadInsertEventTap,
        kCGEventTapOptionDefault,
        EVENTS,
        on_event,
        state as *mut c_void,
    );
    if port.is_null() {
        return None;
    }
    let src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, port, 0);
    if src.is_null() {
        CFMachPortInvalidate(port);
        CFRelease(port as CFTypeRef);
        return None;
    }
    CFRunLoopAddSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
    CGEventTapEnable(port, true);
    Some((port, src))
}

fn mods_of(flags: CGEventFlags) -> Mods {
    Mods {
        shift: flags & kCGEventFlagMaskShift != 0,
        ctrl: flags & kCGEventFlagMaskControl != 0,
        other: flags & (kCGEventFlagMaskCommand | kCGEventFlagMaskAlternate | kCGEventFlagMaskSecondaryFn)
            != 0,
        caps: flags & kCGEventFlagMaskAlphaShift != 0,
    }
}

unsafe fn tag_and_post(proxy: CGEventTapProxy, ev: CGEventRef) {
    if ev.is_null() {
        return;
    }
    CGEventSetIntegerValueField(ev, kCGEventSourceUserData, OWN_TAG);
    CGEventTapPostEvent(proxy, ev);
    CFRelease(ev as CFTypeRef);
}

unsafe fn post_key(proxy: CGEventTapProxy, source: CGEventSourceRef, keycode: u16, units: &[u16]) {
    for down in [true, false] {
        let ev = CGEventCreateKeyboardEvent(source, keycode, down);
        if ev.is_null() {
            return;
        }
        // Clean flags: a held Shift must not turn our Backspace into Shift+Backspace.
        CGEventSetFlags(ev, kCGEventFlagMaskNonCoalesced);
        if !units.is_empty() {
            CGEventKeyboardSetUnicodeString(ev, units.len(), units.as_ptr());
        }
        tag_and_post(proxy, ev);
    }
}

unsafe fn post_outs(st: &TapState, proxy: CGEventTapProxy, original: CGEventRef, outs: &[Out]) {
    for o in outs {
        match *o {
            Out::Backspace => post_key(proxy, st.source, 51, &[]),
            // Unassigned keycode with a Unicode string, one character per event pair.
            Out::Char(c) => post_key(proxy, st.source, UNICODE_KEYCODE, c.encode_utf16(&mut [0u16; 2])),
            Out::Replay => {
                if !original.is_null() {
                    tag_and_post(proxy, CGEventCreateCopy(original));
                }
            }
        }
    }
}

/// Posts an edit. When the probe for this edit found a Safari web field
/// (Path::Replace), an edit that deletes goes out as an AX selection of the
/// old characters plus one text event (see inject.rs), using the caret and
/// text the probe already read. An unsupported selection uses the plain
/// key path. A timeout leaves the selection unknown.
unsafe fn post_edit(st: &mut TapState, proxy: CGEventTapProxy, original: CGEventRef, outs: &[Out]) {
    if let Some(w) = st.ax.web.take() {
        if let Some(r) = as_replace(outs) {
            let t = Instant::now();
            let range = web_range(w.caret, &w.before, r.delete);
            let selection = range.map(|rg| st.ax.select(&w, rg));
            if st.verbose {
                let what = match selection {
                    None => "caret too close to the start",
                    Some(Selection::TimedOut) => "selection timed out",
                    Some(Selection::Unsupported) => "selection failed, key path",
                    Some(Selection::Applied) => "selected",
                };
                eprintln!(
                    "webkit: delete {} -> {} units: {} ({} us, {} us waiting for Safari)",
                    r.delete,
                    r.text.encode_utf16().count(),
                    what,
                    t.elapsed().as_micros(),
                    st.ax.waited_us
                );
            }
            if selection == Some(Selection::Applied) {
                for p in after_select(&r) {
                    match p {
                        Post::Units(u) => post_key(proxy, st.source, UNICODE_KEYCODE, &u),
                        Post::Backspace => post_key(proxy, st.source, 51, &[]),
                        Post::Replay => post_outs(st, proxy, original, &[Out::Replay]),
                    }
                }
                return;
            }
            if matches!(selection, None | Some(Selection::TimedOut)) {
                // The range was invalid or the app may still apply the
                // selection. Extra backspaces could delete unrelated text.
                st.hook.lost_track();
                post_outs(st, proxy, original, &[Out::Replay]);
                return;
            }
        }
    }
    post_outs(st, proxy, original, outs);
}

extern "C" fn on_event(
    proxy: CGEventTapProxy,
    etype: CGEventType,
    event: CGEventRef,
    refcon: *mut c_void,
) -> CGEventRef {
    struct Inside;
    impl Drop for Inside {
        fn drop(&mut self) {
            IN_CALLBACK.with(|c| c.set(false));
        }
    }
    // Accessibility calls can run a nested event loop. Avoid taking a
    // second mutable reference to the tap while the first is in use.
    if IN_CALLBACK.with(|c| c.replace(true)) {
        return event;
    }
    let _inside = Inside;
    let st = unsafe { &mut *(refcon as *mut TapState) };
    if st.suspended || st.port.is_null() {
        return event;
    }
    if etype == kCGEventTapDisabledByTimeout || etype == kCGEventTapDisabledByUserInput {
        st.hook.forget();
        // Without the permission it stays off, which lets every key through,
        // until the watch drops it.
        if ax_trusted_no_prompt() {
            unsafe { CGEventTapEnable(st.port, true) };
            st.reenabled += 1;
            if st.verbose {
                eprintln!("tap re-enabled after {:#x} ({} times)", etype, st.reenabled);
            }
        }
        return event;
    }
    if unsafe { CGEventGetIntegerValueField(event, kCGEventSourceUserData) } == OWN_TAG {
        return event;
    }
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        handle(st, proxy, etype, event)
    }));
    match res {
        Ok(r) => r,
        Err(_) => {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| st.hook.forget()));
            event
        }
    }
}

unsafe fn handle(st: &mut TapState, proxy: CGEventTapProxy, etype: CGEventType, event: CGEventRef) -> CGEventRef {
    match etype {
        kCGEventLeftMouseDown | kCGEventRightMouseDown | kCGEventOtherMouseDown => {
            st.hook.on_mouse_down();
            st.ax.invalidate_cache();
            event
        }
        kCGEventFlagsChanged => {
            let flags = CGEventGetFlags(event);
            let app = CGEventGetIntegerValueField(event, kCGEventTargetUnixProcessID);
            // Not CGEventGetTimestamp: on Apple Silicon it counts Mach ticks, not ns.
            let ms = st.started.elapsed().as_millis() as u64;
            let secure = st.hook.active() && secure_input();
            match st.hook.on_flags_with(mods_of(flags), ms, app, secure, &mut st.ax) {
                ModEvent::Edit(outs) => {
                    post_edit(st, proxy, ptr::null_mut(), &outs);
                    st.ax.last_out = Instant::now();
                }
                ModEvent::Toggled(on) => {
                    eprintln!("vietype: {}", if on { "VI" } else { "EN" });
                    (st.on_toggle)(on);
                }
                ModEvent::Nothing => {}
            }
            st.ax.web = None;
            event
        }
        kCGEventKeyDown => {
            st.last_key = Instant::now();
            let flags = CGEventGetFlags(event);
            let keycode = CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) as u16;
            let alt_only = flags & kCGEventFlagMaskAlternate != 0
                && flags & (kCGEventFlagMaskCommand | kCGEventFlagMaskControl | kCGEventFlagMaskShift) == 0;
            if CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat) != 0 {
                // A held Option+Z toggle: no "Ω" repeats.
                if st.hook.is_toggle_key(keycode, alt_only) {
                    return ptr::null_mut();
                }
                // Backspace, Home, PageUp, ForwardDelete, End, PageDown, Arrows.
                let moves_caret = matches!(keycode, 51 | 115 | 116 | 117 | 119 | 121 | 123..=126);
                st.hook.on_autorepeat(moves_caret);
                if moves_caret {
                    st.ax.last_out = Instant::now();
                }
                return event;
            }
            let active = st.hook.active();
            let secure = active && secure_input();
            let shortcut = flags & (kCGEventFlagMaskCommand | kCGEventFlagMaskControl | kCGEventFlagMaskAlternate) != 0;
            // Modifier tracking and toggles need only the keycode. Leave
            // Unicode text untouched when the hook cannot use it.
            let key = if active && !secure && !shortcut {
                let mut buf = [0u16; 8];
                let mut len: UniCharCount = 0;
                CGEventKeyboardGetUnicodeString(event, buf.len(), &mut len, buf.as_mut_ptr());
                let key = classify(keycode, &buf[..len.min(buf.len())]);
                buf.fill(0);
                key
            } else {
                Key::Other
            };
            let k = KeyIn {
                key,
                shortcut,
                app: CGEventGetIntegerValueField(event, kCGEventTargetUnixProcessID),
                secure,
                keycode,
                alt_only,
            };
            if active && !secure {
                st.ax.note_app(k.app);
            }
            let d = st.hook.handle_key_with(k, &mut st.ax);
            st.ax.last_out = Instant::now();
            let r = match d {
                Decision::Pass => event,
                Decision::Toggled(on) => {
                    eprintln!("vietype: {} (Option+Z)", if on { "VI" } else { "EN" });
                    (st.on_toggle)(on);
                    ptr::null_mut()
                }
                Decision::Swallow(outs) => {
                    if st.verbose {
                        let filler = outs.contains(&Out::Char(crate::hook::FILLER));
                        eprintln!("edit: {} events{}", outs.len(), if filler { " (filler)" } else { "" });
                    }
                    post_edit(st, proxy, event, &outs);
                    st.ax.last_out = Instant::now();
                    ptr::null_mut()
                }
            };
            // A rejected edit leaves the probe's read unused.
            st.ax.web = None;
            r
        }
        _ => event,
    }
}

extern "C" fn on_watch(_timer: CFRunLoopTimerRef, info: *mut c_void) {
    if IN_CALLBACK.with(Cell::get) {
        return;
    }
    let st = unsafe { &mut *(info as *mut TapState) };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { watch(st) }));
}

/// Every WATCH_SECONDS: re-enable a disabled tap, re-create an invalid or
/// deaf one, drop one that has lost its permission.
unsafe fn watch(st: &mut TapState) {
    let valid = !st.port.is_null() && CFMachPortIsValid(st.port) != 0;
    let enabled = valid && CGEventTapIsEnabled(st.port);
    match port_action(st.suspended, valid, enabled, ax_trusted_no_prompt) {
        PortAction::Leave => {}
        PortAction::Enable => {
            CGEventTapEnable(st.port, true);
            st.hook.forget();
            st.reenabled += 1;
            if st.verbose {
                eprintln!("tap re-enabled by the watch ({} times)", st.reenabled);
            }
        }
        PortAction::Recreate => {
            let ok = recreate_state(st);
            eprintln!("vietype: tap port invalid: {}", if ok { "re-created" } else { "re-creation failed" });
            return;
        }
        PortAction::Suspend => {
            suspend_state(st);
            eprintln!("vietype: tap dropped: Accessibility permission is gone");
        }
    }
    if st.suspended {
        return;
    }
    if secure_input() || !st.session_active {
        st.excuse_at = Some(Instant::now());
    }
    let excused = st.excuse_at.is_some_and(|t| t.elapsed().as_secs_f64() < DEAF_EXCUSE_S);
    let system_age = CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateHIDSystemState, kCGEventKeyDown);
    let tap_age = st.last_key.elapsed().as_secs_f64();
    if st.deaf.check(st.started.elapsed().as_secs_f64(), system_age, tap_age, excused) {
        let ok = recreate_state(st);
        eprintln!(
            "vietype: tap deaf (system key {:.1} s ago, tap key {:.1} s ago, alarm {}): {}",
            system_age,
            tap_age,
            st.deaf.alarms,
            if ok { "re-created" } else { "re-creation failed, dropped" }
        );
    }
}

extern "C" fn on_warm(timer: CFRunLoopTimerRef, info: *mut c_void) {
    if IN_CALLBACK.with(Cell::get) {
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        let st = unsafe { &mut *(info as *mut TapState) };
        if st.suspended {
            unsafe { CFRunLoopTimerInvalidate(timer) };
            return;
        }
        // The first AX call into an app costs ~40 ms: pay it here, not on a key.
        // AX calls fail until the run loop has spun, so this retries until the
        // system-wide element names the focused app. While Vietnamese is off
        // there is nothing to warm (`warm` does it when it is switched on).
        let front = if st.hook.active() { st.ax.warm_up() } else { None };
        if front.is_some() || !st.hook.active() || !st.ax.enabled && !st.ax.web_edits || st.started.elapsed().as_secs() > 10 {
            if st.verbose {
                eprintln!("AX warm-up: focused app {:?} after {} ms", front, st.started.elapsed().as_millis());
            }
            unsafe { CFRunLoopTimerInvalidate(timer) };
        }
    });
}

/// Creates the session tap on the current (main) run loop and enables it;
/// the caller runs the loop. Fails, with nothing left behind, while
/// Accessibility is not granted: call again later. Once only: a second call
/// after success is a no-op.
pub fn start(hook: Hook, verbose: bool, ax: Ax, on_toggle: fn(bool)) -> Result<(), String> {
    if is_running() {
        return Ok(());
    }
    let now = Instant::now();
    let state = Box::into_raw(Box::new(TapState {
        hook,
        port: ptr::null_mut(),
        src: ptr::null_mut(),
        source: unsafe { CGEventSourceCreate(kCGEventSourceStatePrivate) },
        verbose,
        reenabled: 0,
        recreated: 0,
        suspended: false,
        started: now,
        last_key: now,
        excuse_at: None,
        session_active: true,
        deaf: DeafWatch::default(),
        ax,
        on_toggle,
    }));
    unsafe {
        let Some((port, src)) = create_port(state) else {
            let st = Box::from_raw(state);
            if !st.source.is_null() {
                CFRelease(st.source as CFTypeRef);
            }
            drop(st);
            return Err("CGEventTapCreate failed: grant Accessibility first; see --check".into());
        };
        (*state).port = port;
        (*state).src = src;
        let rl = CFRunLoopGetMain();
        // The context is copied by CFRunLoopTimerCreate; info reaches on_watch.
        let ctx = TimerContext { version: 0, info: state as *mut c_void, retain: None, release: None, copy_description: None };
        let timer = CFRunLoopTimerCreate(
            kCFAllocatorDefault,
            CFAbsoluteTimeGetCurrent() + WATCH_SECONDS,
            WATCH_SECONDS,
            0,
            0,
            on_watch,
            &ctx as *const TimerContext as *mut c_void,
        );
        CFRunLoopAddTimer(rl, timer, kCFRunLoopCommonModes);
        CFRelease(timer as CFTypeRef);
        // AX calls from this process fail until the run loop has spun (and
        // the first call into an app is slow), so warm up from a timer.
        let warm = CFRunLoopTimerCreate(
            kCFAllocatorDefault,
            CFAbsoluteTimeGetCurrent() + 0.05,
            0.2,
            0,
            0,
            on_warm,
            &ctx as *const TimerContext as *mut c_void,
        );
        CFRunLoopAddTimer(rl, warm, kCFRunLoopCommonModes);
        CFRelease(warm as CFTypeRef);
        TAP.with(|t| t.set(state));
        eprintln!("vietype: tap running");
    }
    Ok(())
}

#[repr(C)]
struct TimerContext {
    version: CFIndex,
    info: *mut c_void,
    retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<extern "C" fn(*const c_void)>,
    copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_events_forget_or_refresh() {
        use SystemAction::*;
        use SystemEvent::*;
        for e in [WillSleep, ScreenLocked, SessionResigned] {
            assert_eq!(system_action(e), Forget, "{:?}", e);
        }
        for e in [DidWake, ScreensDidWake, ScreenUnlocked, SessionActive] {
            assert_eq!(system_action(e), Refresh, "{:?}", e);
        }
    }

    #[test]
    fn nested_events_pass_through_without_borrowing_the_tap() {
        IN_CALLBACK.with(|inside| {
            inside.set(true);
            let event = ptr::dangling_mut();
            // The outer callback holds the state. A nested one cannot use it.
            assert_eq!(on_event(ptr::null_mut(), kCGEventKeyDown, event, ptr::null_mut()), event);
            assert!(inside.replace(false));
        });
    }

    #[test]
    fn a_tap_is_never_enabled_without_the_permission() {
        use PortAction::*;
        let yes = || true;
        let no = || false;
        let never = || -> bool { panic!("asked although nothing needs repair") };
        assert_eq!(port_action(false, true, true, never), Leave);
        assert_eq!(port_action(false, true, false, yes), Enable);
        assert_eq!(port_action(false, false, false, yes), Recreate);
        // macOS turned the tap off, or its port died, because the permission
        // went away: enabling it again would hold up every key.
        assert_eq!(port_action(false, true, false, no), Suspend);
        assert_eq!(port_action(false, false, false, no), Suspend);
        // Dropped on purpose: only app.rs brings it back.
        assert_eq!(port_action(true, false, false, never), Leave);
    }

    #[test]
    fn suspending_lets_go_of_the_port_and_the_watch_leaves_it() {
        // A plain Mach port stands in for the tap's: no event tap is made.
        extern "C" {
            fn CFMachPortCreate(
                allocator: CFAllocatorRef,
                callout: *const c_void,
                context: *const c_void,
                should_free: *mut Boolean,
            ) -> CFMachPortRef;
        }
        fn toggled(_: bool) {}
        let now = Instant::now();
        let mut st = TapState {
            hook: Hook::new(vietype::engine::InputMethod::Telex, None),
            port: unsafe { CFMachPortCreate(kCFAllocatorDefault, ptr::null(), ptr::null(), ptr::null_mut()) },
            src: ptr::null_mut(),
            source: ptr::null_mut(),
            verbose: false,
            reenabled: 0,
            recreated: 0,
            suspended: false,
            started: now,
            last_key: now,
            excuse_at: None,
            session_active: true,
            deaf: DeafWatch::default(),
            ax: Ax::new(false, false, false, 0.03),
            on_toggle: toggled,
        };
        let port = st.port;
        assert!(!port.is_null());
        unsafe {
            CFRetain(port as CFTypeRef); // to look at it afterwards
            st.src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, port, 0);
            suspend_state(&mut st);
            assert!(st.suspended && st.port.is_null() && st.src.is_null());
            assert_eq!(CFMachPortIsValid(port), 0, "the port is dead, so macOS drops the tap");
            CFRelease(port as CFTypeRef);
            // Neither a second report nor the watch touches it again.
            suspend_state(&mut st);
            watch(&mut st);
        }
        assert!(st.suspended && st.port.is_null());
        assert_eq!((st.reenabled, st.recreated, st.deaf.alarms), (0, 0, 0));
    }

    #[test]
    fn deaf_watch_recreates_with_backoff() {
        let mut w = DeafWatch::default();
        // Healthy: the tap saw the last key too (or saw it later).
        assert!(!w.check(0.0, 1.0, 1.0, false));
        assert!(!w.check(1.0, 1.0, 2.9, false));
        // Nothing typed for a while: not deaf, whatever the tap saw.
        assert!(!w.check(2.0, 60.0, 600.0, false));
        // The system saw a key 1 s ago, the tap 10 s ago: deaf.
        assert!(w.check(3.0, 1.0, 10.0, false));
        assert_eq!(w.alarms, 1);
        // Still deaf right after: wait DEAF_BACKOFF_S before the next try.
        assert!(!w.check(4.0, 1.0, 11.0, false));
        assert!(w.check(13.5, 1.0, 20.0, false));
        assert_eq!(w.alarms, 2);
        assert!(!w.check(30.0, 1.0, 30.0, false), "second wait is 20 s");
        assert!(w.check(34.0, 1.0, 30.0, false));
        // Secure Input (or another session) hides keys from every tap: excused.
        let mut w = DeafWatch::default();
        assert!(!w.check(0.0, 1.0, 100.0, true));
        assert_eq!(w.alarms, 0);
        // Keys arrive again: the backoff starts over.
        let mut w = DeafWatch::default();
        assert!(w.check(0.0, 1.0, 10.0, false));
        assert!(!w.check(1.0, 0.5, 0.5, false));
        assert_eq!(w.alarms, 0);
        assert!(!w.check(2.0, 1.0, 10.0, false), "backoff time still counts");
        assert!(w.check(10.5, 1.0, 10.0, false));
        assert_eq!(w.alarms, 1);
        // The backoff never exceeds DEAF_BACKOFF_MAX_S.
        let mut w = DeafWatch::default();
        let mut t = 0.0;
        for _ in 0..12 {
            assert!(w.check(t, 1.0, 1000.0, false));
            t += DEAF_BACKOFF_MAX_S;
        }
    }

    #[test]
    fn unicode_keycode_does_not_collide_with_a() {
        // Keycode 0 is kVK_ANSI_A; rolling over from 'a' into a tone/modifier key
        // drops a synthetic keyDown that reuses keycode 0.
        const {
            assert!(UNICODE_KEYCODE != 0);
            assert!(UNICODE_KEYCODE < 0x7F);
        }
    }

    #[test]
    fn window_pause_bitmask_tracks_independent_windows() {
        assert!(!is_window_paused());
        set_window_paused(PAUSE_SHORTCUTS, true);
        assert!(is_window_paused());
        set_window_paused(PAUSE_ENGLISH_WORDS, true);
        assert!(is_window_paused());
        set_window_paused(PAUSE_SHORTCUTS, false);
        assert!(is_window_paused(), "second window still holds pause");
        set_window_paused(PAUSE_ENGLISH_WORDS, false);
        assert!(!is_window_paused());
    }
}
