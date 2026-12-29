// Accessibility probe of the focused text field (hook::FieldProbe). It is
// asked only right before an edit with backspaces is posted, and answers:
// - the text just before the caret, so that an edit is not applied to text
//   that is not there (a full maxlength field rejected the last letters);
// - whether the field can hold an inline autocomplete selection, the only
//   place where the U+202F filler is needed;
// - for a Safari web-page field, that the edit must go out as an AX selection
//   of the old characters plus one text event (see inject.rs). That path
//   needs only the caret and the text before it, read once: the same read
//   serves the check and the selection;
// - whether the field takes a password that Secure Input does not hide from
//   vietype (PasswordCheck): an AX secure text field (subrole
//   AXSecureTextField: native and web password inputs), or a terminal whose
//   line before the caret ends in a password prompt (`terminal_prompt`).
// Any error or timeout answers "unknown", which keeps the old behaviour (and
// "not a password": Secure Input still covers every native secure field).
#![allow(non_upper_case_globals, non_snake_case)]

use std::ffi::c_void;
use std::time::{Duration, Instant};

use crate::ffi::{kCFAllocatorDefault, kCFBooleanTrue, pid_path, Boolean, CFIndex, CFRelease, CFStringRef, CFTypeRef};
use crate::hook::{Field, FieldProbe};

type AXUIElementRef = *const c_void;
type AXError = i32;
const kAXErrorSuccess: AXError = 0;
const kAXErrorAttributeUnsupported: AXError = -25205;
const kAXErrorParameterizedAttributeUnsupported: AXError = -25213;
const kAXValueTypeCFRange: u32 = 4;
const kCFStringEncodingUTF8: u32 = 0x0800_0100;
const kCFNumberCFIndexType: CFIndex = 14;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CFRange {
    location: CFIndex,
    length: CFIndex,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementGetPid(el: AXUIElementRef, pid: *mut i32) -> AXError;
    fn AXUIElementSetMessagingTimeout(el: AXUIElementRef, seconds: f32) -> AXError;
    fn AXUIElementCopyAttributeValue(el: AXUIElementRef, attr: CFStringRef, out: *mut CFTypeRef) -> AXError;
    fn AXUIElementCopyParameterizedAttributeValue(
        el: AXUIElementRef,
        attr: CFStringRef,
        param: CFTypeRef,
        out: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(el: AXUIElementRef, attr: CFStringRef, value: CFTypeRef) -> AXError;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> Boolean;
    fn AXValueCreate(kind: u32, value: *const c_void) -> CFTypeRef;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        len: CFIndex,
        encoding: u32,
        external: Boolean,
    ) -> CFStringRef;
    fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    fn CFStringGetCharacters(s: CFStringRef, range: CFRange, buf: *mut u16);
    fn CFGetTypeID(cf: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(num: CFTypeRef, kind: CFIndex, out: *mut c_void) -> Boolean;
    fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> Boolean;
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
}

/// Fields that can show an inline completion after the caret: combo boxes,
/// search fields (subrole), a text field inside a combo box or a toolbar
/// (browser address bars: Safari's has no other sign), and any field whose
/// AXAutocompleteValue declares inline completion ("inline" or "both", like
/// Chrome's omnibox; "list" is a dropdown popup with no inline selection).
/// `ancestors`: roles of the parent, grandparent, ... (a few levels).
pub fn autocomplete_role(
    role: Option<&str>,
    subrole: Option<&str>,
    ancestors: &[&str],
    autocomplete_value: Option<&str>,
) -> Option<bool> {
    let role = role?;
    let in_toolbar = role == "AXTextField"
        && ancestors.iter().take_while(|r| **r != "AXWebArea").any(|r| *r == "AXToolbar");
    Some(
        role == "AXComboBox"
            || role == "AXSearchField"
            || subrole == Some("AXSearchField")
            || ancestors.first() == Some(&"AXComboBox")
            || in_toolbar
            || matches!(autocomplete_value, Some(v) if v.eq_ignore_ascii_case("inline") || v.eq_ignore_ascii_case("both")),
    )
}

/// Safari's own executable. Other WKWebView apps are probably affected too,
/// but only Safari was tested; Chrome and the rest never take the
/// replacement path.
pub fn is_webkit_browser(path: &str) -> bool {
    path.ends_with("/Safari.app/Contents/MacOS/Safari")
        || path.ends_with("/Safari Technology Preview.app/Contents/MacOS/Safari Technology Preview")
}

/// Terminal emulators whose text view is read for password prompts.
pub fn is_terminal_app(path: &str) -> bool {
    [
        "/Terminal.app/Contents/MacOS/Terminal",
        "/iTerm.app/Contents/MacOS/iTerm2",
        "/Ghostty.app/Contents/MacOS/ghostty",
        "/Warp.app/Contents/MacOS/stable",
        "/kitty.app/Contents/MacOS/kitty",
        "/Alacritty.app/Contents/MacOS/alacritty",
        "/WezTerm.app/Contents/MacOS/wezterm-gui",
        "/Hyper.app/Contents/MacOS/Hyper",
        "/Tabby.app/Contents/MacOS/Tabby",
        "/Rio.app/Contents/MacOS/rio",
    ]
    .iter()
    .any(|s| path.ends_with(s))
}

/// A field that holds a password, as Accessibility names it: NSSecureTextField
/// and web `<input type=password>` in Safari and Chrome are AXTextField with
/// subrole AXSecureTextField; some toolkits report it as the role.
pub fn secure_role(role: Option<&str>, subrole: Option<&str>) -> bool {
    role == Some("AXSecureTextField") || subrole == Some("AXSecureTextField")
}

/// Characters of the terminal line looked at for a prompt.
pub const PROMPT_TAIL: usize = 80;

/// The terminal rule: the text before the caret, on its line, ends in a
/// password prompt such as `Password:` (sudo, su, login), `[sudo] password
/// for user:`, `user@host's password:` (ssh), `Enter passphrase for key
/// '/Users/x/.ssh/id_ed25519':`, `Enter PIN for 'token':`. Programs that ask
/// for a password do not echo it, so the caret stays right after the prompt
/// while the user types: nothing typed sits between the prompt and the caret.
/// Once something visible is typed after a prompt, it is no longer secret
/// and the rule no longer applies.
pub fn terminal_prompt(before: &str) -> bool {
    let line = before.rsplit(['\n', '\r']).next().unwrap_or("");
    let line = line.trim_end_matches([' ', '\u{A0}', '\t']);
    let Some(body) = line.strip_suffix(':').or_else(|| line.strip_suffix('\u{FF1A}')) else {
        return false;
    };
    let start = body.char_indices().rev().nth(PROMPT_TAIL - 1).map_or(0, |(i, _)| i);
    let tail = body[start..].to_lowercase();
    if ["password", "passphrase", "passcode", "mật khẩu"].iter().any(|w| tail.contains(w)) {
        return true;
    }
    // "PIN" as a word ("Enter PIN for ...:"), not inside "Spinning:".
    tail.split(|c: char| !c.is_alphanumeric()).any(|w| w == "pin")
}

/// What kind of app a pid is, from its executable path (looked up once).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Safari,
    Terminal,
    Other,
}

