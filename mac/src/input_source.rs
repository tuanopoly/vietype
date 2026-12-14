// macOS keyboard input source detection and auto-switch (Carbon TIS API).
//
// macOS's built-in Vietnamese input methods (Telex, Simple Telex, VNI, VIQR)
// and legacy Vietnamese layout conflict with vietype: both try to edit the
// same keys at once. Other languages (ABC, U.S., Japanese, Korean, Chinese,
// French, etc.) are never touched.
//
// Behaviour:
// - On startup (when Vietnamese is on) and whenever the user turns vietype
//   on (hotkey or menu), `switch_to_safe_layout()` switches macOS from an
//   active Apple Vietnamese input source to an enabled ABC / U.S. / ASCII
//   keyboard layout (enabling ABC or U.S. if none is enabled).
// - While running, `start_watching` observes
//   `kTISNotifySelectedKeyboardInputSourceChanged` on the distributed
//   notification center (with app.rs's 1 s tick as a fallback). If the user
//   switches back to an Apple Vietnamese layout later, vietype does not fight
//   them in a loop: it sets `flags.conflict_source` so Hook pauses cleanly
//   and the menu offers a one-click switch back to ABC.
#![allow(dead_code, non_upper_case_globals)]

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;

use crate::ffi::*;

type TISInputSourceRef = *mut c_void;
type OSStatus = i32;

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    static kTISPropertyInputSourceID: CFStringRef;
    static kTISPropertyLocalizedName: CFStringRef;
    static kTISPropertyInputSourceType: CFStringRef;
    static kTISPropertyInputSourceIsEnabled: CFStringRef;
    static kTISPropertyInputSourceIsSelectCapable: CFStringRef;
    static kTISPropertyInputSourceIsASCIICapable: CFStringRef;
    static kTISTypeKeyboardLayout: CFStringRef;
    static kTISNotifySelectedKeyboardInputSourceChanged: CFStringRef;

    fn TISCopyCurrentKeyboardInputSource() -> TISInputSourceRef;
    fn TISCreateInputSourceList(properties: CFDictionaryRef, include_all_installed: Boolean) -> CFArrayRef;
    fn TISGetInputSourceProperty(source: TISInputSourceRef, property_key: CFStringRef) -> *const c_void;
    fn TISSelectInputSource(source: TISInputSourceRef) -> OSStatus;
    fn TISEnableInputSource(source: TISInputSourceRef) -> OSStatus;
}

/// Snapshot of one macOS input source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub is_layout: bool,
    pub enabled: bool,
    pub selectable: bool,
    pub ascii_capable: bool,
}

/// True for Apple's built-in Vietnamese input methods (Telex, Simple Telex,
/// VNI, VIQR) and the legacy direct Vietnamese keyboard layout.
/// Never matches ABC, U.S., or other non-Vietnamese layouts/IMEs.
pub fn is_vietnamese_im(id: &str) -> bool {
    id == "com.apple.inputmethod.VietnameseIM"
        || id.starts_with("com.apple.inputmethod.VietnameseIM.")
        || id == "com.apple.keylayout.Vietnamese"
}

/// Short display name for a conflicting Vietnamese input source.
pub fn friendly_name(id: &str, localized: &str) -> String {
    let trimmed = localized.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    match id {
        "com.apple.inputmethod.VietnameseIM.VietnameseTelex" => "Telex".to_string(),
        "com.apple.inputmethod.VietnameseIM.VietnameseSimpleTelex" => "Simple Telex".to_string(),
        "com.apple.inputmethod.VietnameseIM.VietnameseVNI" => "VNI".to_string(),
        "com.apple.inputmethod.VietnameseIM.VietnameseVIQR" => "VIQR".to_string(),
        "com.apple.keylayout.Vietnamese" => "Vietnamese".to_string(),
        _ => "Tiếng Việt".to_string(),
    }
}

