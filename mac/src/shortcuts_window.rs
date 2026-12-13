// The shortcuts (gõ tắt) window, "Sửa gõ tắt" (P3).
//
// One NSWindow (never more than one; `open` brings it to the front) with
// the list as plain text, one shortcut per line:
//
//     ko = không
//     vn = Việt Nam
//
// It does what the Windows dialog (vietype/rust/src/shortcuts_dialog.rs)
// does, with the same rules and limits from vietype::features: a key is
// `is_shortcut_key` (no spaces, at most MAX_SHORTCUT_KEY UTF-16 units),
// the text is cleaned like `clean_expansion` and may have MAX_EXPANSION
// units, at most MAX_SHORTCUTS lines, keys compared without case. Windows
// cuts an over-long text at 200 units as you type (EM_SETLIMITTEXT); a
// text editor cannot, so a longer text is an error with its line number.
// Errors name the line, in Vietnamese and then English, and select it.
//
// Text format, read: a line splits at its first `=` (or, with no `=`, its
// first tab, so a pasted two-column table works); blank lines are skipped;
// no comment syntax (a key may start with #). Written: `key = text`,
// sorted like the Windows list. A key that contains `=` cannot be written
// in this format; it could never fire anyway (`=` ends a word), so import
// skips it.
//
// Buttons: Khôi phục mặc định (the six defaults, undoable), Nhập từ file...
// (merge a file into the text: same key replaced, new keys added; nothing
// is saved until Lưu), Xuất ra file... (.txt: this format in UTF-8; a name
// ending in .reg: a Windows registry file), Hủy, Lưu. Keys: Cmd+S saves,
// Esc, Cmd+W and the close button cancel (asking first if the text was
// changed), Cmd+X/C/V/A/Z/Shift+Z edit (the accessory app has no Edit
// menu, so the window handles them itself).
//
// Import from a PC: Windows 0.7.0 has no export of its own. It keeps each
// shortcut as a REG_SZ value under HKCU\Software\vietype\Shortcuts, so the
// file to bring over is what `reg export HKCU\Software\vietype\Shortcuts
// go-tat.reg` writes: UTF-16 LE with a BOM (UTF-8 is also read), the
// "Windows Registry Editor Version 5.00" (or REGEDIT4) header, the
// [HKEY_CURRENT_USER\Software\vietype\Shortcuts] section, `"ko"="không"`
// lines with \\ and \" escapes. Values in other sections, non-string
// values and names that fail is_shortcut_key are skipped and counted, as
// tray_app.rs load_shortcuts does.
//
// The on/off switch for shortcuts is not here: Windows has it only in the
// tray menu (menu.rs "Gõ tắt"). The count line says when it is off, and
// follows the menu while the window is open (an OPTIONS change redraws it,
// unless an error or an import result is showing).
//
// Saving: state::update(|s| s.shortcuts = map). app.rs's listener writes
// settings key "Shortcuts" and gives the map to the Hook (apply_to_hook)
// at once. Nothing here calls the tap inside state::with.
//
// Typing into this window (decision, P3). The tap sees keys typed into our
// own windows, like any app's. Windows pauses the Hook only while the key
// box ("Gõ") has focus and lets it work in the text box ("Thành"), so
// people can type the Vietnamese text with vietype itself. This window
// does the same per line: while it is key and the caret is before the
// line's `=` (or the line has none yet), the Hook is set aside
// (tap::with_hook: h.enabled = false and h.paused, so shortcuts typed
// while Vietnamese is off do not expand either); after the `=` it works as
// usual. Evidence (live/p3-check.md): with the Hook working everywhere,
// typing `ko = khoong` and `ddc = ddc` gave `không = không` and `đc = đc`
// (keys nobody can type); with the pause, `ko = không` and `ddc = đc`.
// In the text part Telex and shortcuts behave as in TextEdit, and the
// tap's Accessibility probe of our own text view took 0.1 to 1.3 ms, so
// letting it work there costs nothing. While paused:
// - a state change re-applies the Hook (apply_to_hook): a listener here,
//   registered after app.rs's, sets it aside again;
// - Ctrl+Shift flips the paused Hook to on and reports "on", which can be
//   a no-op for the state. A check on every caret move and every 0.3 s
//   sees the Hook on while paused and applies what the user meant (the
//   opposite of the state when it was pressed).
// When the window closes or another window becomes key, the Hook gets the
// state's value back. VIETYPE_SHORTCUTS_NO_PAUSE=1 turns the pause off (a
// test hook for gathering that evidence).
//
// Dev: `vietype --render-shortcuts-window <file.png>` draws the window
// (title bar included) to a PNG with AppKit, plus <file>-error.png showing
// a line error; no Screen Recording permission needed.
#![allow(dead_code, non_upper_case_globals)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;

use vietype::engine::to_lower_invariant;
use vietype::features::{self, ShortcutMap, MAX_EXPANSION, MAX_SHORTCUTS, MAX_SHORTCUT_KEY};

use crate::objc::{
    self, action_sel, action_target, class, msg0, msg0_rect, msg1, msg2, msg3, msg4, nsstring, sel, to_string,
    Bool, ClassDecl, Id, Imp, NSRect, NSSize, NSUInteger, Sel, NIL, NO, YES,
};
use crate::state::{self, Changes};
use crate::{app, tap};

pub const TITLE: &str = "Sửa gõ tắt";
const HINT: &str = "Mỗi dòng một gõ tắt: chữ viết tắt, dấu =, rồi chữ thay thế. Ví dụ: vn = Việt Nam. \
    Không phân biệt chữ hoa, chữ thường. Ở phần trước dấu =, vietype tạm ngừng bỏ dấu để chữ viết tắt \
    giữ đúng phím bạn bấm.";
const EXPORT_NAME: &str = "vietype-go-tat.txt";
/// Import refuses bigger files (500 lines of 32 + 200 units fit in ~250 KB).
const MAX_IMPORT_BYTES: u64 = 4 * 1024 * 1024;

// ====================================================================== text format (pure)

/// A problem with the text, shown in Vietnamese then English.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// 1-based line number, 0 when no line is to blame.
    pub line: usize,
    pub vi: String,
    pub en: String,
}

