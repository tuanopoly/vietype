// Crash reports (P4), after the Windows crash_report.rs (decision D2):
//
// - A panic hook and handlers for the fatal signals (SIGSEGV, SIGBUS,
//   SIGILL, SIGFPE, SIGABRT, SIGTRAP; an uncaught Objective-C exception
//   ends in SIGABRT) write one report, ASCII only, at most 6,000
//   characters, to ~/Library/Application Support/vietype/crash.txt. The
//   next report replaces it. At most three reports per run.
// - The report holds fixed names and numbers only: app and macOS versions,
//   the CPU, the image UUID, the time, how long the app ran, the signal or
//   "panic", the thread (main or its fixed name), the panic's source file
//   and line, and the stack as image + offset. It never reads the panic
//   message (it can quote a value) and never holds anything typed.
//   Offsets turn into function names with the dSYM that
//   packaging/build-app.sh keeps (see packaging/README.md).
// - Nothing is sent anywhere. On the next start (not in dev mode) the app
//   tells the user once, with a button that shows the file in Finder.
//   Setting CrashTold remembers which report was told (its mtime).
//
// The signal handler only does async-signal-safe work: it formats into a
// fixed buffer from data prepared by `install`, writes with open/write,
// then restores the default action and re-raises the signal, so the
// process still ends the way it would have. An alarm ends a handler that
// hangs. Every callback from C already catches panics (app.rs `guarded`,
// objc `action_target`); the panic hook sees those too, and the app goes
// on.
#![allow(dead_code)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use vietype::crash_report::{clean, MAX_CHARS, MAX_FRAMES};

use crate::notice::{self, Style};
use crate::{app, settings};

pub const FILE_NAME: &str = "crash.txt";
pub const MAX_REPORTS: usize = 3;

const TELL_TITLE: &str = "Lần trước vietype gặp lỗi";
const OPEN_FOLDER: &str = "Mở thư mục";
const CLOSE: &str = "Đóng";

// ---------------------------------------------------------------- FFI (module-private)

#[repr(C)]
struct DlInfo {
    fname: *const c_char,
    fbase: *mut c_void,
    sname: *const c_char,
    saddr: *mut c_void,
}

/// macOS `struct sigaction` (user side): handler, mask, flags.
#[repr(C)]
#[derive(Clone, Copy)]
struct SigAction {
    handler: usize,
    mask: u32,
    flags: i32,
}

const SA_ONSTACK: i32 = 0x0001;
const SA_SIGINFO: i32 = 0x0040;
const SIG_DFL: usize = 0;
const SIGILL: i32 = 4;
const SIGTRAP: i32 = 5;
const SIGABRT: i32 = 6;
const SIGFPE: i32 = 8;
const SIGBUS: i32 = 10;
const SIGSEGV: i32 = 11;
const SIGNALS: [i32; 6] = [SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT, SIGTRAP];

const O_WRONLY: i32 = 0x0001;
const O_APPEND: i32 = 0x0008;
const O_CREAT: i32 = 0x0200;
const O_TRUNC: i32 = 0x0400;

const LC_SEGMENT_64: u32 = 0x19;
const LC_UUID: u32 = 0x1b;

extern "C" {
    fn backtrace(buf: *mut *mut c_void, size: i32) -> i32;
    fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32;
    fn _dyld_image_count() -> u32;
    fn _dyld_get_image_header(index: u32) -> *const c_void;
    fn _dyld_get_image_name(index: u32) -> *const c_char;
    fn pause() -> i32;
    fn sysctlbyname(name: *const c_char, old: *mut c_void, oldlen: *mut usize, new: *mut c_void, newlen: usize) -> i32;
    fn sigaction(sig: i32, act: *const SigAction, old: *mut SigAction) -> i32;
    fn raise(sig: i32) -> i32;
    fn alarm(secs: u32) -> u32;
    fn open(path: *const c_char, flags: i32, ...) -> i32;
    fn write(fd: i32, buf: *const c_void, n: usize) -> isize;
    fn close(fd: i32) -> i32;
    fn mkdir(path: *const c_char, mode: u16) -> i32;
    fn time(t: *mut i64) -> i64;
    fn pthread_main_np() -> i32;
}

