// Small AppKit helpers for vietype's own windows (P1: onboarding, About;
// others may use them): a flipped content view that paints the window
// background, wrapping labels with a measured height, buttons, image views,
// opening a URL, NSAlert, and rendering views or drawings to PNG files
// (assets/preview, `vietype --previews <dir>`). Main thread only.
//
// Layout is by hand: content views are flipped (y grows downward), each
// helper returns the height it used, and the caller stacks them.
#![allow(dead_code, non_upper_case_globals)]

use std::ffi::c_void;

use crate::objc::{self, class, msg0, msg1, msg2, msg3, msg4, nsstring, sel, Bool, ClassDecl, Id, Imp, NSInteger, NSRect, NSSize, NSUInteger, Sel, NIL, NO, YES};

// ---------------------------------------------------------------- C APIs

type CGContextRef = *mut c_void;
type CGImageRef = *mut c_void;
type CGColorSpaceRef = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    fn CGColorSpaceRelease(cs: CGColorSpaceRef);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    fn CGBitmapContextCreateImage(c: CGContextRef) -> CGImageRef;
    fn CGContextRelease(c: CGContextRef);
    fn CGImageRelease(i: CGImageRef);
    fn CGContextScaleCTM(c: CGContextRef, sx: f64, sy: f64);
    fn CGContextSetBlendMode(c: CGContextRef, mode: i32);
}

extern "C" {
    fn NSRectFill(r: NSRect);
}

const kCGImageAlphaPremultipliedLast: u32 = 1;
pub const kCGBlendModeNormal: i32 = 0;
pub const kCGBlendModeDestinationOut: i32 = 23;

// ---------------------------------------------------------------- drawing to bitmaps

