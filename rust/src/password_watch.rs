// Tells the keyboard hook whether the keyboard focus is in a password field that is not a
// Win32 control: a web page in Chrome, Edge or Firefox, an Electron or WPF app, a Windows
// Security prompt. The MTA worker asks UI Automation about password protection and,
// for non-password Chromium fields, IAccessible2 about size. It never asks for text,
// a name or a field value.

use crate::features::BoxSize;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const WAIT_MS: i64 = 40;
pub const FRESH_MS: i64 = 300;
pub const SETTLE_MS: i64 = 250;

// Pure decision model with no thread, no clock and no call to Windows.
pub struct PasswordState {
    focus_gen: i32,
    asks: i32,
    handled_ask: i32,
    answered_gen: i32,
    answered_ask: i32,
    asked_at: i64,
    moved_at: i64,
    password: bool,
    last_slow: bool,
}

impl Default for PasswordState {
    fn default() -> Self {
        Self::new()
    }
}

impl PasswordState {
    pub fn new() -> Self {
        Self {
            focus_gen: 0,
            asks: 0,
            handled_ask: 0,
            answered_gen: -1,
            answered_ask: 0,
            asked_at: 0,
            moved_at: -SETTLE_MS,
            password: false,
            last_slow: false,
        }
    }

    pub fn focus_moved(&mut self, now: i64) {
        self.focus_gen += 1;
        self.moved_at = now;
    }

    pub fn key_needs_question(&mut self, now: i64) -> i32 {
        self.question(now, false)
    }

    fn question(&mut self, now: i64, refresh_size: bool) -> i32 {
        let known = self.answered_gen == self.focus_gen;
        let early = known && !self.password && self.asked_at - self.moved_at < SETTLE_MS;
        let old = known && now - self.asked_at >= FRESH_MS;
        if !known || early || old || refresh_size {
            self.asks += 1;
            return self.asks;
        }
        0
    }

    pub fn waits_for_answers(&self) -> bool {
        !self.last_slow
    }

    pub fn handled(&self, ask: i32) -> bool {
        self.handled_ask >= ask
    }

    pub fn wait_timed_out(&mut self) {
        self.last_slow = true;
    }

    pub fn verdict(&self) -> bool {
        self.answered_gen == self.focus_gen && self.password
    }

    pub fn has_question(&self) -> bool {
        self.handled_ask != self.asks
    }

    pub fn take_question(&self) -> (i32, i32) {
        (self.asks, self.focus_gen)
    }

    pub fn answer(&mut self, ask: i32, gen: i32, answer: i32, asked_at_ms: i64, now: i64) {
        self.handled_ask = ask;
        self.last_slow = now - asked_at_ms > WAIT_MS;
        if gen == self.focus_gen && answer >= 0 {
            self.password = answer == 1;
            self.answered_gen = gen;
            self.answered_ask = ask;
            self.asked_at = asked_at_ms;
        }
    }
}

// Only the Windows accessibility provider can supply a measurement.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BrowserSize {
    Unknown,
    Unrestricted,
    Limited(BoxSize),
}

struct Shared {
    state: PasswordState,
    prime: usize,
    browser: usize,
    size: BrowserSize,
    size_ask: i32,
    misses: u8,
    stop: bool,
    started: bool,
}

impl Shared {
    fn reset_size(&mut self, browser: usize) {
        self.browser = browser;
        self.size = BrowserSize::Unknown;
        self.size_ask = 0;
        self.misses = 0;
    }

    fn question(&mut self, browser: usize, now: i64) -> i32 {
        if self.browser != browser {
            self.reset_size(browser);
        }
        // A new Chromium window can initially expose only its frame. Retry
        // briefly, then use the normal cache interval for unsupported hosts.
        let refresh = browser != 0
            && !self.state.verdict()
            && match self.size {
                BrowserSize::Unknown => self.misses < 3,
                BrowserSize::Unrestricted => false,
                BrowserSize::Limited(_) => true,
            };
        self.state.question(now, refresh)
    }

    fn record_size(&mut self, ask: i32, gen: i32, browser: usize, size: Option<BrowserSize>) {
        if gen != self.state.focus_gen || browser != self.browser {
            return;
        }
        if let Some(size) = size {
            self.size = size;
            self.size_ask = ask;
            self.misses = 0;
        } else {
            if self.size == BrowserSize::Unrestricted {
                self.size = BrowserSize::Unknown;
            }
            self.misses = self.misses.saturating_add(1);
        }
    }