impl Problem {
    fn at(line: usize, vi: String, en: String) -> Self {
        Problem { line, vi, en }
    }
    pub fn message(&self) -> String {
        format!("{}\n{}", self.vi, self.en)
    }
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

fn fold(k: &str) -> String {
    k.chars().map(to_lower_invariant).collect()
}

/// Splits text into lines the way NSTextView counts them: \n, \r\n, \r,
/// U+2028 and U+2029 each end a line.
pub fn lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let b = text.as_bytes();
    let mut i = 0;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap_or('\0');
        let n = c.len_utf8();
        if c == '\n' || c == '\r' || c == '\u{2028}' || c == '\u{2029}' {
            out.push(&text[start..i]);
            let mut end = i + n;
            if c == '\r' && b.get(end) == Some(&b'\n') {
                end += 1;
            }
            start = end;
            i = end;
            continue;
        }
        i += n;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Where the key ends on a line: the earlier of `=` or tab.
fn separator_at(line: &str) -> Option<usize> {
    match (line.find('='), line.find('\t')) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// One line of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    Blank,
    Pair(String, String),
    Bad(String, String),
}

fn read_line(n: usize, raw: &str) -> Line {
    let line = raw.trim_start_matches('\u{FEFF}').trim();
    if line.is_empty() {
        return Line::Blank;
    }
    let Some(at) = separator_at(line) else {
        return Line::Bad(
            format!("Dòng {}: thiếu dấu = giữa chữ viết tắt và chữ thay thế.", n),
            format!("Line {}: put = between the shortcut and its text.", n),
        );
    };
    let key = line[..at].trim();
    let value: String =
        line[at + 1..].chars().filter(|&c| !c.is_control() && c != '\u{2028}' && c != '\u{2029}').collect();
    let value = value.trim();
    if key.is_empty() || value.is_empty() {
        return Line::Bad(
            format!("Dòng {}: cần có cả chữ viết tắt và chữ thay thế.", n),
            format!("Line {}: a line needs both a shortcut and its text.", n),
        );
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Line::Bad(
            format!("Dòng {}: chữ viết tắt không được chứa dấu cách: {}", n, key),
            format!("Line {}: a shortcut cannot contain spaces: {}", n, key),
        );
    }
    if utf16_len(key) > MAX_SHORTCUT_KEY {
        return Line::Bad(
            format!("Dòng {}: chữ viết tắt dài quá {} ký tự: {}", n, MAX_SHORTCUT_KEY, key),
            format!("Line {}: a shortcut can have at most {} characters: {}", n, MAX_SHORTCUT_KEY, key),
        );
    }
    if utf16_len(value) > MAX_EXPANSION {
        return Line::Bad(
            format!("Dòng {}: chữ thay thế dài quá {} ký tự.", n, MAX_EXPANSION),
            format!("Line {}: the text can have at most {} characters.", n, MAX_EXPANSION),
        );
    }
    debug_assert!(features::is_shortcut_key(key));
    Line::Pair(key.to_string(), features::clean_expansion(value))
}

/// Checks the whole text and builds the map, or names the first problem.
pub fn parse(text: &str) -> Result<ShortcutMap, Problem> {
    let mut map = ShortcutMap::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut count = 0usize;
    let mut first_over = 0usize;
    for (i, raw) in lines(text).into_iter().enumerate() {
        let n = i + 1;
        match read_line(n, raw) {
            Line::Blank => {}
            Line::Bad(vi, en) => return Err(Problem::at(n, vi, en)),
            Line::Pair(k, v) => {
                if let Some(&m) = seen.get(&fold(&k)) {
                    return Err(Problem::at(
                        n,
                        format!("Dòng {}: chữ viết tắt {} đã có ở dòng {}.", n, k, m),
                        format!("Line {}: the shortcut {} is already on line {}.", n, k, m),
                    ));
                }
                seen.insert(fold(&k), n);
                count += 1;
                if count == MAX_SHORTCUTS + 1 {
                    first_over = n;
                }
                map.insert(k, v);
            }
        }
    }
    if count > MAX_SHORTCUTS {
        return Err(Problem::at(
            first_over,
            format!("Danh sách có {} dòng. Gõ tắt lưu được nhiều nhất {} dòng.", count, MAX_SHORTCUTS),
            format!("The list has {} lines. Shortcuts can hold at most {}.", count, MAX_SHORTCUTS),
        ));
    }
    Ok(map)
}

fn format_pair(k: &str, v: &str) -> String {
    format!("{} = {}", k, v)
}

/// The map as text, sorted like the Windows list, one line each.
pub fn to_text(map: &ShortcutMap) -> String {
    let mut s = String::new();
    for (k, v) in map.sorted_entries() {
        s.push_str(&format_pair(&k, &v));
        s.push('\n');
    }
    s
}

/// Non-blank lines (the count shown under the text; cheap, per keystroke).
pub fn count_lines(text: &str) -> usize {
    lines(text).into_iter().filter(|l| !l.trim().is_empty()).count()
}

/// What `merge` did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub text: String,
    pub added: usize,
    pub updated: usize,
    pub same: usize,
}

/// Merges pairs into the editor's text: a line with the same key (without
/// case) gets the new text, other keys are added at the end. Lines that
/// do not read as a shortcut are kept as they are.
pub fn merge(text: &str, pairs: &[(String, String)]) -> Merged {
    let mut out: Vec<String> = lines(text).into_iter().map(str::to_string).collect();
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let mut at: HashMap<String, usize> = HashMap::new();
    for (i, l) in out.iter().enumerate() {
        if let Line::Pair(k, _) = read_line(i + 1, l) {
            at.entry(fold(&k)).or_insert(i);
        }
    }
    let mut m = Merged::default();
    for (k, v) in pairs {
        match at.get(&fold(k)) {
            Some(&i) => {
                let same = matches!(read_line(i + 1, &out[i]), Line::Pair(ref ok, ref ov) if ok == k && ov == v);
                if same {
                    m.same += 1;
                } else {
                    out[i] = format_pair(k, v);
                    m.updated += 1;
                }
            }
            None => {
                at.insert(fold(k), out.len());
                out.push(format_pair(k, v));
                m.added += 1;
            }
        }
    }
    m.text = out.join("\n");
    if !m.text.is_empty() {
        m.text.push('\n');
    }
    m
}

/// True if typing at `caret` (UTF-16 offset within `line`) goes into the
/// key part: before or at the separator, or the line has none yet.
pub fn in_key_part(line: &str, caret: usize) -> bool {
    match separator_at(line) {
        None => true,
        Some(b) => caret <= utf16_len(&line[..b]),
    }
}

/// The UTF-16 range (start, length) of 1-based line `n`, without its line
/// break. None if there is no such line.
pub fn line_range_utf16(text: &str, n: usize) -> Option<(usize, usize)> {
    if n == 0 {
        return None;
    }
    let mut start = 0usize;
    let mut line = 1usize;
    let mut it = text.chars().peekable();
    let mut pos = 0usize;
    while let Some(c) = it.next() {
        if c == '\n' || c == '\r' || c == '\u{2028}' || c == '\u{2029}' {
            if line == n {
                return Some((start, pos - start));
            }
            pos += 1;
            if c == '\r' && it.peek() == Some(&'\n') {
                it.next();
                pos += 1;
            }
            line += 1;
            start = pos;
            continue;
        }
        pos += c.len_utf16();
    }
    if line == n {
        Some((start, pos - start))
    } else {
        None
    }
}

// ---------------------------------------------------------------- files

/// What an imported file held.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub pairs: Vec<(String, String)>,
    /// Values or lines left out.
    pub skipped: usize,
    /// Text files: the line numbers left out (the first few).
    pub bad_lines: Vec<usize>,
    /// It was a Windows .reg file.
    pub from_windows: bool,
}

/// Bytes to text: UTF-16 LE/BE (BOM, or a NUL-pattern guess for regedit
/// files without one), UTF-8 with or without a BOM.
pub fn decode(b: &[u8]) -> String {
    fn utf16(b: &[u8], le: bool) -> String {
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| if le { u16::from_le_bytes(c) } else { u16::from_be_bytes(c) })
            .collect();
        String::from_utf16_lossy(&units)
    }
    let s = if b.starts_with(&[0xFF, 0xFE]) {
        utf16(&b[2..], true)
    } else if b.starts_with(&[0xFE, 0xFF]) {
        utf16(&b[2..], false)
    } else if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&b[3..]).into_owned()
    } else if b.len() >= 4 && b[0] != 0 && b[1] == 0 && b[3] == 0 {
        utf16(b, true)
    } else if b.len() >= 4 && b[0] == 0 && b[1] != 0 && b[2] == 0 {
        utf16(b, false)
    } else {
        String::from_utf8_lossy(b).into_owned()
    };
    s.trim_start_matches('\u{FEFF}').to_string()
}

fn is_reg(text: &str) -> bool {
    lines(text).into_iter().map(str::trim).find(|l| !l.is_empty()).is_some_and(|l| {
        l.eq_ignore_ascii_case("Windows Registry Editor Version 5.00") || l.eq_ignore_ascii_case("REGEDIT4")
    })
}

/// A regedit string: `"..."` with \\ and \" escapes. Returns the text and
/// what follows the closing quote.
fn reg_quoted(s: &str) -> Option<(String, &str)> {
    let mut it = s.char_indices();
    if it.next()?.1 != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some((i, c)) = it.next() {
        match c {
            '\\' => out.push(it.next()?.1),
            '"' => return Some((out, &s[i + 1..])),
            _ => out.push(c),
        }
    }
    None
}