fn kind_of(path: &str) -> Kind {
    if is_webkit_browser(path) {
        Kind::Safari
    } else if is_terminal_app(path) {
        Kind::Terminal
    } else {
        Kind::Other
    }
}

/// How an edit is checked and delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// A Safari web-page field: one read of the caret and the text before
    /// it; the edit is an AX selection plus one text event, with no filler.
    Replace,
    /// The full probe: role, parents, AXAutocompleteValue and the text before
    /// the caret; the edit goes out as keys, with the filler only in
    /// autocomplete fields.
    Probe,
    /// No Accessibility: no check, filler on (the old behaviour).
    Off,
}

/// `probe`: the field check is on (not `--no-ax`). `web_edits`: the Safari
/// path is on (not `--keys-only`). `webkit_app`: the key goes to Safari.
/// `in_web`: the focused element sits inside an AXWebArea (only looked up
/// when the first three allow the Safari path).
pub fn choose_path(probe: bool, web_edits: bool, webkit_app: bool, in_web: impl FnOnce() -> bool) -> Path {
    if web_edits && webkit_app && in_web() {
        Path::Replace
    } else if probe {
        Path::Probe
    } else {
        Path::Off
    }
}

/// Ancestor levels looked at for a toolbar.
const ANCESTORS: usize = 3;
/// Levels looked at for the AXWebArea above a Safari field.
const WEB_DEPTH: usize = 64;
/// How long a Safari web field may take to show the user's previous keys
/// before the edit is given up (measured on fix-safari: waits up to 22 ms).
const CATCH_UP: Duration = Duration::from_millis(50);
/// Timeout for `warm_app`'s first messages into an app (the main thread
/// waits at most this long, once per app).
const WARM_TIMEOUT_S: f32 = 0.25;
/// TTL for cached static per-element AX metadata (never caches `secure_role`).
const META_CACHE_TTL: Duration = Duration::from_millis(1500);

/// Characters of `units` (UTF-16) ending at `end`, at most `max_units` long.
pub fn utf16_tail(units: &[u16], end: usize, max_units: usize) -> String {
    let end = end.min(units.len());
    let mut start = end.saturating_sub(max_units);
    // Do not start in the middle of a surrogate pair.
    if start > 0 && start < end && (0xDC00..0xE000).contains(&units[start]) {
        start += 1;
    }
    String::from_utf16_lossy(&units[start..end])
}

fn is_combining_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}')
}

fn is_mid_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}

fn after_char_is_mid_word(s: &str) -> Option<bool> {
    s.chars().next().map(is_mid_word_char)
}

fn decode_before_units(units: &[u16], has_prefix: bool) -> String {
    let drop_lead = has_prefix && units.first().is_some_and(|u| (0xDC00..0xE000).contains(u));
    let max_u = units.len().saturating_sub(usize::from(drop_lead));
    utf16_tail(units, units.len(), max_u)
}

/// Splits a coalesced UTF-16 window `[loc - k .. loc + after_len]` at `k`.
/// Returns `None` if fewer units than needed were returned (e.g. an empty
/// string when `loc < total`), so the caller falls back to `AXValue`.
fn split_around_caret(units: &[u16], k: usize, has_prefix: bool, at_end: bool) -> Option<(String, Option<bool>)> {
    if at_end {
        if units.len() != k {
            return None;
        }
        return Some((decode_before_units(units, has_prefix), Some(false)));
    }
    if units.len() <= k {
        return None;
    }
    let before = decode_before_units(&units[..k], has_prefix);
    let after_s = String::from_utf16_lossy(&units[k..]);
    let after = after_char_is_mid_word(&after_s);
    Some((before, after))
}

/// Extracts the trailing word from `before` when it is eligible for
/// re-opening after a cursor move: non-empty contiguous letters/digits at the
/// end of `before`, not glued to a URL/email/identifier separator or an NFD
/// combining mark.
pub fn trailing_word(before: &str) -> Option<String> {
    let mut start = before.len();
    for (idx, ch) in before.char_indices().rev() {
        if ch.is_alphabetic() || ch.is_ascii_digit() {
            start = idx;
        } else {
            if matches!(ch, '.' | '/' | '@' | '_' | ':') || is_combining_mark(ch) {
                return None;
            }
            break;
        }
    }
    let word = &before[start..];
    (!word.is_empty()).then(|| word.to_string())
}

struct Names {
    focused_app: CFStringRef,
    focused: CFStringRef,
    autocomplete: CFStringRef,
    role: CFStringRef,
    subrole: CFStringRef,
    parent: CFStringRef,
    selected_range: CFStringRef,
    string_for_range: CFStringRef,
    num_chars: CFStringRef,
    value: CFStringRef,
    manual: CFStringRef,
    web_area: CFStringRef,
}

fn cfstr(s: &str) -> CFStringRef {
    unsafe {
        CFStringCreateWithBytes(kCFAllocatorDefault, s.as_ptr(), s.len() as CFIndex, kCFStringEncodingUTF8, 0)
    }
}

/// A +1 Core Foundation reference, released on drop.
pub struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

fn copy_attr(el: AXUIElementRef, attr: CFStringRef) -> Option<Owned> {
    let mut out: CFTypeRef = std::ptr::null();
    let err = unsafe { AXUIElementCopyAttributeValue(el, attr, &mut out) };
    (err == kAXErrorSuccess && !out.is_null()).then_some(Owned(out))
}

fn string_of(v: &Owned) -> Option<String> {
    let mut u = units_of(v)?;
    let s = String::from_utf16_lossy(&u);
    u.fill(0);
    Some(s)
}