    fn result(&self, ask: i32, protect: bool, word: usize) -> Option<BrowserSize> {
        if protect && self.state.verdict() {
            return None;
        }
        if let BrowserSize::Limited(field) = self.size {
            if self.size_ask != ask {
                // Keep an in-flight word through a slow reply. Its length
                // is a lower bound, independent of the previous measurement.
                // Never reuse a stale selection or start editing a new word
                // without knowing whether the field had room for it.
                return (word != 0).then_some(BrowserSize::Limited(BoxSize {
                    limit: field.limit,
                    len: (word as i64).min(field.limit),
                    selected: 0,
                }));
            }
        }
        Some(self.size)
    }
}

type ProbeFn = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct PasswordWatch {
    origin: Instant,
    sync: Arc<(Mutex<Shared>, Condvar)>,
    probe: Option<ProbeFn>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Default for PasswordWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl PasswordWatch {
    pub fn new() -> Self {
        Self::with_probe(None)
    }

    pub fn with_probe(probe: Option<ProbeFn>) -> Self {
        Self {
            origin: Instant::now(),
            sync: Arc::new((
                Mutex::new(Shared {
                    state: PasswordState::new(),
                    prime: 0,
                    browser: 0,
                    size: BrowserSize::Unknown,
                    size_ask: 0,
                    misses: 0,
                    stop: false,
                    started: false,
                }),
                Condvar::new(),
            )),
            probe,
            worker: Mutex::new(None),
        }
    }

    fn now_ms(&self) -> i64 {
        self.origin.elapsed().as_millis() as i64
    }

    pub fn focus_moved(&self) {
        let (lock, _) = &*self.sync;
        if let Ok(mut g) = lock.lock() {
            g.state.focus_moved(self.now_ms());
            g.reset_size(0);
        }
    }

    fn start(&self, g: &mut Shared) -> Option<()> {
        if !g.started {
            let sync = self.sync.clone();
            let origin = self.origin;
            let probe = self.probe.clone();
            let handle = thread::Builder::new()
                .name("vietype password watch".to_string())
                .spawn(move || worker_run(sync, origin, probe))
                .ok()?;
            g.started = true;
            if let Ok(mut w) = self.worker.lock() {
                *w = Some(handle);
            }
        }
        Some(())
    }

    // Ask Chromium to make its accessibility tree available before the
    // first word. Do not wait or cache any field information on activation.
    #[cfg(windows)]
    pub(crate) fn prime_browser(&self, window: usize) {
        let (lock, cv) = &*self.sync;
        if let Ok(mut g) = lock.lock() {
            if !g.stop && self.start(&mut g).is_some() {
                g.prime = window;
                cv.notify_all();
            }
        }
    }

    pub fn is_password(&self) -> bool {
        self.field(0, true, 0).is_none()
    }

    // None tells the hook to pass the key through untouched.
    pub(crate) fn field(&self, browser: usize, protect: bool, word: usize) -> Option<BrowserSize> {
        let (lock, cv) = &*self.sync;
        let mut g = match lock.lock() {
            Ok(g) => g,
            Err(_) => return None,
        };
        if g.stop {
            return None;
        }
        let want = g.question(browser, self.now_ms());
        if want != 0 {
            // Let this key pass untouched if the worker cannot start.
            self.start(&mut g)?;
            g.prime = 0;
            cv.notify_all();
            if g.state.waits_for_answers() {
                let until = self.now_ms() + WAIT_MS;
                while !g.state.handled(want) {
                    let left = until - self.now_ms();
                    if left <= 0 {
                        break;
                    }
                    let res = cv.wait_timeout(g, Duration::from_millis(left as u64));
                    match res {
                        Ok((guard, _)) => g = guard,
                        Err(_) => return None,
                    }
                }
                if !g.state.handled(want) {
                    g.state.wait_timed_out();
                }
            }
        }
        g.result(want, protect, word)
    }

    pub fn dispose(&self) {
        let (lock, cv) = &*self.sync;
        if let Ok(mut g) = lock.lock() {
            g.stop = true;
            cv.notify_all();
        }
    }
}

impl Drop for PasswordWatch {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn worker_run(sync: Arc<(Mutex<Shared>, Condvar)>, origin: Instant, probe: Option<ProbeFn>) {
    #[cfg(windows)]
    let mut uia = UiaClient::new();

    let (lock, cv) = &*sync;
    loop {
        let ((ask, gen), browser) = {
            let mut g = match lock.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            while !g.state.has_question() && g.prime == 0 && !g.stop {
                g = match cv.wait(g) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if g.stop {
                return;
            }
            #[cfg(windows)]
            if !g.state.has_question() {
                let window = std::mem::take(&mut g.prime);
                drop(g);
                let window = window as crate::win32::HWND;
                if unsafe { crate::win32::GetForegroundWindow() } == window {
                    // Activate both providers. The first GetFocusedElement
                    // can take most of a key's wait budget on a new process.
                    crate::browser_field::prime(window);
                    let _ = uia.ask();
                }
                continue;
            }
            (g.state.take_question(), g.browser)
        };

        let start = origin.elapsed().as_millis() as i64;
        let answer = if let Some(ref p) = probe {
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p())) {
                Ok(true) => 1,
                Ok(false) => 0,
                Err(_) => -1,
            }
        } else {
            #[cfg(windows)]
            {
                uia.ask()
            }
            #[cfg(not(windows))]
            {
                -1
            }
        };
        let size = if browser != 0 && answer == 0 {
            #[cfg(windows)]
            {
                crate::browser_field::measure(browser as crate::win32::HWND)
            }
            #[cfg(not(windows))]
            {
                None
            }
        } else if answer == 1 {
            // A password verdict can supersede an old, capped field even if
            // the browser moved focus without a key or mouse event.
            Some(BrowserSize::Unknown)
        } else {
            None
        };
        let end = origin.elapsed().as_millis() as i64;

        if let Ok(mut g) = lock.lock() {
            g.state.answer(ask, gen, answer, start, end);
            g.record_size(ask, gen, browser, size);
            cv.notify_all();
        }
    }
}

#[cfg(windows)]
struct UiaClient {
    com_init: bool,
    uia: *mut std::ffi::c_void,
}

#[cfg(windows)]
impl UiaClient {
    const UIA_IS_PASSWORD_PROPERTY_ID: i32 = 30019;
    const COINIT_MULTITHREADED: u32 = 0;
    const CLSCTX_INPROC_SERVER: u32 = 1;
    const VT_BOOL: u16 = 11;

    fn new() -> Self {
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(reserved: *mut std::ffi::c_void, coinit: u32) -> i32;
        }
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), Self::COINIT_MULTITHREADED) };
        Self {
            com_init: hr >= 0,
            uia: std::ptr::null_mut(),
        }
    }

    fn release_com(ptr: *mut std::ffi::c_void) {
        if ptr.is_null() {
            return;
        }
        unsafe {
            let vtbl = *(ptr as *const *const usize);
            let release: extern "system" fn(*mut std::ffi::c_void) -> u32 =
                std::mem::transmute(*vtbl.add(2));
            release(ptr);
        }
    }

    fn connect(&mut self) -> bool {
        use crate::win32::GUID as Guid;
        use std::ffi::c_void;

        #[link(name = "ole32")]
        extern "system" {
            fn CoCreateInstance(
                rclsid: *const Guid,
                outer: *mut c_void,
                ctx: u32,
                riid: *const Guid,
                ppv: *mut *mut c_void,
            ) -> i32;
        }

        const CLSID_CUIAUTOMATION: Guid = Guid {
            d1: 0xff48dba4,
            d2: 0x60ef,
            d3: 0x4201,
            d4: [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e],
        };
        const IID_IUIAUTOMATION: Guid = Guid {
            d1: 0x30cbe57d,
            d2: 0xd9d0,
            d3: 0x452a,
            d4: [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee],
        };

        if self.uia.is_null() {
            let mut p: *mut c_void = std::ptr::null_mut();
            let hr = unsafe {
                CoCreateInstance(
                    &CLSID_CUIAUTOMATION,
                    std::ptr::null_mut(),
                    Self::CLSCTX_INPROC_SERVER,
                    &IID_IUIAUTOMATION,
                    &mut p,
                )
            };
            if hr < 0 || p.is_null() {
                return false;
            }
            self.uia = p;
        }
        true
    }

    fn ask(&mut self) -> i32 {
        use crate::win32::Variant;
        use std::ffi::c_void;

        if !self.connect() {
            return -1;
        }
        unsafe {
            let vtbl = *(self.uia as *const *const usize);
            // IUIAutomation::GetFocusedElement is at vtable slot 8
            let get_focused: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(*vtbl.add(8));
            let mut elem: *mut c_void = std::ptr::null_mut();
            let hr = get_focused(self.uia, &mut elem);
            if hr != 0 || elem.is_null() {
                if hr < 0 {
                    Self::release_com(self.uia);
                    self.uia = std::ptr::null_mut();
                }
                return -1;
            }

            let elem_vtbl = *(elem as *const *const usize);
            // IUIAutomationElement::GetCurrentPropertyValue is at vtable slot 10
            let get_prop: extern "system" fn(*mut c_void, i32, *mut Variant) -> i32 =
                std::mem::transmute(*elem_vtbl.add(10));
            let mut var = Variant::default();
            let hr2 = get_prop(elem, Self::UIA_IS_PASSWORD_PROPERTY_ID, &mut var);
            Self::release_com(elem);

            if hr2 != 0 {
                return -1;
            }
            // A provider may return a sentinel for an unsupported property.
            // Only a definite answer can replace a prior password verdict.
            if var.kind == Self::VT_BOOL {
                i32::from((var.data[0] as i16) != 0)
            } else {
                -1
            }
        }
    }
}

