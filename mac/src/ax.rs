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
// The one exception is Safari: an edit it does not answer for in time is given
// up, because keys posted blindly into a web field can lose letters.
//
// Every message waits for the app's main thread, and the tap waits with it.
// So an edit takes three: which element has the focus, then its role,
// selection and the rest together (`Group`), then the text. What cannot change
// while a field keeps the focus (its parents) is asked once, and an app that
// lets one message time out gets no more of them for that key.
#![allow(non_upper_case_globals, non_snake_case)]

use std::ffi::c_void;
use std::time::{Duration, Instant};

use crate::ffi::{
    kCFAllocatorDefault, kCFBooleanTrue, pid_path, Boolean, CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef, CFIndex,
    CFRelease, CFStringRef, CFTypeRef,
};
use crate::hook::{wipe, wipe_text, Before, Field, FieldProbe};

type AXUIElementRef = *const c_void;
type AXError = i32;
const kAXErrorSuccess: AXError = 0;
/// The app is busy or gone: the message timed out.
const kAXErrorCannotComplete: AXError = -25204;
const kAXErrorAttributeUnsupported: AXError = -25205;
const kAXErrorParameterizedAttributeUnsupported: AXError = -25213;
const kAXValueTypeCFRange: u32 = 4;
const kAXValueTypeAXError: u32 = 5;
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
    fn AXUIElementCopyMultipleAttributeValues(
        el: AXUIElementRef,
        attrs: CFArrayRef,
        options: u32,
        out: *mut CFArrayRef,
    ) -> AXError;
    fn AXUIElementCopyParameterizedAttributeValue(
        el: AXUIElementRef,
        attr: CFStringRef,
        param: CFTypeRef,
        out: *mut CFTypeRef,
    ) -> AXError;
    fn AXUIElementSetAttributeValue(el: AXUIElementRef, attr: CFStringRef, value: CFTypeRef) -> AXError;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetType(value: CFTypeRef) -> u32;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> Boolean;
    fn AXValueCreate(kind: u32, value: *const c_void) -> CFTypeRef;
}

#[repr(C)]
struct CFArrayCallBacks {
    _private: [u8; 0],
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeArrayCallBacks: CFArrayCallBacks;
    static kCFNull: CFTypeRef;
    fn CFArrayCreate(
        alloc: *const c_void,
        values: *const CFTypeRef,
        n: CFIndex,
        callbacks: *const CFArrayCallBacks,
    ) -> CFArrayRef;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Applied,
    Unsupported,
    TimedOut,
}