/// Picks the best non-Vietnamese Latin keyboard layout to switch to.
///
/// Order:
/// 1. Enabled, selectable keyboard layouts: ABC, then U.S., then
///    ABC-Extended / U.S. Extended, then any other enabled ASCII-capable
///    keyboard layout (British, Australian, etc.).
/// 2. If none is enabled (e.g. only macOS Simple Telex is enabled), installed
///    ABC or U.S. so the caller can enable and select it.
///
/// Always ignores non-layout sources (Emoji & Symbols, PressAndHold, IMEs)
/// and Vietnamese layouts.
pub fn pick_safe_layout(sources: &[SourceInfo]) -> Option<usize> {
    let eligible = |s: &SourceInfo| s.is_layout && s.selectable && !is_vietnamese_im(&s.id);

    // Pass 1: already-enabled layouts.
    for target in [
        "com.apple.keylayout.ABC",
        "com.apple.keylayout.US",
        "com.apple.keylayout.ABC-Extended",
        "com.apple.keylayout.USExtended",
    ] {
        if let Some(i) = sources.iter().position(|s| s.enabled && eligible(s) && s.id == target) {
            return Some(i);
        }
    }
    if let Some(i) = sources.iter().position(|s| s.enabled && eligible(s) && s.ascii_capable) {
        return Some(i);
    }

    // Pass 2: installed but not yet enabled (caller enables before selecting).
    for target in ["com.apple.keylayout.ABC", "com.apple.keylayout.US"] {
        if let Some(i) = sources.iter().position(|s| eligible(s) && s.id == target) {
            return Some(i);
        }
    }
    None
}

unsafe fn cf_to_string(v: *const c_void) -> Option<String> {
    if v.is_null() || CFGetTypeID(v) != CFStringGetTypeID() {
        return None;
    }
    let s = v as CFStringRef;
    let len = CFStringGetLength(s);
    if len == 0 {
        return Some(String::new());
    }
    let max = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
    let mut buf = vec![0u8; max.max(1) as usize];
    if CFStringGetCString(s, buf.as_mut_ptr(), buf.len() as CFIndex, kCFStringEncodingUTF8) == 0 {
        return None;
    }
    let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Some(String::from_utf8_lossy(&buf[..nul]).into_owned())
}

unsafe fn cf_to_bool(v: *const c_void) -> bool {
    !v.is_null() && CFGetTypeID(v) == CFBooleanGetTypeID() && CFBooleanGetValue(v) != 0
}

unsafe fn read_source_info(src: TISInputSourceRef, layout_type: Option<&str>) -> Option<SourceInfo> {
    if src.is_null() {
        return None;
    }
    let id = cf_to_string(TISGetInputSourceProperty(src, kTISPropertyInputSourceID))?;
    if id.is_empty() {
        return None;
    }
    let name = cf_to_string(TISGetInputSourceProperty(src, kTISPropertyLocalizedName)).unwrap_or_default();
    let typ = cf_to_string(TISGetInputSourceProperty(src, kTISPropertyInputSourceType)).unwrap_or_default();
    let is_layout = match layout_type {
        Some(lt) => typ == lt,
        None => typ == "TISTypeKeyboardLayout",
    };
    let enabled = cf_to_bool(TISGetInputSourceProperty(src, kTISPropertyInputSourceIsEnabled));
    let selectable = cf_to_bool(TISGetInputSourceProperty(src, kTISPropertyInputSourceIsSelectCapable));
    let ascii_capable = cf_to_bool(TISGetInputSourceProperty(src, kTISPropertyInputSourceIsASCIICapable));
    Some(SourceInfo { id, name, is_layout, enabled, selectable, ascii_capable })
}

/// The currently selected macOS keyboard input source.
pub fn current() -> Option<SourceInfo> {
    unsafe {
        let src = TISCopyCurrentKeyboardInputSource();
        if src.is_null() {
            return None;
        }
        let lt = cf_to_string(kTISTypeKeyboardLayout);
        let info = read_source_info(src, lt.as_deref());
        CFRelease(src as CFTypeRef);
        info
    }
}

/// If a conflicting Apple Vietnamese input source is active, returns its
/// friendly name (e.g. "Telex", "Simple Telex", "VNI").
pub fn current_conflict() -> Option<String> {
    let cur = current()?;
    if is_vietnamese_im(&cur.id) {
        Some(friendly_name(&cur.id, &cur.name))
    } else {
        None
    }
}

