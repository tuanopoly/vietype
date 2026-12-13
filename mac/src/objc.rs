// A small Objective-C runtime layer: class and selector lookup, typed
// objc_msgSend calls, NSString <-> Rust strings, autorelease pools, and
// classes built at run time (targets and delegates). No blocks. No crates.
//
// Rules (see ARCHITECTURE.md, "objc layer"):
// - AppKit objects are touched on the main thread only. `is_main_thread()`
//   tells; callers that may run elsewhere use `app::run_on_main`.
// - `msg*` calls cast objc_msgSend to the exact C signature you give through
//   the type parameters. Get them right: an `isize` where the method takes a
//   `double` silently passes garbage. BOOL is `Bool` (i8 here, which matches
//   both arm64's `bool` and x86_64's `signed char` at the ABI level).
// - Struct returns larger than 16 bytes (NSRect) need objc_msgSend_stret on
//   x86_64: use `msg0_rect`, never `msg0::<NSRect>`.
// - Objects from alloc/init/new/copy are owned (+1): keep them or `release`
//   them. Everything else is autoreleased: wrap loops that make many of them
//   in `autoreleasepool`. The main run loop drains its own pool every turn.
// - Targets made by `action_target` live for the rest of the process (AppKit
//   holds targets and delegates weakly). Make one per control, once.
#![allow(non_upper_case_globals, dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};

pub type Id = *mut c_void;
pub type Sel = *const c_void;
pub type Class = *mut c_void;
pub type Ivar = *const c_void;
pub type Imp = *const c_void;
/// Objective-C BOOL.
pub type Bool = i8;
pub const YES: Bool = 1;
pub const NO: Bool = 0;
pub const NIL: Id = std::ptr::null_mut();

pub type NSInteger = isize;
pub type NSUInteger = usize;
pub const NSUTF8StringEncoding: NSUInteger = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSPoint {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSSize {
    pub width: f64,
    pub height: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NSRect {
    pub origin: NSPoint,
    pub size: NSSize,
}

impl NSRect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        NSRect { origin: NSPoint { x, y }, size: NSSize { width: w, height: h } }
    }
}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Class;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn sel_getName(sel: Sel) -> *const c_char;
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
    fn objc_allocateClassPair(superclass: Class, name: *const c_char, extra: usize) -> Class;
    fn objc_registerClassPair(cls: Class);
    fn class_addMethod(cls: Class, name: Sel, imp: Imp, types: *const c_char) -> Bool;
    fn class_addIvar(cls: Class, name: *const c_char, size: usize, alignment: u8, types: *const c_char) -> Bool;
    fn class_addProtocol(cls: Class, protocol: *mut c_void) -> Bool;
    fn class_getInstanceVariable(cls: Class, name: *const c_char) -> Ivar;
    fn class_getName(cls: Class) -> *const c_char;
    fn ivar_getOffset(v: Ivar) -> isize;
    fn object_getClass(obj: Id) -> Class;
    fn objc_getProtocol(name: *const c_char) -> *mut c_void;
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

// Foundation and AppKit are linked here once for every module.
#[link(name = "Foundation", kind = "framework")]
extern "C" {}
#[link(name = "AppKit", kind = "framework")]
extern "C" {}

extern "C" {
    fn pthread_main_np() -> i32;
}

pub fn is_main_thread() -> bool {
    unsafe { pthread_main_np() != 0 }
}

thread_local! {
    static CLASSES: RefCell<HashMap<&'static str, usize>> = RefCell::new(HashMap::new());
    static SELS: RefCell<HashMap<&'static str, usize>> = RefCell::new(HashMap::new());
}

fn cstring(s: &str) -> CString {
    CString::new(s).expect("objc name with a NUL byte")
}

/// The class named `name`, or null if no such class is loaded.
pub fn class(name: &'static str) -> Class {
    CLASSES.with(|c| {
        if let Some(&p) = c.borrow().get(name) {
            return p as Class;
        }
        let p = unsafe { objc_getClass(cstring(name).as_ptr()) };
        if !p.is_null() {
            c.borrow_mut().insert(name, p as usize);
        }
        p
    })
}

/// The selector for `name` ("setTitle:"). Selectors are never null.
pub fn sel(name: &'static str) -> Sel {
    SELS.with(|c| {
        if let Some(&p) = c.borrow().get(name) {
            return p as Sel;
        }
        let p = unsafe { sel_registerName(cstring(name).as_ptr()) };
        c.borrow_mut().insert(name, p as usize);
        p
    })
}