fn units_of(v: &Owned) -> Option<Vec<u16>> {
    unsafe {
        if CFGetTypeID(v.0) != CFStringGetTypeID() {
            return None;
        }
        let n = CFStringGetLength(v.0);
        let mut buf = vec![0u16; n.max(0) as usize];
        CFStringGetCharacters(v.0, CFRange { location: 0, length: n }, buf.as_mut_ptr());
        Some(buf)
    }
}

fn slice_before_caret(v: &Owned, loc: CFIndex, k: CFIndex) -> Option<String> {
    unsafe {
        if CFGetTypeID(v.0) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(v.0);
        if loc < 0 || k < 0 || loc > len || k > loc {
            return None;
        }
        let start = loc - k;
        let mut buf = vec![0u16; k as usize];
        if k > 0 {
            CFStringGetCharacters(v.0, CFRange { location: start, length: k }, buf.as_mut_ptr());
        }
        let drop_lead = start > 0 && buf.first().is_some_and(|u| (0xDC00..0xE000).contains(u));
        let max_u = buf.len().saturating_sub(usize::from(drop_lead));
        let s = utf16_tail(&buf, buf.len(), max_u);
        buf.fill(0);
        Some(s)
    }
}

fn range_of(v: &Owned) -> Option<CFRange> {
    let mut r = CFRange::default();
    let ok = unsafe { AXValueGetValue(v.0, kAXValueTypeCFRange, &mut r as *mut CFRange as *mut c_void) };
    (ok != 0).then_some(r)
}

fn cfindex_of(v: &Owned) -> Option<CFIndex> {
    unsafe {
        if CFGetTypeID(v.0) != CFNumberGetTypeID() {
            return None;
        }
        let mut out: CFIndex = 0;
        let ok = CFNumberGetValue(v.0, kCFNumberCFIndexType, &mut out as *mut CFIndex as *mut c_void);
        (ok != 0).then_some(out)
    }
}

#[derive(Default)]
pub struct Stats {
    pub probes: u32,
    pub unknown: u32,
    pub retries: u32,
    pub total_us: u128,
    pub max_us: u128,
}

/// The Safari web field the last probe read, kept for the selection that
/// follows in the same tap callback.
pub struct WebField {
    el: Owned,
    /// AXSelectedTextRange at the time of the read: (location, length), UTF-16.
    pub caret: (isize, isize),
    /// The text before the caret, as read.
    pub before: String,
}

impl Drop for WebField {
    fn drop(&mut self) {
        // What the user typed does not stay in memory longer than needed.
        unsafe { self.before.as_mut_vec().fill(0) };
    }
}

/// Cached static metadata for one focused element (TTL `META_CACHE_TTL`).
/// SECURITY: never caches `secure_role`, so password visibility toggles are
/// always detected immediately.
struct ElMeta {
    el: Owned,
    cached_at: Instant,
    terminal_subrole: bool,
    base_autocomplete: Option<bool>,
    in_web_area: Option<bool>,
    no_string_for_range: bool,
}

pub struct Ax {
    /// The field check (fix-field). Off with --no-ax.
    pub enabled: bool,
    /// The Safari replacement path (fix-safari). Off with --keys-only.
    pub web_edits: bool,
    pub verbose: bool,
    /// When the last key or posted edit went to the app.
    pub last_out: Instant,
    /// How long after `last_out` a disagreeing field is re-read, for apps
    /// that are still processing the keys that went before.
    pub settle: Duration,
    pub stats: Stats,
    /// Set by a probe on the Replace path; taken by the tap to post the edit.
    pub web: Option<WebField>,
    /// How long the last Replace probe waited for Safari to catch up.
    pub waited_us: u128,
    names: Names,
    sys: AXUIElementRef,
    apps: Vec<(i32, AXUIElementRef)>,
    /// pid -> kind (executable path, looked up once per pid).
    kinds: Vec<(i32, Kind)>,
    /// Cached static metadata for the last focused element (invalidated on
    /// app switch, mouse down, or TTL expiry).
    meta: Option<ElMeta>,
    /// Pids whose AX connection was opened by `warm_app`.
    warmed: Vec<i32>,
    /// Edits dropped as password fields, by rule.
    pub secure_fields: u32,
    pub prompts: u32,
}

impl Drop for Ax {
    fn drop(&mut self) {
        unsafe {
            if !self.sys.is_null() {
                CFRelease(self.sys as CFTypeRef);
            }
            for s in [
                self.names.focused_app,
                self.names.focused,
                self.names.autocomplete,
                self.names.role,
                self.names.subrole,
                self.names.parent,
                self.names.selected_range,
                self.names.string_for_range,
                self.names.num_chars,
                self.names.value,
                self.names.manual,
                self.names.web_area,
            ] {
                if !s.is_null() {
                    CFRelease(s as CFTypeRef);
                }
            }
            for (_, a) in self.apps.drain(..) {
                if !a.is_null() {
                    CFRelease(a as CFTypeRef);
                }
            }
        }
    }
}

/// One read of the focused element.
struct Snap {
    autocomplete: Option<bool>,
    before: Option<String>,
    password: bool,
}

impl Ax {
    pub fn new(enabled: bool, web_edits: bool, verbose: bool, timeout_s: f32) -> Self {
        // On the system-wide element this sets the default for every
        // element this process talks to.
        let sys = unsafe { AXUIElementCreateSystemWide() };
        if !sys.is_null() {
            unsafe { AXUIElementSetMessagingTimeout(sys, timeout_s) };
        }
        Self {
            enabled,
            web_edits,
            verbose,
            last_out: Instant::now(),
            settle: Duration::from_millis(40),
            stats: Stats::default(),
            web: None,
            waited_us: 0,
            names: Names {
                focused_app: cfstr("AXFocusedApplication"),
                focused: cfstr("AXFocusedUIElement"),
                autocomplete: cfstr("AXAutocompleteValue"),
                role: cfstr("AXRole"),
                subrole: cfstr("AXSubrole"),
                parent: cfstr("AXParent"),
                selected_range: cfstr("AXSelectedTextRange"),
                string_for_range: cfstr("AXStringForRange"),
                num_chars: cfstr("AXNumberOfCharacters"),
                value: cfstr("AXValue"),
                manual: cfstr("AXManualAccessibility"),
                web_area: cfstr("AXWebArea"),
            },
            sys,
            apps: Vec::new(),
            kinds: Vec::new(),
            meta: None,
            warmed: Vec::new(),
            secure_fields: 0,
            prompts: 0,
        }
    }

    /// Any Accessibility use at all (both flags off: none).
    fn active(&self) -> bool {
        self.enabled || self.web_edits
    }