/// If an Apple Vietnamese input source is currently selected, switches macOS
/// to ABC / U.S. (or another enabled ASCII keyboard layout).
///
/// Returns `Ok(Some(name))` if switched to `name`, `Ok(None)` if the current
/// input source does not conflict, or `Err(reason)` if switching failed.
pub fn switch_to_safe_layout() -> Result<Option<String>, String> {
    let Some(cur) = current() else {
        return Ok(None);
    };
    if !is_vietnamese_im(&cur.id) {
        return Ok(None);
    }
    unsafe {
        let arr = TISCreateInputSourceList(ptr::null(), 1);
        if arr.is_null() {
            return Err("TISCreateInputSourceList returned null".to_string());
        }
        let lt = cf_to_string(kTISTypeKeyboardLayout);
        let count = CFArrayGetCount(arr);
        let mut refs: Vec<TISInputSourceRef> = Vec::with_capacity(count.max(0) as usize);
        let mut infos: Vec<SourceInfo> = Vec::with_capacity(count.max(0) as usize);
        for i in 0..count {
            let src = CFArrayGetValueAtIndex(arr, i) as TISInputSourceRef;
            if let Some(info) = read_source_info(src, lt.as_deref()) {
                refs.push(src);
                infos.push(info);
            }
        }
        let result = match pick_safe_layout(&infos) {
            Some(idx) => {
                let target_src = refs[idx];
                let target_info = &infos[idx];
                if !target_info.enabled {
                    let st = TISEnableInputSource(target_src);
                    if st != 0 {
                        Err(format!("TISEnableInputSource({}) failed: {}", target_info.id, st))
                    } else {
                        let st2 = TISSelectInputSource(target_src);
                        if st2 == 0 {
                            Ok(Some(if target_info.name.is_empty() {
                                target_info.id.clone()
                            } else {
                                target_info.name.clone()
                            }))
                        } else {
                            Err(format!("TISSelectInputSource({}) failed: {}", target_info.id, st2))
                        }
                    }
                } else {
                    let st = TISSelectInputSource(target_src);
                    if st == 0 {
                        Ok(Some(if target_info.name.is_empty() {
                            target_info.id.clone()
                        } else {
                            target_info.name.clone()
                        }))
                    } else {
                        Err(format!("TISSelectInputSource({}) failed: {}", target_info.id, st))
                    }
                }
            }
            None => Err("no safe keyboard layout available".to_string()),
        };
        CFRelease(arr as CFTypeRef);
        result
    }
}

thread_local! {
    static ON_CHANGE: Cell<Option<fn()>> = const { Cell::new(None) };
}

extern "C" fn on_source_changed(
    _center: CFNotificationCenterRef,
    _observer: *mut c_void,
    _name: CFStringRef,
    _object: *const c_void,
    _info: CFDictionaryRef,
) {
    let _ = std::panic::catch_unwind(|| {
        if let Some(f) = ON_CHANGE.with(|c| c.get()) {
            crate::app::defer(f);
        }
    });
}

