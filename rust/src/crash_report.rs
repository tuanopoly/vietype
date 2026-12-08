// The report that the app writes after an error it did not expect (roadmap R2). This is the
// only file of the app that writes to disk: %LOCALAPPDATA%\vietype\crash.txt, at most 6,000
// characters, ASCII only, replaced by the next report.
//
// The report must hold nothing the user typed (decision D2), so it is built from fixed type
// names, stack offsets, app version, Windows version, UTC time and uptime. It never reads a
// panic message payload or error message string, because that text can quote a value or path.

use std::fs;
use std::path::PathBuf;

pub const AT_START: usize = 0;
pub const ON_UI_THREAD: usize = 1;
pub const ON_OTHER_THREAD: usize = 2;
pub const IN_TASK: usize = 3;
pub const IN_COMMAND: usize = 4;
pub const IN_DIALOG: usize = 5;
pub const IN_HOOK: usize = 6;

const PLACES: [&str; 7] = [
    "start",
    "ui thread",
    "another thread",
    "task",
    "menu command",
    "shortcut editor",
    "hook",
];

pub const MAX_FRAMES: usize = 40;
pub const MAX_CAUSES: usize = 3;
pub const MAX_CHARS: usize = 6000;
pub const MAX_NAME: usize = 160;

#[derive(Clone, Debug)]
pub struct ErrorInfo {
    pub kind: &'static str,
    pub code: u32,
    pub win32: Option<i32>,
    pub frames: Vec<usize>,
}

impl ErrorInfo {
    pub fn panic(frames: Vec<usize>) -> Self {
        Self {
            kind: "Rust.Panic",
            code: 0x8013_1509,
            win32: None,
            frames,
        }
    }

    pub fn win32(kind: &'static str, win32: i32, frames: Vec<usize>) -> Self {
        Self {
            kind,
            code: 0x8000_4005,
            win32: Some(win32),
            frames,
        }
    }
}

pub fn folder_path() -> PathBuf {
    let base = local_app_data().unwrap_or_else(|| PathBuf::from("."));
    base.join("vietype")
}

pub fn file_path() -> PathBuf {
    folder_path().join("crash.txt")
}

#[cfg(windows)]
fn local_app_data() -> Option<PathBuf> {
    use std::ffi::c_void;
    // SHGetFolderPathW(CSIDL_LOCAL_APPDATA = 0x001C) so we don't depend on env vars.
    #[link(name = "shell32")]
    extern "system" {
        fn SHGetFolderPathW(
            hwnd: *mut c_void,
            csidl: i32,
            token: *mut c_void,
            flags: u32,
            path: *mut u16,
        ) -> i32;
    }
    let mut buf = [0u16; 260];
    let hr = unsafe { SHGetFolderPathW(std::ptr::null_mut(), 0x001C, std::ptr::null_mut(), 0, buf.as_mut_ptr()) };
    if hr == 0 {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len > 0 {
            return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
    }
    None
}

#[cfg(not(windows))]
fn local_app_data() -> Option<PathBuf> {
    None
}

#[cfg(windows)]
pub fn capture_frames() -> Vec<usize> {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn RtlCaptureStackBackTrace(
            frames_to_skip: u32,
            frames_to_capture: u32,
            back_trace: *mut *mut c_void,
            hash: *mut u32,
        ) -> u16;
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    }
    let mut raw = [std::ptr::null_mut::<c_void>(); MAX_FRAMES + 4];
    let count = unsafe {
        RtlCaptureStackBackTrace(1, (MAX_FRAMES + 4) as u32, raw.as_mut_ptr(), std::ptr::null_mut())
    } as usize;
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let mut out = Vec::with_capacity(count);
    for &p in &raw[..count] {
        let addr = p as usize;
        if base != 0 && addr >= base && addr - base < 0x1000_0000 {
            out.push(addr - base);
        } else {
            out.push(addr & 0xFFFF_FFFF);
        }
    }
    out
}

#[cfg(not(windows))]
pub fn capture_frames() -> Vec<usize> {
    Vec::new()
}

