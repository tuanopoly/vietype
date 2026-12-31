// Chromium exposes the HTML maxlength through IAccessible2, not EM_GETLIMITTEXT.
// All calls run on the password watch's MTA thread. Only ask for numeric field
// metadata. Never request a control's name, value, attributes list or text.

use crate::features::{BoxSize, SMALL_BOX_LIMIT};
use crate::password_watch::BrowserSize;
use crate::win32::{GetForegroundWindow, Variant, GUID as Guid, HWND};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    Guid { d1, d2, d3, d4 }
}

const ACCESSIBLE: Guid = guid(
    0x618736e0,
    0x3c3d,
    0x11cf,
    [0x81, 0x0c, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const SERVICE_PROVIDER: Guid = guid(
    0x6d5140c1,
    0x7436,
    0x11ce,
    [0x80, 0x34, 0, 0xaa, 0, 0x60, 0x09, 0xfa],
);
const ACCESSIBLE2_2: Guid = guid(
    0x6c9430e9,
    0x299d,
    0x4e6f,
    [0xbd, 0x01, 0xa8, 0x2a, 0x1e, 0x88, 0xd3, 0xff],
);
const ACCESSIBLE_TEXT: Guid = guid(
    0x24fd2ffb,
    0x3aad,
    0x4a08,
    [0x83, 0x35, 0xa3, 0xad, 0x89, 0xc0, 0xfb, 0x4b],
);

type Ptr = *mut c_void;
const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;
const VT_DISPATCH: u16 = 9;

type FromWindow = unsafe extern "system" fn(HWND, u32, &Guid, &mut Ptr) -> i32;

// The standalone Windows GNU toolchain has no oleacc import library.
// Load the system copy only on demand and keep it for the process lifetime.
fn from_window() -> Option<FromWindow> {
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Ptr, flags: u32) -> Ptr;
        fn GetProcAddress(module: Ptr, name: *const std::ffi::c_char) -> Ptr;
    }
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
    static API: OnceLock<Option<FromWindow>> = OnceLock::new();
    *API.get_or_init(|| unsafe {
        let name = crate::win32::to_wide("oleacc.dll");
        let lib = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if lib.is_null() {
            return None;
        }
        let p = GetProcAddress(lib, c"AccessibleObjectFromWindow".as_ptr());
        if p.is_null() {
            None
        } else {
            Some(std::mem::transmute::<Ptr, FromWindow>(p))
        }
    })
}

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
    fn SysStringLen(s: *const u16) -> u32;
}

// Each Com owns a reference in this apartment. The IDispatch in get_accFocus's
// VARIANT is borrowed until QueryInterface acquires our own IAccessible.
struct Com(Ptr);

impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let release: extern "system" fn(Ptr) -> u32 = std::mem::transmute(slot(self.0, 2));
            release(self.0);
        }
    }
}

unsafe fn slot(p: Ptr, index: usize) -> usize {
    *(*(p as *const *const usize)).add(index)
}

fn acquire(call: impl FnOnce(&mut Ptr) -> i32) -> Option<Com> {
    let mut p = null_mut();
    if call(&mut p) == 0 && !p.is_null() {
        Some(Com(p))
    } else {
        None
    }
}

unsafe fn query(p: Ptr, iid: &Guid) -> Option<Com> {
    let qi: extern "system" fn(Ptr, &Guid, &mut Ptr) -> i32 = std::mem::transmute(slot(p, 0));
    acquire(|out| qi(p, iid, out))
}

fn client(window: HWND) -> Option<Com> {
    const OBJID_CLIENT: u32 = 0xffff_fffc;
    if window.is_null() || unsafe { GetForegroundWindow() } != window {
        return None;
    }
    let get = from_window()?;
    acquire(|p| unsafe { get(window, OBJID_CLIENT, &ACCESSIBLE, p) })
}

fn accessible2(el: &Com) -> Option<Com> {
    unsafe {
        let provider = query(el.0, &SERVICE_PROVIDER)?;
        let service: extern "system" fn(Ptr, &Guid, &Guid, &mut Ptr) -> i32 =
            std::mem::transmute(slot(provider.0, 3)); // IServiceProvider::QueryService
        acquire(|out| service(provider.0, &ACCESSIBLE, &ACCESSIBLE2_2, out))
    }
}

pub(super) fn prime(window: HWND) {
    // Ask for the interface on the focused object. The frame can be
    // available well before the renderer. Do not request its properties.
    if let Some(el) = focused(window) {
        let _ = accessible2(&el);
    }
}

