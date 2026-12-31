// Tray icon, menu, per-app watcher and settings. Settings live in HKCU\Software\vietype.
// "Start with Windows" adds one value under HKCU\...\Run, and only when ticked.

use std::cell::Cell;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::crash_report::{self, ErrorInfo};
use crate::engine::InputMethod;
use crate::features::{self, AppStateTracker, FlipKeyMode, HookWatch, ShortcutMap, ToggleHotkey, WordList};
use crate::keyboard_hook::{self, KeyboardHook};
use crate::lang_model::LangModel;
use crate::shortcuts_dialog;
use crate::update_check;
use crate::usage::Usage;
use crate::words_dialog;
use crate::win32::{self, HANDLE, HICON, HINSTANCE, HWINEVENTHOOK, HWND, LPARAM, LRESULT, WPARAM};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const SETTINGS_KEY: &str = r"Software\vietype";
const APPS_KEY: &str = r"Software\vietype\Apps";
const SHORTCUTS_KEY: &str = r"Software\vietype\Shortcuts";
const USAGE_KEY: &str = r"Software\vietype\Usage";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const WINDOW_CLASS_NAME: &str = "VietypeTrayMessageWindow";

const WM_APP_TRAY: u32 = 0x8001;
const WM_APP_TOGGLE: u32 = 0x8002;
const WM_APP_TABLES: u32 = 0x8003;
const WM_APP_HOOKS: u32 = 0x8004;
const WM_APP_ERROR: u32 = 0x8005;
const WM_APP_UPDATE: u32 = 0x8006;

const TRAY_ICON_ID: u32 = 1;
const TRAY_RETRY_TIMER: usize = 1;
const HOOK_TIMER: usize = 2;
const CRASH_TEST_TIMER: usize = 3;
const CRASH_TEST_MS: u32 = 10500;
const TRAY_RETRY_MS: u32 = 2000;
const TRAY_RETRY_MAX: i32 = 30;

const TABLES_WARNING: &str = "Không đọc được bảng từ trong vietype.exe, nên vietype không tự nhận \
    được tiếng Anh. File đã hỏng: hãy tải lại vietype từ GitHub.";
const HOOK_NOTICE_TITLE: &str = "vietype không nhận được phím";
const HOOK_NOTICE_TEXT: &str = "Windows đã ngắt vietype khỏi bàn phím và vietype chưa nối lại được. \
    Hãy bấm chuột phải vào biểu tượng, chọn Thoát, rồi mở lại vietype.";
const ADMIN_NOTICE_TITLE: &str = "vietype không gõ được ở cửa sổ này";
const ADMIN_NOTICE_TEXT: &str = "Cửa sổ này chạy bằng quyền cao hơn (Administrator), nên Windows \
    không cho vietype gõ ở đó. Thông báo này chỉ hiện một lần.";
const UPDATE_NOTICE_TITLE: &str = "vietype sẽ tự kiểm tra bản mới";
const UPDATE_NOTICE_TEXT: &str = "Từ mai, mỗi ngày một lần, vietype hỏi GitHub xem có bản mới chưa, \
    không gửi gì khác. Tắt ở menu chuột phải: \"Tự kiểm tra bản mới\".";
const COPY_FAILED_TEXT: &str = "Không chép được vào bảng tạm. Hãy thử lại.";
const INTEGRITY_BUFFER_BYTES: usize = 256;

const CMD_ON: usize = 1;
const CMD_TELEX: usize = 2;
const CMD_VNI: usize = 3;
const CMD_NEW_STYLE: usize = 4;
const CMD_AUTO_DETECT: usize = 5;
const CMD_PER_APP: usize = 7;
const CMD_PASSWORD: usize = 8;
const CMD_SHORTCUTS: usize = 9;
const CMD_EDIT_SHORTCUTS: usize = 10;
const CMD_STARTUP: usize = 11;
const CMD_ABOUT: usize = 12;
const CMD_EXIT: usize = 13;
const CMD_UPDATE: usize = 14;
const CMD_TOGGLE_CTRL_SHIFT: usize = 15;
const CMD_TOGGLE_ALT_Z: usize = 16;
const CMD_FLIP_SHIFT: usize = 17;
const CMD_FLIP_CTRL: usize = 18;
const CMD_FLIP_OFF: usize = 19;
const CMD_SHORTCUTS_ENGLISH: usize = 20;
const CMD_ENGLISH_WORDS: usize = 21;
const ABOUT_COPY: i32 = 101;
const ABOUT_OPEN: i32 = 102;

// Global crash-handler state (thread-safe so worker-thread panics can clean up and report).
static STARTED_AT: OnceLock<Instant> = OnceLock::new();
static CRASH_ENDING: AtomicI32 = AtomicI32::new(0);
static CRASH_SMALL: AtomicI32 = AtomicI32::new(0);
static SINGLE_MUTEX: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static TRAY_HWND_GLOBAL: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    static ACTIVE_APP: Cell<*mut TrayApp> = const { Cell::new(std::ptr::null_mut()) };
}

pub mod crash {
    use super::*;

    const RESTART_AFTER_MS: i64 = 10000;
    const MAX_SMALL: i32 = 3;

    const STOP_TEXT: &str = "vietype gặp lỗi và phải dừng lại. Từ lúc này bạn không gõ được tiếng Việt \
        cho tới khi mở lại vietype.";
    const START_TEXT: &str = "vietype không chạy được.";
    const SMALL_TEXT: &str = "vietype gặp một lỗi nhưng vẫn đang chạy.";
    const NO_REPORT_TEXT: &str = "\n\nvietype không ghi được file báo cáo lỗi.";
    const ASK_TEXT: &str = "\n\nMở lại vietype ngay bây giờ?";

    fn report_text(path: &str) -> String {
        format!(
            "\n\nBáo cáo lỗi đã được ghi vào file:\n{}\n\n\
            File này chỉ có tên lỗi, vị trí lỗi trong mã nguồn, phiên bản vietype và phiên bản Windows. \
            Nó không chứa phím hay chữ bạn đã gõ. Nếu được, hãy dán nội dung file này vào một báo cáo lỗi ở github.com/tuanopoly/vietype/issues.",
            path
        )
    }

    pub fn install() {
        let _ = STARTED_AT.set(Instant::now());
        // Catch uncaught panics on background threads (while UI thread panics are handled via catch_unwind).
        std::panic::set_hook(Box::new(|_| {
            // Note: catch_unwind still invokes the panic hook before unwinding.
            // We do not call fatal() here for caught panics; worker threads spawned without catch_unwind
            // call fatal() explicitly, and unhandled main panics call fatal() in main().
        }));
    }

    pub fn set_single_mutex(h: HANDLE) {
        SINGLE_MUTEX.store(h, Ordering::SeqCst);
    }

    fn ran_ms() -> i64 {
        STARTED_AT
            .get()
            .map(|t| t.elapsed().as_millis() as i64)
            .unwrap_or(0)
    }

    fn let_go_global() {
        keyboard_hook::unhook_global();
        let hwnd = TRAY_HWND_GLOBAL.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if !hwnd.is_null() {
            let nid = tray_icon_data(hwnd);
            unsafe {
                win32::Shell_NotifyIconW(win32::NIM_DELETE, &nid);
            }
        }
    }

    pub fn fatal(error: Option<&ErrorInfo>, place: usize) -> ! {
        if CRASH_ENDING.swap(1, Ordering::SeqCst) != 0 {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
        let_go_global();
        let ran = ran_ms();
        let path = crash_report::save(error, place, true, VERSION, ran);
        let offer = place != crash_report::AT_START && ran >= RESTART_AFTER_MS;
        let mut text = String::from(if place == crash_report::AT_START {
            START_TEXT
        } else {
            STOP_TEXT
        });
        match path {
            Some(ref p) => text.push_str(&report_text(p)),
            None => text.push_str(NO_REPORT_TEXT),
        }
        if offer {
            text.push_str(ASK_TEXT);
        }
        let tw = win32::to_wide(&text);
        let cap = win32::to_wide("vietype");
        let flags = (if offer { win32::MB_YESNO } else { win32::MB_OK })
            | win32::MB_ICONERROR
            | win32::MB_TOPMOST;
        let answer = unsafe { win32::MessageBoxW(std::ptr::null_mut(), tw.as_ptr(), cap.as_ptr(), flags) };
        if offer && answer == win32::IDYES {
            let m = SINGLE_MUTEX.swap(std::ptr::null_mut(), Ordering::SeqCst);
            if !m.is_null() {
                unsafe { win32::CloseHandle(m) };
            }
            let exe = get_executable_path();
            let _ = Command::new(exe).spawn();
        }
        std::process::exit(1);
    }

    pub fn small(error: Option<&ErrorInfo>, place: usize) -> bool {
        if CRASH_SMALL.fetch_add(1, Ordering::SeqCst) + 1 > MAX_SMALL {
            return false;
        }
        let path = crash_report::save(error, place, false, VERSION, ran_ms());
        let w = TRAY_HWND_GLOBAL.load(Ordering::SeqCst);
        if !w.is_null() {
            unsafe {
                win32::PostMessageW(w, WM_APP_ERROR, if path.is_some() { 1 } else { 0 }, 0);
            }
        }
        true
    }

    pub fn show_small(saved: bool) {
        let mut text = String::from(SMALL_TEXT);
        if saved {
            text.push_str(&report_text(&crash_report::file_path().to_string_lossy()));
        } else {
            text.push_str(NO_REPORT_TEXT);
        }
        let tw = win32::to_wide(&text);
        let cap = win32::to_wide("vietype");
        unsafe {
            win32::MessageBoxW(
                std::ptr::null_mut(),
                tw.as_ptr(),
                cap.as_ptr(),
                win32::MB_OK | win32::MB_ICONERROR | win32::MB_TOPMOST,
            );
        }
    }
}

pub fn get_executable_path() -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { win32::GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

pub fn run_main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 2 && args[1] == update_check::CHILD_SWITCH {
        std::process::exit(update_check::child());
    }

    crash::install();
    let crash_test = if args.len() == 3 && args[1] == "--crash-test" {
        Some(args[2].clone())
    } else {
        None
    };

    let mutex_name = win32::to_wide(r"Local\vietype-single-instance");
    let mutex = unsafe { win32::CreateMutexW(std::ptr::null_mut(), 1, mutex_name.as_ptr()) };
    let last_err = unsafe { win32::GetLastError() };
    let first = !mutex.is_null() && last_err != win32::ERROR_ALREADY_EXISTS;

    if !first {
        if !mutex.is_null() {
            unsafe { win32::CloseHandle(mutex) };
        }
        let msg = win32::to_wide(
            "vietype đang chạy rồi. Tìm biểu tượng V hoặc E ở khay hệ thống, góc dưới bên phải.",
        );
        let cap = win32::to_wide("vietype");
        unsafe {
            win32::MessageBoxW(
                std::ptr::null_mut(),
                msg.as_ptr(),
                cap.as_ptr(),
                win32::MB_OK | win32::MB_ICONINFORMATION,
            );
        }
        return;
    }

    crash::set_single_mutex(mutex);
    let mut started = false;
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut app = Box::new(TrayApp::new(crash_test));
        app.start()?;
        started = true;
        app.run();
        Ok::<(), ErrorInfo>(())
    }));

    let m = SINGLE_MUTEX.swap(std::ptr::null_mut(), Ordering::SeqCst);
    if !m.is_null() {
        unsafe { win32::CloseHandle(m) };
    }

    match res {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            crash::fatal(
                Some(&err),
                if started {
                    crash_report::ON_UI_THREAD
                } else {
                    crash_report::AT_START
                },
            );
        }
        Err(_) => {
            let err = ErrorInfo::panic(crash_report::capture_frames());
            crash::fatal(
                Some(&err),
                if started {
                    crash_report::ON_UI_THREAD
                } else {
                    crash_report::AT_START
                },
            );
        }
    }
}