// ---------------------------------------------------------------- the report (pure)

/// One stack frame: the image's file name (or "?") and the offset from
/// the image's start (the raw address when the image is unknown).
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pub image: &'a str,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum What<'a> {
    /// Source file and line from the panic location.
    Panic(Option<(&'a str, u32)>),
    Signal(i32),
}

/// The fixed lines, prepared at install.
#[derive(Clone, Debug, Default)]
pub struct Header {
    pub version: String,
    pub macos: String,
    pub image: String,
}

/// A fixed-size ASCII buffer that never allocates (usable in a signal
/// handler). Text past `MAX_CHARS` is dropped and marked "(cut)".
pub struct Buf {
    data: [u8; MAX_CHARS + 16],
    len: usize,
    cut: bool,
}

impl Buf {
    pub fn new() -> Self {
        Buf { data: [0; MAX_CHARS + 16], len: 0, cut: false }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data[..self.len]
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.bytes()).unwrap_or("")
    }

    fn finish(&mut self) {
        if self.cut {
            for &b in b"\n(cut)\n" {
                self.data[self.len] = b;
                self.len += 1;
            }
        }
    }
}

impl Default for Buf {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Write for Buf {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for &b in s.as_bytes() {
            if self.len >= MAX_CHARS {
                self.cut = true;
                break;
            }
            // ASCII only, like Windows.
            self.data[self.len] = if b < 128 { b } else { b'?' };
            self.len += 1;
        }
        Ok(())
    }
}

pub fn signal_name(sig: i32) -> &'static str {
    match sig {
        SIGSEGV => "SIGSEGV",
        SIGBUS => "SIGBUS",
        SIGILL => "SIGILL",
        SIGFPE => "SIGFPE",
        SIGABRT => "SIGABRT",
        SIGTRAP => "SIGTRAP",
        _ => "signal",
    }
}

