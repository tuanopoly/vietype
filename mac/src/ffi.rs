// Raw FFI to CoreFoundation, CoreGraphics, ApplicationServices (HIServices)
// and one Carbon (HIToolbox) call. No crates.
#![allow(non_upper_case_globals, non_snake_case, dead_code)]

use std::ffi::c_void;

pub type CFTypeRef = *const c_void;
pub type CFAllocatorRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFBooleanRef = *const c_void;
pub type CFMachPortRef = *mut c_void;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;
pub type CFRunLoopTimerRef = *mut c_void;
pub type CFRunLoopMode = CFStringRef;
pub type CFIndex = isize;
pub type CFTimeInterval = f64;
pub type CFAbsoluteTime = f64;
pub type Boolean = u8;

pub type CGEventRef = *mut c_void;
pub type CGEventTapProxy = *mut c_void;
pub type CGEventSourceRef = *mut c_void;
pub type CGEventType = u32;
pub type CGEventMask = u64;
pub type CGEventFlags = u64;
pub type CGEventField = u32;
pub type CGKeyCode = u16;
pub type UniChar = u16;
pub type UniCharCount = usize;

pub type CGEventTapCallBack =
    extern "C" fn(CGEventTapProxy, CGEventType, CGEventRef, *mut c_void) -> CGEventRef;
pub type CFRunLoopTimerCallBack = extern "C" fn(CFRunLoopTimerRef, *mut c_void);

#[repr(C)]
pub struct CFDictionaryKeyCallBacks {
    _private: [u8; 0],
}
#[repr(C)]
pub struct CFDictionaryValueCallBacks {
    _private: [u8; 0],
}

// CGEventTapLocation / placement / options
pub const kCGSessionEventTap: u32 = 1;
pub const kCGHeadInsertEventTap: u32 = 0;
pub const kCGEventTapOptionDefault: u32 = 0;

// CGEventType
pub const kCGEventLeftMouseDown: CGEventType = 1;
pub const kCGEventRightMouseDown: CGEventType = 3;
pub const kCGEventKeyDown: CGEventType = 10;
pub const kCGEventKeyUp: CGEventType = 11;
pub const kCGEventFlagsChanged: CGEventType = 12;
pub const kCGEventOtherMouseDown: CGEventType = 25;
pub const kCGEventTapDisabledByTimeout: CGEventType = 0xFFFF_FFFE;
pub const kCGEventTapDisabledByUserInput: CGEventType = 0xFFFF_FFFF;

// CGEventFlags
pub const kCGEventFlagMaskAlphaShift: CGEventFlags = 0x0001_0000;
pub const kCGEventFlagMaskShift: CGEventFlags = 0x0002_0000;
pub const kCGEventFlagMaskControl: CGEventFlags = 0x0004_0000;
pub const kCGEventFlagMaskAlternate: CGEventFlags = 0x0008_0000;
pub const kCGEventFlagMaskCommand: CGEventFlags = 0x0010_0000;
pub const kCGEventFlagMaskSecondaryFn: CGEventFlags = 0x0080_0000;
pub const kCGEventFlagMaskNonCoalesced: CGEventFlags = 0x0000_0100;

// CGEventField
pub const kCGKeyboardEventAutorepeat: CGEventField = 8;
pub const kCGKeyboardEventKeycode: CGEventField = 9;
// 41 is kCGEventSourceUnixProcessID: the poster, not the app getting the key.
pub const kCGEventTargetUnixProcessID: CGEventField = 40;
pub const kCGEventSourceUserData: CGEventField = 42;

// CGEventSourceStateID
pub const kCGEventSourceStatePrivate: i32 = -1;

