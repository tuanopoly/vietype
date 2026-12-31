// Watches key presses with a low-level keyboard hook and passes them to Composer.
// Only the current word, the last word and a running English/Vietnamese score are kept in memory.
// Dropped at every mouse click, arrow key, shortcut or window change.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::composer::{Composer, Edit};
use crate::crash_report::{self, ErrorInfo};
use crate::engine::InputMethod;
use crate::features::{self, BoxSize, FlipKeyMode, HookWatch, ShortcutMap, ToggleHotkey, WordList};
use crate::lang_model::LangModel;
use crate::password_watch::{BrowserSize, PasswordWatch};
use crate::win32::{self, HHOOK, HKL, HWND, INPUT, KBDLLHOOKSTRUCT, LPARAM, LRESULT, WPARAM};

const OWN_TAG: usize = 0x5654_5950;
const FILLER: u16 = 0x202F; // narrow no-break space
const DOUBLE_TAP_MS: u32 = 400;
const ASK_BOX_MS: u32 = 15;
const CATCH_UP_MS: u32 = 50;
const GLANCE_MS: u32 = 2;

const NORMAL_CONTROL: i32 = 0;
const WIN32_PASSWORD: i32 = 1;
const DRAWS_OWN_CONTROLS: i32 = 2;
const UNKNOWN_FOCUS: i32 = 3;

// Global atomic hook handles so Crash::fatal can unhook from any thread safely.
static GLOBAL_KEY_HOOK: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static GLOBAL_MOUSE_HOOK: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
static GLOBAL_CLOSED: AtomicBool = AtomicBool::new(false);
static LAST_KEY_TICK: AtomicI32 = AtomicI32::new(0);
static LAST_MOUSE_TICK: AtomicI32 = AtomicI32::new(0);

thread_local! {
    static ACTIVE_HOOK: Cell<*mut KeyboardHook> = const { Cell::new(std::ptr::null_mut()) };
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
}

struct HookGuard;

impl HookGuard {
    #[inline]
    fn enter() -> Option<Self> {
        IN_HOOK.with(|flag| {
            if flag.get() {
                None
            } else {
                flag.set(true);
                Some(Self)
            }
        })
    }
}

impl Drop for HookGuard {
    #[inline]
    fn drop(&mut self) {
        IN_HOOK.with(|flag| flag.set(false));
    }
}

pub fn unhook_global() {
    GLOBAL_CLOSED.store(true, Ordering::SeqCst);
    let key = GLOBAL_KEY_HOOK.swap(std::ptr::null_mut(), Ordering::SeqCst);
    let mouse = GLOBAL_MOUSE_HOOK.swap(std::ptr::null_mut(), Ordering::SeqCst);
    unsafe {
        if !key.is_null() {
            win32::UnhookWindowsHookEx(key);
        }
        if !mouse.is_null() {
            win32::UnhookWindowsHookEx(mouse);
        }
    }
}

pub struct KeyboardHook {
    pub enabled: bool,
    pub paused: bool,
    pub flip_mode: FlipKeyMode,
    pub toggle_hotkey: ToggleHotkey,
    pub shortcuts_in_english: bool,
    pub password_check: bool,
    pub composer: Composer,

    key_hook: HHOOK,
    mouse_hook: HHOOK,
    last_window: HWND,
    last_key_event: Option<u32>,
    watch: PasswordWatch,
    last_focus: HWND,
    last_focus_top: HWND,
    last_control: HWND,
    focus_is_edit: bool,
    focus_draws_own: bool,
    focus_chromium: bool,
    browser_size: BrowserSize,
    focus_adobe: bool,
    focus_by_message: bool,
    focus_thread: u32,
    focus_limit: i64,

    ctrl_down: bool,
    shift_down: bool,
    combo_armed: bool,
    combo_dirty: bool,
    shift_tap_clean: bool,
    last_shift_tap: u32,
    ctrl_tap_clean: bool,
    last_ctrl_tap: u32,
    alt_z_down: bool,

    input_buf: Vec<INPUT>,
    key_state: [u8; 256],
    key_chars: [u16; 8],
    dead_key: bool,
    modifier_seen: bool,
    modifier_at: Instant,
    waited_out: bool,
    cls_buf: [u16; 128],

    check: HookWatch,
    pub reinstalls: i32,
    pub removed: i32,
    pub broken: bool,

    toggle_window: HWND,
    toggle_message: u32,
    error_window: HWND,
    error_message: u32,
    hook_error: Option<ErrorInfo>,
}

impl Default for KeyboardHook {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyboardHook {
    pub fn new() -> Self {
        GLOBAL_CLOSED.store(false, Ordering::SeqCst);
        let mut composer = Composer::new();
        composer.shortcuts = Some(features::default_shortcuts());
        Self {
            enabled: true,
            paused: false,
            flip_mode: FlipKeyMode::DoubleShift,
            toggle_hotkey: ToggleHotkey::CtrlShift,
            shortcuts_in_english: false,
            password_check: true,
            composer,

            key_hook: std::ptr::null_mut(),
            mouse_hook: std::ptr::null_mut(),
            last_window: std::ptr::null_mut(),
            last_key_event: None,
            watch: PasswordWatch::new(),
            last_focus: std::ptr::null_mut(),
            last_focus_top: std::ptr::null_mut(),
            last_control: std::ptr::null_mut(),
            focus_is_edit: false,
            focus_draws_own: false,
            focus_chromium: false,
            browser_size: BrowserSize::Unrestricted,
            focus_adobe: false,
            focus_by_message: false,
            focus_thread: 0,
            focus_limit: 0,

            ctrl_down: false,
            shift_down: false,
            combo_armed: false,
            combo_dirty: false,
            shift_tap_clean: false,
            last_shift_tap: 0,
            ctrl_tap_clean: false,
            last_ctrl_tap: 0,
            alt_z_down: false,

            input_buf: Vec::with_capacity(64),
            key_state: [0; 256],
            key_chars: [0; 8],
            dead_key: false,
            modifier_seen: false,
            modifier_at: Instant::now(),
            waited_out: false,
            cls_buf: [0; 128],

            check: HookWatch::new(),
            reinstalls: 0,
            removed: 0,
            broken: false,

            toggle_window: std::ptr::null_mut(),
            toggle_message: 0,
            error_window: std::ptr::null_mut(),
            error_message: 0,
            hook_error: None,
        }
    }