/// A CGBitmapContext of `w` x `h` points at `scale`, with AppKit drawing
/// redirected into it while `draw` runs. `draw` gets the CGContext (for
/// blend modes). Returns a +1 CGImage (release with `release_image`).
pub fn draw_bitmap(w: f64, h: f64, scale: f64, draw: impl FnOnce(*mut c_void)) -> *mut c_void {
    let pw = (w * scale).round().max(1.0) as usize;
    let ph = (h * scale).round().max(1.0) as usize;
    unsafe {
        let cs = CGColorSpaceCreateDeviceRGB();
        let cg = CGBitmapContextCreate(std::ptr::null_mut(), pw, ph, 8, 0, cs, kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(cs);
        if cg.is_null() {
            return std::ptr::null_mut();
        }
        CGContextScaleCTM(cg, scale, scale);
        objc::autoreleasepool(|| {
            let ns: Id = msg2(class("NSGraphicsContext"), sel("graphicsContextWithCGContext:flipped:"), cg, NO);
            msg0::<()>(class("NSGraphicsContext"), sel("saveGraphicsState"));
            msg1::<(), Id>(class("NSGraphicsContext"), sel("setCurrentContext:"), ns);
            draw(cg);
            msg0::<()>(class("NSGraphicsContext"), sel("restoreGraphicsState"));
        });
        let img = CGBitmapContextCreateImage(cg);
        CGContextRelease(cg);
        img
    }
}

pub fn set_blend(cg: *mut c_void, mode: i32) {
    unsafe { CGContextSetBlendMode(cg, mode) }
}

pub fn release_image(img: *mut c_void) {
    if !img.is_null() {
        unsafe { CGImageRelease(img) }
    }
}

/// An NSBitmapImageRep (+1) for a CGImage, sized in points.
pub fn rep_for_image(img: *mut c_void, w: f64, h: f64) -> Id {
    unsafe {
        let rep: Id = msg0(class("NSBitmapImageRep"), sel("alloc"));
        let rep: Id = msg1(rep, sel("initWithCGImage:"), img);
        if !rep.is_null() {
            msg1::<(), NSSize>(rep, sel("setSize:"), NSSize { width: w, height: h });
        }
        rep
    }
}

/// Writes a bitmap rep as PNG. Err: a message.
pub fn write_png(rep: Id, path: &str) -> Result<(), String> {
    if rep.is_null() {
        return Err(format!("{}: no image", path));
    }
    objc::autoreleasepool(|| unsafe {
        let props: Id = msg0(class("NSDictionary"), sel("dictionary"));
        // NSBitmapImageFileTypePNG = 4.
        let data: Id = msg2(rep, sel("representationUsingType:properties:"), 4 as NSUInteger, props);
        if data.is_null() {
            return Err(format!("{}: PNG encoding failed", path));
        }
        let ok: Bool = msg2(data, sel("writeToFile:atomically:"), nsstring(path), YES);
        if ok != NO {
            Ok(())
        } else {
            Err(format!("{}: write failed", path))
        }
    })
}

/// Writes a CGImage as PNG.
pub fn write_image_png(img: *mut c_void, path: &str) -> Result<(), String> {
    let rep = rep_for_image(img, 1.0, 1.0);
    let r = write_png(rep, path);
    if !rep.is_null() {
        unsafe { objc::release(rep) };
    }
    r
}

/// Renders a view (and its subviews) to a PNG with
/// `cacheDisplayInRect:toBitmapImageRep:`, at the window's backing scale.
pub fn render_view_png(view: Id, path: &str) -> Result<(), String> {
    objc::autoreleasepool(|| unsafe {
        let bounds = objc::msg0_rect(view, sel("bounds"));
        let rep: Id = msg1(view, sel("bitmapImageRepForCachingDisplayInRect:"), bounds);
        if rep.is_null() {
            return Err(format!("{}: no bitmap", path));
        }
        msg2::<(), NSRect, Id>(view, sel("cacheDisplayInRect:toBitmapImageRep:"), bounds, rep);
        write_png(rep, path)
    })
}

/// An NSColor from sRGB components (autoreleased).
pub fn rgb(r: f64, g: f64, b: f64, a: f64) -> Id {
    unsafe { msg4(class("NSColor"), sel("colorWithSRGBRed:green:blue:alpha:"), r, g, b, a) }
}

/// A named NSColor class method ("labelColor", "secondaryLabelColor", ...).
pub fn color(name: &'static str) -> Id {
    unsafe { msg0(class("NSColor"), sel(name)) }
}

pub fn system_font(size: f64, bold: bool) -> Id {
    unsafe {
        if bold {
            msg1(class("NSFont"), sel("boldSystemFontOfSize:"), size)
        } else {
            msg1(class("NSFont"), sel("systemFontOfSize:"), size)
        }
    }
}

/// An attributed string with a font and a color (autoreleased).
pub fn attributed(text: &str, font: Id, color: Id) -> Id {
    unsafe {
        let keys = [nsstring("NSFont"), nsstring("NSColor")];
        let vals = [font, color];
        let dict: Id = msg3(
            class("NSDictionary"),
            sel("dictionaryWithObjects:forKeys:count:"),
            vals.as_ptr(),
            keys.as_ptr(),
            2 as NSUInteger,
        );
        let s: Id = msg0(class("NSAttributedString"), sel("alloc"));
        let s: Id = msg2(s, sel("initWithString:attributes:"), nsstring(text), dict);
        objc::autorelease(s)
    }
}

// ---------------------------------------------------------------- content view

const VIEW_CLASS: &str = "VietypeFlippedView";

extern "C" fn view_is_flipped(_this: Id, _cmd: Sel) -> Bool {
    YES
}

extern "C" fn view_draw_rect(_this: Id, _cmd: Sel, r: NSRect) {
    let _ = std::panic::catch_unwind(|| unsafe {
        let c = color("windowBackgroundColor");
        msg0::<()>(c, sel("setFill"));
        NSRectFill(r);
    });
}

/// A new flipped NSView (+1) that paints the window background, so a
/// rendered PNG looks like the window.
pub fn content_view(w: f64, h: f64) -> Id {
    let mut cls = class(VIEW_CLASS);
    if cls.is_null() {
        let mut d = ClassDecl::new(VIEW_CLASS, "NSView").expect("VietypeFlippedView class");
        d.add_method("isFlipped", view_is_flipped as extern "C" fn(Id, Sel) -> Bool as Imp, "c@:");
        d.add_method(
            "drawRect:",
            view_draw_rect as extern "C" fn(Id, Sel, NSRect) as Imp,
            "v@:{CGRect={CGPoint=dd}{CGSize=dd}}",
        );
        cls = d.register();
    }
    unsafe {
        let v: Id = msg0(cls, sel("alloc"));
        msg1(v, sel("initWithFrame:"), NSRect::new(0.0, 0.0, w, h))
    }
}

/// A titled, closable window (+1, not released when closed) with a flipped
/// content view of `w` x `h`.
pub fn window(title: &str, w: f64, h: f64) -> Id {
    unsafe {
        let win: Id = msg0(class("NSWindow"), sel("alloc"));
        // NSWindowStyleMaskTitled | NSWindowStyleMaskClosable; NSBackingStoreBuffered.
        let win: Id = msg4(
            win,
            sel("initWithContentRect:styleMask:backing:defer:"),
            NSRect::new(0.0, 0.0, w, h),
            3 as NSUInteger,
            2 as NSUInteger,
            NO,
        );
        msg1::<(), Bool>(win, sel("setReleasedWhenClosed:"), NO);
        msg1::<(), Id>(win, sel("setTitle:"), nsstring(title));
        let v = content_view(w, h);
        msg1::<(), Id>(win, sel("setContentView:"), v);
        objc::release(v);
        win
    }
}

/// Removes every subview of `view`.
pub fn clear(view: Id) {
    objc::autoreleasepool(|| unsafe {
        let subs: Id = msg0(view, sel("subviews"));
        let subs: Id = msg0(subs, sel("copy"));
        let n: NSUInteger = msg0(subs, sel("count"));
        for i in 0..n {
            let v: Id = msg1(subs, sel("objectAtIndex:"), i);
            msg0::<()>(v, sel("removeFromSuperview"));
        }
        objc::release(subs);
    });
}

/// Resizes the window's content, keeping its top edge where it is.
pub fn set_content_height(win: Id, w: f64, h: f64) {
    unsafe {
        let frame = objc::msg0_rect(win, sel("frame"));
        let content: NSRect = objc::msg1_rect(win, sel("contentRectForFrameRect:"), frame);
        let top = content.origin.y + content.size.height;
        let new_content = NSRect::new(content.origin.x, top - h, w, h);
        let new_frame: NSRect = objc::msg1_rect(win, sel("frameRectForContentRect:"), new_content);
        msg2::<(), NSRect, Bool>(win, sel("setFrame:display:"), new_frame, YES);
        let v: Id = msg0(win, sel("contentView"));
        msg1::<(), NSSize>(v, sel("setFrameSize:"), NSSize { width: w, height: h });
    }
}

/// Activates the app and shows the window in front.
pub fn bring_to_front(win: Id) {
    unsafe {
        let app: Id = msg0(class("NSApplication"), sel("sharedApplication"));
        msg1::<(), Bool>(app, sel("activateIgnoringOtherApps:"), YES);
        msg1::<(), Id>(win, sel("makeKeyAndOrderFront:"), NIL);
        msg0::<()>(win, sel("orderFrontRegardless"));
    }
}

pub fn is_visible(win: Id) -> bool {
    !win.is_null() && unsafe { msg0::<Bool>(win, sel("isVisible")) } != NO
}

/// "NSAppearanceNameAqua" or "NSAppearanceNameDarkAqua" (previews).
pub fn set_appearance(win: Id, dark: bool) {
    unsafe {
        let name = if dark { "NSAppearanceNameDarkAqua" } else { "NSAppearanceNameAqua" };
        let a: Id = msg1(class("NSAppearance"), sel("appearanceNamed:"), nsstring(name));
        msg1::<(), Id>(win, sel("setAppearance:"), a);
    }
}

// ---------------------------------------------------------------- controls

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Secondary,
    Accent,
}