/// The last two parts of a source path ("src/tap.rs"), so no folder of the
/// build machine shows up.
pub fn short_file(path: &str) -> &str {
    let mut cut = path.len();
    for _ in 0..2 {
        match path[..cut].rfind(['/', '\\']) {
            Some(i) => cut = i,
            None => return path,
        }
    }
    &path[cut + 1..]
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Writes the report. No allocation: also used by the signal handler.
pub fn write_report(w: &mut Buf, h: &Header, what: What, thread: &str, now_s: i64, ran_s: i64, frames: &[Frame]) {
    let days = now_s.div_euclid(86_400);
    let rem = now_s.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    let _ = write!(w, "vietype crash report\nversion: {}\nmacos: {}\nimage: {}\n", h.version, h.macos, h.image);
    let _ = write!(
        w,
        "time: {:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC\nran: {} s\n",
        y,
        mo,
        d,
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ran_s.max(0)
    );
    match what {
        What::Panic(place) => {
            let _ = w.write_str("what: panic\n");
            let _ = writeln!(w, "thread: {}", thread);
            match place {
                Some((file, line)) => {
                    let _ = w.write_str("place: ");
                    for c in short_file(file).chars().take(80) {
                        let ok = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/');
                        let _ = w.write_char(if ok { c } else { '?' });
                    }
                    let _ = writeln!(w, ":{}", line);
                }
                None => {
                    let _ = w.write_str("place: ?\n");
                }
            }
        }
        What::Signal(sig) => {
            let _ = write!(w, "what: signal {} ({})\nthread: {}\nends the app: yes\n", signal_name(sig), sig, thread);
        }
    }
    if frames.is_empty() {
        let _ = w.write_str("  (no stack)\n");
    }
    for f in frames.iter().take(MAX_FRAMES) {
        if f.image == "?" {
            let _ = writeln!(w, "  at ? 0x{:x}", f.offset);
        } else {
            let _ = writeln!(w, "  at {} +0x{:x}", f.image, f.offset);
        }
    }
    if frames.len() > MAX_FRAMES {
        let _ = writeln!(w, "  ({} more)", frames.len() - MAX_FRAMES);
    }
    w.finish();
}

/// Tell the user about the report on disk? Only once per report, and only
/// for a report from an earlier run.
pub fn should_tell(report_mtime: i64, told: i64, started: i64) -> bool {
    report_mtime > 0 && report_mtime != told && report_mtime <= started
}

// ---------------------------------------------------------------- prepared at install

struct ImageEntry {
    base: usize,
    end: usize,
    name: &'static str,
}

struct Prepared {
    header: Header,
    dir: CString,
    path: CString,
    /// The main image's start and the size of its __TEXT segment.
    image_base: usize,
    image_size: usize,
    /// Snapshot of loaded images taken at install() so on_signal never calls dladdr().
    images: Vec<ImageEntry>,
    start_s: i64,
}

/// Static scratch storage for on_signal, guarded by IN_SIGNAL (avoids ~8.5 KB
/// on the signal stack and avoids heap allocation in the signal handler).
struct SignalScratch(std::cell::UnsafeCell<SignalScratchInner>);
unsafe impl Sync for SignalScratch {}
struct SignalScratchInner {
    raw: [*mut c_void; 64],
    frames: [Frame<'static>; 64],
    buf: Buf,
}
static SIGNAL_SCRATCH: SignalScratch = SignalScratch(std::cell::UnsafeCell::new(SignalScratchInner {
    raw: [std::ptr::null_mut(); 64],
    frames: [Frame { image: "?", offset: 0 }; 64],
    buf: Buf { data: [0u8; MAX_CHARS + 16], len: 0, cut: false },
}));

static PREPARED: OnceLock<Prepared> = OnceLock::new();
static REPORTS: AtomicUsize = AtomicUsize::new(0);
static IN_SIGNAL: AtomicBool = AtomicBool::new(false);
/// Unix seconds of the last panic report, so a following SIGABRT (a panic
/// that cannot unwind) adds a line instead of replacing it.
static LAST_PANIC_S: AtomicI64 = AtomicI64::new(0);

pub fn folder() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/vietype"))
}

pub fn file() -> Option<PathBuf> {
    folder().map(|f| f.join(FILE_NAME))
}

fn sysctl_string(name: &str) -> Option<String> {
    let n = CString::new(name).ok()?;
    let mut buf = [0u8; 256];
    let mut len = buf.len();
    let r = unsafe { sysctlbyname(n.as_ptr(), buf.as_mut_ptr() as *mut c_void, &mut len, std::ptr::null_mut(), 0) };
    if r != 0 || len == 0 {
        return None;
    }
    let s = CStr::from_bytes_until_nul(&buf[..len]).ok()?.to_str().ok()?;
    Some(clean(Some(s)))
}

fn sysctl_i32(name: &str) -> Option<i32> {
    let n = CString::new(name).ok()?;
    let mut v: i32 = 0;
    let mut len = std::mem::size_of::<i32>();
    let r = unsafe { sysctlbyname(n.as_ptr(), &mut v as *mut i32 as *mut c_void, &mut len, std::ptr::null_mut(), 0) };
    (r == 0).then_some(v)
}

pub fn macos_line() -> String {
    let product = sysctl_string("kern.osproductversion").unwrap_or_else(|| "?".into());
    let build = sysctl_string("kern.osversion").unwrap_or_else(|| "?".into());
    let process = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };
    let rosetta = sysctl_i32("sysctl.proc_translated") == Some(1);
    let cpu = if rosetta { "arm64" } else { process };
    format!("{} ({}), {}, process {}{}", product, build, cpu, process, if rosetta { " under Rosetta" } else { "" })
}