#[derive(Default)]
struct UpdateProcess {
    cancelled: bool,
    child: Option<Child>,
}

impl UpdateProcess {
    fn start(&mut self, spawn: impl FnOnce() -> std::io::Result<Child>) -> bool {
        if self.cancelled {
            return false;
        }
        self.child = spawn().ok();
        self.child.is_some()
    }

    fn cancel(&mut self) {
        self.cancelled = true;
        if let Some(child) = &mut self.child {
            let _ = child.kill();
        }
    }
}

pub struct TrayApp {
    hook: KeyboardHook,
    app_memory: AppStateTracker,
    own_pid: u32,
    own_exe_path: String,
    own_exe_name: String,
    wm_taskbar_created: u32,
    h_instance: HINSTANCE,
    exe_path_buf: [u16; 1024],
    cls_name_buf: [u16; 256],

    hwnd: HWND,
    win_event_hook: HWINEVENTHOOK,
    icon_on: HICON,
    icon_off: HICON,
    tray_added: bool,
    tray_retrying: bool,
    tray_retries: i32,
    closing: bool,
    tables_slot: Arc<Mutex<Option<Option<Arc<LangModel>>>>>,
    tables_failed: bool,
    tables_warned: bool,
    skip_next_click: bool,
    startup_checked: bool,
    shortcuts: ShortcutMap,
    pending_shortcut_deletes: Vec<String>,
    english_words: WordList,

    elevated: bool,
    own_integrity: i32,
    keys_hidden: bool,
    admin_notice_shown: bool,
    crash_test: Option<String>,

    update_on: bool,
    update_notice_shown: bool,
    update_last: i64,
    update_asked: bool,
    update_result: i32,
    update_told: i32,
    update_busy: bool,
    update_balloon: bool,
    settled: i32,
    update_child: Arc<Mutex<UpdateProcess>>,

    usage: Usage,
    usage_loaded: bool,
    usage_ticks: i32,
    toggles: i32,
    seen_words: i32,
    seen_flips: i32,
    seen_restores: i32,
    seen_toggles: i32,
}