fn focused(window: HWND) -> Option<Com> {
    let mut el = client(window)?;
    // Chromium can return an intermediate accessible before the focused edit.
    for _ in 0..5 {
        let mut child = Variant::default();
        let focus: extern "system" fn(Ptr, &mut Variant) -> i32 =
            unsafe { std::mem::transmute(slot(el.0, 18)) }; // IAccessible::get_accFocus
        if focus(el.0, &mut child) != 0 {
            break;
        }
        if child.kind != VT_DISPATCH || child.data[0] == 0 {
            break;
        }
        el = unsafe { query(child.data[0] as Ptr, &ACCESSIBLE) }?;
    }
    Some(el)
}

fn max_length(value: &[u16]) -> Option<i64> {
    let mut n = 0;
    for &unit in value {
        let digit = i64::from(unit) - i64::from(b'0');
        if !(0..=9).contains(&digit) {
            return None;
        }
        n = n * 10 + digit;
        if n > SMALL_BOX_LIMIT {
            return None;
        }
    }
    (n > 0).then_some(n)
}

// S_FALSE means the field has no maxlength. A missing or busy provider is
// different from a positive report that edits are unrestricted.
pub(super) fn measure(window: HWND) -> Option<BrowserSize> {
    const FOCUSED: usize = 0x4;
    const PROTECTED: usize = 0x2000_0000;
    let el = focused(window)?;
    unsafe {
        let state: extern "system" fn(Ptr, Variant, &mut Variant) -> i32 =
            std::mem::transmute(slot(el.0, 14)); // IAccessible::get_accState
        let mut flags = Variant::default();
        let this = Variant {
            kind: VT_I4,
            ..Default::default()
        }; // CHILDID_SELF
        if state(el.0, this, &mut flags) != 0
            || flags.kind != VT_I4
            || flags.data[0] & (FOCUSED | PROTECTED) != FOCUSED
        {
            return None;
        }
        // Early in startup, the frame or the document can still report
        // focus. A missing attribute there says nothing about the edit.
        let role: extern "system" fn(Ptr, Variant, &mut Variant) -> i32 =
            std::mem::transmute(slot(el.0, 13)); // IAccessible::get_accRole
        let mut value = Variant::default();
        let this = Variant {
            kind: VT_I4,
            ..Default::default()
        };
        const ROLE_SYSTEM_TEXT: usize = 0x2a;
        if role(el.0, this, &mut value) != 0
            || value.kind != VT_I4
            || value.data[0] != ROLE_SYSTEM_TEXT
        {
            return None;
        }
        let ia = accessible2(&el)?;
        let attr: extern "system" fn(Ptr, *mut u16, &mut Variant) -> i32 =
            std::mem::transmute(slot(ia.0, 46)); // IAccessible2_2::get_attribute
        let name = SysAllocString(crate::win32::to_wide("maxlength").as_ptr());
        if name.is_null() {
            return None;
        }
        let mut result = Variant::default();
        let hr = attr(ia.0, name, &mut result);
        SysFreeString(name);
        if hr == 1 {
            return Some(BrowserSize::Unrestricted);
        }
        if hr != 0 || result.kind != VT_BSTR || result.data[0] == 0 {
            return None;
        }
        let s = result.data[0] as *const u16;
        let n = SysStringLen(s) as usize;
        if n > 10 {
            return None;
        }
        let Some(limit) = max_length(std::slice::from_raw_parts(s, n)) else {
            return Some(BrowserSize::Unrestricted);
        };
        let text = query(ia.0, &ACCESSIBLE_TEXT)?;
        // IAccessibleText::get_nCharacters, get_nSelections, get_selection.
        let length: extern "system" fn(Ptr, &mut i32) -> i32 =
            std::mem::transmute(slot(text.0, 17));
        let selections: extern "system" fn(Ptr, &mut i32) -> i32 =
            std::mem::transmute(slot(text.0, 7));
        let (mut len, mut count) = (0, 0);
        if length(text.0, &mut len) != 0
            || len < 0
            || selections(text.0, &mut count) != 0
            || !(0..=1).contains(&count)
        {
            return None;
        }
        let mut selected = 0;
        if count == 1 {
            let selection: extern "system" fn(Ptr, i32, &mut i32, &mut i32) -> i32 =
                std::mem::transmute(slot(text.0, 9));
            let (mut a, mut b) = (0, 0);
            if selection(text.0, 0, &mut a, &mut b) != 0
                || !(0..=len).contains(&a)
                || !(0..=len).contains(&b)
            {
                return None;
            }
            selected = (a - b).abs();
        }
        Some(BrowserSize::Limited(BoxSize {
            limit,
            len: len.into(),
            selected: selected.into(),
        }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse_only_small_positive_utf16_limits() {
        let parse = |s: &str| super::max_length(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(parse("3"), Some(3));
        assert_eq!(parse("29999"), Some(29999));
        for v in ["", "-1", "0", "3x", "30000", "222222222222222222222"] {
            assert_eq!(parse(v), None);
        }
    }
}