fn selection_result(error: AXError) -> Selection {
    match error {
        kAXErrorSuccess => Selection::Applied,
        kAXErrorCannotComplete => Selection::TimedOut,
        _ => Selection::Unsupported,
    }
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
/// Retry a quick refusal once. A request that used its 30 ms timeout
/// must not make the keyboard wait through a second timeout.
const QUICK_FAILURE: Duration = Duration::from_millis(10);
/// How long a field that has no AXStringForRange is not asked for it again.
const NO_RANGES_FOR: Duration = Duration::from_millis(1500);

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

fn after_char_is_mid_word(units: &[u16]) -> Option<bool> {
    char::decode_utf16(units.iter().copied()).next()
        .map(|c| is_mid_word_char(c.unwrap_or(char::REPLACEMENT_CHARACTER)))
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
    let after = after_char_is_mid_word(&units[k..]);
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

/// What the next keys run on from, given the text before the caret and
/// whether the character after it belongs to the same word (None: unknown).
pub fn before_of(before: &str, mid_word: Option<bool>) -> Before {
    if mid_word == Some(false) {
        if let Some(word) = trailing_word(before) {
            return Before::Word(word);
        }
    }
    let token = before.rsplit(char::is_whitespace).next().unwrap_or("");
    if token.chars().any(is_mid_word_char) {
        Before::Glued
    } else {
        Before::Nothing
    }
}

struct Names {
    focused_app: Owned,
    focused: Owned,
    parent: Owned,
    selected_range: Owned,
    string_for_range: Owned,
    value: Owned,
    manual: Owned,
    web_area: Owned,
    /// Role and subrole.
    who: Group<2>,
    /// Role, subrole, AXSelectedTextRange, AXAutocompleteValue.
    look: Group<4>,
    /// The same, and AXDOMIdentifier (see `Look::dom`).
    look_safari: Group<5>,
    /// Role, subrole, AXSelectedTextRange, AXNumberOfCharacters.
    caret: Group<4>,
    /// Role and parent.
    up: Group<2>,
}

fn cfstr(s: &str) -> Owned {
    Owned(unsafe {
        CFStringCreateWithBytes(kCFAllocatorDefault, s.as_ptr(), s.len() as CFIndex, kCFStringEncodingUTF8, 0)
    })
}

/// The app did not answer in time. Asking for more now would only wait again.
#[derive(Debug)]
struct NoAnswer;

/// Attributes read in one message to the app instead of one each.
struct Group<const N: usize> {
    names: [Owned; N],
    array: Owned,
}

impl<const N: usize> Group<N> {
    fn new(names: [&str; N]) -> Self {
        let names = names.map(cfstr);
        let raw = names.each_ref().map(|n| n.0);
        // The array retains the names.
        let array = Owned(unsafe {
            CFArrayCreate(kCFAllocatorDefault, raw.as_ptr(), N as CFIndex, &kCFTypeArrayCallBacks)
        });
        Group { names, array }
    }

    /// The values, None for each one the element does not have.
    fn read(&self, el: AXUIElementRef) -> Result<[Option<Owned>; N], NoAnswer> {
        let mut out: CFArrayRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyMultipleAttributeValues(el, self.array.0, 0, &mut out) };
        let out = Owned(out);
        if err == kAXErrorCannotComplete {
            return Err(NoAnswer);
        }
        let mut values = [const { None }; N];
        if err == kAXErrorSuccess && !out.0.is_null() && unsafe { CFArrayGetCount(out.0) } == N as CFIndex {
            for (i, value) in values.iter_mut().enumerate() {
                *value = unsafe { item(&out, i as CFIndex) }?;
            }
            return Ok(values);
        }
        // Whoever does not take a group gets the questions one by one.
        for (v, name) in values.iter_mut().zip(&self.names) {
            *v = copy_attr(el, name)?;
        }
        Ok(values)
    }
}

/// An unsupported attribute may be CFNull or an AX error. Neither is an
/// element we can traverse as a parent or evidence of a web field.
unsafe fn item(values: &Owned, i: CFIndex) -> Result<Option<Owned>, NoAnswer> {
    let v = CFArrayGetValueAtIndex(values.0, i);
    if v.is_null() || v == kCFNull {
        return Ok(None);
    }
    if CFGetTypeID(v) == AXValueGetTypeID() && AXValueGetType(v) == kAXValueTypeAXError {
        let mut code: AXError = 0;
        if AXValueGetValue(v, kAXValueTypeAXError, std::ptr::from_mut(&mut code).cast()) == 0
            || code == kAXErrorCannotComplete
        {
            return Err(NoAnswer);
        }
        return Ok(None);
    }
    Ok(Some(Owned(CFRetain(v))))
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

/// None: the element has no such attribute, or no value for it.
fn copy_attr(el: AXUIElementRef, attr: &Owned) -> Result<Option<Owned>, NoAnswer> {
    let mut out: CFTypeRef = std::ptr::null();
    match unsafe { AXUIElementCopyAttributeValue(el, attr.0, &mut out) } {
        kAXErrorSuccess => Ok((!out.is_null()).then_some(Owned(out))),
        kAXErrorCannotComplete => Err(NoAnswer),
        _ => Ok(None),
    }
}

fn string_of(v: &Owned) -> Option<String> {
    let mut u = units_of(v)?;
    let s = String::from_utf16_lossy(&u);
    wipe(&mut u);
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
        wipe(&mut buf);
        Some(s)
    }
}

fn range_of(v: &Owned) -> Option<CFRange> {
    if unsafe { CFGetTypeID(v.0) != AXValueGetTypeID() } {
        return None;
    }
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
        wipe_text(std::mem::take(&mut self.before));
    }
}