impl TrayApp {
    fn new(crash_test: Option<String>) -> Self {
        let own_pid = unsafe { win32::GetCurrentProcessId() };
        let own_integrity = integrity_of(own_pid);
        let own_exe_path = get_executable_path();
        let own_exe_name = Path::new(&own_exe_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let h_instance = unsafe { win32::GetModuleHandleW(std::ptr::null()) };

        Self {
            hook: KeyboardHook::new(),
            app_memory: AppStateTracker::new(),
            own_pid,
            own_exe_path,
            own_exe_name,
            wm_taskbar_created: 0,
            h_instance,
            exe_path_buf: [0; 1024],
            cls_name_buf: [0; 256],

            hwnd: std::ptr::null_mut(),
            win_event_hook: std::ptr::null_mut(),
            icon_on: std::ptr::null_mut(),
            icon_off: std::ptr::null_mut(),
            tray_added: false,
            tray_retrying: false,
            tray_retries: 0,
            closing: false,
            tables_slot: Arc::new(Mutex::new(None)),
            tables_failed: false,
            tables_warned: false,
            skip_next_click: false,
            startup_checked: false,
            shortcuts: features::default_shortcuts(),
            pending_shortcut_deletes: Vec::new(),
            english_words: WordList::new(),

            elevated: is_elevated(),
            own_integrity,
            keys_hidden: false,
            admin_notice_shown: false,
            crash_test,

            update_on: true,
            update_notice_shown: false,
            update_last: 0,
            update_asked: false,
            update_result: update_check::NO_ANSWER,
            update_told: 0,
            update_busy: false,
            update_balloon: false,
            settled: 0,
            update_child: Arc::default(),

            usage: Usage::new(),
            usage_loaded: false,
            usage_ticks: 0,
            toggles: 0,
            seen_words: 0,
            seen_flips: 0,
            seen_restores: 0,
            seen_toggles: 0,
        }
    }

    fn start(&mut self) -> Result<(), ErrorInfo> {
        if self.crash_test.as_deref() == Some("start") {
            return Err(ErrorInfo::panic(crash_report::capture_frames()));
        }

        ACTIVE_APP.with(|c| c.set(self as *mut TrayApp));

        // Load language tables on a short-lived background thread so typing works immediately.
        let slot = self.tables_slot.clone();
        let loader = std::thread::Builder::new()
            .name("vietype table loader".to_string())
            .spawn(move || {
                let loaded = LangModel::from_resource().ok().map(Arc::new);
                if let Ok(mut g) = slot.lock() {
                    *g = Some(loaded);
                }
                let w = TRAY_HWND_GLOBAL.load(Ordering::SeqCst);
                if !w.is_null() {
                    unsafe { win32::PostMessageW(w, WM_APP_TABLES, 0, 0) };
                }
            });

        if loader.is_err() {
            self.tables_failed = true;
        }

        let first_run = win32::HkcuKey::open_read(SETTINGS_KEY).is_none();
        self.load_settings();
        self.load_app_states();
        self.load_shortcuts();
        self.load_english_words();

        let fg = unsafe { win32::GetForegroundWindow() };
        if let Some(initial_app) = self.get_real_app_exe(fg).0 {
            if let Some(saved) = self.app_memory.on_app_activated(&initial_app) {
                self.hook.enabled = saved;
            }
        }
        self.watch_integrity(fg);

        self.win_event_hook = unsafe {
            win32::SetWinEventHook(
                win32::EVENT_SYSTEM_FOREGROUND,
                win32::EVENT_SYSTEM_FOREGROUND,
                std::ptr::null_mut(),
                on_foreground_event,
                0,
                0,
                win32::WINEVENT_OUTOFCONTEXT,
            )
        };

        let tb_w = win32::to_wide("TaskbarCreated");
        self.wm_taskbar_created = unsafe { win32::RegisterWindowMessageW(tb_w.as_ptr()) };

        let cls_w = win32::to_wide(WINDOW_CLASS_NAME);
        let title_w = win32::to_wide("vietype");
        let wc = win32::WNDCLASSEXW {
            cbSize: std::mem::size_of::<win32::WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(on_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: self.h_instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_w.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        unsafe { win32::RegisterClassExW(&wc) };
        self.hwnd = unsafe {
            win32::CreateWindowExW(
                0,
                cls_w.as_ptr(),
                title_w.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                self.h_instance,
                std::ptr::null_mut(),
            )
        };
        if self.hwnd.is_null() {
            return Err(ErrorInfo::win32(
                "System.InvalidOperationException",
                unsafe { win32::GetLastError() } as i32,
                crash_report::capture_frames(),
            ));
        }
        TRAY_HWND_GLOBAL.store(self.hwnd, Ordering::SeqCst);

        self.hook.set_toggle_target(self.hwnd, WM_APP_TOGGLE);
        self.hook.report_errors_to(self.hwnd, WM_APP_ERROR);

        self.icon_on = make_icon(true);
        self.icon_off = make_icon(false);

        let saved_start = startup_path();
        self.startup_checked = saved_start.is_some();
        if let Some(ref sp) = saved_start {
            let trimmed = sp.trim_matches('"');
            if !Path::new(trimmed).exists() {
                self.set_startup(true);
            }
        }

        self.add_or_update_tray(false, None, None);

        if first_run {
            self.save_settings();
            self.add_or_update_tray(
                true,
                Some("vietype đang chạy"),
                Some(&format!(
                    "Bấm {} hoặc bấm vào biểu tượng để bật, tắt tiếng Việt. Bấm chuột phải để chọn Telex hay VNI.",
                    toggle_name(self.hook.toggle_hotkey)
                )),
            );
        }

        self.check_loaded_tables();
        if self.tables_failed {
            self.warn_about_tables();
        }

        if let Err(err) = self.hook.install() {
            return Err(ErrorInfo::win32(
                "System.ComponentModel.Win32Exception",
                err as i32,
                crash_report::capture_frames(),
            ));
        }
        unsafe {
            win32::SetTimer(self.hwnd, HOOK_TIMER, HookWatch::TICK_MS as u32, std::ptr::null());
            if self.crash_test.is_some() {
                win32::SetTimer(self.hwnd, CRASH_TEST_TIMER, CRASH_TEST_MS, std::ptr::null());
            }
        }
        Ok(())
    }

    fn check_loaded_tables(&mut self) {
        let taken = self.tables_slot.lock().ok().and_then(|mut g| g.take());
        if let Some(result) = taken {
            match result {
                Some(model) => self.hook.set_model(Some(model)),
                None => {
                    self.tables_failed = true;
                    self.warn_about_tables();
                }
            }
        }
    }

    fn warn_about_tables(&mut self) {
        if self.tables_warned {
            return;
        }
        self.tables_warned = true;
        self.add_or_update_tray(true, Some("vietype thiếu bảng từ"), Some(TABLES_WARNING));
    }

    fn run(&mut self) {
        let mut msg = win32::MSG::default();
        while unsafe { win32::GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
            unsafe {
                win32::TranslateMessage(&msg);
                win32::DispatchMessageW(&msg);
            }
        }
    }

    fn run_crash_test(&self) {
        match self.crash_test.as_deref() {
            Some("ui") => {
                let err = ErrorInfo::panic(crash_report::capture_frames());
                crash::fatal(Some(&err), crash_report::ON_UI_THREAD);
            }
            Some("thread") => {
                let _ = std::thread::Builder::new()
                    .name("vietype crash test".to_string())
                    .spawn(|| {
                        let err = ErrorInfo::panic(crash_report::capture_frames());
                        crash::fatal(Some(&err), crash_report::ON_OTHER_THREAD);
                    });
            }
            Some("task") => {
                let _ = std::thread::spawn(|| {
                    let err = ErrorInfo::panic(crash_report::capture_frames());
                    crash::small(Some(&err), crash_report::IN_TASK);
                });
            }
            _ => {}
        }
    }

    fn handle_wnd_proc(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == win32::WM_CLOSE {
            unsafe { win32::PostQuitMessage(0) };
            return 0;
        }
        if msg == win32::WM_DESTROY && !self.closing {
            self.remove_tray_icon();
            unsafe { win32::PostQuitMessage(0) };
            return unsafe { win32::DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        if msg == WM_APP_HOOKS {
            let val = ((self.hook.reinstalls & 0x7FFF) | ((self.hook.removed & 0x7FFF) << 16)) as LRESULT;
            return val;
        }
        if msg == win32::WM_ENDSESSION && wparam != 0 {
            self.flush_usage(false);
            return 0;
        }
        let timer = if msg == win32::WM_TIMER { wparam } else { 0 };
        if timer == CRASH_TEST_TIMER {
            unsafe { win32::KillTimer(self.hwnd, CRASH_TEST_TIMER) };
            if self.crash_test.as_deref() != Some("command") {
                self.run_crash_test();
                return 0;
            }
        }
        let own = msg == WM_APP_TOGGLE
            || msg == WM_APP_TRAY
            || msg == WM_APP_TABLES
            || msg == WM_APP_ERROR
            || msg == WM_APP_UPDATE
            || timer == TRAY_RETRY_TIMER
            || timer == HOOK_TIMER
            || timer == CRASH_TEST_TIMER
            || (self.wm_taskbar_created != 0 && msg == self.wm_taskbar_created);
        if !own {
            return unsafe { win32::DefWindowProcW(hwnd, msg, wparam, lparam) };
        }

        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if msg == WM_APP_TOGGLE {
                self.toggle(true);
            } else if msg == WM_APP_TRAY {
                let ev = (lparam as u64 & 0xFFFF) as u32;
                if ev == win32::WM_LBUTTONDBLCLK {
                    self.skip_next_click = true;
                } else if ev == win32::WM_LBUTTONUP {
                    if self.skip_next_click {
                        self.skip_next_click = false;
                    } else {
                        self.toggle(false);
                    }
                } else if ev == win32::WM_RBUTTONUP || ev == win32::WM_CONTEXTMENU {
                    self.show_context_menu();
                } else if ev == win32::NIN_BALLOONUSERCLICK && self.update_balloon {
                    self.update_balloon = false;
                    open_releases();
                }
            } else if msg == WM_APP_TABLES {
                self.check_loaded_tables();
            } else if msg == WM_APP_ERROR {
                if lparam != 0 {
                    let err = self.hook.hook_error().cloned();
                    crash::small(err.as_ref(), crash_report::IN_HOOK);
                } else {
                    crash::show_small(wparam != 0);
                }
            } else if msg == WM_APP_UPDATE {
                self.update_busy = false;
                if self.update_on && self.update_child.lock().is_ok_and(|state| !state.cancelled) {
                    self.update_answer(lparam as i32);
                }
            } else if timer == HOOK_TIMER {
                let was = self.hook.broken;
                let why = self.hook.check();
                if self.hook.broken && !was {
                    self.add_or_update_tray(true, Some(HOOK_NOTICE_TITLE), Some(HOOK_NOTICE_TEXT));
                } else if was && !self.hook.broken {
                    self.refresh();
                }
                self.settled = if why == HookWatch::STALLED {
                    0
                } else {
                    (self.settled + 1).min(update_check::SETTLE_TICKS)
                };
                self.update_tick();
                self.usage_ticks += 1;
                if self.usage_ticks >= Usage::FLUSH_TICKS {
                    self.usage_ticks = 0;
                    self.flush_usage(false);
                }
            } else if timer == CRASH_TEST_TIMER {
                panic!("crash test command");
            } else if msg == win32::WM_TIMER {
                self.tray_retries += 1;
                self.add_or_update_tray(false, None, None);
                if self.tray_added || self.tray_retries >= TRAY_RETRY_MAX {
                    self.stop_tray_retry();
                }
            } else {
                self.tray_added = false;
                self.add_or_update_tray(false, None, None);
            }
        }));

        if res.is_err() {
            let err = ErrorInfo::panic(crash_report::capture_frames());
            crash::small(Some(&err), crash_report::IN_COMMAND);
        }
        0
    }

    fn show_context_menu(&mut self) {
        let menu = unsafe { win32::CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        add_item(
            menu,
            CMD_ON,
            &format!("Bật tiếng Việt ({})", toggle_name(self.hook.toggle_hotkey)),
            self.hook.enabled,
            true,
        );
        add_sep(menu);
        add_item(menu, CMD_TELEX, "Telex", self.hook.method() == InputMethod::Telex, true);
        add_item(menu, CMD_VNI, "VNI", self.hook.method() == InputMethod::Vni, true);
        add_sep(menu);
        add_item(menu, CMD_NEW_STYLE, "Đặt dấu kiểu mới (oà, uý)", self.hook.new_style(), true);
        add_item(menu, CMD_AUTO_DETECT, "Tự nhận tiếng Anh và tiếng Việt", self.hook.auto_detect(), true);
        add_item(
            menu,
            CMD_ENGLISH_WORDS,
            if self.elevated {
                "Từ luôn giữ tiếng Anh... (không dùng khi chạy bằng quyền Administrator)"
            } else {
                "Từ luôn giữ tiếng Anh..."
            },
            false,
            !self.elevated,
        );
        let toggle_menu = unsafe { win32::CreatePopupMenu() };
        if !toggle_menu.is_null() {
            let t = self.hook.toggle_hotkey;
            add_item(toggle_menu, CMD_TOGGLE_CTRL_SHIFT, "Ctrl+Shift", t == ToggleHotkey::CtrlShift, true);
            add_item(toggle_menu, CMD_TOGGLE_ALT_Z, "Alt+Z", t == ToggleHotkey::AltZ, true);
            add_submenu(menu, toggle_menu, "Phím bật/tắt tiếng Việt");
        }
        let flip_menu = unsafe { win32::CreatePopupMenu() };
        if !flip_menu.is_null() {
            let f = self.hook.flip_mode;
            add_item(flip_menu, CMD_FLIP_SHIFT, "Shift hai lần", f == FlipKeyMode::DoubleShift, true);
            add_item(flip_menu, CMD_FLIP_CTRL, "Ctrl hai lần", f == FlipKeyMode::DoubleCtrl, true);
            add_item(flip_menu, CMD_FLIP_OFF, "Tắt", f == FlipKeyMode::Off, true);
            add_submenu(menu, flip_menu, "Phím đổi chữ vừa gõ");
        }
        add_item(menu, CMD_PER_APP, "Nhớ bật/tắt theo từng ứng dụng", self.app_memory.enabled, true);
        add_item(menu, CMD_PASSWORD, "Để nguyên phím trong ô mật khẩu của trình duyệt", self.hook.password_check, true);
        add_sep(menu);
        add_item(menu, CMD_SHORTCUTS, "Gõ tắt", self.hook.shortcuts_enabled(), true);
        add_item(
            menu,
            CMD_SHORTCUTS_ENGLISH,
            "Gõ tắt cả khi tắt tiếng Việt",
            self.hook.shortcuts_in_english,
            self.hook.shortcuts_enabled(),
        );
        add_item(
            menu,
            CMD_EDIT_SHORTCUTS,
            if self.elevated {
                "Sửa gõ tắt... (không dùng khi chạy bằng quyền Administrator)"
            } else {
                "Sửa gõ tắt..."
            },
            false,
            !self.elevated,
        );
        add_sep(menu);
        add_item(menu, CMD_STARTUP, "Khởi động cùng Windows", self.startup_checked, true);
        add_item(menu, CMD_UPDATE, "Tự kiểm tra bản mới", self.update_on, true);
        add_sep(menu);
        add_item(menu, CMD_ABOUT, "Giới thiệu", false, true);
        add_item(menu, CMD_EXIT, "Thoát", false, true);

        let mut pt = win32::POINT::default();
        let cmd = unsafe {
            win32::GetCursorPos(&mut pt);
            win32::SetForegroundWindow(self.hwnd);
            let c = win32::TrackPopupMenuEx(
                menu,
                win32::TPM_RIGHTBUTTON | win32::TPM_RETURNCMD | win32::TPM_NONOTIFY,
                pt.x,
                pt.y,
                self.hwnd,
                std::ptr::null(),
            );
            win32::PostMessageW(self.hwnd, win32::WM_NULL, 0, 0);
            win32::DestroyMenu(menu);
            c as usize
        };
        if cmd != 0 {
            self.handle_menu_command(cmd);
        }
    }

    fn handle_menu_command(&mut self, cmd: usize) {
        match cmd {
            CMD_ON => self.toggle(false),
            CMD_TELEX => self.set_method(InputMethod::Telex),
            CMD_VNI => self.set_method(InputMethod::Vni),
            CMD_NEW_STYLE => {
                let v = !self.hook.new_style();
                self.hook.set_new_style(v);
                self.hook.reset();
                self.save_settings();
                self.refresh();
            }
            CMD_AUTO_DETECT => {
                let v = !self.hook.auto_detect();
                self.hook.set_auto_detect(v);
                self.hook.reset();
                self.save_settings();
                self.refresh();
            }
            CMD_FLIP_SHIFT | CMD_FLIP_CTRL | CMD_FLIP_OFF => {
                self.hook.flip_mode = match cmd {
                    CMD_FLIP_SHIFT => FlipKeyMode::DoubleShift,
                    CMD_FLIP_CTRL => FlipKeyMode::DoubleCtrl,
                    _ => FlipKeyMode::Off,
                };
                self.save_settings();
                self.refresh();
            }
            CMD_TOGGLE_CTRL_SHIFT | CMD_TOGGLE_ALT_Z => {
                self.hook.toggle_hotkey = if cmd == CMD_TOGGLE_ALT_Z {
                    ToggleHotkey::AltZ
                } else {
                    ToggleHotkey::CtrlShift
                };
                self.hook.reset();
                self.save_settings();
                self.refresh();
            }
            CMD_SHORTCUTS_ENGLISH => {
                self.hook.shortcuts_in_english = !self.hook.shortcuts_in_english;
                self.hook.reset();
                self.save_settings();
                self.refresh();
            }
            CMD_ENGLISH_WORDS => self.edit_english_words(),
            CMD_PER_APP => {
                self.app_memory.enabled = !self.app_memory.enabled;
                self.save_settings();
                self.refresh();
            }
            CMD_PASSWORD => {
                self.hook.password_check = !self.hook.password_check;
                self.hook.reset();
                self.save_settings();
                self.refresh();
            }
            CMD_SHORTCUTS => {
                let v = !self.hook.shortcuts_enabled();
                self.hook.set_shortcuts_enabled(v);
                self.hook.reset();
                self.save_settings();
                self.refresh();
            }
            CMD_EDIT_SHORTCUTS => self.edit_shortcuts(),
            CMD_STARTUP => self.set_startup(!self.startup_checked),
            CMD_UPDATE => {
                self.update_on = !self.update_on;
                if !self.update_on {
                    self.stop_update_check();
                }
                self.save_update();
                self.refresh();
            }
            CMD_ABOUT => self.show_about(),
            CMD_EXIT => unsafe { win32::PostQuitMessage(0) },
            _ => {}
        }
    }

    fn handle_foreground_event(&mut self, hwnd_fg: HWND) {
        // Out-of-context events can arrive after a newer activation. Keys
        // already sample the foreground directly. Don't discard their word
        // or load the language setting of a window that no longer has focus.
        if hwnd_fg != unsafe { win32::GetForegroundWindow() } {
            return;
        }
        self.hook.foreground_changed(hwnd_fg);
        let (exe, shell) = self.get_real_app_exe(hwnd_fg);
        let mut refresh = !shell && self.watch_integrity(hwnd_fg);
        let saved = exe.as_deref().and_then(|e| self.app_memory.on_app_activated(e));
        if let Some(s) = saved {
            if self.hook.enabled != s {
                self.hook.enabled = s;
                self.hook.reset();
                refresh = true;
            }
        }
        if self.keys_hidden && features::admin_notice_due(self.hook.enabled, self.admin_notice_shown) {
            self.show_admin_notice();
        } else if refresh {
            self.refresh();
        }
    }

    fn watch_integrity(&mut self, front: HWND) -> bool {
        let mut pid = 0u32;
        if !front.is_null() {
            unsafe { win32::GetWindowThreadProcessId(front, &mut pid) };
        }
        let hidden = pid != 0
            && pid != self.own_pid
            && features::keys_hidden(self.own_integrity, integrity_of(pid));
        if hidden == self.keys_hidden {
            return false;
        }
        self.keys_hidden = hidden;
        true
    }

    fn show_admin_notice(&mut self) {
        self.admin_notice_shown = true;
        if let Ok(k) = win32::HkcuKey::create(SETTINGS_KEY) {
            let _ = k.set_dword("AdminNotice", 1);
        }
        self.add_or_update_tray(true, Some(ADMIN_NOTICE_TITLE), Some(ADMIN_NOTICE_TEXT));
    }

    fn get_real_app_exe(&mut self, target_hwnd: HWND) -> (Option<String>, bool) {
        if target_hwnd.is_null() {
            return (None, false);
        }
        let mut pid = 0u32;
        unsafe { win32::GetWindowThreadProcessId(target_hwnd, &mut pid) };
        if pid == self.own_pid {
            return (None, true);
        }
        if pid == 0 {
            return (None, false);
        }
        let proc = unsafe { win32::OpenProcess(win32::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if proc.is_null() {
            return (None, false);
        }
        let mut len = self.exe_path_buf.len() as u32;
        let ok = unsafe {
            win32::QueryFullProcessImageNameW(proc, 0, self.exe_path_buf.as_mut_ptr(), &mut len)
        };
        unsafe { win32::CloseHandle(proc) };
        if ok == 0 || len == 0 {
            return (None, false);
        }
        let full = String::from_utf16_lossy(&self.exe_path_buf[..len as usize]);
        let exe = Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if exe.is_empty() {
            return (None, false);
        }
        let cls_len = unsafe {
            win32::GetClassNameW(
                target_hwnd,
                self.cls_name_buf.as_mut_ptr(),
                self.cls_name_buf.len() as i32,
            )
        };
        let class_name = if cls_len > 0 {
            String::from_utf16_lossy(&self.cls_name_buf[..cls_len as usize])
        } else {
            String::new()
        };
        if features::is_ignored_window(&exe, &class_name, &self.own_exe_name) {
            return (None, true);
        }
        (Some(exe), false)
    }

    fn toggle(&mut self, from_hook: bool) {
        if from_hook {
            self.toggles = self.toggles.wrapping_add(1);
            let fg = unsafe { win32::GetForegroundWindow() };
            if let Some(fg_app) = self.get_real_app_exe(fg).0 {
                self.app_memory.set_current_app(&fg_app);
            }
        }
        self.hook.enabled = !self.hook.enabled;
        self.hook.reset();
        if let Some(app_to_save) = self.app_memory.record_toggle(self.hook.enabled) {
            save_app_state(&app_to_save, self.hook.enabled);
        }
        self.save_settings();
        if self.keys_hidden && features::admin_notice_due(self.hook.enabled, self.admin_notice_shown) {
            self.show_admin_notice();
        } else {
            self.refresh();
        }
    }

    fn set_method(&mut self, m: InputMethod) {
        self.hook.set_method(m);
        self.hook.reset();
        self.save_settings();
        self.refresh();
    }

    fn edit_shortcuts(&mut self) {
        if self.elevated {
            return;
        }
        let current = self.shortcuts.clone();
        let hook_ptr = &mut self.hook as *mut KeyboardHook;
        let mut pause = |on: bool| {
            let h = unsafe { &mut *hook_ptr };
            h.paused = on;
            h.reset();
        };
        let updated = shortcuts_dialog::show(&current, &mut pause);
        self.hook.paused = false;
        if let Some(map) = updated {
            queue_shortcut_deletes(&mut self.pending_shortcut_deletes, &current, &map);
            self.shortcuts = map.clone();
            self.hook.set_shortcuts(map);
            if let Err(code) = save_shortcuts(&self.shortcuts, Some(&mut self.pending_shortcut_deletes)) {
                let message = win32::to_wide(&format!(
                    "Windows báo lỗi {} khi lưu gõ tắt. Bạn có thể xuất danh sách ra file trước khi thoát vietype.",
                    code
                ));
                let title = win32::to_wide("vietype");
                unsafe { win32::MessageBoxW(self.hwnd, message.as_ptr(), title.as_ptr(), win32::MB_OK) };
            }
        }
    }

    fn edit_english_words(&mut self) {
        if self.elevated {
            return;
        }
        let current = self.english_words.clone();
        let hook_ptr = &mut self.hook as *mut KeyboardHook;
        let mut pause = |on: bool| {
            let h = unsafe { &mut *hook_ptr };
            h.paused = on;
            h.reset();
        };
        let updated = words_dialog::show(&current, &mut pause);
        self.hook.paused = false;
        if let Some(list) = updated {
            self.english_words = list;
            self.hook.set_always_english(self.english_words.clone());
            self.hook.reset();
            if let Ok(k) = win32::HkcuKey::create(SETTINGS_KEY) {
                let _ = k.set_string("EnglishWords", &self.english_words.format());
            }
        }
    }

    fn load_english_words(&mut self) {
        // Like the shortcut table, an elevated copy uses none: any program can write the key.
        if self.elevated {
            self.english_words = WordList::new();
        } else if let Some(k) = win32::HkcuKey::open_read(SETTINGS_KEY) {
            self.english_words = WordList::parse(&k.get_string("EnglishWords").unwrap_or_default());
        }
        self.hook.set_always_english(self.english_words.clone());
    }

    fn refresh(&mut self) {
        self.add_or_update_tray(false, None, None);
    }

    fn add_or_update_tray(&mut self, show_balloon: bool, title: Option<&str>, text: Option<&str>) {
        if self.hwnd.is_null() {
            return;
        }
        if show_balloon {
            self.update_balloon = false;
        }
        let mut tip = String::from(if self.hook.broken {
            "vietype: không nhận được phím, hãy thoát và mở lại"
        } else if !self.hook.enabled {
            "vietype: tắt (tiếng Anh)"
        } else if self.keys_hidden {
            "vietype: không gõ được ở cửa sổ quyền Administrator"
        } else if self.hook.method() == InputMethod::Telex {
            "vietype: tiếng Việt, Telex"
        } else {
            "vietype: tiếng Việt, VNI"
        });
        if self.tables_failed {
            tip.push_str(" (thiếu bảng từ)");
        }
        if self.update_on && update_check::newer(self.update_result, update_check::parse_version(VERSION)) {
            if let Some(v) = update_check::text(self.update_result) {
                tip.push_str(&format!(" (có bản mới {})", v));
            }
        }

        let mut nid = tray_icon_data(self.hwnd);
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = if self.hook.enabled { self.icon_on } else { self.icon_off };
        win32::write_wide_buf(&mut nid.szTip, &tip);
        nid.uFlags = win32::NIF_MESSAGE | win32::NIF_ICON | win32::NIF_TIP;

        if show_balloon {
            nid.uFlags |= win32::NIF_INFO;
            if let Some(t) = title {
                win32::write_wide_buf(&mut nid.szInfoTitle, t);
            }
            if let Some(b) = text {
                win32::write_wide_buf(&mut nid.szInfo, b);
            }
            nid.dwInfoFlags = win32::NIIF_INFO;
            nid.uTimeoutOrVersion = 5000;
        }

        if self.tray_added {
            self.tray_added = unsafe { win32::Shell_NotifyIconW(win32::NIM_MODIFY, &nid) != 0 };
        }
        if !self.tray_added {
            self.tray_added = unsafe { win32::Shell_NotifyIconW(win32::NIM_ADD, &nid) != 0 };
            if !self.tray_added {
                self.tray_added = unsafe { win32::Shell_NotifyIconW(win32::NIM_MODIFY, &nid) != 0 };
            }
        }
        if !self.tray_added && !self.tray_retrying && !self.closing {
            self.tray_retries = 0;
            self.tray_retrying = unsafe {
                win32::SetTimer(self.hwnd, TRAY_RETRY_TIMER, TRAY_RETRY_MS, std::ptr::null()) != 0
            };
        }
    }

    fn stop_tray_retry(&mut self) {
        if !self.tray_retrying {
            return;
        }
        unsafe { win32::KillTimer(self.hwnd, TRAY_RETRY_TIMER) };
        self.tray_retrying = false;
    }

    fn remove_tray_icon(&mut self) {
        self.stop_tray_retry();
        if !self.tray_added || self.hwnd.is_null() {
            return;
        }
        let nid = tray_icon_data(self.hwnd);
        unsafe { win32::Shell_NotifyIconW(win32::NIM_DELETE, &nid) };
        self.tray_added = false;
    }

    fn update_tick(&mut self) {
        if self.hook.broken {
            return;
        }
        let now = win32::utc_now_dotnet_ticks();
        let next = update_check::next(
            self.update_on,
            self.update_notice_shown,
            self.update_busy,
            self.settled,
            now,
            self.update_last,
        );
        if next == update_check::WAIT {
            return;
        }
        self.update_last = now;
        if next == update_check::RESET {
            self.save_update();
            return;
        }
        if next == update_check::NOTICE {
            self.update_notice_shown = true;
            self.save_update();
            self.add_or_update_tray(true, Some(UPDATE_NOTICE_TITLE), Some(UPDATE_NOTICE_TEXT));
            return;
        }
        self.save_update();
        self.start_update_check();
    }

    fn start_update_check(&mut self) {
        let exe = self.own_exe_path.clone();
        self.update_child = Arc::default();
        let slot = self.update_child.clone();
        self.update_busy = std::thread::Builder::new()
            .name("vietype update check".to_string())
            .spawn(move || {
                // Serialize launch with cancellation. A user can disable checks
                // after this worker is scheduled but before it starts.
                let started = slot.lock().is_ok_and(|mut state| {
                    state.start(|| {
                        Command::new(&exe)
                            .arg(update_check::CHILD_SWITCH)
                            .creation_flags(win32::CREATE_NO_WINDOW)
                            .spawn()
                    })
                });
                let mut code = update_check::NO_ANSWER;
                if started {
                    let deadline = Instant::now() + Duration::from_millis(update_check::WAIT_MS as u64);
                    while let Ok(mut state) = slot.lock() {
                        let Some(child) = &mut state.child else { break };
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                code = status.code().unwrap_or(update_check::NO_ANSWER);
                            }
                            Ok(None) if Instant::now() < deadline => {
                                drop(state);
                                std::thread::sleep(Duration::from_millis(50));
                                continue;
                            }
                            _ => {
                                let _ = child.kill();
                                let _ = child.wait();
                            }
                        }
                        state.child = None;
                        break;
                    }
                }
                let hwnd = TRAY_HWND_GLOBAL.load(Ordering::SeqCst);
                if !hwnd.is_null() {
                    unsafe { win32::PostMessageW(hwnd, WM_APP_UPDATE, 0, code as isize) };
                }
            })
            .is_ok();
    }

    fn stop_update_check(&mut self) {
        if let Ok(mut state) = self.update_child.lock() {
            state.cancel();
        }
    }

    fn update_answer(&mut self, code: i32) {
        self.update_asked = true;
        let current = update_check::parse_version(VERSION);
        self.update_result = update_check::merge_result(self.update_result, code, current);
        let tell = update_check::tell(self.update_result, current, self.update_told);
        if tell {
            self.update_told = self.update_result;
        }
        self.save_update();
        if !tell {
            self.refresh();
            return;
        }
        let ver_s = update_check::text(self.update_result).unwrap_or_default();
        let title = format!("Có bản vietype mới: {}", ver_s);
        let body = format!(
            "Bạn đang dùng bản {}. Bấm vào thông báo này để mở trang tải về trên GitHub. vietype không tự tải hay tự cài gì.",
            VERSION
        );
        self.add_or_update_tray(true, Some(&title), Some(&body));
        self.update_balloon = true;
    }

    fn save_update(&self) {
        if let Ok(k) = win32::HkcuKey::create(SETTINGS_KEY) {
            let _ = k.set_dword("UpdateCheck", if self.update_on { 1 } else { 0 });
            if self.update_notice_shown {
                let _ = k.set_dword("UpdateNotice", 1);
            }
            if self.update_last > 0 {
                let _ = k.set_qword("UpdateLast", self.update_last);
            }
            if self.update_asked {
                let _ = k.set_dword("UpdateResult", self.update_result);
            }
            if self.update_told != 0 {
                let _ = k.set_dword("UpdateTold", self.update_told);
            }
        }
    }

    fn load_usage(&mut self) {
        if self.usage_loaded {
            return;
        }
        self.usage_loaded = true;
        let mut too_many = false;
        if let Some(k) = win32::HkcuKey::open_rw(USAGE_KEY) {
            too_many = k.value_count() > Usage::MAX_VALUES;
            if !too_many {
                for (name, kind, data) in k.enum_values() {
                    let ok = if kind == win32::REG_SZ {
                        let s = win32::registry_string(&data);
                        self.usage.load(&name, &s)
                    } else {
                        false
                    };
                    if !ok {
                        let _ = k.delete_value(&name);
                    }
                }
            }
        }
        if too_many {
            win32::HkcuKey::delete_tree(USAGE_KEY);
        }
    }

    fn flush_usage(&mut self, always: bool) {
        let words = self.hook.composer.words_ended.wrapping_sub(self.seen_words);
        let flips = self.hook.composer.flips.wrapping_sub(self.seen_flips);
        let restores = self.hook.composer.restores.wrapping_sub(self.seen_restores);
        let switches = self.toggles.wrapping_sub(self.seen_toggles);
        let changed = words != 0 || flips != 0 || restores != 0 || switches != 0;
        if !changed && !always {
            return;
        }
        self.seen_words = self.hook.composer.words_ended;
        self.seen_flips = self.hook.composer.flips;
        self.seen_restores = self.hook.composer.restores;
        self.seen_toggles = self.toggles;
        self.load_usage();
        let today = win32::local_today();
        if changed {
            self.usage.add(today, VERSION, words, flips, switches, restores);
        }
        let gone = self.usage.expire(today);
        let row = if changed { self.usage.row(today) } else { None };
        if row.is_none() && gone.is_empty() {
            return;
        }
        if let Ok(k) = win32::HkcuKey::create(USAGE_KEY) {
            if let Some(ref r) = row {
                let _ = k.set_string(&Usage::name(today), r);
            }
            for name in gone {
                let _ = k.delete_value(&name);
            }
        }
    }

    fn about_text(&self) -> String {
        let mut s = String::with_capacity(2400);
        if self.tables_failed {
            s.push_str("Lưu ý: ");
            s.push_str(TABLES_WARNING);
            s.push_str("\n\n");
        }
        if self.hook.removed > 0 {
            s.push_str(&format!(
                "Từ lúc mở, Windows đã ngắt vietype khỏi bàn phím {} lần và vietype đã tự nối lại.\n\n",
                self.hook.removed
            ));
        }
        s.push_str("Gõ tiếng Việt bằng Telex hoặc VNI.\n\n");
        s.push_str(
            "vietype không lưu phím bạn gõ và không gửi phím hay chữ bạn gõ đi đâu. Nó chỉ nhớ chữ đang gõ và \
            chữ vừa gõ xong, trong bộ nhớ, và bỏ đi khi bạn bấm chuột, bấm phím mũi tên hay đổi cửa sổ.\n\n",
        );
        s.push_str(
            "Kiểm tra bản mới: nhiều nhất mỗi ngày một lần, vietype hỏi GitHub (api.github.com) số phiên bản \
            mới nhất của vietype. Câu hỏi này giống hệt nhau ở mọi máy: không kèm phím, chữ, cài đặt hay mã \
            nhận dạng nào. GitHub thấy địa chỉ IP của máy bạn, như khi bạn mở một trang web. vietype không tự \
            tải và không tự cài gì. Muốn tắt, bấm chuột phải vào biểu tượng và bỏ chọn \"Tự kiểm tra bản mới\".\n",
        );
        let when = win32::format_local_from_dotnet_ticks(self.update_last);
        s.push_str(&update_check::status(
            self.update_on,
            self.update_asked,
            self.update_result,
            update_check::parse_version(VERSION),
            &when,
        ));
        s.push_str("\n\n");
        s.push_str(
            "Số liệu sử dụng: mỗi ngày vietype đếm bốn con số: số chữ bạn gõ xong khi vietype đang bật, số lần \
            bạn bấm Shift hai lần để đổi chữ, số lần bạn bấm Ctrl+Shift, và số lần vietype tự trả lại phím đã \
            gõ. Đó chỉ là số đếm: không có phím, không có chữ, không có tên chương trình. Chúng nằm trên máy \
            này, trong registry ở HKCU\\Software\\vietype\\Usage, được giữ 30 ngày, và vietype không gửi chúng \
            đi đâu. Nút \"Chép số liệu\" chép các con số này vào bảng tạm (clipboard) để bạn dán vào tin nhắn, \
            nếu bạn muốn gửi cho người làm vietype.\n",
        );
        s.push_str(&self.usage.total());
        s.push_str("\n\n");
        s.push_str(
            "Khi gặp lỗi, vietype ghi một báo cáo vào file crash.txt trong thư mục \
            %LOCALAPPDATA%\\vietype. Báo cáo chỉ có tên lỗi, vị trí lỗi trong mã nguồn, phiên bản \
            vietype và phiên bản Windows. Nó không chứa phím hay chữ bạn gõ, và vietype không gửi \
            nó đi đâu.\n\n",
        );
        s.push_str(
            "Trong ô mật khẩu, vietype để nguyên phím bạn gõ và không nhớ gì. Nó nhận ra ô mật \
            khẩu của Windows và của trình duyệt (Chrome, Edge, Cốc Cốc, Firefox) bằng cách hỏi \
            Windows một câu có hoặc không; nó không bao giờ đọc chữ trong ô. Nếu một chương \
            trình không trả lời, hãy tắt tiếng Việt (Ctrl+Shift) trước khi gõ mật khẩu.\n\n",
        );
        s.push_str(
            "Cài đặt, trạng thái theo ứng dụng, bảng gõ tắt và số liệu sử dụng nằm trong registry ở HKCU\\Software\\vietype.\n\n",
        );
        s.push_str(
            "Bảng tần suất từ tiếng Anh và tiếng Việt lấy từ wordfreq của Robyn Speer \
            (github.com/rspeer/wordfreq), giấy phép CC BY-SA 4.0. Danh sách từ ghép tiếng Việt \
            lấy từ Wiktionary tiếng Anh (en.wiktionary.org, qua kaikki.org), giấy phép CC BY-SA 4.0.",
        );
        s
    }

    fn show_about(&mut self) {
        self.flush_usage(true);
        let newer = self.update_on
            && update_check::newer(self.update_result, update_check::parse_version(VERSION));
        let text = self.about_text();
        let button = about_box(&text, newer);
        if button == ABOUT_OPEN {
            open_releases();
        } else if button == ABOUT_COPY {
            let summary = self.usage.summary(VERSION);
            let msg = if copy_text(self.hwnd, &summary) {
                format!(
                    "Đã chép số liệu sử dụng vào bảng tạm. Đây là toàn bộ những gì đã chép:\n\n{}\n\
                    Muốn gửi, hãy dán (Ctrl+V) vào tin nhắn cho người làm vietype hoặc vào một issue ở github.com/tuanopoly/vietype/issues.",
                    summary
                )
            } else {
                COPY_FAILED_TEXT.to_string()
            };
            let mw = win32::to_wide(&msg);
            let cap = win32::to_wide("vietype");
            unsafe {
                win32::MessageBoxW(
                    std::ptr::null_mut(),
                    mw.as_ptr(),
                    cap.as_ptr(),
                    win32::MB_OK | win32::MB_ICONINFORMATION,
                );
            }
        }
    }

    fn load_settings(&mut self) {
        let Some(k) = win32::HkcuKey::open_read(SETTINGS_KEY) else {
            return;
        };
        let read_bool = |name: &str, fallback: bool| -> bool {
            k.get_dword(name).map(|v| v != 0).unwrap_or(fallback)
        };
        self.hook.enabled = read_bool("Enabled", true);
        self.hook.set_method(
            if k.get_string("Method").as_deref() == Some("vni") {
                InputMethod::Vni
            } else {
                InputMethod::Telex
            },
        );
        self.hook.set_new_style(read_bool("NewStyle", false));
        self.hook.set_auto_detect(read_bool("AutoRestore", true));
        self.hook.flip_mode = match k.get_dword("FlipKeyMode") {
            Some(v) => FlipKeyMode::from_i32(v),
            None if read_bool("FlipKey", true) => FlipKeyMode::DoubleShift,
            None => FlipKeyMode::Off,
        };
        self.hook.toggle_hotkey = ToggleHotkey::from_i32(k.get_dword("ToggleHotkey").unwrap_or(0));
        self.hook.shortcuts_in_english = read_bool("ShortcutsInEnglish", false);
        self.app_memory.enabled = read_bool("PerApp", true);
        self.hook.set_shortcuts_enabled(read_bool("ShortcutsEnabled", true));
        self.hook.password_check = read_bool("PasswordCheck", true);
        self.admin_notice_shown = read_bool("AdminNotice", false);
        self.update_on = read_bool("UpdateCheck", true);
        self.update_notice_shown = read_bool("UpdateNotice", false);
        self.update_last = k.get_qword("UpdateLast").unwrap_or(0);
        if let Some(res) = k.get_dword("UpdateResult") {
            self.update_asked = true;
            self.update_result = if update_check::is_version(res)
                || res == update_check::NO_PLATFORM_BUILD
            {
                res
            } else {
                update_check::NO_ANSWER
            };
        }
        self.update_told = k.get_dword("UpdateTold").unwrap_or(0);
    }

    fn save_settings(&self) {
        if let Ok(k) = win32::HkcuKey::create(SETTINGS_KEY) {
            let _ = k.set_dword("Enabled", if self.hook.enabled { 1 } else { 0 });
            let _ = k.set_string(
                "Method",
                if self.hook.method() == InputMethod::Vni { "vni" } else { "telex" },
            );
            let _ = k.set_dword("NewStyle", if self.hook.new_style() { 1 } else { 0 });
            let _ = k.set_dword("AutoRestore", if self.hook.auto_detect() { 1 } else { 0 });
            let _ = k.set_dword("FlipKey", if self.hook.flip_mode == FlipKeyMode::Off { 0 } else { 1 });
            let _ = k.set_dword("FlipKeyMode", self.hook.flip_mode.as_i32());
            let _ = k.set_dword("ToggleHotkey", self.hook.toggle_hotkey.as_i32());
            let _ = k.set_dword("ShortcutsInEnglish", if self.hook.shortcuts_in_english { 1 } else { 0 });
            let _ = k.set_dword("PerApp", if self.app_memory.enabled { 1 } else { 0 });
            let _ = k.set_dword("ShortcutsEnabled", if self.hook.shortcuts_enabled() { 1 } else { 0 });
            let _ = k.set_dword("PasswordCheck", if self.hook.password_check { 1 } else { 0 });
        }
    }

    fn load_app_states(&mut self) {
        let mut saved = Vec::new();
        if let Some(k) = win32::HkcuKey::open_read(APPS_KEY) {
            for (name, kind, data) in k.enum_values() {
                if !name.is_empty() && kind == win32::REG_DWORD && data.len() >= 4 {
                    let v = i32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                    saved.push((name, v != 0));
                }
            }
        }
        self.app_memory.load(&saved);
    }

    fn load_shortcuts(&mut self) {
        if self.elevated {
            self.shortcuts = features::default_shortcuts();
            self.hook.set_shortcuts(self.shortcuts.clone());
            return;
        }
        let Some(k) = win32::HkcuKey::open_read(SHORTCUTS_KEY) else {
            self.shortcuts = features::default_shortcuts();
            self.hook.set_shortcuts(self.shortcuts.clone());
            let _ = save_shortcuts(&self.shortcuts, None);
            return;
        };
        let mut map = ShortcutMap::new();
        for (name, kind, data) in k.enum_values() {
            if !features::is_shortcut_key(&name) || kind != win32::REG_SZ {
                continue;
            }
            let val = features::clean_expansion(&win32::registry_string(&data));
            if !val.is_empty() {
                map.insert(name, val);
            }
            if map.len() >= features::MAX_SHORTCUTS {
                break;
            }
        }
        self.shortcuts = map;
        self.hook.set_shortcuts(self.shortcuts.clone());
    }

    fn set_startup(&mut self, on: bool) {
        let res = win32::HkcuKey::create(RUN_KEY).and_then(|k| {
            if on {
                k.set_string("vietype", &format!("\"{}\"", self.own_exe_path))
            } else {
                let _ = k.delete_value("vietype");
                Ok(())
            }
        });
        match res {
            Ok(()) => self.startup_checked = on,
            Err(code) => {
                let msg = win32::to_wide(&format!(
                    "Không đổi được cài đặt khởi động: lỗi Windows {}",
                    code
                ));
                let cap = win32::to_wide("vietype");
                unsafe {
                    win32::MessageBoxW(std::ptr::null_mut(), msg.as_ptr(), cap.as_ptr(), win32::MB_OK);
                }
            }
        }
    }
}

impl Drop for TrayApp {
    fn drop(&mut self) {
        self.closing = true;
        self.stop_update_check();
        self.flush_usage(false);
        if !self.hwnd.is_null() {
            unsafe { win32::KillTimer(self.hwnd, HOOK_TIMER) };
        }
        if !self.win_event_hook.is_null() {
            unsafe { win32::UnhookWinEvent(self.win_event_hook) };
            self.win_event_hook = std::ptr::null_mut();
        }
        self.hook.unhook();
        self.remove_tray_icon();
        TRAY_HWND_GLOBAL.store(std::ptr::null_mut(), Ordering::SeqCst);
        if !self.hwnd.is_null() {
            unsafe { win32::DestroyWindow(self.hwnd) };
            self.hwnd = std::ptr::null_mut();
        }
        let cls_w = win32::to_wide(WINDOW_CLASS_NAME);
        unsafe { win32::UnregisterClassW(cls_w.as_ptr(), self.h_instance) };
        if !self.icon_on.is_null() {
            unsafe { win32::DestroyIcon(self.icon_on) };
            self.icon_on = std::ptr::null_mut();
        }
        if !self.icon_off.is_null() {
            unsafe { win32::DestroyIcon(self.icon_off) };
            self.icon_off = std::ptr::null_mut();
        }
        ACTIVE_APP.with(|c| {
            if std::ptr::eq(c.get(), self) {
                c.set(std::ptr::null_mut());
            }
        });
    }
}

fn tray_icon_data(hwnd: HWND) -> win32::NOTIFYICONDATAW {
    win32::NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<win32::NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        ..Default::default()
    }
}

fn add_item(menu: win32::HMENU, id: usize, text: &str, checked: bool, enabled: bool) {
    let mut flags = win32::MF_STRING;
    if checked {
        flags |= win32::MF_CHECKED;
    }
    if !enabled {
        flags |= win32::MF_GRAYED;
    }
    let w = win32::to_wide(text);
    unsafe { win32::AppendMenuW(menu, flags, id, w.as_ptr()) };
}

fn add_submenu(menu: win32::HMENU, sub: win32::HMENU, text: &str) {
    let w = win32::to_wide(text);
    unsafe { win32::AppendMenuW(menu, win32::MF_POPUP, sub as usize, w.as_ptr()) };
}

fn toggle_name(t: ToggleHotkey) -> &'static str {
    match t {
        ToggleHotkey::CtrlShift => "Ctrl+Shift",
        ToggleHotkey::AltZ => "Alt+Z",
    }
}

fn add_sep(menu: win32::HMENU) {
    unsafe { win32::AppendMenuW(menu, win32::MF_SEPARATOR, 0, std::ptr::null()) };
}

fn save_app_state(exe_name: &str, on: bool) {
    if let Ok(k) = win32::HkcuKey::create(APPS_KEY) {
        let _ = k.set_dword(exe_name, if on { 1 } else { 0 });
    }
}

fn queue_shortcut_deletes(pending: &mut Vec<String>, previous: &ShortcutMap, map: &ShortcutMap) {
    // A failed save leaves the edited list in memory. Retry any outstanding
    // removals unless the user has since put the shortcut back.
    pending.retain(|name| !map.contains_key(name));
    for (name, _) in previous.iter() {
        if !map.contains_key(name) {
            pending.push(name.to_owned());
        }
    }
}

fn save_shortcuts(map: &ShortcutMap, pending: Option<&mut Vec<String>>) -> Result<(), i32> {
    let (key, created) = win32::HkcuKey::create_with_disposition(SHORTCUTS_KEY)?;
    // Seed defaults only on first creation. A failed read of an existing
    // key must never replace the user's values.
    if pending.is_none() && !created {
        return Ok(());
    }
    write_shortcuts(map, pending, |k, v| key.set_string(k, v), |k| key.delete_value(k))
}

fn write_shortcuts(
    map: &ShortcutMap,
    pending: Option<&mut Vec<String>>,
    mut write: impl FnMut(&str, &str) -> Result<(), i32>,
    mut remove: impl FnMut(&str) -> Result<(), i32>,
) -> Result<(), i32> {
    // Write first. Only remove shortcuts the user saw and chose to delete.
    for (name, value) in map.iter() {
        write(name, value)?;
    }
    if let Some(pending) = pending {
        while let Some(name) = pending.last() {
            match remove(name) {
                Ok(()) | Err(win32::ERROR_FILE_NOT_FOUND) => { pending.pop(); }
                Err(code) => return Err(code),
            }
        }
    }
    Ok(())
}

fn startup_path() -> Option<String> {
    win32::HkcuKey::open_read(RUN_KEY)?.get_string("vietype")
}

fn open_releases() {
    let _ = std::thread::spawn(|| {
        let op = win32::to_wide("open");
        let url = win32::to_wide(update_check::RELEASES_URL);
        unsafe {
            win32::ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                win32::SW_SHOW,
            );
        }
    });
}