fn reg_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// A Windows registry export: the REG_SZ values of the ...\vietype\Shortcuts
/// section, filtered like tray_app.rs load_shortcuts.
fn parse_reg(text: &str) -> Imported {
    let mut im = Imported { from_windows: true, ..Default::default() };
    let mut inside = false;
    for raw in lines(text) {
        let l = raw.trim();
        if l.starts_with('[') {
            let name = l.trim_start_matches('[').trim_end_matches(']').trim();
            inside = !name.starts_with('-') && name.to_lowercase().ends_with("\\software\\vietype\\shortcuts");
            continue;
        }
        // Default values (@=) and hex continuation lines are not shortcuts.
        if !inside || !l.starts_with('"') {
            continue;
        }
        let Some((name, rest)) = reg_quoted(l) else {
            im.skipped += 1;
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            im.skipped += 1;
            continue;
        };
        // dword:, hex(..):, a deletion (-): not a REG_SZ.
        let Some((value, _)) = reg_quoted(rest.trim_start()) else {
            im.skipped += 1;
            continue;
        };
        let value = features::clean_expansion(&value);
        if !features::is_shortcut_key(&name) || name.contains('=') || value.is_empty() {
            im.skipped += 1;
            continue;
        }
        im.pairs.push((name, value));
    }
    im
}

/// Reads a file for import: a Windows .reg export or this window's text.
pub fn import(bytes: &[u8]) -> Result<Imported, Problem> {
    let text = decode(bytes);
    let im = if is_reg(&text) {
        let im = parse_reg(&text);
        if im.pairs.is_empty() {
            return Err(Problem::at(
                0,
                "File .reg này không có gõ tắt nào của vietype (mục HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts).".into(),
                "This .reg file has no vietype shortcuts (the HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts key).".into(),
            ));
        }
        im
    } else {
        let mut im = Imported::default();
        for (i, raw) in lines(&text).into_iter().enumerate() {
            match read_line(i + 1, raw) {
                Line::Blank => {}
                Line::Pair(k, v) => im.pairs.push((k, v)),
                Line::Bad(..) => {
                    im.skipped += 1;
                    if im.bad_lines.len() < 5 {
                        im.bad_lines.push(i + 1);
                    }
                }
            }
        }
        if im.pairs.is_empty() {
            return Err(Problem::at(
                0,
                "File này không có dòng gõ tắt nào đọc được. Mỗi dòng cần có dạng: vn = Việt Nam".into(),
                "This file has no shortcut lines vietype can read. Each line should look like: vn = Việt Nam".into(),
            ));
        }
        im
    };
    Ok(im)
}

/// This window's format, UTF-8.
pub fn export_text(map: &ShortcutMap) -> Vec<u8> {
    to_text(map).into_bytes()
}

/// A Windows registry file (UTF-16 LE with a BOM, CRLF), as regedit writes
/// it: double-clicking it on a PC puts the shortcuts where vietype for
/// Windows reads them (at its next start).
pub fn export_reg(map: &ShortcutMap) -> Vec<u8> {
    let mut s = String::from("Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts]\r\n");
    for (k, v) in map.sorted_entries() {
        s.push_str(&format!("\"{}\"=\"{}\"\r\n", reg_escape(&k), reg_escape(&v)));
    }
    s.push_str("\r\n");
    let mut out = vec![0xFF, 0xFE];
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// The status line under the text when nothing is wrong.
fn count_message(n: usize, shortcuts_on: bool) -> String {
    let mut vi = format!("{} gõ tắt. Lưu được nhiều nhất {}.", n, MAX_SHORTCUTS);
    let mut en = format!("{} shortcuts. At most {}.", n, MAX_SHORTCUTS);
    if !shortcuts_on {
        vi.push_str(" Gõ tắt đang tắt: bật lại ở mục Gõ tắt trên menu.");
        en.push_str(" Shortcuts are off: turn them on with Gõ tắt in the menu.");
    }
    format!("{}\n{}", vi, en)
}

fn import_message(im: &Imported, m: &Merged) -> String {
    let mut vi = format!(
        "Đã nhập {} gõ tắt: {} mới, {} cập nhật, {} không đổi.",
        im.pairs.len(),
        m.added,
        m.updated,
        m.same
    );
    let mut en = format!(
        "Imported {} shortcuts: {} new, {} updated, {} unchanged.",
        im.pairs.len(),
        m.added,
        m.updated,
        m.same
    );
    if im.skipped > 0 {
        let lines: Vec<String> = im.bad_lines.iter().map(|n| n.to_string()).collect();
        if lines.is_empty() {
            vi.push_str(&format!(" Bỏ qua {} mục.", im.skipped));
            en.push_str(&format!(" Skipped {}.", im.skipped));
        } else {
            vi.push_str(&format!(" Bỏ qua {} dòng (dòng {}).", im.skipped, lines.join(", ")));
            en.push_str(&format!(" Skipped {} lines (line {}).", im.skipped, lines.join(", ")));
        }
    }
    vi.push_str(" Bấm Lưu để giữ.");
    en.push_str(" Press Lưu to keep them.");
    format!("{}\n{}", vi, en)
}

// ====================================================================== the window

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NSRange {
    location: NSUInteger,
    length: NSUInteger,
}

#[repr(C)]
struct ObjcSuper {
    receiver: Id,
    super_class: *mut c_void,
}

#[link(name = "objc")]
extern "C" {
    fn objc_msgSendSuper();
}
extern "C" {
    fn NSBeep();
}

const NSWindowStyleMaskTitled: NSUInteger = 1;
const NSWindowStyleMaskClosable: NSUInteger = 2;
const NSWindowStyleMaskMiniaturizable: NSUInteger = 4;
const NSWindowStyleMaskResizable: NSUInteger = 8;
const NSBackingStoreBuffered: NSUInteger = 2;
const NSWindowCollectionBehaviorMoveToActiveSpace: NSUInteger = 1 << 1;

const NSViewMinXMargin: NSUInteger = 1;
const NSViewWidthSizable: NSUInteger = 2;
const NSViewMaxXMargin: NSUInteger = 4;
const NSViewMinYMargin: NSUInteger = 8;
const NSViewHeightSizable: NSUInteger = 16;
const NSViewMaxYMargin: NSUInteger = 32;

const NSEventTypeKeyDown: NSUInteger = 10;
const FlagShift: NSUInteger = 1 << 17;
const FlagControl: NSUInteger = 1 << 18;
const FlagOption: NSUInteger = 1 << 19;
const FlagCommand: NSUInteger = 1 << 20;

const NSModalResponseOK: isize = 1;
const NSAlertFirstButtonReturn: isize = 1000;
const NSBitmapImageFileTypePNG: NSUInteger = 4;
const NSBezelBorder: NSUInteger = 2;

const W: f64 = 600.0;
const H: f64 = 480.0;
const PAD: f64 = 16.0;

/// The window's parts (Copy: read them out, never hold a borrow across
/// AppKit calls, which can call back in).
#[derive(Clone, Copy)]
struct Ui {
    window: Id,
    text: Id,
    status: Id,
}

thread_local! {
    static UI: Cell<Option<Ui>> = const { Cell::new(None) };
    /// The text when the window was filled from the state (for "changed?").
    static ORIGINAL: RefCell<String> = const { RefCell::new(String::new()) };
    /// The Hook is set aside (caret in a key part of the key window).
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    /// The status line shows the count message (not an error or an import result).
    static COUNT_SHOWN: Cell<bool> = const { Cell::new(false) };
}

fn ui() -> Option<Ui> {
    UI.with(|u| u.get())
}

fn guard<R: Default>(what: &str, f: impl FnOnce() -> R) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => {
            eprintln!("vietype: shortcuts window: {} panicked", what);
            R::default()
        }
    }
}

fn nsapp() -> Id {
    unsafe { msg0(class("NSApplication"), sel("sharedApplication")) }
}

/// Opens (or brings to the front) the shortcuts window.
pub fn open() {
    if !state::is_ready() {
        return;
    }
    objc::autoreleasepool(|| unsafe {
        let u = match ui() {
            Some(u) => u,
            None => match build() {
                Some(u) => u,
                None => return,
            },
        };
        watch();
        let visible: Bool = msg0(u.window, sel("isVisible"));
        if visible == NO {
            let text = state::with(|s| to_text(&s.shortcuts));
            fill(u, &text);
            msg0::<()>(u.window, sel("center"));
        }
        let app = nsapp();
        if msg1::<Bool, Sel>(app, sel("respondsToSelector:"), sel("activate")) != NO {
            msg0::<()>(app, sel("activate"));
        }
        msg1::<(), Bool>(app, sel("activateIgnoringOtherApps:"), YES);
        msg1::<(), Id>(u.window, sel("makeKeyAndOrderFront:"), NIL);
        msg1::<Bool, Id>(u.window, sel("makeFirstResponder:"), u.text);
        refresh_pause();
    });
}

