// "Khởi động cùng macOS" (P4): SMAppService.mainAppService (macOS 13+,
// ServiceManagement) through the Objective-C runtime. It registers the
// running .app bundle itself as a login item, so it works only when
// vietype runs from vietype.app (bundle id com.tuanopoly.vietype); a bare
// binary from `cargo build` gets a clear error instead.
//
// macOS shows its own notification ("Background item added" / "vietype
// can open at login") when an item is registered, and the user can turn it
// off in System Settings > General > Login Items. When the user turned it
// off there, the status is "requires approval": `set_enabled(true)` then
// opens that page and says so.
//
// The menu reads `is_enabled()` each time it opens. `set_enabled` returns
// Err with a message for the user (P1 shows it). Main thread.
#![allow(dead_code)]

use std::ffi::c_void;

use crate::objc::{self, class, msg0, msg1, sel, to_string, Bool, Id, NSInteger, NIL};
use crate::settings::BUNDLE_ID;

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    NotRegistered,
    Enabled,
    RequiresApproval,
    NotFound,
}

impl Status {
    /// SMAppServiceStatus values.
    pub fn from_raw(v: NSInteger) -> Status {
        match v {
            1 => Status::Enabled,
            2 => Status::RequiresApproval,
            3 => Status::NotFound,
            _ => Status::NotRegistered,
        }
    }
}

const NOT_BUNDLE: &str = "Chỉ bật được khi mở vietype từ vietype.app. \
    Hãy kéo vietype.app vào thư mục Ứng dụng (Applications) rồi mở nó từ đó.";
const OLD_MACOS: &str = "Cần macOS 13 trở lên để vietype tự mở khi đăng nhập.";
const APPROVAL: &str = "macOS đang chặn vietype tự mở khi đăng nhập. \
    Trong Cài đặt hệ thống, mục Cài đặt chung > Mục đăng nhập, hãy bật vietype.";

/// True if the process runs from a .app bundle with vietype's bundle id.
pub fn in_bundle() -> bool {
    objc::autoreleasepool(|| unsafe {
        let b: Id = msg0(class("NSBundle"), sel("mainBundle"));
        if b.is_null() {
            return false;
        }
        let id = to_string(msg0(b, sel("bundleIdentifier")));
        let path = to_string(msg0(b, sel("bundlePath")));
        id == BUNDLE_ID && path.ends_with(".app")
    })
}

/// The SMAppService for this app, or a message for the user.
fn service() -> Result<Id, String> {
    if !in_bundle() {
        return Err(NOT_BUNDLE.into());
    }
    let cls = class("SMAppService");
    if cls.is_null() {
        return Err(OLD_MACOS.into());
    }
    let s: Id = unsafe { msg0(cls, sel("mainAppService")) };
    if s.is_null() {
        return Err(OLD_MACOS.into());
    }
    Ok(s)
}

/// The login item's status, or None outside the bundle / before macOS 13.
pub fn status() -> Option<Status> {
    objc::autoreleasepool(|| {
        let s = service().ok()?;
        let raw: NSInteger = unsafe { msg0(s, sel("status")) };
        Some(Status::from_raw(raw))
    })
}

/// True if vietype opens at login.
pub fn is_enabled() -> bool {
    status() == Some(Status::Enabled)
}

/// Opens System Settings > General > Login Items.
pub fn open_settings() {
    let cls = class("SMAppService");
    if !cls.is_null() {
        unsafe { msg0::<()>(cls, sel("openSystemSettingsLoginItems")) };
    }
}

fn error_text(err: Id) -> String {
    if err.is_null() {
        return "macOS không cho biết lý do.".into();
    }
    let code: NSInteger = unsafe { msg0(err, sel("code")) };
    let desc = to_string(unsafe { msg0(err, sel("localizedDescription")) });
    format!("macOS báo lỗi: {} (mã {}).", desc.trim_end_matches('.'), code)
}

/// Turns opening at login on or off. Err: a message for the user.
pub fn set_enabled(on: bool) -> Result<(), String> {
    objc::autoreleasepool(|| {
        let s = service()?;
        let now = Status::from_raw(unsafe { msg0(s, sel("status")) });
        if !on && now == Status::NotRegistered {
            return Ok(());
        }
        if on && now == Status::Enabled {
            return Ok(());
        }
        let mut err: Id = NIL;
        let name = if on { "registerAndReturnError:" } else { "unregisterAndReturnError:" };
        let ok: Bool = unsafe { msg1(s, sel(name), &mut err as *mut Id as *mut c_void) };
        let after = Status::from_raw(unsafe { msg0(s, sel("status")) });
        if on && after == Status::RequiresApproval {
            open_settings();
            return Err(APPROVAL.into());
        }
        if ok == 0 {
            return Err(error_text(err));
        }
        Ok(())
    })
}

/// `vietype --login-item status|on|off|test`: for checks from a shell.
/// `test` registers, prints the status, unregisters at once and prints it
/// again. Returns an exit code.
pub fn cli(arg: &str) -> i32 {
    let show = || match status() {
        Some(s) => println!("login item: {:?}", s),
        None => println!("login item: unavailable (in bundle: {})", in_bundle()),
    };
    let report = |r: Result<(), String>| match r {
        Ok(()) => 0,
        Err(e) => {
            println!("error: {}", e);
            1
        }
    };
    match arg {
        "status" => {
            show();
            0
        }
        "on" => {
            let c = report(set_enabled(true));
            show();
            c
        }
        "off" => {
            let c = report(set_enabled(false));
            show();
            c
        }
        "test" => {
            show();
            let before = status();
            let c1 = report(set_enabled(true));
            show();
            // Leave it as it was.
            let c2 = if before == Some(Status::Enabled) { 0 } else { report(set_enabled(false)) };
            show();
            c1.max(c2)
        }
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_values() {
        assert_eq!(Status::from_raw(0), Status::NotRegistered);
        assert_eq!(Status::from_raw(1), Status::Enabled);
        assert_eq!(Status::from_raw(2), Status::RequiresApproval);
        assert_eq!(Status::from_raw(3), Status::NotFound);
    }

    #[test]
    fn bare_binary_says_why() {
        // `cargo test` runs a bare binary, not vietype.app.
        assert!(!in_bundle());
        assert_eq!(status(), None);
        assert!(!is_enabled());
        let e = set_enabled(true).unwrap_err();
        assert!(e.contains("vietype.app"));
    }
}