fn copy_text(owner: HWND, text: &str) -> bool {
    let wide = win32::to_wide(text);
    let bytes = wide.len() * 2;
    let mem = unsafe { win32::GlobalAlloc(win32::GMEM_MOVEABLE, bytes) };
    if mem.is_null() {
        return false;
    }
    let p = unsafe { win32::GlobalLock(mem) };
    if p.is_null() {
        unsafe { win32::GlobalFree(mem) };
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p as *mut u16, wide.len());
        win32::GlobalUnlock(mem);
    }
    let mut open = false;
    for _ in 0..5 {
        if unsafe { win32::OpenClipboard(owner) != 0 } {
            open = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if !open {
        unsafe { win32::GlobalFree(mem) };
        return false;
    }
    let ok = unsafe {
        win32::EmptyClipboard() != 0 && !win32::SetClipboardData(win32::CF_UNICODETEXT, mem).is_null()
    };
    unsafe { win32::CloseClipboard() };
    if !ok {
        unsafe { win32::GlobalFree(mem) };
    }
    ok
}

fn about_box(text: &str, with_open: bool) -> i32 {
    let open_w = win32::to_wide("Mở trang tải về");
    let copy_w = win32::to_wide("Chép số liệu");
    let close_w = win32::to_wide("Đóng");
    let buttons = if with_open {
        vec![
            win32::TASKDIALOG_BUTTON {
                nButtonID: ABOUT_OPEN,
                pszButtonText: open_w.as_ptr(),
            },
            win32::TASKDIALOG_BUTTON {
                nButtonID: ABOUT_COPY,
                pszButtonText: copy_w.as_ptr(),
            },
            win32::TASKDIALOG_BUTTON {
                nButtonID: win32::IDCANCEL,
                pszButtonText: close_w.as_ptr(),
            },
        ]
    } else {
        vec![
            win32::TASKDIALOG_BUTTON {
                nButtonID: ABOUT_COPY,
                pszButtonText: copy_w.as_ptr(),
            },
            win32::TASKDIALOG_BUTTON {
                nButtonID: win32::IDCANCEL,
                pszButtonText: close_w.as_ptr(),
            },
        ]
    };

    let title_w = win32::to_wide("Giới thiệu vietype");
    let main_w = win32::to_wide(&format!("vietype {}", VERSION));
    let content_w = win32::to_wide(text);

    let config = win32::TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<win32::TASKDIALOGCONFIG>() as u32,
        hwndParent: std::ptr::null_mut(),
        hInstance: std::ptr::null_mut(),
        dwFlags: win32::TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: 0,
        pszWindowTitle: title_w.as_ptr(),
        hMainIcon: 65533usize as *const u16, // TD_INFORMATION_ICON
        pszMainInstruction: main_w.as_ptr(),
        pszContent: content_w.as_ptr(),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: win32::IDCANCEL,
        cRadioButtons: 0,
        pRadioButtons: std::ptr::null(),
        nDefaultRadioButton: 0,
        pszVerificationText: std::ptr::null(),
        pszExpandedInformation: std::ptr::null(),
        pszExpandedControlText: std::ptr::null(),
        pszCollapsedControlText: std::ptr::null(),
        hFooterIcon: std::ptr::null(),
        pszFooter: std::ptr::null(),
        pfCallback: std::ptr::null(),
        lpCallbackData: 0,
        cxWidth: 420,
    };

    let mut btn = win32::IDCANCEL;
    let hr = unsafe {
        win32::TaskDialogIndirect(&config, &mut btn, std::ptr::null_mut(), std::ptr::null_mut())
    };
    if hr == 0 {
        return btn;
    }

    let fallback = win32::to_wide(&format!("vietype {}\n\n{}", VERSION, text));
    unsafe {
        win32::MessageBoxW(
            std::ptr::null_mut(),
            fallback.as_ptr(),
            title_w.as_ptr(),
            win32::MB_OK | win32::MB_ICONINFORMATION,
        );
    }
    win32::IDCANCEL
}