/// Puts `text` in the editor as the unchanged starting point.
unsafe fn fill(u: Ui, text: &str) {
    msg1::<(), Id>(u.text, sel("setString:"), nsstring(text));
    msg1::<(), Id>(u.text, sel("setFont:"), editor_font());
    msg1::<(), NSRange>(u.text, sel("setSelectedRange:"), NSRange::default());
    let um: Id = msg0(u.text, sel("undoManager"));
    if !um.is_null() {
        msg0::<()>(um, sel("removeAllActions"));
    }
    ORIGINAL.with(|o| *o.borrow_mut() = text.to_string());
    show_count(u);
}

unsafe fn editor_font() -> Id {
    let f: Id = msg2(class("NSFont"), sel("monospacedSystemFontOfSize:weight:"), 13.0f64, 0.0f64);
    if f.is_null() {
        msg1(class("NSFont"), sel("userFixedPitchFontOfSize:"), 13.0f64)
    } else {
        f
    }
}

fn current_text(u: Ui) -> String {
    unsafe { to_string(msg0(u.text, sel("string"))) }
}

fn is_dirty(u: Ui) -> bool {
    let now = current_text(u);
    ORIGINAL.with(|o| *o.borrow() != now)
}

unsafe fn set_status(u: Ui, text: &str, error: bool) {
    COUNT_SHOWN.with(|c| c.set(false));
    msg1::<(), Id>(u.status, sel("setStringValue:"), nsstring(text));
    let color: Id = if error {
        msg0(class("NSColor"), sel("systemRedColor"))
    } else {
        msg0(class("NSColor"), sel("secondaryLabelColor"))
    };
    msg1::<(), Id>(u.status, sel("setTextColor:"), color);
}

unsafe fn show_count(u: Ui) {
    let n = count_lines(&current_text(u));
    let on = state::with(|s| s.shortcuts_enabled);
    set_status(u, &count_message(n, on), false);
    COUNT_SHOWN.with(|c| c.set(true));
}

/// Shows a problem and selects its line.
unsafe fn show_problem(u: Ui, p: &Problem) {
    set_status(u, &p.message(), true);
    if let Some((start, len)) = line_range_utf16(&current_text(u), p.line) {
        let r = NSRange { location: start, length: len };
        msg1::<(), NSRange>(u.text, sel("setSelectedRange:"), r);
        msg1::<(), NSRange>(u.text, sel("scrollRangeToVisible:"), r);
        msg1::<Bool, Id>(u.window, sel("makeFirstResponder:"), u.text);
    }
    NSBeep();
}

/// Replaces the whole text, undoably (Cmd+Z brings the old text back).
unsafe fn replace_all(u: Ui, text: &str) {
    let len: NSUInteger = msg0(msg0::<Id>(u.text, sel("string")), sel("length"));
    let r = NSRange { location: 0, length: len };
    let ns = nsstring(text);
    if msg2::<Bool, NSRange, Id>(u.text, sel("shouldChangeTextInRange:replacementString:"), r, ns) != NO {
        let storage: Id = msg0(u.text, sel("textStorage"));
        msg2::<(), NSRange, Id>(storage, sel("replaceCharactersInRange:withString:"), r, ns);
        msg1::<(), Id>(u.text, sel("setFont:"), editor_font());
        msg0::<()>(u.text, sel("didChangeText"));
    }
    msg1::<(), NSRange>(u.text, sel("setSelectedRange:"), NSRange::default());
    msg1::<(), NSRange>(u.text, sel("scrollRangeToVisible:"), NSRange::default());
}

// ---------------------------------------------------------------- commands

fn save() {
    let Some(u) = ui() else { return };
    objc::autoreleasepool(|| unsafe {
        match parse(&current_text(u)) {
            Err(p) => show_problem(u, &p),
            Ok(map) => {
                state::update(|s| s.shortcuts = map);
                close_now(u);
            }
        }
    });
}

/// Hủy, Esc, Cmd+W, the close button: close, asking first if changed.
fn cancel() {
    let Some(u) = ui() else { return };
    objc::autoreleasepool(|| unsafe {
        if is_dirty(u) && !confirm_discard() {
            return;
        }
        close_now(u);
    });
}

unsafe fn confirm_discard() -> bool {
    let a: Id = objc::new_object("NSAlert");
    msg1::<(), Id>(a, sel("setMessageText:"), nsstring("Bỏ các thay đổi chưa lưu?"));
    msg1::<(), Id>(
        a,
        sel("setInformativeText:"),
        nsstring("Danh sách gõ tắt đã sửa nhưng chưa lưu.\nThe shortcut list has changes that are not saved."),
    );
    let _keep: Id = msg1(a, sel("addButtonWithTitle:"), nsstring("Tiếp tục sửa"));
    let drop: Id = msg1(a, sel("addButtonWithTitle:"), nsstring("Bỏ thay đổi"));
    if msg1::<Bool, Sel>(drop, sel("respondsToSelector:"), sel("setHasDestructiveAction:")) != NO {
        msg1::<(), Bool>(drop, sel("setHasDestructiveAction:"), YES);
    }
    let r: isize = msg0(a, sel("runModal"));
    objc::release(a);
    r == NSAlertFirstButtonReturn + 1
}

unsafe fn close_now(u: Ui) {
    // `close` skips windowShouldClose:; windowWillClose: restores the Hook.
    msg0::<()>(u.window, sel("close"));
}

fn restore_defaults() {
    let Some(u) = ui() else { return };
    objc::autoreleasepool(|| unsafe {
        replace_all(u, &to_text(&features::default_shortcuts()));
        set_status(
            u,
            "Đã đưa về sáu gõ tắt có sẵn. Bấm Lưu để giữ, hoặc Cmd+Z để lấy lại danh sách cũ.\n\
             Back to the six built-in shortcuts. Press Lưu to keep them, or Cmd+Z to undo.",
            false,
        );
    });
}

unsafe fn path_of_panel(panel: Id) -> Option<String> {
    let url: Id = msg0(panel, sel("URL"));
    if url.is_null() {
        return None;
    }
    let p = to_string(msg0(url, sel("path")));
    (!p.is_empty()).then_some(p)
}