/// The main image: (start, __TEXT size, "UUID" text).
fn main_image() -> (usize, usize, String) {
    unsafe {
        let h = _dyld_get_image_header(0) as *const u8;
        if h.is_null() {
            return (0, 0, "?".into());
        }
        let ncmds = *(h.add(16) as *const u32);
        let mut p = h.add(32); // mach_header_64
        let mut size = 0usize;
        let mut uuid = String::from("?");
        for _ in 0..ncmds.min(512) {
            let cmd = *(p as *const u32);
            let cmdsize = *(p.add(4) as *const u32) as usize;
            if cmd == LC_UUID {
                let u = std::slice::from_raw_parts(p.add(8), 16);
                uuid.clear();
                for (i, b) in u.iter().enumerate() {
                    if matches!(i, 4 | 6 | 8 | 10) {
                        uuid.push('-');
                    }
                    let _ = write!(uuid, "{:02X}", b);
                }
            } else if cmd == LC_SEGMENT_64 {
                let name = std::slice::from_raw_parts(p.add(8), 16);
                if name.starts_with(b"__TEXT\0") {
                    size = *(p.add(32) as *const u64) as usize;
                }
            }
            if cmdsize < 8 {
                break;
            }
            p = p.add(cmdsize);
        }
        (h as usize, size, uuid)
    }
}

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// __TEXT size of a Mach-O 64-bit image header.
unsafe fn image_text_size(h: *const u8) -> usize {
    if h.is_null() {
        return 0;
    }
    let magic = *(h as *const u32);
    if magic != 0xfeed_facf {
        return 0;
    }
    let ncmds = *(h.add(16) as *const u32);
    let mut p = h.add(32);
    for _ in 0..ncmds.min(512) {
        let cmd = *(p as *const u32);
        let cmdsize = *(p.add(4) as *const u32) as usize;
        if cmd == LC_SEGMENT_64 {
            let name = std::slice::from_raw_parts(p.add(8), 16);
            if name.starts_with(b"__TEXT\0") {
                return *(p.add(32) as *const u64) as usize;
            }
        }
        if cmdsize < 8 {
            break;
        }
        p = p.add(cmdsize);
    }
    0
}

fn snapshot_images(main_base: usize, main_size: usize) -> Vec<ImageEntry> {
    let mut out = Vec::new();
    if main_base != 0 && main_size != 0 {
        out.push(ImageEntry { base: main_base, end: main_base.saturating_add(main_size), name: "vietype" });
    }
    unsafe {
        let n = _dyld_image_count().min(1024);
        for i in 1..n {
            let h = _dyld_get_image_header(i) as *const u8;
            let raw_name = _dyld_get_image_name(i);
            if h.is_null() || raw_name.is_null() {
                continue;
            }
            let sz = image_text_size(h);
            if sz == 0 {
                continue;
            }
            // dyld keeps image paths for the life of the process.
            let full = CStr::from_ptr(raw_name).to_str().unwrap_or("?");
            let name = full.rsplit('/').next().unwrap_or("?");
            let base = h as usize;
            out.push(ImageEntry { base, end: base.saturating_add(sz), name });
        }
    }
    out
}

fn prepare() -> Option<Prepared> {
    let dir = folder()?;
    let path = dir.join(FILE_NAME);
    let (base, size, uuid) = main_image();
    let image = format!("vietype uuid {}, text 0x{:x} bytes", uuid, size);
    let images = snapshot_images(base, size);
    Some(Prepared {
        header: Header { version: clean(Some(app::VERSION)), macos: macos_line(), image },
        dir: CString::new(dir.to_str()?).ok()?,
        path: CString::new(path.to_str()?).ok()?,
        image_base: base,
        image_size: size,
        images,
        start_s: now_s(),
    })
}

// ---------------------------------------------------------------- capture and write

/// Raw return addresses of the current stack.
fn raw_frames(out: &mut [*mut c_void; 64]) -> usize {
    let n = unsafe { backtrace(out.as_mut_ptr(), out.len() as i32) };
    n.max(0) as usize
}