/// Label style: point size, bold, colour.
#[derive(Clone, Copy)]
pub struct Style(pub f64, pub bool, pub Tone);

/// A wrapping, non-selectable label at (x, y) with width `w`, added to
/// `parent`. Returns its height.
pub fn label(parent: Id, text: &str, x: f64, y: f64, w: f64, style: Style) -> f64 {
    label_opts(parent, text, x, y, w, style, false)
}

/// Like `label`, but the user can select and copy the text.
pub fn selectable_label(parent: Id, text: &str, x: f64, y: f64, w: f64, style: Style) -> f64 {
    label_opts(parent, text, x, y, w, style, true)
}

fn label_opts(parent: Id, text: &str, x: f64, y: f64, w: f64, style: Style, selectable: bool) -> f64 {
    let Style(size, bold, tone) = style;
    unsafe {
        let tf: Id = msg1(class("NSTextField"), sel("wrappingLabelWithString:"), nsstring(text));
        msg1::<(), Bool>(tf, sel("setSelectable:"), if selectable { YES } else { NO });
        msg1::<(), Id>(tf, sel("setFont:"), system_font(size, bold));
        let c = match tone {
            Tone::Primary => color("labelColor"),
            Tone::Secondary => color("secondaryLabelColor"),
            Tone::Accent => color("systemOrangeColor"),
        };
        msg1::<(), Id>(tf, sel("setTextColor:"), c);
        msg1::<(), f64>(tf, sel("setPreferredMaxLayoutWidth:"), w);
        let cell: Id = msg0(tf, sel("cell"));
        let sz: NSSize = msg1(cell, sel("cellSizeForBounds:"), NSRect::new(0.0, 0.0, w, 10_000.0));
        let h = sz.height.ceil();
        msg1::<(), NSRect>(tf, sel("setFrame:"), NSRect::new(x, y, w, h));
        msg1::<(), Id>(parent, sel("addSubview:"), tf);
        h
    }
}