#[cfg(windows)]
impl Drop for UiaClient {
    fn drop(&mut self) {
        Self::release_com(self.uia);
        self.uia = std::ptr::null_mut();
        if self.com_init {
            #[link(name = "ole32")]
            extern "system" {
                fn CoUninitialize();
            }
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod field_tests {
    use super::*;

    const FULL: BrowserSize = BrowserSize::Limited(BoxSize {
        limit: 3,
        len: 3,
        selected: 0,
    });

    #[test]
    fn late_measurement_retains_only_the_limit_until_focus_changes() {
        let watch = PasswordWatch::new();
        let mut g = watch.sync.0.lock().unwrap();
        let first = g.question(1, 10);
        g.state.answer(first, 0, 0, 10, 12);
        let partial = BrowserSize::Limited(BoxSize {
            limit: 3,
            len: 2,
            selected: 1,
        });
        g.record_size(first, 0, 1, Some(partial));
        assert_eq!(g.result(first, true, 0), Some(partial));

        let next = g.question(1, 13);
        assert!(next > first);
        assert_eq!(g.result(next, true, 0), None);
        g.record_size(next, 0, 1, None);
        assert_eq!(g.result(next, false, 0), None);
        assert_eq!(
            g.result(next, true, 1),
            Some(BrowserSize::Limited(BoxSize {
                limit: 3,
                len: 1,
                selected: 0,
            }))
        );
        assert_eq!(g.result(next, true, 3), Some(FULL));

        g.state.focus_moved(14);
        g.reset_size(0);
        let new = g.question(1, 300);
        g.record_size(next, 0, 1, Some(FULL));
        assert_eq!(g.result(new, true, 3), Some(BrowserSize::Unknown));
        g.state.answer(new, 1, 1, 300, 301);
        assert_eq!(g.result(new, true, 3), None);
        assert_eq!(g.question(1, 302), 0);
    }

    #[test]
    fn retry_missing_browser_metadata_then_cache_unrestricted_fields() {
        let watch = PasswordWatch::new();
        let mut g = watch.sync.0.lock().unwrap();
        for now in 0..3 {
            let ask = g.question(1, now);
            assert_ne!(ask, 0);
            g.state.answer(ask, 0, 0, now, now);
            g.record_size(ask, 0, 1, None);
            assert_eq!(g.result(ask, true, 1), Some(BrowserSize::Unknown));
        }
        assert_eq!(g.question(1, 4), 0);
        let ask = g.question(1, FRESH_MS + 2);
        assert_ne!(ask, 0);
        g.state.answer(ask, 0, 0, FRESH_MS + 2, FRESH_MS + 3);
        g.record_size(ask, 0, 1, Some(BrowserSize::Unrestricted));
        assert_eq!(g.question(1, FRESH_MS + 4), 0);
        assert_eq!(g.result(0, true, 0), Some(BrowserSize::Unrestricted));
        assert_ne!(g.question(2, FRESH_MS + 5), 0);
    }
}