pub fn sel_name(s: Sel) -> String {
    unsafe { CStr::from_ptr(sel_getName(s)).to_string_lossy().into_owned() }
}

pub fn class_name_of(obj: Id) -> String {
    if obj.is_null() {
        return "nil".into();
    }
    unsafe { CStr::from_ptr(class_getName(object_getClass(obj))).to_string_lossy().into_owned() }
}

// ---------------------------------------------------------------- messages
//
// msgN::<R, A1, ..>(receiver, sel("name:"), a1, ..). The receiver may be a
// class (for class methods) or an instance. A nil receiver returns zero.

pub unsafe fn msg0<R>(obj: Id, s: Sel) -> R {
    let f: unsafe extern "C" fn(Id, Sel) -> R = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
    f(obj, s)
}
pub unsafe fn msg1<R, A>(obj: Id, s: Sel, a: A) -> R {
    let f: unsafe extern "C" fn(Id, Sel, A) -> R = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
    f(obj, s, a)
}
pub unsafe fn msg2<R, A, B>(obj: Id, s: Sel, a: A, b: B) -> R {
    let f: unsafe extern "C" fn(Id, Sel, A, B) -> R =
        std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
    f(obj, s, a, b)
}
pub unsafe fn msg3<R, A, B, C>(obj: Id, s: Sel, a: A, b: B, c: C) -> R {
    let f: unsafe extern "C" fn(Id, Sel, A, B, C) -> R =
        std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
    f(obj, s, a, b, c)
}
pub unsafe fn msg4<R, A, B, C, D>(obj: Id, s: Sel, a: A, b: B, c: C, d: D) -> R {
    let f: unsafe extern "C" fn(Id, Sel, A, B, C, D) -> R =
        std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
    f(obj, s, a, b, c, d)
}

/// A method returning NSRect (32 bytes: returned in memory on x86_64).
pub unsafe fn msg0_rect(obj: Id, s: Sel) -> NSRect {
    #[cfg(target_arch = "x86_64")]
    {
        let f: unsafe extern "C" fn(*mut NSRect, Id, Sel) =
            std::mem::transmute(objc_msgSend_stret as unsafe extern "C" fn());
        let mut r = NSRect::default();
        f(&mut r, obj, s);
        r
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        msg0::<NSRect>(obj, s)
    }
}

/// A 1-argument method returning NSRect (32 bytes: returned in memory on x86_64).
pub unsafe fn msg1_rect<A>(obj: Id, s: Sel, a: A) -> NSRect {
    #[cfg(target_arch = "x86_64")]
    {
        let f: unsafe extern "C" fn(Id, Sel, A) -> NSRect =
            std::mem::transmute(objc_msgSend_stret as unsafe extern "C" fn());
        f(obj, s, a)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        msg1::<NSRect, A>(obj, s, a)
    }
}

/// [[cls alloc] init]: owned (+1).
pub unsafe fn new_object(cls: &'static str) -> Id {
    let c = class(cls);
    if c.is_null() {
        return NIL;
    }
    let o: Id = msg0(c, sel("alloc"));
    msg0(o, sel("init"))
}

pub unsafe fn retain(obj: Id) -> Id {
    msg0(obj, sel("retain"))
}
pub unsafe fn release(obj: Id) {
    msg0::<()>(obj, sel("release"))
}
pub unsafe fn autorelease(obj: Id) -> Id {
    msg0(obj, sel("autorelease"))
}

// ---------------------------------------------------------------- pools

/// Runs `f` inside an autorelease pool. The pool is popped even if `f`
/// panics.
pub fn autoreleasepool<R>(f: impl FnOnce() -> R) -> R {
    struct Pool(*mut c_void);
    impl Drop for Pool {
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }
    let _p = Pool(unsafe { objc_autoreleasePoolPush() });
    f()
}

// ---------------------------------------------------------------- strings

/// A new autoreleased NSString with the text of `s` (NUL bytes included).
pub fn nsstring(s: &str) -> Id {
    unsafe {
        let o: Id = msg0(class("NSString"), sel("alloc"));
        let o: Id = msg3(
            o,
            sel("initWithBytes:length:encoding:"),
            s.as_ptr() as *const c_void,
            s.len() as NSUInteger,
            NSUTF8StringEncoding,
        );
        if o.is_null() {
            return NIL;
        }
        autorelease(o)
    }
}