fn integrity_of(pid: u32) -> i32 {
    unsafe {
        let proc = win32::OpenProcess(win32::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc.is_null() {
            return 0;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let ok = win32::OpenProcessToken(proc, win32::TOKEN_QUERY, &mut token) != 0;
        win32::CloseHandle(proc);
        if !ok || token.is_null() {
            return 0;
        }
        let mut buf = [0u8; INTEGRITY_BUFFER_BYTES];
        let mut needed = 0u32;
        let ok2 = win32::GetTokenInformation(
            token,
            win32::TOKEN_INTEGRITY_LEVEL,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut needed,
        ) != 0;
        let mut level = 0i32;
        if ok2 {
            let sid = *(buf.as_ptr() as *const *mut c_void);
            if !sid.is_null() {
                let count = *win32::GetSidSubAuthorityCount(sid) as u32;
                if count > 0 {
                    level = *win32::GetSidSubAuthority(sid, count - 1) as i32;
                }
            }
        }
        win32::CloseHandle(token);
        level
    }
}

fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if win32::OpenProcessToken(win32::GetCurrentProcess(), win32::TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = 0u32;
        let mut ret_len = 0u32;
        let ok = win32::GetTokenInformation(
            token,
            win32::TOKEN_ELEVATION_CLASS,
            (&mut elevation as *mut u32).cast(),
            4,
            &mut ret_len,
        ) != 0;
        win32::CloseHandle(token);
        ok && elevation != 0
    }
}

// Renders a DPI-aware 32-bit ARGB rounded-square V/E tray icon with 4x4 supersampling.
pub fn make_icon(on: bool) -> HICON {
    let size = unsafe { win32::GetSystemMetrics(win32::SM_CXSMICON) }.clamp(16, 64) as usize;
    let mask_stride = size.div_ceil(32) * 4;
    let header_size = 40usize;
    let xor_size = size * size * 4;
    let and_size = mask_stride * size;
    let mut buf = vec![0u8; header_size + xor_size + and_size];

    buf[0..4].copy_from_slice(&(header_size as i32).to_le_bytes());
    buf[4..8].copy_from_slice(&(size as i32).to_le_bytes());
    buf[8..12].copy_from_slice(&((size * 2) as i32).to_le_bytes());
    buf[12] = 1;
    buf[14] = 32;
    buf[20..24].copy_from_slice(&(xor_size as i32).to_le_bytes());

    let (bg_r, bg_g, bg_b) = if on { (218.0, 37.0, 29.0) } else { (90.0, 90.0, 90.0) };
    let radius = 0.25f64;
    let inner = 0.5 - radius;
    let r2 = radius * radius;
    let sz_f = size as f64;

    for py in 0..size {
        let row_off = header_size + (size - 1 - py) * size * 4;
        for px in 0..size {
            let mut bg_hits = 0u32;
            let mut fg_hits = 0u32;
            for sy in 0..4 {
                let v = (py as f64 + (sy as f64 + 0.5) * 0.25) / sz_f;
                let dy = ((v - 0.5).abs() - inner).max(0.0);
                let dy2 = dy * dy;
                for sx in 0..4 {
                    let u = (px as f64 + (sx as f64 + 0.5) * 0.25) / sz_f;
                    let dx = ((u - 0.5).abs() - inner).max(0.0);
                    if dx * dx + dy2 <= r2 {
                        bg_hits += 1;
                        let hit = if on { in_letter_v(u, v) } else { in_letter_e(u, v) };
                        if hit {
                            fg_hits += 1;
                        }
                    }
                }
            }
            if bg_hits == 0 {
                continue;
            }
            let fg_frac = (fg_hits as f64) / (bg_hits as f64);
            let r = (bg_r + (255.0 - bg_r) * fg_frac).round() as u8;
            let g = (bg_g + (255.0 - bg_g) * fg_frac).round() as u8;
            let b = (bg_b + (255.0 - bg_b) * fg_frac).round() as u8;
            let a = ((bg_hits * 255 + 8) / 16) as u8;
            let o = row_off + px * 4;
            buf[o] = b;
            buf[o + 1] = g;
            buf[o + 2] = r;
            buf[o + 3] = a;
        }
    }
    unsafe {
        win32::CreateIconFromResourceEx(
            buf.as_ptr(),
            buf.len() as u32,
            1,
            0x0003_0000,
            size as i32,
            size as i32,
            0,
        )
    }
}

fn in_letter_v(u: f64, v: f64) -> bool {
    if !(0.22..=0.78).contains(&v) {
        return false;
    }
    let t = (v - 0.22) / 0.56;
    let x_l = 0.265 + (0.50 - 0.265) * t;
    let x_r = 0.735 - (0.735 - 0.50) * t;
    (u - x_l).abs() <= 0.074 || (u - x_r).abs() <= 0.074
}

fn in_letter_e(u: f64, v: f64) -> bool {
    if u < 0.29 || !(0.22..=0.78).contains(&v) {
        return false;
    }
    if u <= 0.425 {
        return true;
    }
    if u <= 0.725 && (v <= 0.34 || v >= 0.66) {
        return true;
    }
    u <= 0.675 && (0.445..=0.555).contains(&v)
}

extern "system" fn on_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = ACTIVE_APP.with(|c| c.get());
    if ptr.is_null() {
        return unsafe { win32::DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let app = unsafe { &mut *ptr };
    app.handle_wnd_proc(hwnd, msg, wparam, lparam)
}

extern "system" fn on_foreground_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd_fg: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    let ptr = ACTIVE_APP.with(|c| c.get());
    if ptr.is_null() {
        return;
    }
    let app = unsafe { &mut *ptr };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app.handle_foreground_event(hwnd_fg);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_before_launch_prevents_the_update_process() {
        let mut state = UpdateProcess::default();
        state.cancel();
        assert!(!state.start(|| panic!("cancelled check launched")));
        let mut fresh = UpdateProcess::default();
        assert!(!fresh.start(|| Err(std::io::ErrorKind::NotFound.into())));
        assert!(fresh.child.is_none());
    }

    #[test]
    fn registry_values_end_at_the_first_nul() {
        let bytes: Vec<_> = "Việt Nam\0ignored".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(win32::registry_string(&bytes), "Việt Nam");
        assert_eq!(win32::registry_string(&[0, 216, 0]), "\u{fffd}");
    }

    #[test]
    fn shortcut_removals_only_follow_successful_writes() {
        let mut old = ShortcutMap::new();
        old.insert("ko".into(), "không".into());
        old.insert("vn".into(), "Việt Nam".into());
        let mut edited = ShortcutMap::new();
        edited.insert("VN".into(), "Việt Nam".into());
        let mut pending = Vec::new();
        queue_shortcut_deletes(&mut pending, &old, &edited);
        let failed = write_shortcuts(&edited, Some(&mut pending), |_, _| Err(5), |_| panic!("removed after failed write"));
        assert_eq!(failed, Err(5));
        // The edit window now shows the new list, even though the save failed.
        queue_shortcut_deletes(&mut pending, &edited, &edited);
        let mut removed = Vec::new();
        write_shortcuts(&edited, Some(&mut pending), |_, _| Ok(()), |key| {
            removed.push(key.to_owned());
            Ok(())
        }).unwrap();
        assert_eq!(removed, ["ko"]);
        assert!(pending.is_empty());
    }

    #[test]
    fn failed_removals_can_be_retried_or_undone() {
        let empty = ShortcutMap::new();
        let mut pending = vec!["ko".to_owned(), "dc".to_owned(), "vn".to_owned()];
        let failed = write_shortcuts(&empty, Some(&mut pending), |_, _| Ok(()), |name| {
            if name == "vn" { Ok(()) } else { Err(5) }
        });
        assert_eq!(failed, Err(5));
        assert_eq!(pending, ["ko", "dc"]);
        let mut restored = ShortcutMap::new();
        restored.insert("KO".into(), "không".into());
        queue_shortcut_deletes(&mut pending, &empty, &restored);
        assert_eq!(pending, ["dc"]);
        write_shortcuts(&restored, Some(&mut pending), |_, _| Ok(()), |name| {
            assert_eq!(name, "dc");
            Err(win32::ERROR_FILE_NOT_FOUND)
        }).unwrap();
        assert!(pending.is_empty());
    }
}