fn import_file() {
    let Some(u) = ui() else { return };
    objc::autoreleasepool(|| unsafe {
        let p: Id = msg0(class("NSOpenPanel"), sel("openPanel"));
        msg1::<(), Bool>(p, sel("setCanChooseFiles:"), YES);
        msg1::<(), Bool>(p, sel("setCanChooseDirectories:"), NO);
        msg1::<(), Bool>(p, sel("setAllowsMultipleSelection:"), NO);
        msg1::<(), Id>(
            p,
            sel("setMessage:"),
            nsstring("Chọn file gõ tắt: file .txt xuất từ vietype trên Mac, hoặc file .reg lấy từ vietype trên Windows."),
        );
        msg1::<(), Id>(p, sel("setPrompt:"), nsstring("Nhập"));
        let r: isize = msg0(p, sel("runModal"));
        msg1::<(), Id>(u.window, sel("makeKeyAndOrderFront:"), NIL);
        if r != NSModalResponseOK {
            return;
        }
        let Some(path) = path_of_panel(p) else { return };
        let bytes = (|| -> Result<Vec<u8>, String> {
            use std::io::Read;
            let f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
            let mut buf = Vec::new();
            f.take(MAX_IMPORT_BYTES + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
            if buf.len() as u64 > MAX_IMPORT_BYTES {
                return Err("file quá lớn / file too large".to_string());
            }
            Ok(buf)
        })();
        let bytes = match bytes {
            Ok(b) => b,
            Err(e) => {
                let p = Problem::at(0, format!("Không đọc được file: {}", e), format!("Could not read the file: {}", e));
                set_status(u, &p.message(), true);
                NSBeep();
                return;
            }
        };
        match import(&bytes) {
            Err(p) => {
                set_status(u, &p.message(), true);
                NSBeep();
            }
            Ok(im) => {
                let m = merge(&current_text(u), &im.pairs);
                replace_all(u, &m.text);
                set_status(u, &import_message(&im, &m), false);
            }
        }
    });
}

fn export_file() {
    let Some(u) = ui() else { return };
    objc::autoreleasepool(|| unsafe {
        let map = match parse(&current_text(u)) {
            Ok(m) => m,
            Err(p) => {
                show_problem(u, &p);
                return;
            }
        };
        let p: Id = msg0(class("NSSavePanel"), sel("savePanel"));
        msg1::<(), Id>(p, sel("setNameFieldStringValue:"), nsstring(EXPORT_NAME));
        msg1::<(), Bool>(p, sel("setCanCreateDirectories:"), YES);
        msg1::<(), Id>(
            p,
            sel("setMessage:"),
            nsstring("Đuôi .txt: file chữ cho vietype trên Mac. Đuôi .reg: file cho vietype trên Windows."),
        );
        msg1::<(), Id>(p, sel("setPrompt:"), nsstring("Xuất"));
        let r: isize = msg0(p, sel("runModal"));
        msg1::<(), Id>(u.window, sel("makeKeyAndOrderFront:"), NIL);
        if r != NSModalResponseOK {
            return;
        }
        let Some(path) = path_of_panel(p) else { return };
        let reg = path.to_lowercase().ends_with(".reg");
        let bytes = if reg { export_reg(&map) } else { export_text(&map) };
        match std::fs::write(&path, bytes) {
            Ok(()) => {
                let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path);
                set_status(
                    u,
                    &format!(
                        "Đã xuất {} gõ tắt ra {}.\nExported {} shortcuts to {}.",
                        map.len(),
                        name,
                        map.len(),
                        name
                    ),
                    false,
                );
            }
            Err(e) => {
                let p = Problem::at(0, format!("Không ghi được file: {}", e), format!("Could not write the file: {}", e));
                set_status(u, &p.message(), true);
                NSBeep();
            }
        }
    });
}

// ---------------------------------------------------------------- the Hook pause

fn pause_allowed() -> bool {
    std::env::var("VIETYPE_SHORTCUTS_NO_PAUSE").map(|v| v != "1").unwrap_or(true)
}

/// Is the caret in the key part of its line?
unsafe fn caret_in_key_part(text_view: Id) -> bool {
    let s: Id = msg0(text_view, sel("string"));
    let r: NSRange = msg0(text_view, sel("selectedRange"));
    let len: NSUInteger = msg0(s, sel("length"));
    let loc = r.location.min(len);
    let lr: NSRange = msg1(s, sel("lineRangeForRange:"), NSRange { location: loc, length: 0 });
    let line = to_string(msg1(s, sel("substringWithRange:"), lr));
    in_key_part(&line, loc - lr.location)
}

/// Recomputes the pause from the window and the caret.
fn refresh_pause() {
    let Some(u) = ui() else { return };
    let want = unsafe {
        let key: Bool = msg0(u.window, sel("isKeyWindow"));
        key != NO && pause_allowed() && caret_in_key_part(u.text)
    };
    set_paused(want);
}

fn set_paused(p: bool) {
    let was = PAUSED.with(|c| c.replace(p));
    if p {
        check_paused_hook(was);
    } else if was {
        let on = state::with(|s| s.enabled);
        tap::with_hook(|h| {
            h.enabled = on;
            h.paused = false;
            h.reset();
        });
    }
}

/// While paused: keeps the Hook aside. If it is on, Ctrl+Shift flipped it
/// (from off to on, whatever the state was): apply what the user meant,
/// the opposite of the state now (see the header).
fn check_paused_hook(was_paused: bool) {
    let on = tap::with_hook(|h| {
        let on = h.enabled;
        h.paused = true;
        if on {
            h.enabled = false;
            h.reset();
        }
        on
    });
    if was_paused && on == Some(true) {
        let want = !state::with(|s| s.enabled);
        app::defer(move || {
            state::update(|s| s.set_enabled_by_user(want));
        });
    }
}

/// Once: the state listener and the 0.3 s check (see the header).
fn watch() {
    if WATCHING.with(|w| w.replace(true)) {
        return;
    }
    state::subscribe(|_s, ch| {
        // "Gõ tắt" switched in the menu: the count line says whether it is on.
        if ch.has(Changes::OPTIONS) && COUNT_SHOWN.with(|c| c.get()) {
            app::defer(|| {
                if let Some(u) = ui() {
                    if COUNT_SHOWN.with(|c| c.get()) {
                        unsafe { show_count(u) };
                    }
                }
            });
        }
        if PAUSED.with(|p| p.get())
            && ch.has(Changes::ENABLED | Changes::METHOD | Changes::OPTIONS | Changes::SHORTCUTS | Changes::ENGLISH_WORDS)
        {
            tap::with_hook(|h| {
                h.enabled = false;
                h.paused = true;
                h.reset();
            });
        }
    });
    let _ = app::every(0.3, || {
        if PAUSED.with(|p| p.get()) {
            check_paused_hook(true);
        }
    });
}

// ---------------------------------------------------------------- Objective-C classes

extern "C" fn d_text_did_change(_this: Id, _cmd: Sel, _n: Id) {
    guard("textDidChange", || {
        if let Some(u) = ui() {
            unsafe { show_count(u) };
        }
        refresh_pause();
    })
}

extern "C" fn d_selection_did_change(_this: Id, _cmd: Sel, _n: Id) {
    guard("selection", refresh_pause)
}

extern "C" fn d_do_command(_this: Id, _cmd: Sel, _tv: Id, command: Sel) -> Bool {
    guard("doCommandBySelector", || {
        if command == sel("cancelOperation:") {
            app::defer(cancel);
            YES
        } else {
            NO
        }
    })
}

extern "C" fn d_key_changed(_this: Id, _cmd: Sel, _n: Id) {
    guard("key window", refresh_pause)
}

extern "C" fn d_should_close(_this: Id, _cmd: Sel, _w: Id) -> Bool {
    guard("windowShouldClose", || {
        app::defer(cancel);
        NO
    })
}

extern "C" fn d_will_close(_this: Id, _cmd: Sel, _n: Id) {
    guard("windowWillClose", || set_paused(false))
}

/// The window's own key equivalents (there is no main menu with an Edit
/// menu in an accessory app).
extern "C" fn w_perform_key_equivalent(this: Id, cmd: Sel, ev: Id) -> Bool {
    let handled = guard("performKeyEquivalent", || unsafe {
        let ty: NSUInteger = msg0(ev, sel("type"));
        let flags: NSUInteger = msg0(ev, sel("modifierFlags"));
        if ty != NSEventTypeKeyDown || flags & FlagCommand == 0 || flags & (FlagControl | FlagOption) != 0 {
            return NO;
        }
        let key = to_string(msg0(ev, sel("charactersIgnoringModifiers"))).to_lowercase();
        let shift = flags & FlagShift != 0;
        let action = match (key.as_str(), shift) {
            ("w", false) => {
                msg1::<(), Id>(this, sel("performClose:"), NIL);
                return YES;
            }
            ("s", false) => {
                app::defer(save);
                return YES;
            }
            ("x", false) => sel("cut:"),
            ("c", false) => sel("copy:"),
            ("v", false) => sel("paste:"),
            ("a", false) => sel("selectAll:"),
            ("z", false) => sel("undo:"),
            ("z", true) => sel("redo:"),
            _ => return NO,
        };
        msg3::<Bool, Sel, Id, Id>(nsapp(), sel("sendAction:to:from:"), action, NIL, this)
    });
    if handled != NO {
        return YES;
    }
    unsafe {
        let sup = ObjcSuper { receiver: this, super_class: class("NSWindow") };
        let f: unsafe extern "C" fn(*const ObjcSuper, Sel, Id) -> Bool =
            std::mem::transmute(objc_msgSendSuper as unsafe extern "C" fn());
        f(&sup, cmd, ev)
    }
}

/// Esc when a button (not the text) has focus.
extern "C" fn w_cancel_operation(_this: Id, _cmd: Sel, _sender: Id) {
    guard("cancelOperation", || app::defer(cancel))
}