/// Observes macOS selected keyboard input source changes on the distributed
/// notification center. `on_change` runs deferred on the main thread.
pub fn start_watching(on_change: fn()) {
    ON_CHANGE.with(|c| c.set(Some(on_change)));
    unsafe {
        let dc = CFNotificationCenterGetDistributedCenter();
        if dc.is_null() || kTISNotifySelectedKeyboardInputSourceChanged.is_null() {
            return;
        }
        static OBSERVER: u8 = 0;
        CFNotificationCenterAddObserver(
            dc,
            &OBSERVER as *const u8 as *const c_void,
            on_source_changed,
            kTISNotifySelectedKeyboardInputSourceChanged,
            ptr::null(),
            CFNotificationSuspensionBehaviorDeliverImmediately,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(id: &str, name: &str, is_layout: bool, enabled: bool, selectable: bool, ascii: bool) -> SourceInfo {
        SourceInfo {
            id: id.into(),
            name: name.into(),
            is_layout,
            enabled,
            selectable,
            ascii_capable: ascii,
        }
    }

    #[test]
    fn vietnamese_im_ids_are_detected() {
        for id in [
            "com.apple.inputmethod.VietnameseIM",
            "com.apple.inputmethod.VietnameseIM.VietnameseTelex",
            "com.apple.inputmethod.VietnameseIM.VietnameseSimpleTelex",
            "com.apple.inputmethod.VietnameseIM.VietnameseVNI",
            "com.apple.inputmethod.VietnameseIM.VietnameseVIQR",
            "com.apple.keylayout.Vietnamese",
        ] {
            assert!(is_vietnamese_im(id), "should conflict: {}", id);
        }
        for id in [
            "com.apple.keylayout.ABC",
            "com.apple.keylayout.US",
            "com.apple.keylayout.British",
            "com.apple.inputmethod.Kotoeri.RomajiTyping.Japanese",
            "com.apple.inputmethod.SCIM.ITABC",
            "com.apple.inputmethod.Korean.2SetKorean",
            "com.apple.CharacterPaletteIM",
            "",
        ] {
            assert!(!is_vietnamese_im(id), "must not conflict: {}", id);
        }
    }

    #[test]
    fn friendly_name_uses_localized_or_falls_back_to_id() {
        assert_eq!(friendly_name("com.apple.inputmethod.VietnameseIM.VietnameseTelex", "Telex"), "Telex");
        assert_eq!(
            friendly_name("com.apple.inputmethod.VietnameseIM.VietnameseSimpleTelex", "Simple Telex"),
            "Simple Telex"
        );
        assert_eq!(friendly_name("com.apple.inputmethod.VietnameseIM.VietnameseTelex", "  "), "Telex");
        assert_eq!(friendly_name("com.apple.inputmethod.VietnameseIM.VietnameseVNI", ""), "VNI");
        assert_eq!(friendly_name("com.apple.inputmethod.VietnameseIM.VietnameseVIQR", ""), "VIQR");
        assert_eq!(friendly_name("com.apple.keylayout.Vietnamese", ""), "Vietnamese");
        assert_eq!(friendly_name("com.apple.inputmethod.VietnameseIM.Other", ""), "Tiếng Việt");
    }

    #[test]
    fn pick_safe_layout_prefers_enabled_abc_then_us_then_other_ascii() {
        let list = vec![
            src("com.apple.CharacterPaletteIM", "Emoji & Symbols", false, true, true, true),
            src("com.apple.inputmethod.VietnameseIM.VietnameseTelex", "Telex", false, true, true, true),
            src("com.apple.keylayout.Vietnamese", "Vietnamese", true, true, true, true),
            src("com.apple.keylayout.US", "U.S.", true, true, true, true),
            src("com.apple.keylayout.ABC", "ABC", true, true, true, true),
        ];
        assert_eq!(pick_safe_layout(&list), Some(4), "ABC beats U.S.");

        // Without ABC enabled, pick enabled U.S.
        let list2 = vec![
            src("com.apple.CharacterPaletteIM", "Emoji & Symbols", false, true, true, true),
            src("com.apple.keylayout.ABC", "ABC", true, false, true, true),
            src("com.apple.keylayout.US", "U.S.", true, true, true, true),
            src("com.apple.keylayout.British", "British", true, true, true, true),
        ];
        assert_eq!(pick_safe_layout(&list2), Some(2), "enabled U.S. beats disabled ABC");

        // Only British enabled: pick it instead of enabling a new layout.
        let list3 = vec![
            src("com.apple.keylayout.ABC", "ABC", true, false, true, true),
            src("com.apple.keylayout.British", "British", true, true, true, true),
            src("com.apple.keylayout.Russian", "Russian", true, true, true, false),
        ];
        assert_eq!(pick_safe_layout(&list3), Some(1));

        // Only Vietnamese enabled: fall back to disabled installed ABC.
        let list4 = vec![
            src("com.apple.CharacterPaletteIM", "Emoji & Symbols", false, true, true, true),
            src("com.apple.inputmethod.VietnameseIM.VietnameseSimpleTelex", "Simple Telex", false, true, true, true),
            src("com.apple.keylayout.ABC", "ABC", true, false, true, true),
            src("com.apple.keylayout.US", "U.S.", true, false, true, true),
        ];
        assert_eq!(pick_safe_layout(&list4), Some(2), "falls back to disabled ABC");

        // Nothing safe at all.
        let list5 = vec![
            src("com.apple.CharacterPaletteIM", "Emoji & Symbols", false, true, true, true),
            src("com.apple.keylayout.Vietnamese", "Vietnamese", true, true, true, true),
        ];
        assert_eq!(pick_safe_layout(&list5), None);
    }
}
