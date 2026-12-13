// Small system UI for P4's modules (update.rs, crash.rs, login_item.rs):
// a modal NSAlert, opening a web page, showing a file in Finder. Main
// thread only. Call these from a deferred job (`app::defer`), never from
// inside a timer callback or `state::with`: `alert` runs a modal loop.
//
// P1 may replace any of these call sites with its own windows; the texts
// live in the calling modules.
#![allow(dead_code)]

use std::path::Path;

use crate::objc::{self, class, msg0, msg1, nsstring, sel, Bool, Id, NSInteger, NSUInteger, NIL, YES};

/// NSAlertFirstButtonReturn.
const FIRST_BUTTON: NSInteger = 1000;
/// NSAlertStyleInformational.
const STYLE_INFO: NSUInteger = 1;
/// NSAlertStyleCritical.
const STYLE_CRITICAL: NSUInteger = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Info,
    Problem,
}

/// Shows a modal alert and returns the index of the button pressed (0 is
/// the first, the default for Return). `buttons` empty: one "OK" button.
pub fn alert(style: Style, title: &str, text: &str, buttons: &[&str]) -> usize {
    objc::autoreleasepool(|| unsafe {
        let app: Id = msg0(class("NSApplication"), sel("sharedApplication"));
        if app.is_null() {
            return 0;
        }
        let a: Id = msg0(class("NSAlert"), sel("new"));
        if a.is_null() {
            return 0;
        }
        msg1::<(), Id>(a, sel("setMessageText:"), nsstring(title));
        msg1::<(), Id>(a, sel("setInformativeText:"), nsstring(text));
        msg1::<(), NSUInteger>(
            a,
            sel("setAlertStyle:"),
            if style == Style::Problem { STYLE_CRITICAL } else { STYLE_INFO },
        );
        if buttons.is_empty() {
            let _: Id = msg1(a, sel("addButtonWithTitle:"), nsstring("OK"));
        }
        for b in buttons {
            let _: Id = msg1(a, sel("addButtonWithTitle:"), nsstring(b));
        }
        // An accessory app's windows do not come to the front by themselves.
        msg1::<(), Bool>(app, sel("activateIgnoringOtherApps:"), YES);
        let r: NSInteger = msg0(a, sel("runModal"));
        objc::release(a);
        if r >= FIRST_BUTTON {
            (r - FIRST_BUTTON) as usize
        } else {
            0
        }
    })
}

/// Opens `url` in the default browser. False if macOS refused.
pub fn open_url(url: &str) -> bool {
    objc::autoreleasepool(|| unsafe {
        let u: Id = msg1(class("NSURL"), sel("URLWithString:"), nsstring(url));
        if u.is_null() {
            return false;
        }
        let ws: Id = msg0(class("NSWorkspace"), sel("sharedWorkspace"));
        let ok: Bool = msg1(ws, sel("openURL:"), u);
        ok != 0
    })
}

/// Shows `path` selected in a Finder window (its folder if the file is gone).
pub fn reveal(path: &Path) -> bool {
    let target = if path.exists() { path } else { path.parent().unwrap_or(path) };
    let Some(p) = target.to_str() else { return false };
    objc::autoreleasepool(|| unsafe {
        let u: Id = msg1(class("NSURL"), sel("fileURLWithPath:"), nsstring(p));
        if u.is_null() {
            return false;
        }
        let arr: Id = msg1(class("NSArray"), sel("arrayWithObject:"), u);
        let ws: Id = msg0(class("NSWorkspace"), sel("sharedWorkspace"));
        msg1::<(), Id>(ws, sel("activateFileViewerSelectingURLs:"), arr);
        arr != NIL
    })
}