fn delegate_class() -> *mut c_void {
    const NAME: &str = "VietypeShortcutsDelegate";
    let Some(mut d) = ClassDecl::new(NAME, "NSObject") else { return class(NAME) };
    d.add_method("textDidChange:", d_text_did_change as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
    d.add_method("textViewDidChangeSelection:", d_selection_did_change as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
    d.add_method(
        "textView:doCommandBySelector:",
        d_do_command as extern "C" fn(Id, Sel, Id, Sel) -> Bool as Imp,
        "c@:@:",
    );
    d.add_method("windowDidBecomeKey:", d_key_changed as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
    d.add_method("windowDidResignKey:", d_key_changed as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
    d.add_method("windowShouldClose:", d_should_close as extern "C" fn(Id, Sel, Id) -> Bool as Imp, "c@:@");
    d.add_method("windowWillClose:", d_will_close as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
    d.add_protocol("NSTextViewDelegate");
    d.add_protocol("NSWindowDelegate");
    d.register()
}

fn window_class() -> *mut c_void {
    const NAME: &str = "VietypeShortcutsWindow";
    let Some(mut d) = ClassDecl::new(NAME, "NSWindow") else { return class(NAME) };
    d.add_method(
        "performKeyEquivalent:",
        w_perform_key_equivalent as extern "C" fn(Id, Sel, Id) -> Bool as Imp,
        "c@:@",
    );
    d.add_method("cancelOperation:", w_cancel_operation as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
    d.register()
}

// ---------------------------------------------------------------- building

unsafe fn set_frame(v: Id, r: NSRect) {
    msg1::<(), NSRect>(v, sel("setFrame:"), r);
}

unsafe fn set_mask(v: Id, m: NSUInteger) {
    msg1::<(), NSUInteger>(v, sel("setAutoresizingMask:"), m);
}

unsafe fn off(v: Id, name: &'static str) {
    if msg1::<Bool, Sel>(v, sel("respondsToSelector:"), sel(name)) != NO {
        msg1::<(), Bool>(v, sel(name), NO);
    }
}

unsafe fn button(content: Id, title: &str, f: fn()) -> Id {
    let target = action_target(move |_| app::defer(f));
    let b: Id = msg3(class("NSButton"), sel("buttonWithTitle:target:action:"), nsstring(title), target, action_sel());
    msg0::<()>(b, sel("sizeToFit"));
    msg1::<(), Id>(content, sel("addSubview:"), b);
    b
}

unsafe fn width_of(v: Id) -> f64 {
    msg0_rect(v, sel("frame")).size.width
}

unsafe fn build() -> Option<Ui> {
    let wc = window_class();
    let delegate: Id = msg0(msg0::<Id>(delegate_class(), sel("alloc")), sel("init"));
    let style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable;
    let w: Id = msg0(wc, sel("alloc"));
    let w: Id = msg4(
        w,
        sel("initWithContentRect:styleMask:backing:defer:"),
        NSRect::new(0.0, 0.0, W, H),
        style,
        NSBackingStoreBuffered,
        NO,
    );
    if w.is_null() {
        return None;
    }
    msg1::<(), Bool>(w, sel("setReleasedWhenClosed:"), NO);
    msg1::<(), Id>(w, sel("setTitle:"), nsstring(TITLE));
    msg1::<(), NSSize>(w, sel("setContentMinSize:"), NSSize { width: 600.0, height: 340.0 });
    msg1::<(), NSUInteger>(w, sel("setCollectionBehavior:"), NSWindowCollectionBehaviorMoveToActiveSpace);
    msg1::<(), Id>(w, sel("setDelegate:"), delegate);
    let content: Id = msg0(w, sel("contentView"));

    // Hint, top.
    let hint: Id = msg1(class("NSTextField"), sel("wrappingLabelWithString:"), nsstring(HINT));
    set_frame(hint, NSRect::new(PAD, H - PAD - 64.0, W - 2.0 * PAD, 64.0));
    set_mask(hint, NSViewWidthSizable | NSViewMinYMargin);
    msg1::<(), Id>(content, sel("addSubview:"), hint);

    // Buttons, bottom.
    let by = 12.0;
    let restore = button(content, "Khôi phục mặc định", restore_defaults);
    let import_b = button(content, "Nhập từ file…", import_file);
    let export_b = button(content, "Xuất ra file…", export_file);
    let save_b = button(content, "Lưu", save);
    let cancel_b = button(content, "Hủy", cancel);
    let mut x = PAD - 6.0;
    for b in [restore, import_b, export_b] {
        let bw = width_of(b);
        msg1::<(), objc::NSPoint>(b, sel("setFrameOrigin:"), objc::NSPoint { x, y: by });
        set_mask(b, NSViewMaxXMargin | NSViewMaxYMargin);
        x += bw + 2.0;
    }
    let mut x = W - PAD + 6.0;
    for b in [save_b, cancel_b] {
        let bw = width_of(b).max(84.0);
        let h = msg0_rect(b, sel("frame")).size.height;
        x -= bw;
        set_frame(b, NSRect::new(x, by, bw, h));
        set_mask(b, NSViewMinXMargin | NSViewMaxYMargin);
        x -= 2.0;
    }
    msg1::<(), Id>(save_b, sel("setKeyEquivalent:"), nsstring("s"));
    msg1::<(), NSUInteger>(save_b, sel("setKeyEquivalentModifierMask:"), FlagCommand);
    msg1::<(), Id>(cancel_b, sel("setKeyEquivalent:"), nsstring("\u{1b}"));
    msg1::<(), Id>(save_b, sel("setToolTip:"), nsstring("Lưu (Cmd+S)"));
    msg1::<(), Id>(cancel_b, sel("setToolTip:"), nsstring("Hủy (Esc)"));
    msg1::<(), Id>(export_b, sel("setToolTip:"), nsstring("Đuôi .txt cho Mac, đuôi .reg cho Windows"));

    // Status line (count or error), above the buttons.
    let status: Id = msg1(class("NSTextField"), sel("wrappingLabelWithString:"), nsstring(""));
    set_frame(status, NSRect::new(PAD, 48.0, W - 2.0 * PAD, 48.0));
    set_mask(status, NSViewWidthSizable | NSViewMaxYMargin);
    let small: Id = msg1(class("NSFont"), sel("systemFontOfSize:"), 11.0f64);
    msg1::<(), Id>(status, sel("setFont:"), small);
    msg1::<(), Bool>(status, sel("setSelectable:"), YES);
    msg1::<(), Id>(content, sel("addSubview:"), status);

    // The text, filling the middle.
    let scroll: Id = msg0(class("NSTextView"), sel("scrollableTextView"));
    let top = H - PAD - 64.0 - 8.0;
    set_frame(scroll, NSRect::new(PAD, 100.0, W - 2.0 * PAD, top - 100.0));
    set_mask(scroll, NSViewWidthSizable | NSViewHeightSizable);
    msg1::<(), NSUInteger>(scroll, sel("setBorderType:"), NSBezelBorder);
    msg1::<(), Bool>(scroll, sel("setHasHorizontalScroller:"), NO);
    msg1::<(), Id>(content, sel("addSubview:"), scroll);
    let tv: Id = msg0(scroll, sel("documentView"));
    msg1::<(), Bool>(tv, sel("setRichText:"), NO);
    msg1::<(), Bool>(tv, sel("setImportsGraphics:"), NO);
    msg1::<(), Bool>(tv, sel("setAllowsUndo:"), YES);
    msg1::<(), Id>(tv, sel("setFont:"), editor_font());
    // Nothing may rewrite what is typed but vietype: no quotes, dashes,
    // replacements, corrections, completion or predictions.
    for name in [
        "setAutomaticQuoteSubstitutionEnabled:",
        "setAutomaticDashSubstitutionEnabled:",
        "setAutomaticTextReplacementEnabled:",
        "setAutomaticSpellingCorrectionEnabled:",
        "setContinuousSpellCheckingEnabled:",
        "setGrammarCheckingEnabled:",
        "setAutomaticLinkDetectionEnabled:",
        "setAutomaticDataDetectionEnabled:",
        "setSmartInsertDeleteEnabled:",
        "setAutomaticTextCompletionEnabled:",
    ] {
        off(tv, name);
    }
    // NSTextInputTraitTypeNo = 1 (macOS 14+ inline predictions, 15+ math).
    for name in ["setInlinePredictionType:", "setMathExpressionCompletionType:"] {
        if msg1::<Bool, Sel>(tv, sel("respondsToSelector:"), sel(name)) != NO {
            msg1::<(), isize>(tv, sel(name), 1);
        }
    }
    // NSWritingToolsBehaviorNone = -1 (macOS 15+).
    if msg1::<Bool, Sel>(tv, sel("respondsToSelector:"), sel("setWritingToolsBehavior:")) != NO {
        msg1::<(), isize>(tv, sel("setWritingToolsBehavior:"), -1);
    }
    msg1::<(), Id>(tv, sel("setDelegate:"), delegate);
    msg1::<(), Id>(tv, sel("setAccessibilityLabel:"), nsstring("Danh sách gõ tắt"));
    msg1::<(), Id>(status, sel("setAccessibilityIdentifier:"), nsstring("vietype-shortcuts-status"));
    msg1::<(), Id>(tv, sel("setAccessibilityIdentifier:"), nsstring("vietype-shortcuts-text"));

    msg1::<(), Id>(w, sel("setInitialFirstResponder:"), tv);
    let u = Ui { window: w, text: tv, status };
    UI.with(|c| c.set(Some(u)));
    Some(u)
}

// ---------------------------------------------------------------- render (dev)

unsafe fn write_png(view: Id, path: &str) -> Result<(), String> {
    let b = msg0_rect(view, sel("bounds"));
    let rep: Id = msg1(view, sel("bitmapImageRepForCachingDisplayInRect:"), b);
    if rep.is_null() {
        return Err("no bitmap".into());
    }
    msg2::<(), NSRect, Id>(view, sel("cacheDisplayInRect:toBitmapImageRep:"), b, rep);
    let props: Id = msg0(class("NSDictionary"), sel("dictionary"));
    let data: Id = msg2(rep, sel("representationUsingType:properties:"), NSBitmapImageFileTypePNG, props);
    if data.is_null() {
        return Err("no PNG data".into());
    }
    let ok: Bool = msg2(data, sel("writeToFile:atomically:"), nsstring(path), YES);
    if ok != NO {
        Ok(())
    } else {
        Err(format!("could not write {}", path))
    }
}

/// `--render-shortcuts-window <file.png>`: draws the window (the default
/// list) to `file.png` and the same window with a line error to
/// `file-error.png`. Settings stay in memory.
pub fn render_png(path: &str) -> Result<(), String> {
    crate::settings::use_memory();
    if !state::is_ready() {
        state::init(state::AppState::default());
    }
    objc::autoreleasepool(|| unsafe {
        let _ = nsapp();
        let u = build().ok_or("no window")?;
        let aqua: Id = msg1(class("NSAppearance"), sel("appearanceNamed:"), nsstring("NSAppearanceNameAqua"));
        msg1::<(), Id>(u.window, sel("setAppearance:"), aqua);
        // On screen, far away, so layout and drawing happen as usual.
        msg1::<(), objc::NSPoint>(u.window, sel("setFrameTopLeftPoint:"), objc::NSPoint { x: -4000.0, y: -4000.0 });
        msg0::<()>(u.window, sel("orderFrontRegardless"));
        let text = state::with(|s| to_text(&s.shortcuts));
        fill(u, &format!("{}vt = vietype\n", text));
        let frame: Id = msg0(msg0::<Id>(u.window, sel("contentView")), sel("superview"));
        msg0::<()>(frame, sel("layoutSubtreeIfNeeded"));
        msg0::<()>(frame, sel("display"));
        write_png(frame, path)?;

        replace_all(u, &format!("{}vt vietype\n", text));
        if let Err(p) = parse(&current_text(u)) {
            show_problem(u, &p);
        }
        msg0::<()>(frame, sel("display"));
        let err_path = match path.strip_suffix(".png") {
            Some(stem) => format!("{}-error.png", stem),
            None => format!("{}-error.png", path),
        };
        write_png(frame, &err_path)?;
        msg1::<(), Id>(u.window, sel("orderOut:"), NIL);
        Ok(())
    })
}

// ====================================================================== tests

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn defaults_round_trip_through_text() {
        let d = features::default_shortcuts();
        let t = to_text(&d);
        assert!(t.starts_with("bn = bạn\n"));
        assert!(t.contains("vn = Việt Nam\n"));
        let back = parse(&t).unwrap();
        assert_eq!(back.sorted_entries(), d.sorted_entries());
        assert_eq!(count_lines(&t), 6);
    }

    #[test]
    fn parse_accepts_the_format() {
        let m = parse("vt = vietype\n\n  hn=Hà Nội  \r\nsg\tSài Gòn\nx = a = b\nKO = Không\n").unwrap();
        assert_eq!(m.len(), 5);
        assert_eq!(m.get("vt"), Some("vietype"));
        assert_eq!(m.get("HN"), Some("Hà Nội"));
        assert_eq!(m.get("sg"), Some("Sài Gòn"));
        assert_eq!(m.get("x"), Some("a = b"));
        // The key keeps its case; lookups ignore it.
        assert_eq!(m.get("ko"), Some("Không"));
        assert!(m.sorted_entries().iter().any(|(k, _)| k == "KO"));
        assert_eq!(parse("").unwrap().len(), 0);
        assert_eq!(parse("\n \n\t\n").unwrap().len(), 0);
        // Control characters in the text are dropped, like clean_expansion.
        assert_eq!(parse("a = b\u{7}c").unwrap().get("a"), Some("bc"));
        // A tab after the = is cleaned away.
        assert_eq!(parse("a =\tb").unwrap().get("a"), Some("b"));
    }

    #[test]
    fn errors_name_the_line() {
        let e = parse("ko = không\nvt vietype\n").unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.vi.starts_with("Dòng 2:") && e.en.starts_with("Line 2:"), "{:?}", e);
        assert!(e.vi.contains('='));

        let e = parse("a = b\n\n= nothing\n").unwrap_err();
        assert_eq!(e.line, 3);
        assert!(e.vi.contains("cả chữ viết tắt"));
        assert_eq!(parse("a =   \n").unwrap_err().line, 1);

        let e = parse("v n = Việt Nam").unwrap_err();
        assert!(e.vi.contains("dấu cách") && e.en.contains("spaces"));

        let long = "k".repeat(MAX_SHORTCUT_KEY);
        assert!(parse(&format!("{} = x", long)).is_ok());
        let e = parse(&format!("a = b\n{}k = x", long)).unwrap_err();
        assert_eq!(e.line, 2);
        assert!(e.vi.contains("32"));
        // UTF-16 units, like Windows: 16 emoji are 32 units, 17 are 34.
        assert!(parse(&format!("{} = x", "🙂".repeat(16))).is_ok());
        assert!(parse(&format!("{} = x", "🙂".repeat(17))).is_err());

        let v = "x".repeat(MAX_EXPANSION);
        assert!(parse(&format!("a = {}", v)).is_ok());
        let e = parse(&format!("a = {}x", v)).unwrap_err();
        assert!(e.vi.contains("200") && e.en.contains("200"));
    }

    #[test]
    fn duplicates_ignore_case() {
        let e = parse("ko = không\nvn = Việt Nam\nKO = Không\n").unwrap_err();
        assert_eq!(e.line, 3);
        assert!(e.vi.contains("dòng 1") && e.en.contains("line 1"), "{:?}", e);
        // Vietnamese letters fold too.
        assert_eq!(parse("đc = được\nĐC = Được").unwrap_err().line, 2);
    }

    #[test]
    fn at_most_500() {
        let mut t: String = (0..MAX_SHORTCUTS).map(|i| format!("k{} = v{}\n", i, i)).collect();
        assert_eq!(parse(&t).unwrap().len(), MAX_SHORTCUTS);
        t.push_str("\nmore = x\nagain = y\n");
        let e = parse(&t).unwrap_err();
        assert_eq!(e.line, MAX_SHORTCUTS + 2);
        assert!(e.vi.contains("502") && e.vi.contains("500"), "{:?}", e);
    }

    #[test]
    fn line_splitting_matches_text_views() {
        assert_eq!(lines("a\nb\r\nc\rd\u{2028}e"), vec!["a", "b", "c", "d", "e"]);
        assert_eq!(lines("a\n"), vec!["a"]);
        assert_eq!(lines("\n\n"), vec!["", ""]);
        assert_eq!(parse("a = 1\r\nb c\n").unwrap_err().line, 2);
        let t = "ab = c\r\nđc = được\nxy";
        assert_eq!(line_range_utf16(t, 1), Some((0, 6)));
        assert_eq!(line_range_utf16(t, 2), Some((8, 9)));
        assert_eq!(line_range_utf16(t, 3), Some((18, 2)));
        assert_eq!(line_range_utf16(t, 4), None);
        assert_eq!(line_range_utf16("🙂 = x\nb", 2), Some((7, 1)));
        assert_eq!(line_range_utf16("a\n", 2), Some((2, 0)));
    }

    #[test]
    fn key_part_for_the_pause() {
        assert!(in_key_part("", 0));
        assert!(in_key_part("vt", 2));
        assert!(in_key_part("vt ", 3));
        assert!(in_key_part("vt = vietype\n", 3));
        assert!(!in_key_part("vt = vietype\n", 4));
        assert!(!in_key_part("vt = vietype\n", 12));
        assert!(in_key_part("vt\tvietype", 2));
        assert!(!in_key_part("vt\tvietype", 3));
        // UTF-16 offsets.
        assert!(in_key_part("đc = được", 3));
        assert!(!in_key_part("🙂 = x", 4));
        assert!(in_key_part("🙂 = x", 3));
    }

    #[test]
    fn merge_replaces_and_adds() {
        let base = "ko = không\nvn = Việt Nam\nbroken line\n\n\n";
        let m = merge(base, &pairs(&[("VN", "Viet Nam"), ("ko", "không"), ("hn", "Hà Nội"), ("hn", "Hà Nội!")]));
        assert_eq!((m.added, m.updated, m.same), (1, 2, 1));
        assert_eq!(m.text, "ko = không\nVN = Viet Nam\nbroken line\nhn = Hà Nội!\n");
        let m = merge("", &pairs(&[("a", "b")]));
        assert_eq!(m.text, "a = b\n");
        let m = merge("a = b", &[]);
        assert_eq!(m.text, "a = b\n");
        assert_eq!(merge("", &[]).text, "");
    }

    fn utf16le(s: &str) -> Vec<u8> {
        let mut v = vec![0xFF, 0xFE];
        for u in s.encode_utf16() {
            v.extend_from_slice(&u.to_le_bytes());
        }
        v
    }

    // What `reg export HKCU\Software\vietype go.reg` writes on Windows
    // (the whole key, so other sections come along).
    const REG: &str = "Windows Registry Editor Version 5.00\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype]\r\n\
        \"Method\"=\"telex\"\r\n\
        \"Enabled\"=dword:00000001\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype\\Apps]\r\n\
        \"code.exe\"=dword:00000000\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts]\r\n\
        \"ko\"=\"không\"\r\n\
        \"vn\"=\"Việt Nam\"\r\n\
        \"q\"=\"say \\\"hi\\\" C:\\\\temp\"\r\n\
        \"bad key\"=\"x\"\r\n\
        \"n\"=dword:00000005\r\n\
        \"h\"=hex(2):25,00,\\\r\n  00,00\r\n\
        \"a=b\"=\"c\"\r\n\
        \"empty\"=\"\"\r\n\
        @=\"\"\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\vietype\\Usage]\r\n\
        \"Words\"=dword:00000010\r\n\r\n";

    #[test]
    fn imports_a_windows_reg_export() {
        let im = import(&utf16le(REG)).unwrap();
        assert!(im.from_windows);
        assert_eq!(
            im.pairs,
            pairs(&[("ko", "không"), ("vn", "Việt Nam"), ("q", "say \"hi\" C:\\temp")])
        );
        // bad key, dword, hex(2), a=b, empty.
        assert_eq!(im.skipped, 5);
        // UTF-8 (with and without a BOM) reads the same.
        assert_eq!(import(REG.as_bytes()).unwrap().pairs, im.pairs);
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(REG.as_bytes());
        assert_eq!(import(&bom).unwrap().pairs, im.pairs);
        // UTF-16 LE without a BOM, and big-endian.
        assert_eq!(import(&utf16le(REG)[2..]).unwrap().pairs, im.pairs);
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(REG.encode_utf16().flat_map(|u| u.to_be_bytes())).collect();
        assert_eq!(import(&be).unwrap().pairs, im.pairs);
        // REGEDIT4 header too.
        let old = REG.replace("Windows Registry Editor Version 5.00", "REGEDIT4");
        assert_eq!(import(old.as_bytes()).unwrap().pairs, im.pairs);
        // Then merged into the editor and saved like typed text.
        let m = merge(&to_text(&features::default_shortcuts()), &im.pairs);
        assert_eq!((m.added, m.updated, m.same), (1, 0, 2));
        let map = parse(&m.text).unwrap();
        assert_eq!(map.len(), 7);
        assert_eq!(map.get("q"), Some("say \"hi\" C:\\temp"));
    }

    #[test]
    fn reg_without_shortcuts_says_so() {
        let e = import(utf16le("Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\vietype]\r\n\"Method\"=\"vni\"\r\n").as_slice()).unwrap_err();
        assert!(e.vi.contains("Shortcuts") && e.en.contains("no vietype shortcuts"));
        // A deleted key is not read.
        let e = import(b"REGEDIT4\n[-HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts]\n\"ko\"=\"x\"\n").unwrap_err();
        assert_eq!(e.line, 0);
    }

    #[test]
    fn imports_text_files() {
        let im = import("vt = vietype\nno separator\n\nhn = Hà Nội\n".as_bytes()).unwrap();
        assert!(!im.from_windows);
        assert_eq!(im.pairs, pairs(&[("vt", "vietype"), ("hn", "Hà Nội")]));
        assert_eq!((im.skipped, im.bad_lines.clone()), (1, vec![2]));
        assert!(import_message(&im, &merge("", &im.pairs)).contains("dòng 2"));
        let e = import(b"nothing here\n").unwrap_err();
        assert!(e.vi.contains("vn = Việt Nam"));
        assert!(import(b"").is_err());
    }

    #[test]
    fn exports_round_trip() {
        let mut m = features::default_shortcuts();
        m.insert("q".into(), "say \"hi\" C:\\temp".into());
        let t = export_text(&m);
        assert_eq!(parse(std::str::from_utf8(&t).unwrap()).unwrap().sorted_entries(), m.sorted_entries());
        let r = export_reg(&m);
        assert_eq!(&r[..2], &[0xFF, 0xFE]);
        let text = decode(&r);
        assert!(text.starts_with("Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts]\r\n"));
        assert!(text.contains("\"q\"=\"say \\\"hi\\\" C:\\\\temp\"\r\n"));
        let back = import(&r).unwrap();
        assert_eq!(back.skipped, 0);
        let mut got = ShortcutMap::new();
        for (k, v) in back.pairs {
            got.insert(k, v);
        }
        assert_eq!(got.sorted_entries(), m.sorted_entries());
    }

    #[test]
    fn messages_are_plain() {
        let all = [
            count_message(6, true),
            count_message(0, false),
            parse("x").unwrap_err().message(),
            import_message(&Imported { pairs: pairs(&[("a", "b")]), skipped: 2, ..Default::default() }, &Merged::default()),
            HINT.to_string(),
        ];
        for m in all {
            assert!(!m.contains('\u{2014}') && !m.contains("!"), "{}", m);
            assert!(!m.chars().any(|c| c as u32 >= 0x1F300), "{}", m);
        }
    }

    #[test]
    fn parse_handles_tab_with_equals_and_pasted_bom() {
        let m = parse("\u{FEFF}vt = vietype\neq\ta = b\n").unwrap();
        assert_eq!(m.get("vt"), Some("vietype"));
        assert_eq!(m.get("eq"), Some("a = b"));
    }
}