    /// Opens the connection to the focused app ahead of the first edit (the
    /// first AX call into an app costs ~40 ms, over the 30 ms timeout), and
    /// for Safari looks up the focused field's web area. Ok once the
    /// system-wide element answered.
    pub fn warm_up(&mut self) -> Option<i32> {
        if !self.active() {
            return None;
        }
        let pid = self.focused_pid()?;
        if self.enabled || self.is_webkit(pid) {
            self.app(pid);
        }
        if self.web_edits && self.is_webkit(pid) {
            if let Some(el) = self.focused_el(pid) {
                self.in_web_area(&el);
            }
        }
        Some(pid)
    }

    /// Called for every key with its target pid: a vector lookup, plus one
    /// message the first time an app is seen (Chromium then builds its tree
    /// before the first edit needs it).
    pub fn note_app(&mut self, pid: i64) {
        if pid > 0 && pid <= i32::MAX as i64 {
            let pid = pid as i32;
            if self.enabled || (self.web_edits && self.is_webkit(pid)) {
                self.app(pid);
            }
        }
    }

    /// Cheap, cached per pid: one proc_pidpath the first time.
    fn kind(&mut self, pid: i32) -> Kind {
        if let Some(&(_, k)) = self.kinds.iter().find(|(p, _)| *p == pid) {
            return k;
        }
        let k = pid_path(pid).map_or(Kind::Other, |p| kind_of(&p));
        if self.kinds.len() >= 32 {
            self.kinds.remove(0);
        }
        self.kinds.push((pid, k));
        k
    }

    fn is_webkit(&mut self, pid: i32) -> bool {
        self.kind(pid) == Kind::Safari
    }

    fn app(&mut self, pid: i32) -> AXUIElementRef {
        if let Some(&(_, a)) = self.apps.iter().find(|(p, _)| *p == pid) {
            return a;
        }
        let a = unsafe { AXUIElementCreateApplication(pid) };
        if !a.is_null() {
            // Chromium builds its web accessibility tree only when asked;
            // other apps ignore the attribute.
            unsafe { AXUIElementSetAttributeValue(a, self.names.manual, kCFBooleanTrue) };
            if self.apps.len() >= 16 {
                let (_, old) = self.apps.remove(0);
                unsafe { CFRelease(old) };
            }
            self.apps.push((pid, a));
        }
        a
    }