/// A push button sized to its title. `target` from `objc::action_target`.
/// Returns the button (owned by `parent`).
pub fn button(parent: Id, title: &str, target: Id, default: bool) -> Id {
    unsafe {
        let b: Id = msg3(class("NSButton"), sel("buttonWithTitle:target:action:"), nsstring(title), target, objc::action_sel());
        if default {
            msg1::<(), Id>(b, sel("setKeyEquivalent:"), nsstring("\r"));
        }
        msg0::<()>(b, sel("sizeToFit"));
        msg1::<(), Id>(parent, sel("addSubview:"), b);
        b
    }
}

pub fn button_size(b: Id) -> NSSize {
    unsafe { objc::msg0_rect(b, sel("frame")).size }
}

/// Binds Escape to a button (Close / Later).
pub fn set_escape(b: Id) {
    unsafe { msg1::<(), Id>(b, sel("setKeyEquivalent:"), nsstring("\u{1b}")) }
}

pub fn set_frame(view: Id, r: NSRect) {
    unsafe { msg1::<(), NSRect>(view, sel("setFrame:"), r) }
}

/// A horizontal separator line.
pub fn separator(parent: Id, x: f64, y: f64, w: f64) -> f64 {
    unsafe {
        let b: Id = msg0(class("NSBox"), sel("alloc"));
        let b: Id = msg1(b, sel("initWithFrame:"), NSRect::new(x, y, w, 1.0));
        // NSBoxSeparator = 2.
        msg1::<(), NSUInteger>(b, sel("setBoxType:"), 2);
        msg1::<(), Id>(parent, sel("addSubview:"), b);
        objc::release(b);
    }
    1.0
}

/// An image view showing `image` at its point size.
pub fn image_view(parent: Id, image: Id, x: f64, y: f64) -> NSSize {
    unsafe {
        let sz: NSSize = msg0(image, sel("size"));
        let v: Id = msg1(class("NSImageView"), sel("imageViewWithImage:"), image);
        msg1::<(), NSRect>(v, sel("setFrame:"), NSRect::new(x, y, sz.width, sz.height));
        msg1::<(), Id>(parent, sel("addSubview:"), v);
        sz
    }
}

/// Opens a URL with the default app (a web page, or System Settings for
/// x-apple.systempreferences: URLs).
pub fn open_url(url: &str) -> bool {
    objc::autoreleasepool(|| unsafe {
        let u: Id = msg1(class("NSURL"), sel("URLWithString:"), nsstring(url));
        if u.is_null() {
            return false;
        }
        let ws: Id = msg0(class("NSWorkspace"), sel("sharedWorkspace"));
        msg1::<Bool, Id>(ws, sel("openURL:"), u) != NO
    })
}

/// A modal NSAlert with one OK button. Never call inside `state::with`.
pub fn alert(title: &str, text: &str) {
    objc::autoreleasepool(|| unsafe {
        let a: Id = objc::new_object("NSAlert");
        msg1::<(), Id>(a, sel("setMessageText:"), nsstring(title));
        msg1::<(), Id>(a, sel("setInformativeText:"), nsstring(text));
        msg1::<Id, Id>(a, sel("addButtonWithTitle:"), nsstring("OK"));
        let app: Id = msg0(class("NSApplication"), sel("sharedApplication"));
        msg1::<(), Bool>(app, sel("activateIgnoringOtherApps:"), YES);
        msg0::<NSInteger>(a, sel("runModal"));
        objc::release(a);
    });
}