    pub fn method(&self) -> InputMethod {
        self.composer.method
    }

    pub fn set_method(&mut self, m: InputMethod) {
        self.composer.method = m;
    }

    pub fn new_style(&self) -> bool {
        self.composer.new_style
    }

    pub fn set_new_style(&mut self, v: bool) {
        self.composer.new_style = v;
    }

    pub fn auto_detect(&self) -> bool {
        self.composer.auto_detect
    }

    pub fn set_auto_detect(&mut self, v: bool) {
        self.composer.auto_detect = v;
    }

    pub fn shortcuts_enabled(&self) -> bool {
        self.composer.shortcuts_enabled
    }

    pub fn set_shortcuts_enabled(&mut self, v: bool) {
        self.composer.shortcuts_enabled = v;
    }

    pub fn set_shortcuts(&mut self, map: ShortcutMap) {
        self.composer.shortcuts = Some(map);
    }

    pub fn set_model(&mut self, model: Option<Arc<LangModel>>) {
        self.composer.model = model;
    }

    pub fn set_always_english(&mut self, words: WordList) {
        self.composer.always_english = if words.is_empty() { None } else { Some(words) };
    }

    pub fn set_toggle_target(&mut self, window: HWND, message: u32) {
        self.toggle_window = window;
        self.toggle_message = message;
    }

    pub fn report_errors_to(&mut self, window: HWND, message: u32) {
        self.error_window = window;
        self.error_message = message;
    }

    pub fn hook_error(&self) -> Option<&ErrorInfo> {
        self.hook_error.as_ref()
    }

    fn note_hook_error(&mut self, err: ErrorInfo) {
        if self.hook_error.is_some() {
            return;
        }
        self.hook_error = Some(err);
        if !self.error_window.is_null() {
            unsafe {
                win32::PostMessageW(self.error_window, self.error_message, 0, 1);
            }
        }
    }

    pub fn install(&mut self) -> Result<(), u32> {
        if !self.key_hook.is_null() {
            return Ok(());
        }
        unsafe {
            let module = win32::GetModuleHandleW(std::ptr::null());
            let kh = win32::SetWindowsHookExW(win32::WH_KEYBOARD_LL, on_key_proc, module, 0);
            if kh.is_null() {
                return Err(win32::GetLastError());
            }
            let mh = win32::SetWindowsHookExW(win32::WH_MOUSE_LL, on_mouse_proc, module, 0);
            ACTIVE_HOOK.with(|c| c.set(self as *mut KeyboardHook));
            self.key_hook = kh;
            self.mouse_hook = mh;
            GLOBAL_KEY_HOOK.store(kh, Ordering::SeqCst);
            GLOBAL_MOUSE_HOOK.store(mh, Ordering::SeqCst);
            let now = win32::GetTickCount() as i32;
            LAST_KEY_TICK.store(now, Ordering::Relaxed);
            LAST_MOUSE_TICK.store(now, Ordering::Relaxed);
            self.check.started(now);
        }
        Ok(())
    }

    pub fn check(&mut self) -> i32 {
        if GLOBAL_CLOSED.load(Ordering::SeqCst) || self.key_hook.is_null() {
            return HookWatch::NONE;
        }
        let now = unsafe { win32::GetTickCount() as i32 };
        let last_key_tick = LAST_KEY_TICK.load(Ordering::Relaxed);
        let last_mouse_tick = LAST_MOUSE_TICK.load(Ordering::Relaxed);
        let seen = if last_key_tick.wrapping_sub(last_mouse_tick) > 0 {
            last_key_tick
        } else {
            last_mouse_tick
        };
        let mut info = win32::LASTINPUTINFO { cbSize: 8, dwTime: 0 };
        let known = unsafe { win32::GetLastInputInfo(&mut info) } != 0;
        let input = if known { info.dwTime as i32 } else { seen };
        let mut why = self.check.tick(now, input, last_key_tick, last_mouse_tick);
        if why == HookWatch::NONE && self.broken {
            why = HookWatch::UNSEEN;
        }
        if why != HookWatch::NONE {
            // A late timer alone doesn't mean a key was lost. Require an
            // exact match with the input timestamp (not our processing time)
            // before keeping a word through a stall.
            let uncertain = why == HookWatch::STALLED
                && (!known || self.last_key_event != Some(info.dwTime));
            self.reinstall(now, why, uncertain || input.wrapping_sub(seen) > 0);
        }
        why
    }