/// The text of an NSString (or any object answering UTF8String). nil gives "".
pub fn to_string(ns: Id) -> String {
    if ns.is_null() {
        return String::new();
    }
    unsafe {
        let len: NSUInteger = msg1(ns, sel("lengthOfBytesUsingEncoding:"), NSUTF8StringEncoding);
        let p: *const c_char = msg0(ns, sel("UTF8String"));
        if p.is_null() {
            return String::new();
        }
        let bytes = std::slice::from_raw_parts(p as *const u8, len);
        String::from_utf8_lossy(bytes).into_owned()
    }
}

// ---------------------------------------------------------------- classes

/// A class being declared. `ClassDecl::new("VietypeFoo", "NSObject")`, then
/// `add_method`s and `add_ivar`s, then `register`.
pub struct ClassDecl {
    cls: Class,
}

impl ClassDecl {
    /// None if a class with this name already exists (look it up with `class`).
    pub fn new(name: &str, superclass: &'static str) -> Option<Self> {
        let sup = class(superclass);
        if sup.is_null() {
            return None;
        }
        let n = cstring(name);
        let cls = unsafe { objc_allocateClassPair(sup, n.as_ptr(), 0) };
        if cls.is_null() {
            None
        } else {
            Some(ClassDecl { cls })
        }
    }

    /// `imp` is an `extern "C" fn(Id, Sel, ...)` cast to `Imp`; `types` is
    /// its Objective-C type encoding ("v@:@" for `- (void)x:(id)sender`).
    pub fn add_method(&mut self, name: &'static str, imp: Imp, types: &str) -> bool {
        let t = cstring(types);
        unsafe { class_addMethod(self.cls, sel(name), imp, t.as_ptr()) != 0 }
    }

    /// A pointer-sized ivar (read and write with `ivar_ptr`/`set_ivar_ptr`).
    pub fn add_ivar_ptr(&mut self, name: &str) -> bool {
        let n = cstring(name);
        let t = cstring("^v");
        let size = std::mem::size_of::<usize>();
        unsafe { class_addIvar(self.cls, n.as_ptr(), size, size.trailing_zeros() as u8, t.as_ptr()) != 0 }
    }

    /// Declares conformance ("NSMenuDelegate"). Optional for most AppKit
    /// delegates, but it keeps runtime checks quiet.
    pub fn add_protocol(&mut self, name: &str) -> bool {
        let n = cstring(name);
        let p = unsafe { objc_getProtocol(n.as_ptr()) };
        !p.is_null() && unsafe { class_addProtocol(self.cls, p) != 0 }
    }

    pub fn register(self) -> Class {
        unsafe { objc_registerClassPair(self.cls) };
        self.cls
    }
}

fn ivar_offset(obj: Id, name: &str) -> Option<isize> {
    let n = cstring(name);
    let v = unsafe { class_getInstanceVariable(object_getClass(obj), n.as_ptr()) };
    if v.is_null() {
        None
    } else {
        Some(unsafe { ivar_getOffset(v) })
    }
}

/// Reads a pointer ivar added with `add_ivar_ptr`. Null if there is none.
pub unsafe fn ivar_ptr(obj: Id, name: &str) -> *mut c_void {
    match ivar_offset(obj, name) {
        Some(off) => *((obj as *mut u8).offset(off) as *mut *mut c_void),
        None => std::ptr::null_mut(),
    }
}

pub unsafe fn set_ivar_ptr(obj: Id, name: &str, value: *mut c_void) -> bool {
    match ivar_offset(obj, name) {
        Some(off) => {
            *((obj as *mut u8).offset(off) as *mut *mut c_void) = value;
            true
        }
        None => false,
    }
}

// ---------------------------------------------------------------- actions

const ACTION_CLASS: &str = "VietypeAction";
const ACTION_IVAR: &str = "_vt_fn";
type ActionFn = Box<dyn Fn(Id)>;

extern "C" fn action_fire(this: Id, _cmd: Sel, sender: Id) {
    let p = unsafe { ivar_ptr(this, ACTION_IVAR) } as *const ActionFn;
    if p.is_null() {
        return;
    }
    // A panic must not unwind into Objective-C.
    let f = unsafe { &*p };
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(sender))).is_err() {
        eprintln!("vietype: an action handler panicked");
    }
}