pub const fn mask(t: CGEventType) -> CGEventMask {
    1u64 << t
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFAllocatorDefault: CFAllocatorRef;
    pub static kCFRunLoopCommonModes: CFRunLoopMode;
    pub static kCFBooleanTrue: CFBooleanRef;
    pub static kCFBooleanFalse: CFBooleanRef;
    pub static kCFTypeDictionaryKeyCallBacks: CFDictionaryKeyCallBacks;
    pub static kCFTypeDictionaryValueCallBacks: CFDictionaryValueCallBacks;

    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: CFIndex,
        key_callbacks: *const CFDictionaryKeyCallBacks,
        value_callbacks: *const CFDictionaryValueCallBacks,
    ) -> CFDictionaryRef;
    pub fn CFMachPortCreateRunLoopSource(
        allocator: CFAllocatorRef,
        port: CFMachPortRef,
        order: CFIndex,
    ) -> CFRunLoopSourceRef;
    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFRunLoopMode);
    pub fn CFRunLoopAddTimer(rl: CFRunLoopRef, timer: CFRunLoopTimerRef, mode: CFRunLoopMode);
    pub fn CFRunLoopTimerInvalidate(timer: CFRunLoopTimerRef);
    pub fn CFRunLoopRun();
    pub fn CFAbsoluteTimeGetCurrent() -> CFAbsoluteTime;
    pub fn CFRunLoopTimerCreate(
        allocator: CFAllocatorRef,
        fire_date: CFAbsoluteTime,
        interval: CFTimeInterval,
        flags: u64,
        order: CFIndex,
        callout: CFRunLoopTimerCallBack,
        context: *mut c_void, // CFRunLoopTimerContext*
    ) -> CFRunLoopTimerRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: CGEventMask,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    pub fn CGEventTapIsEnabled(tap: CFMachPortRef) -> bool;
    pub fn CGEventTapPostEvent(proxy: CGEventTapProxy, event: CGEventRef);

    pub fn CGEventSourceCreate(state_id: i32) -> CGEventSourceRef;
    pub fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: CGKeyCode,
        key_down: bool,
    ) -> CGEventRef;
    pub fn CGEventCreateCopy(event: CGEventRef) -> CGEventRef;
    pub fn CGEventKeyboardGetUnicodeString(
        event: CGEventRef,
        max_len: UniCharCount,
        actual_len: *mut UniCharCount,
        buf: *mut UniChar,
    );
    pub fn CGEventKeyboardSetUnicodeString(
        event: CGEventRef,
        len: UniCharCount,
        buf: *const UniChar,
    );
    pub fn CGEventGetFlags(event: CGEventRef) -> CGEventFlags;
    pub fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    pub fn CGEventGetIntegerValueField(event: CGEventRef, field: CGEventField) -> i64;
    pub fn CGEventSetIntegerValueField(event: CGEventRef, field: CGEventField, value: i64);
    pub fn CGEventGetTimestamp(event: CGEventRef) -> u64;

    // 10.15+: report the TCC state without showing a prompt.
    pub fn CGPreflightListenEventAccess() -> bool;
    pub fn CGPreflightPostEventAccess() -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub static kAXTrustedCheckOptionPrompt: CFStringRef;
    pub fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> Boolean;
}

// IsSecureEventInputEnabled lives in HIToolbox, reached through Carbon.
#[link(name = "Carbon", kind = "framework")]
extern "C" {
    pub fn IsSecureEventInputEnabled() -> Boolean;
}

// libproc (libSystem): used by --check to find the app that macOS will most
// likely ask permission for (the terminal, when launched from one).
extern "C" {
    pub fn proc_pidpath(pid: i32, buffer: *mut u8, buffersize: u32) -> i32;
    pub fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut c_void, buffersize: i32) -> i32;
    pub fn getppid() -> i32;
    pub fn getpid() -> i32;
}

pub const PROC_PIDTBSDINFO: i32 = 3;
pub const PROC_BSDINFO_SIZE: usize = 136;
pub const PROC_BSDINFO_PPID_OFFSET: usize = 16;

/// AXIsProcessTrustedWithOptions with the prompt option set to false.
pub fn ax_trusted_no_prompt() -> bool {
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanFalse];
        let dict = CFDictionaryCreate(
            kCFAllocatorDefault,
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        let ok = AXIsProcessTrustedWithOptions(dict) != 0;
        if !dict.is_null() {
            CFRelease(dict);
        }
        ok
    }
}

pub fn secure_input() -> bool {
    unsafe { IsSecureEventInputEnabled() != 0 }
}