    fn reinstall(&mut self, now: i32, why: i32, unseen: bool) {
        unsafe {
            let module = win32::GetModuleHandleW(std::ptr::null());
            let mut gone = false;
            let key = win32::SetWindowsHookExW(win32::WH_KEYBOARD_LL, on_key_proc, module, 0);
            if !key.is_null() {
                if win32::UnhookWindowsHookEx(self.key_hook) == 0 {
                    gone = true;
                }
                self.key_hook = key;
                GLOBAL_KEY_HOOK.store(key, Ordering::SeqCst);
                self.broken = false;
            } else if why != HookWatch::REFRESH {
                self.broken = true;
            }
            let mouse = win32::SetWindowsHookExW(win32::WH_MOUSE_LL, on_mouse_proc, module, 0);
            if !mouse.is_null() {
                if !self.mouse_hook.is_null() && win32::UnhookWindowsHookEx(self.mouse_hook) == 0 {
                    gone = true;
                }
                self.mouse_hook = mouse;
                GLOBAL_MOUSE_HOOK.store(mouse, Ordering::SeqCst);
            }
            if key.is_null() {
                return;
            }
            LAST_KEY_TICK.store(now, Ordering::Relaxed);
            LAST_MOUSE_TICK.store(now, Ordering::Relaxed);
            self.check.installed(now, why, gone);
            self.reinstalls += 1;
            if gone {
                self.removed += 1;
            }
            let forget = HookWatch::forget(why, gone, unseen);
            if forget {
                self.reset();
            }
            if forget || why == HookWatch::STALLED {
                self.ctrl_down = false;
                self.shift_down = false;
                self.combo_armed = false;
                self.combo_dirty = false;
                self.shift_tap_clean = false;
                self.ctrl_tap_clean = false;
                self.alt_z_down = false;
                self.dead_key = false;
                self.modifier_seen = true;
                self.modifier_at = Instant::now();
            }
            if GLOBAL_CLOSED.load(Ordering::SeqCst) {
                self.unhook();
            }
        }
    }

    pub fn reset(&mut self) {
        self.clear_word();
        self.watch.focus_moved();
    }

    pub fn foreground_changed(&mut self, foreground: HWND) {
        if foreground != self.last_window {
            self.reset();
            self.dead_key = false;
            self.last_window = foreground;
            if self.enabled && !self.paused && !foreground.is_null()
                && self.class_name(foreground).starts_with("Chrome_")
            {
                self.watch.prime_browser(foreground as usize);
            }
        }
    }

    fn clear_word(&mut self) {
        self.composer.reset();
        self.last_shift_tap = 0;
        self.last_ctrl_tap = 0;
    }

    pub fn unhook(&mut self) {
        self.key_hook = std::ptr::null_mut();
        self.mouse_hook = std::ptr::null_mut();
        unhook_global();
    }

    fn handle_mouse(&mut self, msg: u32) {
        if msg == win32::WM_LBUTTONDOWN
            || msg == win32::WM_RBUTTONDOWN
            || msg == win32::WM_MBUTTONDOWN
            || msg == win32::WM_XBUTTONDOWN
        {
            // A click consumes any held modifiers, including Ctrl+Shift.
            if self.ctrl_down || self.shift_down {
                self.combo_dirty = true;
                self.combo_armed = false;
            }
            self.shift_tap_clean = false;
            self.ctrl_tap_clean = false;
            self.reset();
        }
    }