fn action_class() -> Class {
    let c = class(ACTION_CLASS);
    if !c.is_null() {
        return c;
    }
    let mut d = ClassDecl::new(ACTION_CLASS, "NSObject").expect("VietypeAction class");
    d.add_ivar_ptr(ACTION_IVAR);
    d.add_method("fire:", action_fire as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
    d.register()
}

/// The selector to pass as the action of a target from `action_target`.
pub fn action_sel() -> Sel {
    sel("fire:")
}

/// An object whose `fire:` method calls `f(sender)`: the target for an
/// NSMenuItem, NSButton or NSTimer (`setTarget:` + `setAction:(action_sel())`).
/// It is never freed: AppKit keeps targets weakly, so it must outlive the
/// control. Main thread only.
pub fn action_target(f: impl Fn(Id) + 'static) -> Id {
    let cls = action_class();
    unsafe {
        let o: Id = msg0(cls, sel("alloc"));
        let o: Id = msg0(o, sel("init"));
        let boxed: Box<ActionFn> = Box::new(Box::new(f));
        set_ivar_ptr(o, ACTION_IVAR, Box::into_raw(boxed) as *mut c_void);
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn classes_and_selectors() {
        assert!(!class("NSObject").is_null());
        assert!(!class("NSString").is_null());
        assert!(class("NoSuchClassVietype").is_null());
        assert_eq!(sel("setTitle:"), sel("setTitle:"));
        assert_eq!(sel_name(sel("initWithBytes:length:encoding:")), "initWithBytes:length:encoding:");
    }

    #[test]
    fn strings_round_trip() {
        autoreleasepool(|| {
            for s in ["", "VI", "tiếng Việt", "Bật tiếng Việt ⌃⇧", "emoji 🙂 and \u{202F}"] {
                let ns = nsstring(s);
                assert!(!ns.is_null());
                assert_eq!(to_string(ns), s);
                let len: NSUInteger = unsafe { msg0(ns, sel("length")) };
                assert_eq!(len, s.encode_utf16().count());
            }
            assert_eq!(to_string(NIL), "");
        });
    }

    #[test]
    fn typed_messages() {
        autoreleasepool(|| unsafe {
            let a = nsstring("abc");
            let b = nsstring("abc");
            let eq: Bool = msg1(a, sel("isEqualToString:"), b);
            assert_eq!(eq, YES);
            let n: Id = msg1(class("NSNumber"), sel("numberWithDouble:"), 2.5f64);
            let d: f64 = msg0(n, sel("doubleValue"));
            assert_eq!(d, 2.5);
            let n: Id = msg1(class("NSNumber"), sel("numberWithInteger:"), -7isize);
            let i: NSInteger = msg0(n, sel("integerValue"));
            assert_eq!(i, -7);
            assert_eq!(class_name_of(NIL), "nil");
            // nil receiver: zero.
            let z: NSInteger = msg0(NIL, sel("integerValue"));
            assert_eq!(z, 0);
        });
    }

    #[test]
    fn rect_returns() {
        autoreleasepool(|| unsafe {
            let v: Id = msg1(class("NSValue"), sel("valueWithRect:"), NSRect::new(1.0, 2.0, 30.0, 40.0));
            assert_eq!(msg0_rect(v, sel("rectValue")), NSRect::new(1.0, 2.0, 30.0, 40.0));
        });
    }

    #[test]
    fn declared_class_with_ivar() {
        extern "C" fn answer(this: Id, _cmd: Sel) -> NSInteger {
            unsafe { ivar_ptr(this, "_n") as NSInteger }
        }
        let mut d = ClassDecl::new("VietypeTestAnswer", "NSObject").expect("new class");
        assert!(d.add_ivar_ptr("_n"));
        assert!(d.add_method("answer", answer as extern "C" fn(Id, Sel) -> NSInteger as Imp, "q@:"));
        d.register();
        assert!(ClassDecl::new("VietypeTestAnswer", "NSObject").is_none());
        unsafe {
            let o = new_object("VietypeTestAnswer");
            assert!(set_ivar_ptr(o, "_n", 42 as *mut c_void));
            let r: NSInteger = msg0(o, sel("answer"));
            assert_eq!(r, 42);
            assert!(!set_ivar_ptr(o, "_missing", std::ptr::null_mut()));
            release(o);
        }
    }

    #[test]
    fn action_targets_call_their_closure() {
        let hits = Rc::new(Cell::new(0));
        let h = hits.clone();
        let t = action_target(move |sender| {
            assert!(!sender.is_null());
            h.set(h.get() + 1);
        });
        let t2 = action_target(|_| panic!("caught, not unwound into objc"));
        autoreleasepool(|| unsafe {
            let sender = nsstring("sender");
            // performSelector:withObject: is how AppKit calls an action.
            let _: Id = msg2(t, sel("performSelector:withObject:"), action_sel(), sender);
            msg1::<(), Id>(t, action_sel(), sender);
            let _: Id = msg2(t2, sel("performSelector:withObject:"), action_sel(), sender);
        });
        assert_eq!(hits.get(), 2);
    }
}