/// Image name and offset for an address, through dladdr.
fn frame_for(addr: usize) -> Frame<'static> {
    let mut info = DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
    if addr == 0 || unsafe { dladdr(addr as *const c_void, &mut info) } == 0 || info.fname.is_null() {
        return Frame { image: "?", offset: addr };
    }
    // dyld keeps image paths for the life of the process.
    let full = unsafe { CStr::from_ptr(info.fname) }.to_str().unwrap_or("?");
    let name = full.rsplit('/').next().unwrap_or("?");
    // Our own binary under its own name, whatever the bundle path is.
    let name = if is_main_image(addr) { "vietype" } else { name };
    Frame { image: name, offset: addr.wrapping_sub(info.fbase as usize) }
}

fn is_main_image(addr: usize) -> bool {
    PREPARED.get().is_some_and(|p| p.image_base != 0 && addr >= p.image_base && addr - p.image_base < p.image_size)
}

fn write_file(p: &Prepared, bytes: &[u8], append: bool) {
    unsafe {
        mkdir(p.dir.as_ptr(), 0o755);
        let flags = O_WRONLY | O_CREAT | if append { O_APPEND } else { O_TRUNC };
        let fd = open(p.path.as_ptr(), flags, 0o644_u32);
        if fd < 0 {
            return;
        }
        let mut done = 0usize;
        while done < bytes.len() {
            let n = write(fd, bytes[done..].as_ptr() as *const c_void, bytes.len() - done);
            if n <= 0 {
                break;
            }
            done += n as usize;
        }
        close(fd);
    }
}

fn thread_label(buf: &mut String) -> &str {
    let t = std::thread::current();
    buf.clear();
    if unsafe { pthread_main_np() } == 1 {
        buf.push_str("main");
    } else {
        buf.push_str(&clean(Some(t.name().unwrap_or("other"))));
    }
    buf.as_str()
}

fn on_panic(info: &std::panic::PanicHookInfo) {
    let Some(p) = PREPARED.get() else { return };
    if REPORTS.fetch_add(1, Ordering::SeqCst) >= MAX_REPORTS {
        return;
    }
    let mut raw = [std::ptr::null_mut(); 64];
    let n = raw_frames(&mut raw);
    // Skip this function and the hook closure.
    let frames: Vec<Frame> = raw[..n].iter().skip(2).map(|&a| frame_for(a as usize)).collect();
    let place = info.location().map(|l| (l.file(), l.line()));
    let mut name = String::new();
    let thread = thread_label(&mut name);
    let now = now_s();
    let mut buf = Box::new(Buf::new());
    write_report(&mut buf, &p.header, What::Panic(place), thread, now, now - p.start_s, &frames);
    write_file(p, buf.bytes(), false);
    LAST_PANIC_S.store(now, Ordering::SeqCst);
}

/// Lock-free image lookup for on_signal (uses the snapshot from install(),
/// never calls dladdr()).
fn frame_for_signal(p: &Prepared, addr: usize) -> Frame<'static> {
    if addr == 0 {
        return Frame { image: "?", offset: 0 };
    }
    for img in &p.images {
        if addr >= img.base && addr < img.end {
            return Frame { image: img.name, offset: addr - img.base };
        }
    }
    Frame { image: "?", offset: addr }
}