#[cfg(windows)]
fn windows_version_line() -> String {
    #[repr(C)]
    struct OsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
    let mut info = OsVersionInfoW {
        dw_os_version_info_size: std::mem::size_of::<OsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
    };
    let (maj, min, bld) = unsafe {
        if RtlGetVersion(&mut info) == 0 {
            (info.dw_major_version, info.dw_minor_version, info.dw_build_number)
        } else {
            (10, 0, 0)
        }
    };
    let bits = std::mem::size_of::<usize>() * 8;
    format!("{}.{}.{}.0, 64-bit, {}-bit process", maj, min, bld, bits)
}

#[cfg(not(windows))]
fn windows_version_line() -> String {
    "0.0.0.0, 64-bit, 64-bit process".to_string()
}

#[cfg(windows)]
fn utc_now_string() -> String {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        dow: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        millis: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemTime(st: *mut SystemTime);
    }
    let mut st = SystemTime {
        year: 0,
        month: 0,
        dow: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        millis: 0,
    };
    unsafe { GetSystemTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        st.year, st.month, st.day, st.hour, st.minute, st.second
    )
}

#[cfg(not(windows))]
fn utc_now_string() -> String {
    "2026-01-01 00:00:00 UTC".to_string()
}

pub fn save(
    error: Option<&ErrorInfo>,
    place: usize,
    ends: bool,
    version: &str,
    ran_ms: i64,
) -> Option<String> {
    let dir = folder_path();
    let path = file_path();
    fs::create_dir_all(&dir).ok()?;
    let report = build(error, place, ends, version, ran_ms);
    let ascii: Vec<u8> = report
        .chars()
        .map(|c| if (c as u32) < 128 { c as u8 } else { b'?' })
        .collect();
    fs::write(&path, ascii).ok()?;
    Some(path.to_string_lossy().into_owned())
}

pub fn build(
    error: Option<&ErrorInfo>,
    place: usize,
    ends: bool,
    version: &str,
    ran_ms: i64,
) -> String {
    let mut sb = String::with_capacity(1024);
    sb.push_str("vietype crash report\r\n");
    sb.push_str("version: ");
    sb.push_str(&clean(Some(version)));
    sb.push_str("\r\n");
    sb.push_str("windows: ");
    sb.push_str(&windows_version_line());
    sb.push_str("\r\n");
    sb.push_str("time: ");
    sb.push_str(&utc_now_string());
    sb.push_str("\r\n");
    let ran_s = if ran_ms < 0 { 0 } else { ran_ms / 1000 };
    sb.push_str(&format!("ran: {} s\r\n", ran_s));
    let where_s = PLACES.get(place).copied().unwrap_or("unknown");
    sb.push_str("where: ");
    sb.push_str(where_s);
    sb.push_str("\r\n");
    sb.push_str("ends the app: ");
    sb.push_str(if ends { "yes" } else { "no" });
    sb.push_str("\r\n");

    match error {
        Some(err) => {
            sb.push_str("error: ");
            sb.push_str(&clean(Some(err.kind)));
            sb.push_str(&format!(", code 0x{:08x}", err.code));
            if let Some(w) = err.win32 {
                sb.push_str(&format!(", win32 {}", w));
            }
            sb.push_str("\r\n");
            if err.frames.is_empty() {
                sb.push_str("  (no stack)\r\n");
            } else {
                for &off in err.frames.iter().take(MAX_FRAMES) {
                    sb.push_str(&format!("  at vietype.native +0x{:x}\r\n", off));
                }
                if err.frames.len() > MAX_FRAMES {
                    sb.push_str(&format!("  ({} more)\r\n", err.frames.len() - MAX_FRAMES));
                }
            }
        }
        None => {
            sb.push_str("error: none given\r\n");
        }
    }

    if sb.len() > MAX_CHARS {
        sb.truncate(MAX_CHARS);
        if sb.ends_with('\r') {
            sb.pop();
        }
        sb.push_str("\r\n(cut)\r\n");
    }
    sb
}

pub fn clean(name: Option<&str>) -> String {
    let Some(mut s) = name else {
        return "?".to_string();
    };
    if let Some(cut) = s.find('[') {
        s = &s[..cut];
    }
    let mut out = String::with_capacity(s.len().min(MAX_NAME));
    for c in s.chars().take(MAX_NAME) {
        let ok = c.is_ascii_alphanumeric()
            || matches!(
                c,
                '.' | '_' | '+' | '<' | '>' | '`' | '-' | '$' | '|' | ','
            );
        out.push(if ok { c } else { '?' });
    }
    out
}