    fn handle_key(&mut self, msg: u32, k: KBDLLHOOKSTRUCT) -> bool {
        self.last_key_event = Some(k.time);
        let vk = k.vkCode;
        let down = msg == win32::WM_KEYDOWN || msg == win32::WM_SYSKEYDOWN;
        let is_ctrl = vk == 0x11 || vk == 0xA2 || vk == 0xA3;
        let is_shift = vk == 0x10 || vk == 0xA0 || vk == 0xA1;
        if is_ctrl || vk == 0x12 || vk == 0xA4 || vk == 0xA5 {
            self.modifier_seen = true;
            self.modifier_at = Instant::now();
        }
        self.waited_out = false;

        if is_ctrl || is_shift {
            let other_mod = pressed(0x12) || pressed(0x5B) || pressed(0x5C);
            if other_mod {
                self.combo_dirty = true;
                self.combo_armed = false;
                self.shift_tap_clean = false;
                self.last_shift_tap = 0;
                self.ctrl_tap_clean = false;
                self.last_ctrl_tap = 0;
            }
            if down {
                let was_shift = self.shift_down;
                let was_ctrl = self.ctrl_down;
                if is_ctrl {
                    self.ctrl_down = true;
                    self.shift_down = pressed(0x10);
                } else {
                    self.shift_down = true;
                    self.ctrl_down = pressed(0x11);
                }
                if self.ctrl_down
                    && self.shift_down
                    && !self.combo_dirty
                    && self.toggle_hotkey == ToggleHotkey::CtrlShift
                {
                    self.combo_armed = true;
                }
                if is_shift && !was_shift {
                    self.shift_tap_clean = !self.ctrl_down && !other_mod;
                }
                if is_ctrl && !was_ctrl {
                    self.ctrl_tap_clean = !self.shift_down && !other_mod;
                }
                if is_ctrl {
                    self.shift_tap_clean = false;
                    self.last_shift_tap = 0;
                } else {
                    self.ctrl_tap_clean = false;
                    self.last_ctrl_tap = 0;
                }
            } else {
                if self.combo_armed && !self.combo_dirty {
                    self.combo_armed = false;
                    self.combo_dirty = true;
                    self.reset();
                    self.ask_toggle();
                }
                if is_shift && self.shift_tap_clean {
                    self.shift_tap_clean = false;
                    if self.last_shift_tap != 0
                        && k.time.wrapping_sub(self.last_shift_tap) <= DOUBLE_TAP_MS
                    {
                        self.last_shift_tap = 0;
                        if self.flip_mode == FlipKeyMode::DoubleShift {
                            self.flip_now();
                        }
                    } else {
                        self.last_shift_tap = k.time;
                    }
                }
                if is_ctrl && self.ctrl_tap_clean {
                    self.ctrl_tap_clean = false;
                    if self.last_ctrl_tap != 0
                        && k.time.wrapping_sub(self.last_ctrl_tap) <= DOUBLE_TAP_MS
                    {
                        self.last_ctrl_tap = 0;
                        if self.flip_mode == FlipKeyMode::DoubleCtrl {
                            self.flip_now();
                        }
                    } else {
                        self.last_ctrl_tap = k.time;
                    }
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
            }
            return false;
        }
        // Alt+Z: the key is kept from the program, and so is its release.
        if vk == 0x5A && self.toggle_hotkey == ToggleHotkey::AltZ {
            if down {
                if pressed(0x12)
                    && !pressed(0x11)
                    && !pressed(0x10)
                    && !pressed(0x5B)
                    && !pressed(0x5C)
                {
                    if !self.alt_z_down {
                        self.alt_z_down = true;
                        self.shift_tap_clean = false;
                        self.ctrl_tap_clean = false;
                        self.reset();
                        // A key between Alt down and up, so the program does not open its
                        // menu bar when Alt goes up.
                        self.send_mask_key();
                        self.ask_toggle();
                    }
                    return true;
                }
            } else if self.alt_z_down {
                self.alt_z_down = false;
                return true;
            }
        }
        if !down {
            return false;
        }
        if self.ctrl_down || self.shift_down {
            self.combo_dirty = true;
            self.combo_armed = false;
        }
        self.shift_tap_clean = false;
        self.last_shift_tap = 0;
        self.ctrl_tap_clean = false;
        self.last_ctrl_tap = 0;

        if matches!(vk, 0x14 | 0x90 | 0x91 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C) {
            return false;
        }

        if self.paused {
            return false;
        }
        // Vietnamese off: keys go through as typed; with "Gõ tắt cả khi tắt tiếng Việt" the
        // word is kept so that a shortcut can still expand at word end.
        let english = !self.enabled;
        if english && !(self.shortcuts_in_english && self.composer.shortcuts_enabled) {
            return false;
        }

        let fg = unsafe { win32::GetForegroundWindow() };
        self.foreground_changed(fg);

        let focus = self.focus_kind(fg);
        if matches!(focus, WIN32_PASSWORD | UNKNOWN_FOCUS) {
            self.clear_word();
            return false;
        }

        let by_message = self.focus_by_message && !self.last_focus.is_null();

        if self.dead_key {
            self.dead_key = false;
            if by_message {
                self.clear_word();
                return false;
            }
        }

        if msg == win32::WM_SYSKEYDOWN
            || pressed(0x11)
            || pressed(0x12)
            || pressed(0x5B)
            || pressed(0x5C)
        {
            self.reset();
            let layout = unsafe { win32::GetKeyboardLayout(self.focus_thread) };
            return by_message
                && self.post_alt_gr(
                    vk,
                    k.scanCode,
                    pressed(0x10),
                    pressed(0x11),
                    pressed(0x12),
                    pressed(0x5B) || pressed(0x5C),
                    layout,
                );
        }

        if by_message && self.modifier_seen {
            let _ = self.settled(false);
        }

        let shift = pressed(0x10);
        let ch = map_key(vk, shift);
        let moves_focus = vk == 0x09 || vk == 0x0D;

        self.browser_size = BrowserSize::Unrestricted;
        if focus == DRAWS_OWN_CONTROLS
            && features::asks_about_password(vk, ch, shift, self.composer.word_length())
            && self.check_field(fg)
        {
            self.clear_word();
            if moves_focus {
                self.watch.focus_moved();
            }
            return false;
        }

        if vk == 0x08 {
            let e = if english {
                self.composer.english_backspace();
                None
            } else {
                self.composer.backspace()
            };
            if by_message {
                let e = self.deliverable(e);
                return match e {
                    None => self.post_typed(vk, k.scanCode, shift),
                    Some(ref ed) => self.post_edit(Some(ed)),
                };
            }
            return match e {
                None => false,
                Some(ref ed) => self.send_to_box(Some(ed), None),
            };
        }

        if ch != '\0' {
            let e = if english {
                self.composer.english_letter(ch);
                None
            } else {
                self.composer.letter(ch)
            };
            if by_message {
                let e = self.deliverable(e);
                return match e {
                    None => self.post_typed(vk, k.scanCode, shift),
                    Some(ref ed) => self.post_edit(Some(ed)),
                };
            }
            if e.is_none() {
                if self.box_is_full() {
                    self.clear_word();
                }
                return false;
            }
            return self.send_to_box(e.as_ref(), None);
        }

        if features::is_word_end_key(vk, shift) {
            let sep = if vk == 0x20 {
                ' '
            } else if vk == 0x0D {
                '\n'
            } else if vk == 0x09 {
                '\t'
            } else if features::is_sentence_mark(vk, shift) {
                '.'
            } else if vk == 0xDE && !shift {
                '\''
            } else {
                '#'
            };
            let e = if english {
                self.composer.english_word_end(sep)
            } else {
                self.composer.word_end(sep)
            };
            if moves_focus {
                self.watch.focus_moved();
            }
            if by_message {
                let e = self.deliverable(e);
                if let Some(ref ed) = e {
                    if !self.post_edit(Some(ed)) {
                        return false;
                    }
                    if !self.focus_by_message {
                        return true;
                    }
                }
                return self.post_typed(vk, k.scanCode, shift);
            }
            if e.is_none() {
                if self.box_is_full() {
                    self.clear_word();
                }
                return false;
            }
            return self.send_to_box(e.as_ref(), Some(k));
        }

        self.reset();
        by_message && self.post_typed(vk, k.scanCode, shift)
    }

    fn ask_toggle(&mut self) {
        if !self.toggle_window.is_null() {
            unsafe {
                win32::PostMessageW(self.toggle_window, self.toggle_message, 0, 0);
            }
        }
    }

    fn send_mask_key(&mut self) {
        self.input_buf.clear();
        self.push_key(features::SEPARATOR, 0, 0);
        self.push_key(features::SEPARATOR, 0, win32::KEYEVENTF_KEYUP);
        unsafe {
            win32::SendInput(
                self.input_buf.len() as u32,
                self.input_buf.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
        self.input_buf.clear();
    }

    // The flip key was tapped twice: change the word being typed or the one just typed.
    fn flip_now(&mut self) {
        if !self.enabled || self.paused {
            return;
        }
        let now = unsafe { win32::GetForegroundWindow() };
        self.foreground_changed(now);
        let kind = self.focus_kind(now);
        self.browser_size = BrowserSize::Unrestricted;
        if matches!(kind, WIN32_PASSWORD | UNKNOWN_FOCUS)
            || (kind == DRAWS_OWN_CONTROLS && self.check_field(now))
        {
            self.clear_word();
        } else if self.focus_by_message && !self.last_focus.is_null() {
            let e = self.composer.flip();
            let e = self.deliverable(e);
            self.post_edit(e.as_ref());
        } else {
            let e = self.composer.flip();
            self.send_to_box(e.as_ref(), None);
        }
    }

    fn check_field(&mut self, window: HWND) -> bool {
        if !self.focus_chromium {
            return self.password_check && self.watch.is_password();
        }
        let word = self.composer.word_length();
        let Some(size) = self.watch.field(window as usize, self.password_check, word) else {
            return true;
        };
        if unsafe { win32::GetForegroundWindow() } != window {
            return true;
        }
        self.set_browser_size(size);
        false
    }

    fn set_browser_size(&mut self, mut size: BrowserSize) {
        if let BrowserSize::Limited(ref mut field) = size {
            // Chromium can report the length before the preceding key. Each
            // letter in the current Vietnamese word takes one UTF-16 unit.
            let word = self.composer.word_length() as i64;
            if word > field.limit {
                // The limit only became available after a dropped letter.
                self.clear_word();
            } else if field.selected == 0 {
                field.len = field.len.max(word);
            }
        }
        self.browser_size = size;
    }

    fn focus_kind(&mut self, foreground: HWND) -> i32 {
        if foreground.is_null() {
            return self.no_focus();
        }
        let mut pid = 0u32;
        let thread = unsafe { win32::GetWindowThreadProcessId(foreground, &mut pid) };
        if thread == 0 {
            return self.no_focus();
        }
        let mut info = win32::GUITHREADINFO {
            cbSize: std::mem::size_of::<win32::GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { win32::GetGUIThreadInfo(thread, &mut info) } == 0 {
            // Classic conhost can reject its window thread ID (error 87).
            // Thread 0 queries the foreground queue. A different active window
            // or child focus means the target may have changed under us.
            const ERROR_INVALID_PARAMETER: u32 = 87;
            if unsafe { win32::GetLastError() } != ERROR_INVALID_PARAMETER
                || unsafe { win32::GetGUIThreadInfo(0, &mut info) } == 0
                || info.hwndActive != foreground
                || info.hwndFocus != foreground
                || self.class_name(foreground) != "ConsoleWindowClass"
            {
                return self.no_focus();
            }
        }
        let focus = info.hwndFocus;
        if focus != self.last_focus || foreground != self.last_focus_top {
            let same_window = foreground == self.last_focus_top;
            let other_control = same_window
                && !focus.is_null()
                && !self.last_control.is_null()
                && focus != self.last_control;
            if !same_window || !focus.is_null() {
                self.last_control = focus;
            }
            if other_control {
                self.clear_word();
            }
            self.last_focus = focus;
            self.last_focus_top = foreground;
            let cls = if focus.is_null() {
                String::new()
            } else {
                self.class_name(focus)
            };
            self.focus_is_edit = cls.to_ascii_lowercase().contains("edit");
            self.focus_by_message = !focus.is_null() && features::takes_messages(&cls);
            self.focus_limit = if self.focus_is_edit && !self.focus_by_message {
                edit_limit(focus)
            } else {
                0
            };
            self.focus_thread = thread;
            let top_cls = self.class_name(foreground);
            self.focus_chromium = top_cls.starts_with("Chrome_") || cls.starts_with("Chrome_");
            self.focus_draws_own =
                features::draws_own_controls(&cls) || features::draws_own_controls(&top_cls);
            self.focus_adobe = features::separates_backspaces(&top_cls);
            self.watch.focus_moved();
            // Chromium can move focus from the frame to a renderer long
            // after activation. A pending key query takes precedence.
            if self.focus_chromium && !focus.is_null() && focus != foreground {
                self.watch.prime_browser(foreground as usize);
            }
        }
        if self.focus_is_edit
            && (unsafe { win32::GetWindowLongW(focus, win32::GWL_STYLE) } & win32::ES_PASSWORD) != 0
        {
            return WIN32_PASSWORD;
        }
        if self.focus_draws_own {
            DRAWS_OWN_CONTROLS
        } else {
            NORMAL_CONTROL
        }
    }

    fn no_focus(&mut self) -> i32 {
        self.dead_key = false;
        self.last_focus = std::ptr::null_mut();
        self.last_control = std::ptr::null_mut();
        // The next successful query must rebuild the control metadata, even
        // when the foreground window hasn't changed and hwndFocus is null.
        self.last_focus_top = std::ptr::null_mut();
        self.focus_is_edit = false;
        self.focus_draws_own = false;
        self.focus_chromium = false;
        self.browser_size = BrowserSize::Unrestricted;
        self.focus_adobe = false;
        self.focus_by_message = false;
        self.focus_limit = 0;
        UNKNOWN_FOCUS
    }

    fn ask_box(&self) -> Option<BoxSize> {
        if let BrowserSize::Limited(size) = self.browser_size {
            return Some(size);
        }
        if self.focus_limit == 0 || self.last_focus.is_null() {
            return None;
        }
        let mut count = 0usize;
        let mut sel = 0usize;
        unsafe {
            if win32::SendMessageTimeoutW(
                self.last_focus,
                win32::WM_GETTEXTLENGTH,
                0,
                0,
                win32::SMTO_ABORTIFHUNG | win32::SMTO_BLOCK,
                ASK_BOX_MS,
                &mut count,
            ) == 0
            {
                return None;
            }
            if win32::SendMessageTimeoutW(
                self.last_focus,
                win32::EM_GETSEL,
                0,
                0,
                win32::SMTO_ABORTIFHUNG | win32::SMTO_BLOCK,
                ASK_BOX_MS,
                &mut sel,
            ) == 0
            {
                return None;
            }
        }
        let start = (sel & 0xFFFF) as i64;
        let end = ((sel >> 16) & 0xFFFF) as i64;
        Some(BoxSize { limit: self.focus_limit, len: count as i64, selected: (end - start).abs() })
    }

    fn box_is_full(&self) -> bool {
        self.ask_box().is_some_and(BoxSize::full)
    }

    fn send_to_box(&mut self, e: Option<&Edit>, replay: Option<KBDLLHOOKSTRUCT>) -> bool {
        let Some(ed) = e else {
            return true;
        };
        let asked = self.ask_box();
        let full = asked.is_some_and(BoxSize::full);
        let text_u16_len: usize = ed.text.encode_utf16().count();
        let too_long = asked
            .map(|size| {
                features::box_overflows(
                    size.limit,
                    size.len,
                    size.selected,
                    ed.backspaces as i32,
                    (text_u16_len + if replay.is_some() { 1 } else { 0 }) as i32,
                )
            })
            .unwrap_or(false);
        // A fresh Chromium window may not have exposed the edit field yet.
        // If a full box rejects the filler, its extra backspace would eat a letter.
        let no_filler = full || self.focus_adobe || matches!(
            self.browser_size,
            BrowserSize::Unknown | BrowserSize::Limited(BoxSize { selected: 0, .. })
        );
        let sent = self.send(Some(ed), replay, no_filler, self.focus_adobe);
        if too_long {
            self.clear_word();
        }
        sent
    }

    fn post(&mut self, msg: u32, wparam: usize, lparam: u32) -> bool {
        let ok = unsafe {
            win32::SendNotifyMessageW(self.last_focus, msg, wparam, lparam as i32 as isize) != 0
        };
        if ok {
            return true;
        }
        self.focus_by_message = false;
        self.reset();
        false
    }

    fn post_char(&mut self, c: u16) -> bool {
        self.post(win32::WM_CHAR, c as usize, 1)
    }

    fn post_key(&mut self, vk: usize, scan: u32) -> bool {
        if !self.post(win32::WM_KEYDOWN, vk, 1u32 | (scan << 16)) {
            return false;
        }
        self.post(win32::WM_KEYUP, vk, 0xC000_0001u32 | (scan << 16));
        true
    }

    fn post_edit(&mut self, e: Option<&Edit>) -> bool {
        let Some(ed) = e else {
            return true;
        };
        for i in 0..ed.backspaces {
            if !self.post_key(0x08, 0x0E) {
                return i > 0;
            }
        }
        for (i, u) in ed.text.encode_utf16().enumerate() {
            if !self.post_char(u) {
                return i > 0 || ed.backspaces > 0;
            }
        }
        true
    }

    fn settled(&mut self, wait: bool) -> bool {
        if !self.modifier_seen {
            return true;
        }
        if self.waited_out {
            return false;
        }
        let ms = if wait { CATCH_UP_MS } else { GLANCE_MS };
        let start = Instant::now();
        let busy = start.saturating_duration_since(self.modifier_at) < Duration::from_millis(5);
        let mut answer = 0usize;
        let mut ok = unsafe {
            win32::SendMessageTimeoutW(
                self.last_focus,
                win32::WM_NULL,
                0,
                0,
                win32::SMTO_ABORTIFHUNG | win32::SMTO_BLOCK,
                ms,
                &mut answer,
            ) != 0
        };
        if ok && (busy || start.elapsed() >= Duration::from_millis(1)) {
            if !wait {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
            ok = unsafe {
                win32::SendMessageTimeoutW(
                    self.last_focus,
                    win32::WM_NULL,
                    0,
                    0,
                    win32::SMTO_ABORTIFHUNG | win32::SMTO_BLOCK,
                    ms,
                    &mut answer,
                ) != 0
            };
        }
        if !ok {
            if wait {
                self.waited_out = true;
            }
            return false;
        }
        self.modifier_seen = false;
        true
    }

    fn deliverable(&mut self, e: Option<Edit>) -> Option<Edit> {
        match e {
            None => None,
            Some(ref ed) if ed.backspaces == 0 => e,
            Some(_) => {
                if self.settled(true) {
                    e
                } else {
                    self.clear_word();
                    None
                }
            }
        }
    }

    fn translate(
        &mut self,
        vk: u32,
        scan: u32,
        shift: bool,
        ctrl: bool,
        alt: bool,
        layout: HKL,
    ) -> i32 {
        self.key_state.fill(0);
        if shift {
            self.key_state[0x10] = 0x80;
        }
        if ctrl {
            self.key_state[0x11] = 0x80;
        }
        if alt {
            self.key_state[0x12] = 0x80;
        }
        if (unsafe { win32::GetKeyState(0x14) } & 1) != 0 {
            self.key_state[0x14] = 1;
        }
        unsafe {
            win32::ToUnicodeEx(
                vk,
                scan,
                self.key_state.as_ptr(),
                self.key_chars.as_mut_ptr(),
                self.key_chars.len() as i32,
                4,
                layout,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn post_alt_gr(
        &mut self,
        vk: u32,
        scan: u32,
        shift: bool,
        ctrl: bool,
        alt: bool,
        win: bool,
        layout: HKL,
    ) -> bool {
        let n = self.translate(vk, scan, shift, ctrl, alt, layout);
        let typed_u16 = if n == 1 { self.key_chars[0] } else { 0 };
        let typed = char::from_u32(typed_u16 as u32).unwrap_or('\0');
        self.dead_key = n < 0;
        let mut plain = '\0';
        if features::alt_gr_as_character(ctrl, alt, win, n, typed, plain)
            && self.translate(vk, scan, shift, false, false, layout) == 1
        {
            plain = char::from_u32(self.key_chars[0] as u32).unwrap_or('\0');
        }
        self.key_chars.fill(0);
        features::alt_gr_as_character(ctrl, alt, win, n, typed, plain) && self.post_char(typed_u16)
    }

    fn post_typed(&mut self, vk: u32, scan: u32, shift: bool) -> bool {
        let layout = unsafe { win32::GetKeyboardLayout(self.focus_thread) };
        let n = if vk != 0x08 && vk != 0x0D && vk != 0x09 {
            self.translate(vk, scan, shift, false, false, layout)
        } else {
            0
        };
        let typed_u16 = if n == 1 { self.key_chars[0] } else { 0 };
        let typed = char::from_u32(typed_u16 as u32).unwrap_or('\0');
        self.key_chars.fill(0);
        if n < 0 {
            self.dead_key = true;
        }
        match features::message_kind(vk, shift, n, typed) {
            features::KEY_AS_BACKSPACE => self.settled(true) && self.post_key(0x08, 0x0E),
            features::KEY_AS_ENTER => self.settled(true) && self.post_key(0x0D, 0x1C),
            features::KEY_AS_CHARACTER => {
                self.post_char(if vk == 0x09 { '\t' as u16 } else { typed_u16 })
            }
            _ => false,
        }
    }

    fn class_name(&mut self, window: HWND) -> String {
        let n = unsafe {
            win32::GetClassNameW(window, self.cls_buf.as_mut_ptr(), self.cls_buf.len() as i32)
        };
        if n > 0 {
            String::from_utf16_lossy(&self.cls_buf[..n as usize])
        } else {
            String::new()
        }
    }

    fn build_inputs(
        &mut self,
        e: Option<&Edit>,
        replay: Option<KBDLLHOOKSTRUCT>,
        no_filler: bool,
        separate: bool,
    ) -> usize {
        self.input_buf.clear();
        if let Some(ed) = e {
            let backspaces = ed.backspaces;
            if backspaces > 0 {
                if !no_filler {
                    self.push_key(0, FILLER, win32::KEYEVENTF_UNICODE);
                    self.push_key(0, FILLER, win32::KEYEVENTF_UNICODE | win32::KEYEVENTF_KEYUP);
                }
                let bs = if no_filler { backspaces } else { backspaces + 1 };
                for _ in 0..bs {
                    if separate {
                        self.push_key(features::SEPARATOR, 0, 0);
                        self.push_key(features::SEPARATOR, 0, win32::KEYEVENTF_KEYUP);
                    }
                    self.push_key(0x08, 0, 0);
                    self.push_key(0x08, 0, win32::KEYEVENTF_KEYUP);
                }
                if separate && ed.text.is_empty() {
                    self.push_key(features::SEPARATOR, 0, 0);
                    self.push_key(features::SEPARATOR, 0, win32::KEYEVENTF_KEYUP);
                }
            }
            for u in ed.text.encode_utf16() {
                self.push_key(0, u, win32::KEYEVENTF_UNICODE);
                self.push_key(0, u, win32::KEYEVENTF_UNICODE | win32::KEYEVENTF_KEYUP);
            }
        }
        if let Some(k) = replay {
            let ext = if (k.flags & 1) != 0 {
                win32::KEYEVENTF_EXTENDEDKEY
            } else {
                0
            };
            self.push_key(k.vkCode as u16, k.scanCode as u16, ext);
            self.push_key(
                k.vkCode as u16,
                k.scanCode as u16,
                ext | win32::KEYEVENTF_KEYUP,
            );
        }
        self.input_buf.len()
    }

    fn push_key(&mut self, vk: u16, scan: u16, flags: u32) {
        self.input_buf.push(INPUT {
            r#type: win32::INPUT_KEYBOARD,
            u: win32::INPUT_UNION {
                ki: win32::KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: OWN_TAG,
                },
            },
        });
    }

    fn send(
        &mut self,
        e: Option<&Edit>,
        replay: Option<KBDLLHOOKSTRUCT>,
        no_filler: bool,
        separate: bool,
    ) -> bool {
        let count = self.build_inputs(e, replay, no_filler, separate);
        if count == 0 {
            return true;
        }
        let sent = unsafe {
            win32::SendInput(
                count as u32,
                self.input_buf.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        // Scrub buffer so no typed text stays in memory.
        for item in &mut self.input_buf {
            *item = INPUT::default();
        }
        self.input_buf.clear();
        if sent == count as u32 {
            return true;
        }
        self.reset();
        sent != 0
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        self.unhook();
        self.watch.dispose();
        ACTIVE_HOOK.with(|c| {
            if std::ptr::eq(c.get(), self) {
                c.set(std::ptr::null_mut());
            }
        });
    }
}

fn pressed(vk: i32) -> bool {
    (unsafe { win32::GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

fn map_key(vk: u32, shift: bool) -> char {
    if (0x41..=0x5A).contains(&vk) {
        let caps = (unsafe { win32::GetKeyState(0x14) } & 1) != 0;
        let c = (b'a' + (vk - 0x41) as u8) as char;
        return if shift ^ caps {
            c.to_ascii_uppercase()
        } else {
            c
        };
    }
    if (0x30..=0x39).contains(&vk) && !shift {
        return (vk as u8) as char;
    }
    if (0x60..=0x69).contains(&vk) {
        return (b'0' + (vk - 0x60) as u8) as char;
    }
    '\0'
}

fn edit_limit(edit: HWND) -> i64 {
    unsafe {
        if win32::IsWindowUnicode(edit) == 0 {
            return 0;
        }
        let mut limit = 0usize;
        if win32::SendMessageTimeoutW(
            edit,
            win32::EM_GETLIMITTEXT,
            0,
            0,
            win32::SMTO_ABORTIFHUNG | win32::SMTO_BLOCK,
            ASK_BOX_MS,
            &mut limit,
        ) == 0
        {
            return 0;
        }
        let n = limit as i64;
        if n > 0 && n <= features::SMALL_BOX_LIMIT {
            n
        } else {
            0
        }
    }
}

extern "system" fn on_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = ACTIVE_HOOK.with(|c| c.get());
    if !ptr.is_null() {
        LAST_MOUSE_TICK.store(unsafe { win32::GetTickCount() as i32 }, Ordering::Relaxed);
        if code >= 0 {
            if let Some(_guard) = HookGuard::enter() {
                let hook = unsafe { &mut *ptr };
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    hook.handle_mouse(wparam as u32);
                }));
                if res.is_err() {
                    hook.note_hook_error(ErrorInfo::panic(crash_report::capture_frames()));
                }
            }
        }
    }
    unsafe { win32::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

extern "system" fn on_key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = ACTIVE_HOOK.with(|c| c.get());
    if ptr.is_null() {
        return unsafe { win32::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }
    LAST_KEY_TICK.store(unsafe { win32::GetTickCount() as i32 }, Ordering::Relaxed);
    if code < 0 {
        return unsafe { win32::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }
    let k = unsafe { *(lparam as *const KBDLLHOOKSTRUCT) };
    if k.dwExtraInfo == OWN_TAG {
        return unsafe { win32::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    }
    let Some(_guard) = HookGuard::enter() else {
        return unsafe { win32::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
    };
    let hook = unsafe { &mut *ptr };
    let swallow = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hook.handle_key(wparam as u32, k)
    })) {
        Ok(s) => s,
        Err(_) => {
            hook.note_hook_error(ErrorInfo::panic(crash_report::capture_frames()));
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                hook.reset();
            }));
            false
        }
    };
    if swallow {
        1
    } else {
        unsafe { win32::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_browser_follows_the_word_when_the_provider_lags() {
        let mut hook = KeyboardHook::new();
        let lagging = BrowserSize::Limited(BoxSize { limit: 3, len: 2, selected: 0 });
        for c in "tooi".chars() {
            hook.composer.letter(c);
        }
        hook.set_browser_size(lagging);
        assert!(hook.box_is_full());
        assert_eq!(hook.composer.word(), "tôi");

        hook.set_browser_size(BrowserSize::Limited(BoxSize { limit: 3, len: 3, selected: 1 }));
        assert!(!hook.box_is_full());
        hook.composer.letter('n');
        hook.set_browser_size(lagging);
        assert_eq!(hook.composer.word_length(), 0);
    }

    #[test]
    fn clicks_cancel_modifier_gestures_and_window_changes_drop_the_word() {
        let mut hook = KeyboardHook::new();
        hook.ctrl_down = true;
        hook.shift_down = true;
        hook.combo_armed = true;
        hook.shift_tap_clean = true;
        hook.ctrl_tap_clean = true;
        hook.handle_mouse(win32::WM_LBUTTONDOWN);
        assert!(!hook.combo_armed && hook.combo_dirty);
        assert!(!hook.shift_tap_clean && !hook.ctrl_tap_clean);

        // No key needs to arrive in the intervening window.
        let a: HWND = std::ptr::dangling_mut();
        hook.foreground_changed(a);
        hook.composer.letter('a');
        hook.foreground_changed(a);
        assert_eq!(hook.composer.word_length(), 1);
        hook.dead_key = true;
        hook.foreground_changed(std::ptr::null_mut());
        hook.foreground_changed(a);
        assert!(!hook.dead_key);
        assert_eq!(hook.composer.word_length(), 0);
        hook.last_focus_top = a;
        assert_eq!(hook.focus_kind(std::ptr::null_mut()), UNKNOWN_FOCUS);
        assert!(hook.last_focus_top.is_null());
    }
}