extern "C" fn on_signal(sig: i32, _info: *mut c_void, _ctx: *mut c_void) {
    unsafe {
        // Whatever happens below, the process ends within a few seconds.
        alarm(3);
        if IN_SIGNAL.swap(true, Ordering::SeqCst) {
            // Another thread is already writing crash.txt: wait so we do not
            // kill the process mid-write and truncate its report.
            pause();
            return;
        }
        if let Some(p) = PREPARED.get() {
            let s = &mut *SIGNAL_SCRATCH.0.get();
            s.buf.len = 0;
            s.buf.cut = false;
            let now = time(std::ptr::null_mut());
            let last_panic = LAST_PANIC_S.load(Ordering::SeqCst);
            if sig == SIGABRT && last_panic > 0 && now - last_panic <= 10 {
                // A panic that could not unwind: keep its report, add the end.
                let _ = writeln!(s.buf, "then: signal {} ({}), ends the app", signal_name(sig), sig);
                write_file(p, s.buf.bytes(), true);
            } else if REPORTS.fetch_add(1, Ordering::SeqCst) < MAX_REPORTS {
                let n = raw_frames(&mut s.raw);
                for i in 0..n {
                    s.frames[i] = frame_for_signal(p, s.raw[i] as usize);
                }
                let thread = if pthread_main_np() == 1 { "main" } else { "other" };
                // Skip this handler; _sigtramp and the faulting frame follow.
                let from = 1.min(n);
                write_report(&mut s.buf, &p.header, What::Signal(sig), thread, now, now - p.start_s, &s.frames[from..n]);
                write_file(p, s.buf.bytes(), false);
            }
        }
        let dfl = SigAction { handler: SIG_DFL, mask: 0, flags: 0 };
        sigaction(sig, &dfl, std::ptr::null_mut());
        // Delivered when this handler returns (the signal is blocked here);
        // a fault also comes back when the instruction runs again.
        raise(sig);
    }
}

fn install_signals() {
    let act = SigAction {
        handler: on_signal as extern "C" fn(i32, *mut c_void, *mut c_void) as usize,
        mask: 0,
        flags: SA_SIGINFO | SA_ONSTACK,
    };
    for sig in SIGNALS {
        unsafe {
            sigaction(sig, &act, std::ptr::null_mut());
        }
    }
}

/// Installs the panic hook and the signal handlers, and (once the run loop
/// runs) tells the user about a report from an earlier run. Call once,
/// first thing.
pub fn install() {
    if PREPARED.get().is_some() {
        return;
    }
    let Some(p) = prepare() else { return };
    let _ = PREPARED.set(p);
    // backtrace() loads its unwinder on first use: do it now, not in a handler.
    let mut raw = [std::ptr::null_mut(); 64];
    let _ = raw_frames(&mut raw);
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        on_panic(info);
        prev(info); // stderr only; an app started by macOS has none
    }));
    install_signals();
    app::defer(tell_if_new);
}

fn report_mtime() -> Option<i64> {
    let m = std::fs::metadata(file()?).ok()?.modified().ok()?;
    m.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// "~/Library/Application Support/vietype/crash.txt".
pub fn display_path() -> String {
    let Some(f) = file() else { return FILE_NAME.into() };
    let s = f.display().to_string();
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && s.starts_with(&h) => format!("~{}", &s[h.len()..]),
        _ => s,
    }
}

pub fn tell_text(path: &str) -> String {
    format!(
        "vietype đã ghi một báo cáo lỗi vào file:\n{}\n\n\
         File này chỉ có loại lỗi, vị trí lỗi trong mã nguồn, phiên bản vietype và phiên bản macOS. \
         Nó không chứa phím hay chữ bạn đã gõ. vietype không gửi nó đi đâu.\n\n\
         Nếu được, hãy gửi file này cho người làm vietype, hoặc dán nội dung của nó vào một báo cáo lỗi \
         ở github.com/tuanopoly/vietype/issues.",
        path
    )
}

/// On start: a report from an earlier run that the user has not been told
/// about gets one alert.
fn tell_if_new() {
    if app::options().dev {
        return;
    }
    let Some(mtime) = report_mtime() else { return };
    let told = settings::get_int(settings::keys::CRASH_TOLD).unwrap_or(0);
    let started = PREPARED.get().map_or(0, |p| p.start_s);
    if !should_tell(mtime, told, started) {
        return;
    }
    settings::set_int(settings::keys::CRASH_TOLD, mtime);
    if notice::alert(Style::Problem, TELL_TITLE, &tell_text(&display_path()), &[OPEN_FOLDER, CLOSE]) == 0 {
        if let Some(f) = file() {
            notice::reveal(&f);
        }
    }
}

