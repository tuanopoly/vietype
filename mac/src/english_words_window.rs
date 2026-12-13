// The "Từ luôn giữ tiếng Anh" window (v0.9.0): the words automatic
// detection must always leave in English (list, host, mix...).
//
// One NSWindow (never more than one; `open` brings it to the front), built
// like shortcuts_window.rs: a hint, a plain NSTextView with one word per
// line, a status line with the word count, and Xóa hết, Hủy, Lưu. Keys:
// Cmd+S saves; Esc, Cmd+W and the close button cancel (asking first if the
// text was changed); Cmd+X/C/V/A/Z/Shift+Z edit (no Edit menu in an
// accessory app).
//
// The rules are vietype::features::WordList (shared with Windows): words
// split at new lines, commas, semicolons and spaces; compared without case;
// at most MAX_SHORTCUT_KEY UTF-16 units each and MAX_ENGLISH_WORDS in all.
// Saving: state::update(|s| s.english_words = list); app.rs writes the
// setting EnglishWords and hands the list to the Hook (apply_to_hook).
//
// Typing here: the words must stay as typed, so the Hook is set aside for
// the whole window while it is key (h.enabled = false and h.paused, so
// shortcuts do not expand either), as shortcuts_window.rs does for its key
// part, including its handling of a Ctrl+Shift/Option+Z toggle while
// paused. Closing the window or another window becoming key gives the
// Hook the state's value back.
#![allow(dead_code, non_upper_case_globals)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use vietype::features::{WordList, MAX_ENGLISH_WORDS, MAX_SHORTCUT_KEY};

use crate::objc::{
    self, action_sel, action_target, class, msg0, msg0_rect, msg1, msg2, msg3, msg4, nsstring, sel, to_string,
    Bool, ClassDecl, Id, Imp, NSRect, NSSize, NSUInteger, Sel, NIL, NO, YES,
};
use crate::state::{self, Changes};
use crate::{app, tap};

pub const TITLE: &str = "Từ luôn giữ tiếng Anh";
const HINT: &str = "Mỗi dòng một từ. vietype luôn để nguyên các từ này như bạn gõ, không bỏ dấu tiếng Việt \
    (ví dụ: list, host, mix). Không phân biệt chữ hoa, chữ thường.\n\
    One word per line: vietype always keeps these words in English (e.g. list, host, mix).";

// ====================================================================== text (pure)

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|w| !w.is_empty())
}

/// What the text holds: the list it saves as, and how many words it leaves
/// out (too long, has control characters, or past MAX_ENGLISH_WORDS).
pub fn summary(text: &str) -> (WordList, usize) {
    let list = WordList::parse(text);
    let skipped = tokens(text)
        .filter(|w| {
            let w = w.trim_start_matches('\u{FEFF}');
            !w.is_empty() && !list.contains(w)
        })
        .count();
    (list, skipped)
}

/// The list as the editor shows it: one word per line, sorted.
pub fn to_text(list: &WordList) -> String {
    let mut s = list.format();
    if !s.is_empty() {
        s.push('\n');
    }
    s
}