pub fn pid_path(pid: i32) -> Option<String> {
    let mut buf = [0u8; 4096];
    let n = unsafe { proc_pidpath(pid, buf.as_mut_ptr(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

pub fn parent_pid(pid: i32) -> Option<i32> {
    let mut info = [0u8; PROC_BSDINFO_SIZE];
    let n = unsafe {
        proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, info.as_mut_ptr() as *mut c_void, info.len() as i32)
    };
    if n as usize != PROC_BSDINFO_SIZE {
        return None;
    }
    let o = PROC_BSDINFO_PPID_OFFSET;
    Some(u32::from_ne_bytes([info[o], info[o + 1], info[o + 2], info[o + 3]]) as i32)
}

// ---------------------------------------------------------------------------
// Foundation shell additions: run-loop sources and timers (app.rs), and
// CFPreferences with the CF value types it stores (settings.rs).

pub type CFNumberRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFPropertyListRef = CFTypeRef;
pub type CFTypeID = usize;
pub type CFStringEncoding = u32;
pub const kCFStringEncodingUTF8: CFStringEncoding = 0x0800_0100;
pub const kCFNumberSInt64Type: CFIndex = 4;
pub const kCFNumberDoubleType: CFIndex = 13;

#[repr(C)]
pub struct CFRunLoopSourceContext {
    pub version: CFIndex,
    pub info: *mut c_void,
    pub retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    pub release: Option<extern "C" fn(*const c_void)>,
    pub copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
    pub equal: Option<extern "C" fn(*const c_void, *const c_void) -> Boolean>,
    pub hash: Option<extern "C" fn(*const c_void) -> usize>,
    pub schedule: Option<extern "C" fn(*mut c_void, CFRunLoopRef, CFRunLoopMode)>,
    pub cancel: Option<extern "C" fn(*mut c_void, CFRunLoopRef, CFRunLoopMode)>,
    pub perform: Option<extern "C" fn(*mut c_void)>,
}

#[repr(C)]
pub struct CFRunLoopTimerContext {
    pub version: CFIndex,
    pub info: *mut c_void,
    pub retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    pub release: Option<extern "C" fn(*const c_void)>,
    pub copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFPreferencesCurrentUser: CFStringRef;
    pub static kCFPreferencesAnyHost: CFStringRef;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    pub fn CFRunLoopGetMain() -> CFRunLoopRef;
    pub fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    pub fn CFRunLoopSourceCreate(
        allocator: CFAllocatorRef,
        order: CFIndex,
        context: *mut CFRunLoopSourceContext,
    ) -> CFRunLoopSourceRef;
    pub fn CFRunLoopSourceSignal(source: CFRunLoopSourceRef);
    pub fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFRunLoopMode);
    pub fn CFRunLoopSourceInvalidate(source: CFRunLoopSourceRef);
    pub fn CFMachPortInvalidate(port: CFMachPortRef);

    pub fn CFPreferencesCopyAppValue(key: CFStringRef, app: CFStringRef) -> CFPropertyListRef;
    pub fn CFPreferencesSetAppValue(key: CFStringRef, value: CFPropertyListRef, app: CFStringRef);
    pub fn CFPreferencesAppSynchronize(app: CFStringRef) -> Boolean;

    pub fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        len: CFIndex,
        encoding: CFStringEncoding,
        external: Boolean,
    ) -> CFStringRef;
    pub fn CFStringGetLength(s: CFStringRef) -> CFIndex;
    pub fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: CFStringEncoding) -> CFIndex;
    pub fn CFStringGetCString(s: CFStringRef, buf: *mut u8, size: CFIndex, encoding: CFStringEncoding) -> Boolean;
    pub fn CFStringGetTypeID() -> CFTypeID;

    pub fn CFBooleanGetValue(b: CFBooleanRef) -> Boolean;
    pub fn CFBooleanGetTypeID() -> CFTypeID;

    pub fn CFNumberCreate(alloc: CFAllocatorRef, kind: CFIndex, value: *const c_void) -> CFNumberRef;
    pub fn CFNumberGetValue(n: CFNumberRef, kind: CFIndex, out: *mut c_void) -> Boolean;
    pub fn CFNumberGetTypeID() -> CFTypeID;

    pub fn CFDictionaryGetTypeID() -> CFTypeID;
    pub fn CFDictionaryGetCount(d: CFDictionaryRef) -> CFIndex;
    pub fn CFDictionaryGetKeysAndValues(d: CFDictionaryRef, keys: *mut *const c_void, values: *mut *const c_void);
}

// ---- P2: tap re-creation, the tap-health check, the secure-input holder,
// distributed notifications (screen lock).

pub type CFNotificationCenterRef = *mut c_void;
pub type CFNotificationCallback =
    extern "C" fn(CFNotificationCenterRef, *mut c_void, CFStringRef, *const c_void, CFDictionaryRef);
pub const kCGEventSourceStateHIDSystemState: i32 = 1;
pub const CFNotificationSuspensionBehaviorDeliverImmediately: CFIndex = 4;
/// io_registry_entry_t / io_object_t.
pub type IoObject = u32;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub fn CFMachPortIsValid(port: CFMachPortRef) -> Boolean;
    pub fn CFArrayGetCount(a: CFArrayRef) -> CFIndex;
    pub fn CFArrayGetValueAtIndex(a: CFArrayRef, i: CFIndex) -> *const c_void;
    pub fn CFArrayGetTypeID() -> CFTypeID;
    pub fn CFDictionaryGetValue(d: CFDictionaryRef, key: *const c_void) -> *const c_void;
    pub fn CFNotificationCenterGetDistributedCenter() -> CFNotificationCenterRef;
    pub fn CFNotificationCenterAddObserver(
        center: CFNotificationCenterRef,
        observer: *const c_void,
        callback: CFNotificationCallback,
        name: CFStringRef,
        object: *const c_void,
        behavior: CFIndex,
    );
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub fn CGEventSourceSecondsSinceLastEventType(state_id: i32, event_type: CGEventType) -> f64;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    pub fn IORegistryGetRootEntry(main_port: u32) -> IoObject;
    pub fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
    pub fn IOObjectRelease(obj: IoObject) -> i32;
}