/// `vietype --crash-test panic|signal`: installs the handlers and crashes
/// on purpose, to check the report.
pub fn test(kind: &str) -> ! {
    install();
    match kind {
        "signal" => unsafe {
            raise(SIGSEGV);
            std::process::exit(3)
        },
        _ => panic!("crash test"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Header {
        Header { version: "0.8.0".into(), macos: "27.0 (27A1), arm64, process arm64".into(), image: "vietype uuid X".into() }
    }

    #[test]
    fn panic_report() {
        let frames = [Frame { image: "vietype", offset: 0x1a2b }, Frame { image: "libsystem_kernel.dylib", offset: 0x10 }, Frame { image: "?", offset: 0xdead }];
        let mut b = Buf::new();
        write_report(&mut b, &header(), What::Panic(Some(("/Users/someone/dev/mac-proto/src/tap.rs", 120))), "main", 1_765_615_800, 42, &frames);
        let s = b.as_str();
        assert_eq!(
            s,
            "vietype crash report\nversion: 0.8.0\nmacos: 27.0 (27A1), arm64, process arm64\nimage: vietype uuid X\n\
             time: 2025-12-13 08:50:00 UTC\nran: 42 s\nwhat: panic\nthread: main\nplace: src/tap.rs:120\n\
             \x20 at vietype +0x1a2b\n  at libsystem_kernel.dylib +0x10\n  at ? 0xdead\n"
        );
        assert!(!s.contains("someone"));
    }

    #[test]
    fn signal_report_and_limits() {
        let frames: Vec<Frame> = (0..50).map(|i| Frame { image: "vietype", offset: i }).collect();
        let mut b = Buf::new();
        write_report(&mut b, &header(), What::Signal(SIGSEGV), "other", 0, -5, &frames);
        let s = b.as_str();
        assert!(s.contains("what: signal SIGSEGV (11)\nthread: other\nends the app: yes\n"));
        assert!(s.contains("ran: 0 s"));
        assert!(s.contains("  (10 more)\n"));
        assert_eq!(s.matches("  at vietype").count(), MAX_FRAMES);
        // Non-ASCII becomes '?', and the report stops at MAX_CHARS.
        let mut b = Buf::new();
        let h = Header { version: "0.8.0é".into(), macos: "x".repeat(MAX_CHARS), image: String::new() };
        write_report(&mut b, &h, What::Panic(None), "main", 0, 0, &[]);
        let s = b.as_str();
        assert!(s.contains("0.8.0??"));
        assert!(s.ends_with("\n(cut)\n"));
        assert!(s.len() <= MAX_CHARS + 8);
        assert!(s.is_ascii());
    }

    #[test]
    fn paths_dates_and_telling() {
        assert_eq!(short_file("/a/b/c/src/tap.rs"), "src/tap.rs");
        assert_eq!(short_file("src/tap.rs"), "src/tap.rs");
        assert_eq!(short_file("tap.rs"), "tap.rs");
        assert_eq!(short_file("..\\vietype\\rust\\src\\composer.rs"), "src\\composer.rs");
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_435), (2025, 12, 13));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert!(should_tell(100, 0, 200));
        assert!(!should_tell(100, 100, 200)); // told already
        assert!(!should_tell(300, 0, 200)); // written during this run
        assert!(!should_tell(0, 0, 200));
        assert_eq!(signal_name(SIGABRT), "SIGABRT");
        let t = tell_text("~/Library/Application Support/vietype/crash.txt");
        assert!(t.contains("crash.txt") && !t.contains('\u{2014}'));
    }

    #[test]
    fn this_machine() {
        let m = macos_line();
        assert!(m.contains("process"), "{}", m);
        let (base, size, uuid) = main_image();
        assert!(base != 0 && size > 0 && uuid.len() == 36, "{} {} {}", base, size, uuid);
    }
}