/// The status line under the text.
pub fn count_message(n: usize, skipped: usize, auto_detect: bool) -> String {
    let mut vi = format!("{} từ. Lưu được nhiều nhất {}.", n, MAX_ENGLISH_WORDS);
    let mut en = format!("{} words. At most {}.", n, MAX_ENGLISH_WORDS);
    if skipped > 0 {
        vi.push_str(&format!(
            " {} từ sẽ bị bỏ qua (dài quá {} ký tự hoặc quá {} từ).",
            skipped, MAX_SHORTCUT_KEY, MAX_ENGLISH_WORDS
        ));
        en.push_str(&format!(
            " {} words will be left out (over {} characters or past {} words).",
            skipped, MAX_SHORTCUT_KEY, MAX_ENGLISH_WORDS
        ));
    }
    if !auto_detect {
        vi.push_str(" Danh sách chỉ dùng khi bật Tự nhận tiếng Anh và tiếng Việt.");
        en.push_str(" The list works only with automatic detection on.");
    }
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

const NSAlertFirstButtonReturn: isize = 1000;
const NSBezelBorder: NSUInteger = 2;

const W: f64 = 460.0;
const H: f64 = 440.0;
const PAD: f64 = 16.0;
const HINT_H: f64 = 64.0;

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
    /// The Hook is set aside (this window is key).
    static PAUSED: Cell<bool> = const { Cell::new(false) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

fn ui() -> Option<Ui> {
    UI.with(|u| u.get())
}

fn guard<R: Default>(what: &str, f: impl FnOnce() -> R) -> R {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => {
            eprintln!("vietype: English words window: {} panicked", what);
            R::default()
        }
    }
}

fn nsapp() -> Id {
    unsafe { msg0(class("NSApplication"), sel("sharedApplication")) }
}

/// Opens (or brings to the front) the window.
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
            let text = state::with(|s| to_text(&s.english_words));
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

unsafe fn editor_font() -> Id {
    let f: Id = msg2(class("NSFont"), sel("monospacedSystemFontOfSize:weight:"), 13.0f64, 0.0f64);
    if f.is_null() {
        msg1(class("NSFont"), sel("userFixedPitchFontOfSize:"), 13.0f64)
    } else {
        f
    }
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

fn current_text(u: Ui) -> String {
    unsafe { to_string(msg0(u.text, sel("string"))) }
}

fn is_dirty(u: Ui) -> bool {
    let now = current_text(u);
    ORIGINAL.with(|o| *o.borrow() != now)
}

unsafe fn set_status(u: Ui, text: &str) {
    msg1::<(), Id>(u.status, sel("setStringValue:"), nsstring(text));
    let color: Id = msg0(class("NSColor"), sel("secondaryLabelColor"));
    msg1::<(), Id>(u.status, sel("setTextColor:"), color);
}

unsafe fn show_count(u: Ui) {
    let (list, skipped) = summary(&current_text(u));
    let auto = state::with(|s| s.auto_detect);
    set_status(u, &count_message(list.len(), skipped, auto));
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
}

// ---------------------------------------------------------------- commands

fn save() {
    let Some(u) = ui() else { return };
    objc::autoreleasepool(|| unsafe {
        let (list, _) = summary(&current_text(u));
        state::update(|s| s.english_words = list);
        close_now(u);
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

fn clear_all() {
    let Some(u) = ui() else { return };
    objc::autoreleasepool(|| unsafe {
        replace_all(u, "");
        set_status(
            u,
            "Đã xóa hết. Bấm Lưu để giữ, hoặc Cmd+Z để lấy lại danh sách cũ.\n\
             The list is empty. Press Lưu to keep it, or Cmd+Z to undo.",
        );
    });
}

unsafe fn confirm_discard() -> bool {
    let a: Id = objc::new_object("NSAlert");
    msg1::<(), Id>(a, sel("setMessageText:"), nsstring("Bỏ các thay đổi chưa lưu?"));
    msg1::<(), Id>(
        a,
        sel("setInformativeText:"),
        nsstring("Danh sách từ tiếng Anh đã sửa nhưng chưa lưu.\nThe word list has changes that are not saved."),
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

// ---------------------------------------------------------------- the Hook pause

fn refresh_pause() {
    let Some(u) = ui() else { return };
    let key: Bool = unsafe { msg0(u.window, sel("isKeyWindow")) };
    set_paused(key != NO);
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

/// While paused: keeps the Hook aside. If it is on, the toggle hotkey
/// flipped it: apply what the user meant, the opposite of the state now.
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

/// Once: the state listener and the 0.3 s check.
fn watch() {
    if WATCHING.with(|w| w.replace(true)) {
        return;
    }
    state::subscribe(|_s, ch| {
        if ch.has(Changes::OPTIONS) {
            app::defer(|| {
                if let Some(u) = ui() {
                    unsafe { show_count(u) };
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
    })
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

/// The window's own key equivalents (no main menu with an Edit menu).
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
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let sup = ObjcSuper { receiver: this, super_class: class("NSWindow") };
        let f: unsafe extern "C" fn(*const ObjcSuper, Sel, Id) -> Bool =
            std::mem::transmute(objc_msgSendSuper as unsafe extern "C" fn());
        f(&sup, cmd, ev)
    }));
    r.unwrap_or(NO)
}

/// Esc when a button (not the text) has focus.
extern "C" fn w_cancel_operation(_this: Id, _cmd: Sel, _sender: Id) {
    guard("cancelOperation", || app::defer(cancel))
}

fn delegate_class() -> *mut c_void {
    const NAME: &str = "VietypeEnglishWordsDelegate";
    let Some(mut d) = ClassDecl::new(NAME, "NSObject") else { return class(NAME) };
    d.add_method("textDidChange:", d_text_did_change as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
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
    const NAME: &str = "VietypeEnglishWordsWindow";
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
    msg1::<(), NSSize>(w, sel("setContentMinSize:"), NSSize { width: 420.0, height: 320.0 });
    msg1::<(), NSUInteger>(w, sel("setCollectionBehavior:"), NSWindowCollectionBehaviorMoveToActiveSpace);
    msg1::<(), Id>(w, sel("setDelegate:"), delegate);
    let content: Id = msg0(w, sel("contentView"));

    // Hint, top.
    let hint: Id = msg1(class("NSTextField"), sel("wrappingLabelWithString:"), nsstring(HINT));
    set_frame(hint, NSRect::new(PAD, H - PAD - HINT_H, W - 2.0 * PAD, HINT_H));
    set_mask(hint, NSViewWidthSizable | NSViewMinYMargin);
    msg1::<(), Id>(content, sel("addSubview:"), hint);

    // Buttons, bottom.
    let by = 12.0;
    let clear_b = button(content, "Xóa hết", clear_all);
    msg1::<(), objc::NSPoint>(clear_b, sel("setFrameOrigin:"), objc::NSPoint { x: PAD - 6.0, y: by });
    set_mask(clear_b, NSViewMaxXMargin | NSViewMaxYMargin);
    let save_b = button(content, "Lưu", save);
    let cancel_b = button(content, "Hủy", cancel);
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
    msg1::<(), Id>(clear_b, sel("setToolTip:"), nsstring("Xóa cả danh sách (Cmd+Z để lấy lại)"));

    // Status line (count), above the buttons.
    let status: Id = msg1(class("NSTextField"), sel("wrappingLabelWithString:"), nsstring(""));
    set_frame(status, NSRect::new(PAD, 48.0, W - 2.0 * PAD, 48.0));
    set_mask(status, NSViewWidthSizable | NSViewMaxYMargin);
    let small: Id = msg1(class("NSFont"), sel("systemFontOfSize:"), 11.0f64);
    msg1::<(), Id>(status, sel("setFont:"), small);
    msg1::<(), Bool>(status, sel("setSelectable:"), YES);
    msg1::<(), Id>(content, sel("addSubview:"), status);

    // The text, filling the middle.
    let scroll: Id = msg0(class("NSTextView"), sel("scrollableTextView"));
    let top = H - PAD - HINT_H - 8.0;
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
    // Nothing may rewrite the words: no quotes, dashes, replacements,
    // corrections, completion, predictions or writing tools.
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
    msg1::<(), Id>(tv, sel("setAccessibilityLabel:"), nsstring("Danh sách từ luôn giữ tiếng Anh"));
    msg1::<(), Id>(status, sel("setAccessibilityIdentifier:"), nsstring("vietype-english-words-status"));
    msg1::<(), Id>(tv, sel("setAccessibilityIdentifier:"), nsstring("vietype-english-words-text"));

    msg1::<(), Id>(w, sel("setInitialFirstResponder:"), tv);
    let u = Ui { window: w, text: tv, status };
    UI.with(|c| c.set(Some(u)));
    Some(u)
}

// ====================================================================== tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_counts_kept_and_left_out_words() {
        let (l, skipped) = summary("list\nhost, Mix;  LIST\n\n");
        assert_eq!(l.sorted_words(), ["host", "LIST", "Mix"]);
        assert_eq!(skipped, 0, "a repeat is not left out");
        let long = "x".repeat(MAX_SHORTCUT_KEY + 1);
        let (l, skipped) = summary(&format!("ok {}\n\u{FEFF}bom", long));
        assert_eq!(l.sorted_words(), ["bom", "ok"]);
        assert_eq!(skipped, 1);
        let many: String = (0..MAX_ENGLISH_WORDS + 3).map(|i| format!("w{}\n", i)).collect();
        let (l, skipped) = summary(&many);
        assert_eq!((l.len(), skipped), (MAX_ENGLISH_WORDS, 3));
        assert_eq!(summary("").0.len(), 0);
    }

    #[test]
    fn text_round_trips_through_the_list() {
        let l = WordList::parse("mix list host");
        let t = to_text(&l);
        assert_eq!(t, "host\nlist\nmix\n");
        assert_eq!(summary(&t).0, l);
        assert_eq!(to_text(&WordList::new()), "");
    }

    #[test]
    fn count_message_is_vietnamese_then_english() {
        let m = count_message(3, 0, true);
        assert_eq!(m, "3 từ. Lưu được nhiều nhất 500.\n3 words. At most 500.");
        let m = count_message(2, 1, false);
        assert!(m.contains("1 từ sẽ bị bỏ qua") && m.contains("1 words will be left out"));
        assert!(m.contains("Tự nhận tiếng Anh và tiếng Việt"));
        assert!(TITLE == "Từ luôn giữ tiếng Anh" && HINT.contains("list, host, mix"));
    }
}