    fn focused_el(&mut self, pid: i32) -> Option<Owned> {
        let app = self.app(pid);
        if app.is_null() {
            return None;
        }
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(app, self.names.focused, &mut out) };
        if err != kAXErrorSuccess || out.is_null() {
            if self.verbose {
                eprintln!("ax: pid {} focused element: error {}", pid, err);
            }
            return None;
        }
        Some(Owned(out))
    }

    /// Drops cached per-element AX metadata (called on app switch and click).
    pub fn invalidate_cache(&mut self) {
        self.meta = None;
    }

    fn meta_matches(&self, el: &Owned) -> bool {
        self.meta.as_ref().is_some_and(|m| {
            m.cached_at.elapsed() < META_CACHE_TTL && unsafe { CFEqual(m.el.0, el.0) } != 0
        })
    }

    fn ensure_meta(&mut self, el: &Owned) -> &mut ElMeta {
        if !self.meta_matches(el) {
            unsafe { CFRetain(el.0) };
            self.meta = Some(ElMeta {
                el: Owned(el.0),
                cached_at: Instant::now(),
                terminal_subrole: false,
                base_autocomplete: None,
                in_web_area: None,
                no_string_for_range: false,
            });
        }
        self.meta.as_mut().unwrap()
    }

    /// The element sits in web content (an AXWebArea above it). Cached for
    /// the last element, so typing in one field walks the parents once.
    fn in_web_area(&mut self, el: &Owned) -> bool {
        if self.meta_matches(el) {
            if let Some(found) = self.meta.as_ref().and_then(|m| m.in_web_area) {
                return found;
            }
        }
        let n = &self.names;
        let mut found = false;
        let mut cur = copy_attr(el.0, n.parent);
        for _ in 0..WEB_DEPTH {
            let Some(p) = cur else { break };
            if let Some(role) = copy_attr(p.0, n.role) {
                if unsafe { CFEqual(role.0, n.web_area) } != 0 {
                    found = true;
                    break;
                }
            }
            cur = copy_attr(p.0, n.parent);
        }
        self.ensure_meta(el).in_web_area = Some(found);
        found
    }

    /// The Safari path's password question: always read fresh so
    /// `<input type="text">` <-> `<input type="password">` toggles ("Show
    /// password") are caught immediately.
    fn web_secure(&self, el: &Owned) -> bool {
        let n = &self.names;
        let role = copy_attr(el.0, n.role).and_then(|v| string_of(&v));
        let subrole = copy_attr(el.0, n.subrole).and_then(|v| string_of(&v));
        secure_role(role.as_deref(), subrole.as_deref())
    }

    /// The text before the caret (at most about `want` characters) and the
    /// selection. None for the text if it cannot be read.
    fn before_caret(&mut self, el: &Owned, want: usize) -> (Option<String>, CFRange) {
        let Some(sel) = copy_attr(el.0, self.names.selected_range).and_then(|v| range_of(&v)) else {
            return (None, CFRange::default());
        };
        if want == 0 {
            return (Some(String::new()), sel);
        }
        let loc = sel.location.max(0);
        // UTF-16 units: two per character covers anything outside the BMP.
        let k = loc.min(want as CFIndex * 2 + 2);
        let skip_sfr = self.meta_matches(el) && self.meta.as_ref().is_some_and(|m| m.no_string_for_range);
        if !skip_sfr {
            let r = CFRange { location: loc - k, length: k };
            let mut permanent_err = false;
            let res = unsafe {
                let param = AXValueCreate(kAXValueTypeCFRange, &r as *const CFRange as *const c_void);
                if !param.is_null() {
                    let param = Owned(param);
                    let mut out: CFTypeRef = std::ptr::null();
                    let err = AXUIElementCopyParameterizedAttributeValue(
                        el.0,
                        self.names.string_for_range,
                        param.0,
                        &mut out,
                    );
                    if err == kAXErrorSuccess && !out.is_null() {
                        let out = Owned(out);
                        string_of(&out)
                    } else {
                        permanent_err = err == kAXErrorAttributeUnsupported
                            || err == kAXErrorParameterizedAttributeUnsupported;
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(s) = res {
                return (Some(s), sel);
            }
            if permanent_err {
                self.ensure_meta(el).no_string_for_range = true;
            }
        }
        // No AXStringForRange: read only the k UTF-16 units before loc directly
        // from AXValue (avoids copying megabytes from large editors/terminals).
        if let Some(v) = copy_attr(el.0, self.names.value) {
            if let Some(s) = slice_before_caret(&v, loc, k) {
                return (Some(s), sel);
            }
        }
        (None, sel)
    }

    /// Reads the text before the caret (up to `want` chars) and whether the
    /// character immediately after the caret is mid-word (alphanumeric or
    /// combining mark). Coalesces before + after into one `AXStringForRange`
    /// call, or at most one `AXValue` read on fallback.
    fn read_around_caret(&mut self, el: &Owned, want: usize) -> Option<(String, Option<bool>)> {
        let sel = copy_attr(el.0, self.names.selected_range).and_then(|v| range_of(&v))?;
        if sel.length != 0 || sel.location <= 0 {
            return None;
        }
        let loc = sel.location;
        let k = loc.min(want as CFIndex * 2 + 2);
        let start = loc - k;
        let skip_sfr = self.meta_matches(el) && self.meta.as_ref().is_some_and(|m| m.no_string_for_range);
        if !skip_sfr {
            if let Some(total) = copy_attr(el.0, self.names.num_chars).and_then(|v| cfindex_of(&v)) {
                let at_end = loc >= total;
                let after_len = if at_end { 0 } else { (total - loc).min(2) };
                let r = CFRange { location: start, length: k + after_len };
                let mut permanent_err = false;
                let units = unsafe {
                    let param = AXValueCreate(kAXValueTypeCFRange, &r as *const CFRange as *const c_void);
                    if !param.is_null() {
                        let param = Owned(param);
                        let mut out: CFTypeRef = std::ptr::null();
                        let err = AXUIElementCopyParameterizedAttributeValue(
                            el.0,
                            self.names.string_for_range,
                            param.0,
                            &mut out,
                        );
                        if err == kAXErrorSuccess && !out.is_null() {
                            let out = Owned(out);
                            units_of(&out)
                        } else {
                            permanent_err = err == kAXErrorAttributeUnsupported
                                || err == kAXErrorParameterizedAttributeUnsupported;
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(mut units) = units {
                    let split = split_around_caret(&units, k as usize, start > 0, at_end);
                    units.fill(0);
                    if let Some(pair) = split {
                        return Some(pair);
                    }
                } else if permanent_err {
                    self.ensure_meta(el).no_string_for_range = true;
                }
            }
        }
        // Fallback: read AXValue at most once for both before and after caret.
        let v = copy_attr(el.0, self.names.value)?;
        unsafe {
            if CFGetTypeID(v.0) != CFStringGetTypeID() {
                return None;
            }
            let total = CFStringGetLength(v.0);
            if loc < 0 || loc > total {
                return None;
            }
            let at_end = loc == total;
            let after_len = if at_end { 0 } else { (total - loc).min(2) };
            let total_len = (k + after_len) as usize;
            let mut buf = vec![0u16; total_len];
            if total_len > 0 {
                CFStringGetCharacters(
                    v.0,
                    CFRange { location: start, length: k + after_len },
                    buf.as_mut_ptr(),
                );
            }
            let split = split_around_caret(&buf, k as usize, start > 0, at_end);
            buf.fill(0);
            split
        }
    }

    /// Opens the AX connection to `pid` when it comes to the front (apps.rs),
    /// so its first edit does not pay for it: the first message into an app
    /// costs ~40 ms, more than the 30 ms timeout, and the start-up warm-up
    /// can only name the focused app once the system-wide element answers.
    /// Once per pid; returns the time taken, None if nothing was done.
    pub fn warm_app(&mut self, pid: i32) -> Option<u128> {
        if !self.active() || pid <= 0 || self.warmed.contains(&pid) {
            return None;
        }
        let kind = self.kind(pid);
        let webkit = self.web_edits && kind == Kind::Safari;
        if !self.enabled && !webkit {
            return None;
        }
        let t = Instant::now();
        let app = self.app(pid);
        if app.is_null() {
            return None;
        }
        unsafe { AXUIElementSetMessagingTimeout(app, WARM_TIMEOUT_S) };
        let el = self.focused_el(pid);
        if let Some(el) = &el {
            unsafe { AXUIElementSetMessagingTimeout(el.0, WARM_TIMEOUT_S) };
            let _ = copy_attr(el.0, self.names.role);
            if webkit {
                self.in_web_area(el);
            }
            unsafe { AXUIElementSetMessagingTimeout(el.0, 0.0) };
        }
        // 0: back to the global 30 ms timeout.
        unsafe { AXUIElementSetMessagingTimeout(app, 0.0) };
        if el.is_some() {
            if self.warmed.len() >= 32 {
                self.warmed.remove(0);
            }
            self.warmed.push(pid);
        }
        Some(t.elapsed().as_micros())
    }

    /// Is the focused element of `pid` a secure text field? None: no answer
    /// (no Accessibility, timeout). For the secure-input watch (apps.rs).
    pub fn focused_is_password(&mut self, pid: i32) -> Option<bool> {
        if pid <= 0 {
            return None;
        }
        let el = self.focused_el(pid)?;
        let n = &self.names;
        let role = copy_attr(el.0, n.role).and_then(|v| string_of(&v));
        let subrole = copy_attr(el.0, n.subrole).and_then(|v| string_of(&v));
        role.as_ref()?;
        Some(secure_role(role.as_deref(), subrole.as_deref()))
    }

    /// The focused application, asked from the system-wide element: used
    /// when the event carries no target pid. Falls back to NSWorkspace
    /// (`apps::front`) when system-wide AXFocusedApplication fails (e.g.
    /// `-25204` while some Electron apps are frontmost).
    pub fn focused_pid(&self) -> Option<i32> {
        if !self.sys.is_null() {
            let mut out: CFTypeRef = std::ptr::null();
            let err = unsafe { AXUIElementCopyAttributeValue(self.sys, self.names.focused_app, &mut out) };
            if err == kAXErrorSuccess && !out.is_null() {
                let app = Owned(out);
                let mut pid = 0;
                if unsafe { AXUIElementGetPid(app.0, &mut pid) } == kAXErrorSuccess && pid > 0 {
                    return Some(pid);
                }
            } else if self.verbose {
                eprintln!("ax: focused application: error {}", err);
            }
        }
        crate::apps::front().map(|a| a.pid).filter(|&p| p > 0)
    }

    /// The full probe of a field (Path::Probe). `terminal`: the app is a
    /// terminal emulator, whose line before the caret is read for a prompt.
    fn describe(&mut self, el: &Owned, want: usize, terminal: bool) -> Snap {
        let role = copy_attr(el.0, self.names.role).and_then(|v| string_of(&v));
        let subrole = copy_attr(el.0, self.names.subrole).and_then(|v| string_of(&v));
        if secure_role(role.as_deref(), subrole.as_deref()) {
            if self.verbose {
                eprintln!("ax: role={:?} sub={:?}: password field", role, subrole);
            }
            return Snap { autocomplete: None, before: None, password: true };
        }
        let terminal_subrole = subrole.as_deref() == Some("AXTerminalTextArea");
        let terminal = terminal || terminal_subrole;
        if want == 0 && !terminal {
            if self.verbose {
                eprintln!("ax: role={:?} sub={:?} want=0 fast-path", role, subrole);
            }
            return Snap { autocomplete: None, before: None, password: false };
        }
        let cached_ac = if self.meta_matches(el) {
            self.meta.as_ref().and_then(|m| m.base_autocomplete)
        } else {
            None
        };
        let mut autocomplete = if let Some(ac) = cached_ac {
            Some(ac)
        } else {
            let quick = matches!(role.as_deref(), Some("AXComboBox" | "AXSearchField"))
                || subrole.as_deref() == Some("AXSearchField");
            let ac = if quick {
                Some(true)
            } else {
                let n = &self.names;
                let mut ancestors: Vec<String> = Vec::with_capacity(ANCESTORS);
                let mut up = copy_attr(el.0, n.parent);
                while let Some(p) = up {
                    let Some(r) = copy_attr(p.0, n.role).and_then(|v| string_of(&v)) else { break };
                    // Web content and windows hold no browser toolbar.
                    let stop = matches!(r.as_str(), "AXWebArea" | "AXWindow" | "AXScrollArea")
                        || role.as_deref() != Some("AXTextField");
                    ancestors.push(r);
                    if stop || ancestors.len() >= ANCESTORS {
                        break;
                    }
                    up = copy_attr(p.0, n.parent);
                }
                let ac_value = copy_attr(el.0, n.autocomplete).and_then(|v| string_of(&v));
                let anc: Vec<&str> = ancestors.iter().map(|s| s.as_str()).collect();
                autocomplete_role(role.as_deref(), subrole.as_deref(), &anc, ac_value.as_deref())
            };
            let meta = self.ensure_meta(el);
            meta.terminal_subrole = terminal_subrole;
            if let Some(v) = ac {
                meta.base_autocomplete = Some(v);
            }
            ac
        };
        let (before, sel) = self.before_caret(el, if terminal { want.max(PROMPT_TAIL) } else { want });
        // A selection after the caret would take the first backspace.
        if sel.length > 0 {
            autocomplete = Some(true);
        }
        let password = terminal && sel.length == 0 && before.as_deref().is_some_and(terminal_prompt);
        if self.verbose {
            eprintln!(
                "ax: role={:?} sub={:?} autocomplete={:?} cached={} sel_len={} before_len={}{}",
                role,
                subrole,
                autocomplete,
                cached_ac.is_some(),
                sel.length,
                before.as_ref().map_or(0, |b| b.chars().count()),
                if password { " password prompt" } else { "" }
            );
        }
        Snap { autocomplete, before, password }
    }

    fn probe(&mut self, el: &Owned, want: usize, agrees: &dyn Fn(&str) -> bool, terminal: bool) -> Field {
        let mut s = self.describe(el, want, terminal);
        if s.password {
            if s.before.is_some() {
                self.prompts += 1;
            } else {
                self.secure_fields += 1;
            }
            return Field { password: true, ..Field::default() };
        }
        // The app may not have drawn the keys that went just before:
        // re-read the text until it agrees or the app had time to settle.
        while matches!(&s.before, Some(b) if !agrees(b)) && Instant::now() < self.last_out + self.settle {
            std::thread::sleep(Duration::from_millis(1));
            self.stats.retries += 1;
            let (b, _) = self.before_caret(el, want);
            if b.is_none() {
                break;
            }
            s.before = b;
        }
        Field { before: s.before, autocomplete: s.autocomplete, replace: false, password: false }
    }

    /// Path::Replace: the caret and the text before it, read once (with
    /// retries while Safari catches up with the previous keys), kept for the
    /// selection.
    fn replace(&mut self, el: Owned, want: usize, agrees: &dyn Fn(&str) -> bool) -> Field {
        let t0 = Instant::now();
        let (mut before, mut sel) = self.before_caret(&el, want);
        let mut tries = 0;
        while matches!(&before, Some(b) if !agrees(b)) && t0.elapsed() < CATCH_UP {
            std::thread::sleep(Duration::from_millis(1));
            tries += 1;
            (before, sel) = self.before_caret(&el, want);
        }
        self.stats.retries += tries;
        self.waited_us = if tries > 0 { t0.elapsed().as_micros() } else { 0 };
        let Some(b) = before else {
            // Unreadable: the key path, as for any unknown field.
            return Field::default();
        };
        if self.verbose {
            eprintln!(
                "ax: safari web field, caret=({},{}) before_len={}",
                sel.location,
                sel.length,
                b.chars().count()
            );
        }
        self.web = Some(WebField { el, caret: (sel.location, sel.length), before: b.clone() });
        Field { before: Some(b), autocomplete: None, replace: true, password: false }
    }

    /// Selects `range` (UTF-16) in the field the last probe read.
    pub fn select(&self, w: &WebField, range: (isize, isize)) -> bool {
        let r = CFRange { location: range.0, length: range.1 };
        let v = unsafe { AXValueCreate(kAXValueTypeCFRange, &r as *const CFRange as *const c_void) };
        if v.is_null() {
            return false;
        }
        let v = Owned(v);
        unsafe { AXUIElementSetAttributeValue(w.el.0, self.names.selected_range, v.0) == kAXErrorSuccess }
    }
}

impl FieldProbe for Ax {
    fn field(&mut self, app: i64, want: usize, agrees: &dyn Fn(&str) -> bool) -> Field {
        self.web = None;
        if !self.active() {
            return Field::default();
        }
        let t0 = Instant::now();
        let pid = match app {
            1..=0x7FFF_FFFF => Some(app as i32),
            _ => self.focused_pid(),
        };
        let mut path = Path::Off;
        let mut field = Field::default();
        let mut known = false;
        if let Some(pid) = pid {
            let kind = self.kind(pid);
            let webkit = self.web_edits && kind == Kind::Safari;
            // --no-ax outside Safari: no Accessibility message at all.
            if self.enabled || webkit {
                if let Some(el) = self.focused_el(pid) {
                    known = true;
                    path = choose_path(self.enabled, self.web_edits, webkit, || self.in_web_area(&el));
                    field = match path {
                        Path::Replace if self.web_secure(&el) => {
                            self.secure_fields += 1;
                            Field { password: true, ..Field::default() }
                        }
                        Path::Replace if want == 0 => Field { replace: true, ..Field::default() },
                        Path::Replace => self.replace(el, want, agrees),
                        Path::Probe => self.probe(&el, want, agrees, kind == Kind::Terminal),
                        Path::Off => Field::default(),
                    };
                }
            } else {
                known = true;
            }
        }
        if !known {
            self.stats.unknown += 1;
        }
        let us = t0.elapsed().as_micros();
        self.stats.probes += 1;
        self.stats.total_us += us;
        self.stats.max_us = self.stats.max_us.max(us);
        if self.verbose {
            let ok = field.before.as_deref().map(agrees);
            eprintln!(
                "probe: {:?} {} us, want {}, agrees {:?}, autocomplete {:?}{} (avg {} us over {}, max {} us, {} retries, {} unknown)",
                path,
                us,
                want,
                ok,
                field.autocomplete,
                if field.password { ", password" } else { "" },
                self.stats.total_us / self.stats.probes as u128,
                self.stats.probes,
                self.stats.max_us,
                self.stats.retries,
                self.stats.unknown
            );
        }
        field
    }

    fn word_before_caret(&mut self, app: i64) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let pid = match app {
            1..=0x7FFF_FFFF => Some(app as i32),
            _ => self.focused_pid(),
        }?;
        let kind = self.kind(pid);
        let el = self.focused_el(pid)?;
        let n = &self.names;
        let role = copy_attr(el.0, n.role).and_then(|v| string_of(&v));
        let subrole = copy_attr(el.0, n.subrole).and_then(|v| string_of(&v));
        if secure_role(role.as_deref(), subrole.as_deref()) {
            return None;
        }
        let terminal = kind == Kind::Terminal || subrole.as_deref() == Some("AXTerminalTextArea");
        let want = if terminal { PROMPT_TAIL } else { 24 };
        let deadline = self.last_out + Duration::from_millis(25);
        let mut retries = 0u32;
        loop {
            let (before, after_alnum) = self.read_around_caret(&el, want)?;
            if terminal && terminal_prompt(&before) {
                return None;
            }
            if after_alnum == Some(false) {
                if let Some(word) = trailing_word(&before) {
                    if self.verbose {
                        eprintln!("ax: reopen word len={}", word.chars().count());
                    }
                    return Some(word);
                }
            }
            if retries >= 12 || Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
            retries += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autocomplete_roles() {
        let r = autocomplete_role;
        assert_eq!(r(None, None, &[], None), None);
        assert_eq!(r(Some("AXComboBox"), None, &[], None), Some(true));
        // Web <input type=search>, Chrome and Safari.
        assert_eq!(r(Some("AXTextField"), Some("AXSearchField"), &["AXWebArea"], None), Some(true));
        assert_eq!(r(Some("AXTextField"), None, &["AXComboBox"], None), Some(true));
        // Chrome's omnibox declares inline completion (and sits in a toolbar).
        assert_eq!(r(Some("AXTextField"), None, &["AXGroup"], Some("both")), Some(true));
        assert_eq!(r(Some("AXTextField"), None, &["AXGroup"], Some("inline")), Some(true));
        // Popup-only autocomplete (mentions, slash commands) has no inline selection.
        assert_eq!(r(Some("AXTextArea"), None, &["AXGroup"], Some("list")), Some(false));
        assert_eq!(r(Some("AXTextField"), None, &["AXGroup"], Some("none")), Some(false));
        // Safari's address bar: only its place in the toolbar tells.
        assert_eq!(r(Some("AXTextField"), None, &["AXGroup", "AXToolbar", "AXWindow"], None), Some(true));
        // A toolbar above the web area does not count.
        assert_eq!(r(Some("AXTextField"), None, &["AXWebArea", "AXToolbar"], None), Some(false));
        // Plain fields: web textarea and input, TextEdit, Terminal.
        assert_eq!(r(Some("AXTextArea"), None, &["AXWebArea"], None), Some(false));
        assert_eq!(r(Some("AXTextField"), None, &["AXWebArea"], None), Some(false));
        assert_eq!(r(Some("AXTextArea"), None, &["AXScrollArea"], None), Some(false));
        assert_eq!(r(Some("AXTextArea"), None, &["AXToolbar"], None), Some(false));
    }

    #[test]
    fn utf16_tail_keeps_whole_characters() {
        let u: Vec<u16> = "ab😀cd".encode_utf16().collect();
        assert_eq!(utf16_tail(&u, u.len(), 2), "cd");
        assert_eq!(utf16_tail(&u, u.len(), 3), "cd"); // would split the emoji
        assert_eq!(utf16_tail(&u, u.len(), 4), "😀cd");
        assert_eq!(utf16_tail(&u, 2, 10), "ab");
        assert_eq!(utf16_tail(&u, 99, 1), "d");
    }

    #[test]
    fn webkit_browsers_by_path() {
        assert!(is_webkit_browser("/Applications/Safari.app/Contents/MacOS/Safari"));
        assert!(is_webkit_browser(
            "/Applications/Safari Technology Preview.app/Contents/MacOS/Safari Technology Preview"
        ));
        assert!(!is_webkit_browser("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"));
        assert!(!is_webkit_browser("/System/Applications/TextEdit.app/Contents/MacOS/TextEdit"));
    }

    #[test]
    fn secure_fields_by_role() {
        assert!(secure_role(Some("AXTextField"), Some("AXSecureTextField")));
        assert!(secure_role(Some("AXSecureTextField"), None));
        assert!(!secure_role(Some("AXTextField"), None));
        assert!(!secure_role(Some("AXTextArea"), Some("AXTerminalTextArea")));
        assert!(!secure_role(None, None));
    }

    #[test]
    fn terminal_password_prompts() {
        for p in [
            "Password:",
            "~ % sudo ls\nPassword:",
            "~ % sudo ls\nPassword: ",
            "[sudo] password for user:",
            "user@example.com's password:",
            "Enter passphrase for key '/Users/user/.ssh/id_ed25519':",
            "Enter PIN for 'PIV Card Holder pin':",
            "Password for 'https://user@github.com':",
            "Enter password: ",
            "Mật khẩu:",
            "Passcode or option (1-3):",
        ] {
            assert!(terminal_prompt(p), "{:?}", p);
        }
        for p in [
            "",
            "~ % ",
            "~ % tie",
            "~ % echo Password",
            "Password:tie", // echoed text after the prompt: not secret
            "Password: hunter2",
            "Password:\n~ % ",
            "Username for 'https://github.com':",
            "Spinning:",
            "The password was changed.",
            "~ % vim password.txt",
        ] {
            assert!(!terminal_prompt(p), "{:?}", p);
        }
        // Only the last line counts, and only its last PROMPT_TAIL characters.
        let long = format!("{}Password:", "x".repeat(200));
        assert!(terminal_prompt(&long));
        let far = format!("password {}:", "x".repeat(PROMPT_TAIL));
        assert!(!terminal_prompt(&far));
    }

    #[test]
    fn app_kinds_by_path() {
        assert_eq!(kind_of("/Applications/Safari.app/Contents/MacOS/Safari"), Kind::Safari);
        assert_eq!(kind_of("/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal"), Kind::Terminal);
        assert_eq!(kind_of("/Applications/iTerm.app/Contents/MacOS/iTerm2"), Kind::Terminal);
        assert_eq!(kind_of("/Applications/Ghostty.app/Contents/MacOS/ghostty"), Kind::Terminal);
        assert_eq!(kind_of("/Applications/Warp.app/Contents/MacOS/stable"), Kind::Terminal);
        assert_eq!(kind_of("/Applications/kitty.app/Contents/MacOS/kitty"), Kind::Terminal);
        assert_eq!(kind_of("/Applications/Alacritty.app/Contents/MacOS/alacritty"), Kind::Terminal);
        assert_eq!(kind_of("/Applications/WezTerm.app/Contents/MacOS/wezterm-gui"), Kind::Terminal);
        assert_eq!(kind_of("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"), Kind::Other);
    }

    #[test]
    fn path_for_each_flag_and_field() {
        use Path::*;
        let yes = || true;
        let no = || false;
        // Default flags: Safari web fields take the replacement, the rest
        // (Safari's address bar, other apps) the probe.
        assert_eq!(choose_path(true, true, true, yes), Replace);
        assert_eq!(choose_path(true, true, true, no), Probe);
        assert_eq!(choose_path(true, true, false, yes), Probe);
        // --keys-only: the probe everywhere.
        assert_eq!(choose_path(true, false, true, yes), Probe);
        // --no-ax: the Safari path stays, everything else has no AX.
        assert_eq!(choose_path(false, true, true, yes), Replace);
        assert_eq!(choose_path(false, true, true, no), Off);
        assert_eq!(choose_path(false, true, false, yes), Off);
        // Both: the old behaviour.
        assert_eq!(choose_path(false, false, true, yes), Off);
        // The web-area walk only happens for Safari with the path on.
        let never = || -> bool { panic!("looked up the web area") };
        assert_eq!(choose_path(true, true, false, never), Probe);
        assert_eq!(choose_path(true, false, true, never), Probe);
    }

    #[test]
    fn trailing_word_extracts_word_and_skips_glued_tokens() {
        assert_eq!(trailing_word("đươc"), Some("đươc".into()));
        assert_eq!(trailing_word("được vs đươc"), Some("đươc".into()));
        assert_eq!(trailing_word("(đươc"), Some("đươc".into()));
        assert_eq!(trailing_word("đươc "), None);
        assert_eq!(trailing_word(""), None);
        assert_eq!(trailing_word("foo.bar"), None);
        assert_eq!(trailing_word("user@host"), None);
        assert_eq!(trailing_word("foo_bar"), None);
        assert_eq!(trailing_word("path/to"), None);
        // NFD combining marks must reject the word rather than splitting it.
        assert_eq!(trailing_word("e\u{0302}"), None);
        assert_eq!(trailing_word("te\u{0302}n"), None);
        assert_eq!(trailing_word("a\u{1AB0}b"), None);
        assert_eq!(trailing_word("a\u{1DC0}b"), None);
    }

    #[test]
    fn after_caret_and_split_handle_empty_and_combining_marks() {
        // Empty after-caret string never claims "not mid-word" (None instead of Some(false)).
        assert_eq!(after_char_is_mid_word(""), None);
        assert_eq!(after_char_is_mid_word(" "), Some(false));
        assert_eq!(after_char_is_mid_word("."), Some(false));
        assert_eq!(after_char_is_mid_word("a"), Some(true));
        assert_eq!(after_char_is_mid_word("\u{0301}"), Some(true));
        assert_eq!(after_char_is_mid_word("\u{1AB0}"), Some(true));
        assert_eq!(after_char_is_mid_word("\u{1DC0}"), Some(true));

        // Coalesced split at end-of-text.
        let end_u: Vec<u16> = "đươc".encode_utf16().collect();
        assert_eq!(split_around_caret(&end_u, end_u.len(), false, true), Some(("đươc".into(), Some(false))));
        // Empty response when loc < total returns None so caller falls back to AXValue.
        assert_eq!(split_around_caret(&[], 4, false, false), None);
        assert_eq!(split_around_caret(&end_u, end_u.len(), false, false), None);
        // Coalesced split before space vs letter vs NFD combining mark.
        let before_space: Vec<u16> = "đươc x".encode_utf16().collect();
        assert_eq!(split_around_caret(&before_space, 4, false, false), Some(("đươc".into(), Some(false))));
        let mid_word: Vec<u16> = "đươcx".encode_utf16().collect();
        assert_eq!(split_around_caret(&mid_word, 4, false, false), Some(("đươc".into(), Some(true))));
        let before_comb: Vec<u16> = "e\u{0302}".encode_utf16().collect();
        assert_eq!(split_around_caret(&before_comb, 1, false, false), Some(("e".into(), Some(true))));
        // Leading low surrogate dropped when window started mid-surrogate.
        let surr: Vec<u16> = "😀ab ".encode_utf16().collect();
        assert_eq!(split_around_caret(&surr[1..], 3, true, false), Some(("ab".into(), Some(false))));
    }
}
