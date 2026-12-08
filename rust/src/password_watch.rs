// Tells the keyboard hook whether the keyboard focus is in a password field that is not a
// Win32 control: a web page in Chrome, Edge or Firefox, an Electron or WPF app, a Windows
// Security prompt. Asks Windows UI Automation one yes-or-no question (UIA_IsPasswordPropertyId)
// on a worker MTA thread. Never asks for text, name or value.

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
        let known = self.answered_gen == self.focus_gen;
        let early = known && !self.password && self.asked_at - self.moved_at < SETTLE_MS;
        let old = known && now - self.asked_at >= FRESH_MS;
        if !known || early || old {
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

struct Shared {
    state: PasswordState,
    stop: bool,
    started: bool,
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
        }
    }

    pub fn is_password(&self) -> bool {
        let (lock, cv) = &*self.sync;
        let mut g = match lock.lock() {
            Ok(g) => g,
            Err(_) => return false,
        };
        if g.stop {
            return false;
        }
        let want = g.state.key_needs_question(self.now_ms());
        if want != 0 {
            if !g.started {
                g.started = true;
                let sync_clone = self.sync.clone();
                let origin = self.origin;
                let probe = self.probe.clone();
                if let Ok(handle) = thread::Builder::new()
                    .name("vietype password watch".to_string())
                    .spawn(move || worker_run(sync_clone, origin, probe))
                {
                    if let Ok(mut w) = self.worker.lock() {
                        *w = Some(handle);
                    }
                }
            }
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
                        Err(_) => return false,
                    }
                }
                if !g.state.handled(want) {
                    g.state.wait_timed_out();
                }
            }
        }
        g.state.verdict()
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
        let (ask, gen) = {
            let mut g = match lock.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            while !g.state.has_question() && !g.stop {
                g = match cv.wait(g) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if g.stop {
                return;
            }
            g.state.take_question()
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
        let end = origin.elapsed().as_millis() as i64;

        if let Ok(mut g) = lock.lock() {
            g.state.answer(ask, gen, answer, start, end);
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

    fn ask(&mut self) -> i32 {
        use std::ffi::c_void;

        #[repr(C)]
        struct Guid {
            d1: u32,
            d2: u16,
            d3: u16,
            d4: [u8; 8],
        }

        // 24 bytes on x64
        #[repr(C)]
        struct Variant {
            vt: u16,
            r1: u16,
            r2: u16,
            r3: u16,
            val: i64,
            pad: i64,
        }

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
        #[link(name = "oleaut32")]
        extern "system" {
            fn VariantClear(pvarg: *mut Variant) -> i32;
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

        unsafe {
            if self.uia.is_null() {
                let mut p: *mut c_void = std::ptr::null_mut();
                let hr = CoCreateInstance(
                    &CLSID_CUIAUTOMATION,
                    std::ptr::null_mut(),
                    Self::CLSCTX_INPROC_SERVER,
                    &IID_IUIAUTOMATION,
                    &mut p,
                );
                if hr < 0 || p.is_null() {
                    return -1;
                }
                self.uia = p;
            }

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
            let mut var = Variant {
                vt: 0,
                r1: 0,
                r2: 0,
                r3: 0,
                val: 0,
                pad: 0,
            };
            let hr2 = get_prop(elem, Self::UIA_IS_PASSWORD_PROPERTY_ID, &mut var);
            Self::release_com(elem);

            if hr2 != 0 {
                let _ = VariantClear(&mut var);
                return -1;
            }
            let is_pw = var.vt == Self::VT_BOOL && (var.val as i16) != 0;
            let _ = VariantClear(&mut var);
            if is_pw { 1 } else { 0 }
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