/// What cannot change while an element keeps the focus, asked once.
/// SECURITY: role and subrole are not kept, so a field that starts or stops
/// hiding what is typed ("show password") is noticed at the next edit.
struct ElMeta {
    el: Owned,
    /// Roles of the parents, as far up as the toolbar check looks.
    ancestors: Option<Vec<String>>,
    in_web_area: Option<bool>,
    /// When it last said it has no AXStringForRange.
    no_ranges: Option<Instant>,
}

/// The focused element, from one message.
struct Look {
    role: Option<String>,
    subrole: Option<String>,
    /// AXSelectedTextRange.
    sel: Option<CFRange>,
    /// AXAutocompleteValue.
    completes: Option<String>,
    /// It has an AXDOMIdentifier, if only an empty one: WebKit gives that to
    /// all web content, and Safari's own fields have none. Asked in Safari.
    dom: bool,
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
    /// The last focused element (dropped on app switch and mouse down).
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
            for (_, a) in self.apps.drain(..) {
                if !a.is_null() {
                    CFRelease(a as CFTypeRef);
                }
            }
        }
    }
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
                parent: cfstr("AXParent"),
                selected_range: cfstr("AXSelectedTextRange"),
                string_for_range: cfstr("AXStringForRange"),
                value: cfstr("AXValue"),
                manual: cfstr("AXManualAccessibility"),
                web_area: cfstr("AXWebArea"),
                who: Group::new(["AXRole", "AXSubrole"]),
                look: Group::new(["AXRole", "AXSubrole", "AXSelectedTextRange", "AXAutocompleteValue"]),
                look_safari: Group::new([
                    "AXRole",
                    "AXSubrole",
                    "AXSelectedTextRange",
                    "AXAutocompleteValue",
                    "AXDOMIdentifier",
                ]),
                caret: Group::new(["AXRole", "AXSubrole", "AXSelectedTextRange", "AXNumberOfCharacters"]),
                up: Group::new(["AXRole", "AXParent"]),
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
            if let Ok(Some(el)) = self.focused_el(pid) {
                let _ = self.look(&el, true).and_then(|l| self.is_web(&el, &l));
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
            unsafe { AXUIElementSetAttributeValue(a, self.names.manual.0, kCFBooleanTrue) };
            if self.apps.len() >= 16 {
                let (_, old) = self.apps.remove(0);
                unsafe { CFRelease(old) };
            }
            self.apps.push((pid, a));
        }
        a
    }

    /// None: nothing has the focus, or the app does not say.
    fn focused_el(&mut self, pid: i32) -> Result<Option<Owned>, NoAnswer> {
        let app = self.app(pid);
        if app.is_null() {
            return Ok(None);
        }
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(app, self.names.focused.0, &mut out) };
        if err != kAXErrorSuccess || out.is_null() {
            self.invalidate_cache();
            if self.verbose {
                eprintln!("ax: pid {} focused element: error {}", pid, err);
            }
            return if err == kAXErrorCannotComplete { Err(NoAnswer) } else { Ok(None) };
        }
        Ok(Some(Owned(out)))
    }

    /// Forgets the last focused element (called on app switch and click).
    pub fn invalidate_cache(&mut self) {
        self.meta = None;
    }

    /// What is known about `el`: nothing yet if it is not the last one asked
    /// about.
    fn meta(&mut self, el: &Owned) -> &mut ElMeta {
        if self.meta.as_ref().is_some_and(|m| unsafe { CFEqual(m.el.0, el.0) } == 0) {
            self.meta = None;
        }
        self.meta.get_or_insert_with(|| ElMeta {
            el: Owned(unsafe { CFRetain(el.0) }),
            ancestors: None,
            in_web_area: None,
            no_ranges: None,
        })
    }

    fn look(&self, el: &Owned, safari: bool) -> Result<Look, NoAnswer> {
        let (values, dom) = if safari {
            let [role, subrole, sel, completes, dom] = self.names.look_safari.read(el.0)?;
            ([role, subrole, sel, completes], dom.is_some())
        } else {
            (self.names.look.read(el.0)?, false)
        };
        let [role, subrole, sel, completes] = values;
        Ok(Look {
            role: role.and_then(|v| string_of(&v)),
            subrole: subrole.and_then(|v| string_of(&v)),
            sel: sel.and_then(|v| range_of(&v)),
            completes: completes.and_then(|v| string_of(&v)),
            dom,
        })
    }

    /// The element sits in web content (Safari).
    fn is_web(&mut self, el: &Owned, look: &Look) -> Result<bool, NoAnswer> {
        if look.dom {
            self.meta(el).in_web_area = Some(true);
            return Ok(true);
        }
        self.in_web_area(el)
    }

    /// An AXWebArea sits above the element: its parents are walked once. A
    /// walk cut short by a timeout is no answer and is not kept.
    fn in_web_area(&mut self, el: &Owned) -> Result<bool, NoAnswer> {
        if let Some(found) = self.meta(el).in_web_area {
            return Ok(found);
        }
        let mut found = false;
        let mut cur = copy_attr(el.0, &self.names.parent)?;
        for _ in 0..WEB_DEPTH {
            let Some(p) = cur else { break };
            let [role, parent] = self.names.up.read(p.0)?;
            if role.is_some_and(|r| unsafe { CFEqual(r.0, self.names.web_area.0) } != 0) {
                found = true;
                break;
            }
            cur = parent;
        }
        self.meta(el).in_web_area = Some(found);
        Ok(found)
    }

    /// Can the field hold an inline completion (`autocomplete_role`)?
    fn autocomplete(&mut self, el: &Owned, look: &Look) -> Result<Option<bool>, NoAnswer> {
        let (role, subrole) = (look.role.as_deref(), look.subrole.as_deref());
        if matches!(role, Some("AXComboBox" | "AXSearchField")) || subrole == Some("AXSearchField") {
            return Ok(Some(true));
        }
        if self.meta(el).ancestors.is_none() {
            let mut roles: Vec<String> = Vec::with_capacity(ANCESTORS);
            let mut cur = copy_attr(el.0, &self.names.parent)?;
            while let Some(p) = cur {
                let [r, parent] = self.names.up.read(p.0)?;
                let Some(r) = r.and_then(|v| string_of(&v)) else { break };
                // Web content and windows hold no browser toolbar.
                let stop = matches!(r.as_str(), "AXWebArea" | "AXWindow" | "AXScrollArea") || role != Some("AXTextField");
                roles.push(r);
                if stop || roles.len() >= ANCESTORS {
                    break;
                }
                cur = parent;
            }
            self.meta(el).ancestors = Some(roles);
        }
        let ancestors: Vec<&str> = self.meta(el).ancestors.iter().flatten().map(String::as_str).collect();
        Ok(autocomplete_role(role, subrole, &ancestors, look.completes.as_deref()))
    }

    /// A part of the element's text, as UTF-16. None: it does not give parts,
    /// so the text has to come from AXValue.
    fn string_for_range(&mut self, el: &Owned, r: CFRange) -> Result<Option<Vec<u16>>, NoAnswer> {
        if self.meta(el).no_ranges.is_some_and(|t| t.elapsed() < NO_RANGES_FOR) {
            return Ok(None);
        }
        let param = Owned(unsafe { AXValueCreate(kAXValueTypeCFRange, &r as *const CFRange as *const c_void) });
        if param.0.is_null() {
            return Ok(None);
        }
        let mut out: CFTypeRef = std::ptr::null();
        let err = unsafe {
            AXUIElementCopyParameterizedAttributeValue(el.0, self.names.string_for_range.0, param.0, &mut out)
        };
        match err {
            kAXErrorSuccess if !out.is_null() => Ok(units_of(&Owned(out))),
            kAXErrorCannotComplete => Err(NoAnswer),
            kAXErrorAttributeUnsupported | kAXErrorParameterizedAttributeUnsupported => {
                self.meta(el).no_ranges = Some(Instant::now());
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// The text before the caret at `loc`, at most about `want` characters.
    /// None: it cannot be read.
    fn text_before(&mut self, el: &Owned, loc: CFIndex, want: usize) -> Result<Option<String>, NoAnswer> {
        let loc = loc.max(0);
        // UTF-16 units: two per character covers anything outside the BMP.
        let k = loc.min(want as CFIndex * 2 + 2);
        if let Some(mut units) = self.string_for_range(el, CFRange { location: loc - k, length: k })? {
            let s = String::from_utf16_lossy(&units);
            wipe(&mut units);
            return Ok(Some(s));
        }
        // Only the k units before the caret are copied out of AXValue, which
        // can be megabytes in an editor or a terminal.
        Ok(copy_attr(el.0, &self.names.value)?.and_then(|v| slice_before_caret(&v, loc, k)))
    }

    /// The selection and the text before it, for an app that had not shown
    /// the last keys yet.
    fn read_again(&mut self, el: &Owned, want: usize) -> Result<(Option<String>, CFRange), NoAnswer> {
        let Some(sel) = copy_attr(el.0, &self.names.selected_range)?.and_then(|v| range_of(&v)) else {
            return Ok((None, CFRange::default()));
        };
        Ok((self.text_before(el, sel.location, want)?, sel))
    }

    /// The text before the caret at `loc` (up to `want` characters) and
    /// whether the character right after it is mid-word (alphanumeric or a
    /// combining mark), from one `AXStringForRange` or one `AXValue`.
    fn text_around(
        &mut self,
        el: &Owned,
        loc: CFIndex,
        total: Option<CFIndex>,
        want: usize,
    ) -> Result<Option<(String, Option<bool>)>, NoAnswer> {
        let k = loc.min(want as CFIndex * 2 + 2);
        let start = loc - k;
        if let Some(total) = total {
            let at_end = loc >= total;
            let after_len = if at_end { 0 } else { (total - loc).min(2) };
            if let Some(mut units) = self.string_for_range(el, CFRange { location: start, length: k + after_len })? {
                let split = split_around_caret(&units, k as usize, start > 0, at_end);
                wipe(&mut units);
                if split.is_some() {
                    return Ok(split);
                }
            }
        }
        let Some(v) = copy_attr(el.0, &self.names.value)? else { return Ok(None) };
        unsafe {
            if CFGetTypeID(v.0) != CFStringGetTypeID() {
                return Ok(None);
            }
            let total = CFStringGetLength(v.0);
            if loc > total {
                return Ok(None);
            }
            let at_end = loc == total;
            let after_len = if at_end { 0 } else { (total - loc).min(2) };
            let mut buf = vec![0u16; (k + after_len) as usize];
            if !buf.is_empty() {
                CFStringGetCharacters(v.0, CFRange { location: start, length: k + after_len }, buf.as_mut_ptr());
            }
            let split = split_around_caret(&buf, k as usize, start > 0, at_end);
            wipe(&mut buf);
            Ok(split)
        }
    }

    /// What the caret of `pid`'s focused field stands after.
    fn caret_context(&mut self, pid: i32) -> Result<Before, NoAnswer> {
        let kind = self.kind(pid);
        let Some(el) = self.focused_el(pid)? else { return Ok(Before::Nothing) };
        let deadline = self.last_out + Duration::from_millis(25);
        let mut retries = 0u32;
        loop {
            let [role, subrole, sel, total] = self.names.caret.read(el.0)?;
            let [role, subrole] = [role, subrole].map(|v| v.and_then(|v| string_of(&v)));
            if secure_role(role.as_deref(), subrole.as_deref()) {
                return Ok(Before::Password);
            }
            let loc = match sel.and_then(|v| range_of(&v)) {
                Some(r) if r.length == 0 && r.location > 0 => r.location,
                _ => return Ok(Before::Nothing),
            };
            let terminal = kind == Kind::Terminal || subrole.as_deref() == Some("AXTerminalTextArea");
            let want = if terminal { PROMPT_TAIL } else { 24 };
            let Some((before, mid_word)) = self.text_around(&el, loc, total.and_then(|v| cfindex_of(&v)), want)? else {
                return Ok(Before::Nothing);
            };
            let found = if terminal && terminal_prompt(&before) {
                Before::Password
            } else {
                before_of(&before, mid_word)
            };
            wipe_text(before);
            // No word there: the app may still be moving the caret.
            if matches!(found, Before::Word(_) | Before::Password) || retries >= 12 || Instant::now() >= deadline {
                return Ok(found);
            }
            std::thread::sleep(Duration::from_millis(2));
            retries += 1;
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
        // focused_el opens the connection before asking for focus. Use
        // the usual per-message timeout even here: this runs on the tap's
        // thread. Only Safari needs a look at the field ahead of an edit.
        if let Ok(Some(el)) = self.focused_el(pid) {
            if webkit {
                if let Ok(look) = self.look(&el, true) {
                    let _ = self.is_web(&el, &look);
                }
            }
            if self.warmed.len() >= 32 {
                self.warmed.remove(0);
            }
            self.warmed.push(pid);
        }
        Some(t.elapsed().as_micros())
    }

    fn roles(&self, el: &Owned) -> Result<[Option<String>; 2], NoAnswer> {
        Ok(self.names.who.read(el.0)?.map(|v| v.and_then(|v| string_of(&v))))
    }

    /// Is the focused element of `pid` a secure text field? None: no answer
    /// (no Accessibility, timeout). For the secure-input watch (apps.rs).
    pub fn focused_is_password(&mut self, pid: i32) -> Option<bool> {
        if pid <= 0 {
            return None;
        }
        let el = self.focused_el(pid).ok()??;
        let [role, subrole] = self.roles(&el).ok()?;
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
            let err = unsafe { AXUIElementCopyAttributeValue(self.sys, self.names.focused_app.0, &mut out) };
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
    fn describe(&mut self, el: &Owned, look: &Look, want: usize, terminal: bool) -> Result<Field, NoAnswer> {
        let (role, subrole) = (look.role.as_deref(), look.subrole.as_deref());
        if secure_role(role, subrole) {
            if self.verbose {
                eprintln!("ax: role={:?} sub={:?}: password field", role, subrole);
            }
            return Ok(Field { password: true, before: None, ..Field::default() });
        }
        let terminal = terminal || subrole == Some("AXTerminalTextArea");
        if want == 0 && !terminal {
            if self.verbose {
                eprintln!("ax: role={:?} sub={:?} want=0 fast-path", role, subrole);
            }
            return Ok(Field::default());
        }
        let mut autocomplete = self.autocomplete(el, look)?;
        let sel_len = look.sel.map_or(0, |r| r.length);
        let before = match look.sel {
            Some(r) => self.text_before(el, r.location, if terminal { want.max(PROMPT_TAIL) } else { want })?,
            None => None,
        };
        // A selection after the caret would take the first backspace.
        if sel_len > 0 {
            autocomplete = Some(true);
        }
        let password = terminal && sel_len == 0 && before.as_deref().is_some_and(terminal_prompt);
        if self.verbose {
            eprintln!(
                "ax: role={:?} sub={:?} autocomplete={:?} sel_len={} before_len={}{}",
                role,
                subrole,
                autocomplete,
                sel_len,
                before.as_ref().map_or(0, |b| b.chars().count()),
                if password { " password prompt" } else { "" }
            );
        }
        Ok(Field { autocomplete, before, password, ..Field::default() })
    }

    fn probe(
        &mut self,
        el: &Owned,
        look: &Look,
        want: usize,
        agrees: &dyn Fn(&str) -> bool,
        terminal: bool,
    ) -> Result<Field, NoAnswer> {
        let mut s = self.describe(el, look, want, terminal)?;
        if s.password {
            if s.before.is_some() {
                self.prompts += 1;
            } else {
                self.secure_fields += 1;
            }
            return Ok(Field { password: true, before: None, ..Field::default() });
        }
        // The app may not have drawn the keys that went just before:
        // re-read the text until it agrees or the app had time to settle.
        while matches!(&s.before, Some(b) if !agrees(b)) && Instant::now() < self.last_out + self.settle {
            std::thread::sleep(Duration::from_millis(1));
            self.stats.retries += 1;
            let Ok((Some(b), _)) = self.read_again(el, want) else { break };
            if let Some(old) = s.before.replace(b) {
                wipe_text(old);
            }
        }
        Ok(s)
    }

    /// Path::Replace: the caret and the text before it, read once (with
    /// retries while Safari catches up with the previous keys), kept for the
    /// selection.
    fn replace(
        &mut self,
        el: Owned,
        look: &Look,
        want: usize,
        agrees: &dyn Fn(&str) -> bool,
    ) -> Result<Field, NoAnswer> {
        let t0 = Instant::now();
        let mut sel = look.sel.unwrap_or_default();
        let before = match look.sel {
            Some(r) => self.text_before(&el, r.location, want)?,
            None => None,
        };
        let mut field = Field { before, replace: true, ..Field::default() };
        self.waited_us = 0;
        while matches!(&field.before, Some(b) if !agrees(b)) && t0.elapsed() < CATCH_UP {
            std::thread::sleep(Duration::from_millis(1));
            self.stats.retries += 1;
            let (text, range) = self.read_again(&el, want)?;
            field = Field { before: text, replace: true, ..Field::default() };
            sel = range;
            self.waited_us = t0.elapsed().as_micros();
        }
        let Some(b) = &field.before else {
            // Unreadable: the key path, as for any unknown field.
            return Ok(Field::default());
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
        Ok(field)
    }

    /// One round of questions about the field `pid` has in focus. None:
    /// there is none, or it cannot be asked.
    fn ask(
        &mut self,
        pid: i32,
        kind: Kind,
        want: usize,
        agrees: &dyn Fn(&str) -> bool,
    ) -> Result<Option<(Path, Field)>, NoAnswer> {
        let safari = self.web_edits && kind == Kind::Safari;
        let Some(el) = self.focused_el(pid)? else { return Ok(None) };
        // A timeout while reading the new element cannot rely on the last
        // field's cached answer about Safari's address bar.
        if safari {
            self.meta(&el);
        }
        // Without deletions the hook only needs the password verdict.
        // Terminal prompts also need the selection and the preceding text.
        if want == 0 && self.enabled && kind != Kind::Terminal {
            let [role, subrole] = self.roles(&el)?;
            if subrole.as_deref() != Some("AXTerminalTextArea") {
                let password = secure_role(role.as_deref(), subrole.as_deref());
                self.secure_fields += u32::from(password);
                return Ok(Some((Path::Probe, Field { password, before: None, ..Field::default() })));
            }
        }
        let look = self.look(&el, safari)?;
        let web = safari && self.is_web(&el, &look)?;
        let path = choose_path(self.enabled, self.web_edits, safari, || web);
        let field = match path {
            Path::Replace if secure_role(look.role.as_deref(), look.subrole.as_deref()) => {
                self.secure_fields += 1;
                Field { password: true, before: None, ..Field::default() }
            }
            Path::Replace if want == 0 => Field { replace: true, before: None, ..Field::default() },
            Path::Replace => self.replace(el, &look, want, agrees)?,
            Path::Probe => self.probe(&el, &look, want, agrees, kind == Kind::Terminal)?,
            Path::Off => Field::default(),
        };
        Ok(Some((path, field)))
    }

    /// Selects `range` (UTF-16) in the field the last probe read.
    pub fn select(&self, w: &WebField, range: (isize, isize)) -> Selection {
        let r = CFRange { location: range.0, length: range.1 };
        let v = unsafe { AXValueCreate(kAXValueTypeCFRange, &r as *const CFRange as *const c_void) };
        if v.is_null() {
            return Selection::Unsupported;
        }
        let v = Owned(v);
        selection_result(unsafe { AXUIElementSetAttributeValue(w.el.0, self.names.selected_range.0, v.0) })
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
            let safari = self.web_edits && kind == Kind::Safari;
            // --no-ax outside Safari: no Accessibility message at all.
            if self.enabled || safari {
                let mut asked = self.ask(pid, kind, want, agrees);
                // Retry once if Safari was busy. Some AX errors are returned
                // immediately, so an unbounded retry loop can flood the app.
                if safari && asked.is_err() && t0.elapsed() < QUICK_FAILURE {
                    std::thread::sleep(Duration::from_millis(1));
                    self.stats.retries += 1;
                    asked = self.ask(pid, kind, want, agrees);
                }
                match asked {
                    Ok(Some((p, f))) => {
                        known = true;
                        path = p;
                        field = f;
                    }
                    // Its address bar takes keys like any native field.
                    Err(NoAnswer) if safari && self.meta.as_ref().and_then(|m| m.in_web_area) != Some(false) => {
                        field = Field::silent();
                    }
                    Ok(None) | Err(NoAnswer) => {}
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

    fn before_caret(&mut self, app: i64) -> Before {
        if !self.enabled {
            return Before::Nothing;
        }
        let pid = match app {
            1..=0x7FFF_FFFF => Some(app as i32),
            _ => self.focused_pid(),
        };
        let found = pid.map_or(Before::Nothing, |pid| self.caret_context(pid).unwrap_or_default());
        if self.verbose {
            match &found {
                Before::Word(w) => eprintln!("ax: reopen word len={}", w.chars().count()),
                Before::Glued => eprintln!("ax: caret inside a longer token"),
                Before::Nothing | Before::Password => {}
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_timeout_is_not_permission_to_send_backspaces() {
        assert_eq!(selection_result(kAXErrorSuccess), Selection::Applied);
        assert_eq!(selection_result(kAXErrorCannotComplete), Selection::TimedOut);
        assert_eq!(selection_result(kAXErrorAttributeUnsupported), Selection::Unsupported);
    }

    #[test]
    fn grouped_values_distinguish_absent_attributes_from_timeouts() {
        let error = |code: AXError| unsafe {
            Owned(AXValueCreate(kAXValueTypeAXError, std::ptr::from_ref(&code).cast()))
        };
        let missing = error(kAXErrorAttributeUnsupported);
        let timeout = error(kAXErrorCannotComplete);
        let role = cfstr("AXTextField");
        let range = CFRange { location: 7, length: 2 };
        let sel = Owned(unsafe { AXValueCreate(kAXValueTypeCFRange, std::ptr::from_ref(&range).cast()) });
        let retained = unsafe {
            let raw = [kCFNull, missing.0, timeout.0, role.0, sel.0];
            assert!(raw.iter().all(|p| !p.is_null()));
            let values = Owned(CFArrayCreate(kCFAllocatorDefault, raw.as_ptr(), raw.len() as CFIndex, &kCFTypeArrayCallBacks));
            assert!(!values.0.is_null());
            assert!(item(&values, 0).unwrap().is_none());
            assert!(item(&values, 1).unwrap().is_none());
            assert!(item(&values, 2).is_err());
            let r = range_of(&item(&values, 4).unwrap().unwrap()).expect("a range");
            assert_eq!((r.location, r.length), (7, 2));
            item(&values, 3).unwrap().unwrap()
        };
        drop(role);
        assert!(range_of(&retained).is_none());
        assert_eq!(string_of(&retained).as_deref(), Some("AXTextField"));
    }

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
    fn what_the_next_keys_run_on_from() {
        let at_end = |s: &str| before_of(s, Some(false));
        assert_eq!(at_end("được vs đươc"), Before::Word("đươc".into()));
        assert_eq!(at_end("(đươc"), Before::Word("đươc".into()));
        for free in ["", " ", "anh ", "anh\n", "anh\u{A0}", "(", "anh (", "$ ", "---"] {
            assert_eq!(at_end(free), Before::Nothing, "{:?}", free);
        }
        for glued in ["tuoitre.", "tuoitre.vn", "https://example.com/", "user@host", "user_name", "te\u{0302}n", "anh,"] {
            assert_eq!(at_end(glued), Before::Glued, "{:?}", glued);
        }
        // Inside a word, or no telling: not one to take up, but not free either.
        assert_eq!(before_of("anh", Some(true)), Before::Glued);
        assert_eq!(before_of("anh", None), Before::Glued);
        assert_eq!(before_of("anh ", Some(true)), Before::Nothing);
    }

    #[test]
    fn after_caret_and_split_handle_empty_and_combining_marks() {
        // Empty after-caret string never claims "not mid-word" (None instead of Some(false)).
        assert_eq!(after_char_is_mid_word(&[]), None);
        for s in [" ", ".", "a", "\u{0301}", "\u{1AB0}", "\u{1DC0}", "\u{10400}"] {
            let units: Vec<_> = s.encode_utf16().collect();
            assert_eq!(after_char_is_mid_word(&units), Some(s != " " && s != "."), "{s}");
        }
        assert_eq!(after_char_is_mid_word(&[0xd800]), Some(false));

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
