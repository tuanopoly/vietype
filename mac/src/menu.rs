// The menu-bar item (NSStatusItem) and its menu. Same choices and wording
// as the Windows tray menu (tray_app.rs show_context_menu), where they
// apply on macOS, plus status lines at the top that only show when
// something needs the user:
//
//   (no permission)  vietype chưa có quyền Trợ năng, chưa gõ được. Bấm để xem cách bật
//   (conflict)       Đang bật <Telex> của macOS, vietype tạm dừng. Bấm để chuyển sang ABC
//   (secure input)   <App> đang khóa bàn phím (Secure Input), vietype tạm dừng
//                    Đóng ô mật khẩu hoặc thoát <App> để gõ tiếp.
//   (update)         Có bản vietype mới: <ver>. Bấm để tải về
//
// The indicator is a template image drawn in code (`Icon`): VI (filled
// box, letters cut out) when Vietnamese is on, EN (outlined box) when off,
// and an outlined VI with a warning triangle while permission is missing.
//
// API for other streams (main thread; from another thread use
// app::run_on_main):
//   menu::set_update_available(version, url)   P4: a newer release exists
//   menu::clear_update_available()             P4
//   menu::update_available() -> Option<(String, String)>
//   menu::set_secure_input_app(Some(name)|None) P2: the app holding secure input
// The secure-input lines show while state.flags.secure_input_pid is set
// (P2, apps.rs: another app has held Secure Input for 3 s while no password
// field has focus, so vietype sees no keys); the name comes from
// set_secure_input_app (app.rs passes state.secure_input_app; None: "Một
// ứng dụng"). A password field with focus is Secure Input doing its job:
// no line then.
//
// One Objective-C object (VietypeMenuController) is the menu's delegate
// (menuNeedsUpdate: refreshes before the menu opens) and the target of every
// item (menuAction:, the tag is the Cmd). The icon follows the state through
// a state listener.
#![allow(dead_code)]

use std::cell::RefCell;

use vietype::engine::InputMethod;
use vietype::features::{FlipKeyMode, ToggleHotkey};

use crate::objc::{self, class, msg0, msg1, msg2, msg3, nsstring, sel, Bool, ClassDecl, Id, Imp, NSInteger, NSPoint, NSRect, NSSize, Sel, NIL, NO, YES};
use crate::state::{self, AppState, Changes};
use crate::{about, app, english_words_window, login_item, onboarding, shortcuts_window, ui, update};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(isize)]
pub enum Cmd {
    Problem = 1,
    On,
    Telex,
    Vni,
    NewStyle,
    AutoDetect,
    /// Submenu "Phím đổi chữ vừa gõ": FlipShift, FlipCtrl, FlipOff.
    FlipMenu,
    PerApp,
    Shortcuts,
    EditShortcuts,
    StartAtLogin,
    UpdateCheck,
    About,
    Quit,
    SecureStuck,
    SecureHint,
    UpdateAvailable,
    /// Submenu "Phím bật/tắt": HotkeyCtrlShift, HotkeyAltZ.
    HotkeyMenu,
    HotkeyCtrlShift,
    HotkeyAltZ,
    FlipShift,
    FlipCtrl,
    FlipOff,
    ShortcutsInEnglish,
    EnglishWords,
    ConflictSource,
}

pub const ALL: [Cmd; 26] = [
    Cmd::Problem,
    Cmd::ConflictSource,
    Cmd::On,
    Cmd::Telex,
    Cmd::Vni,
    Cmd::NewStyle,
    Cmd::AutoDetect,
    Cmd::FlipMenu,
    Cmd::PerApp,
    Cmd::Shortcuts,
    Cmd::EditShortcuts,
    Cmd::StartAtLogin,
    Cmd::UpdateCheck,
    Cmd::About,
    Cmd::Quit,
    Cmd::SecureStuck,
    Cmd::SecureHint,
    Cmd::UpdateAvailable,
    Cmd::HotkeyMenu,
    Cmd::HotkeyCtrlShift,
    Cmd::HotkeyAltZ,
    Cmd::FlipShift,
    Cmd::FlipCtrl,
    Cmd::FlipOff,
    Cmd::ShortcutsInEnglish,
    Cmd::EnglishWords,
];

/// Menu groups, top to bottom, separated by lines. The first group holds
/// the status lines; its separator hides when none of them shows.
pub const GROUPS: [&[Cmd]; 6] = [
    &[Cmd::Problem, Cmd::ConflictSource, Cmd::SecureStuck, Cmd::SecureHint, Cmd::UpdateAvailable],
    &[Cmd::On, Cmd::HotkeyMenu],
    &[Cmd::Telex, Cmd::Vni],
    &[
        Cmd::NewStyle,
        Cmd::AutoDetect,
        Cmd::EnglishWords,
        Cmd::FlipMenu,
        Cmd::PerApp,
        Cmd::Shortcuts,
        Cmd::ShortcutsInEnglish,
        Cmd::EditShortcuts,
    ],
    &[Cmd::StartAtLogin, Cmd::UpdateCheck],
    &[Cmd::About, Cmd::Quit],
];

/// The items of a submenu line (radio choices); empty for other lines.
pub fn submenu(cmd: Cmd) -> &'static [Cmd] {
    match cmd {
        Cmd::HotkeyMenu => &[Cmd::HotkeyCtrlShift, Cmd::HotkeyAltZ],
        Cmd::FlipMenu => &[Cmd::FlipShift, Cmd::FlipCtrl, Cmd::FlipOff],
        _ => &[],
    }
}

/// Things the menu shows that are not in AppState.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    /// The app holding secure input (P2), if known.
    pub secure_app: Option<String>,
    /// A newer release: (version, download page URL) (P4).
    pub update: Option<(String, String)>,
    /// Opens at login (login_item::is_enabled, read when the menu opens).
    pub login_on: bool,
}

/// One menu line, from the state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub title: String,
    pub visible: bool,
    pub enabled: bool,
    pub checked: bool,
}

impl Cmd {
    pub fn from_tag(t: NSInteger) -> Option<Cmd> {
        ALL.iter().copied().find(|c| *c as NSInteger == t)
    }

    /// The fixed Windows menu text, adapted to macOS where it names
    /// Windows. Status lines with a name in them: see `line`.
    pub fn title(self) -> &'static str {
        match self {
            Cmd::Problem => "vietype chưa có quyền Trợ năng, chưa gõ được. Bấm để xem cách bật",
            Cmd::On => "Bật tiếng Việt (Control+Shift)",
            Cmd::HotkeyMenu => "Phím bật/tắt",
            Cmd::HotkeyCtrlShift => "Control+Shift",
            Cmd::HotkeyAltZ => "Option+Z",
            Cmd::FlipMenu => "Phím đổi chữ vừa gõ",
            Cmd::FlipShift => "Shift hai lần",
            Cmd::FlipCtrl => "Control hai lần",
            Cmd::FlipOff => "Tắt",
            Cmd::ShortcutsInEnglish => "Gõ tắt cả khi tắt tiếng Việt",
            Cmd::EnglishWords => "Từ luôn giữ tiếng Anh…",
            Cmd::Telex => "Telex",
            Cmd::Vni => "VNI",
            Cmd::NewStyle => "Đặt dấu kiểu mới (oà, uý)",
            Cmd::AutoDetect => "Tự nhận tiếng Anh và tiếng Việt",
            Cmd::PerApp => "Nhớ bật/tắt theo từng ứng dụng",
            Cmd::Shortcuts => "Gõ tắt",
            Cmd::EditShortcuts => "Sửa gõ tắt...",
            Cmd::StartAtLogin => "Khởi động cùng macOS",
            Cmd::UpdateCheck => "Tự kiểm tra bản mới",
            Cmd::About => "Giới thiệu",
            Cmd::Quit => "Thoát",
            Cmd::SecureStuck => "Một ứng dụng đang khóa bàn phím (Secure Input), vietype tạm dừng",
            Cmd::SecureHint => "Đóng ô mật khẩu hoặc thoát ứng dụng đó để gõ tiếp.",
            Cmd::UpdateAvailable => "Có bản vietype mới. Bấm để tải về",
            Cmd::ConflictSource => "Đang bật bộ gõ Tiếng Việt của macOS, vietype tạm dừng. Bấm để chuyển sang ABC",
        }
    }

    pub fn is_status_line(self) -> bool {
        matches!(self, Cmd::Problem | Cmd::ConflictSource | Cmd::SecureStuck | Cmd::SecureHint | Cmd::UpdateAvailable)
    }
}

/// What a menu line shows for this state.
pub fn line(cmd: Cmd, s: &AppState, x: &Extra) -> Line {
    let mut l = Line { title: cmd.title().to_string(), visible: true, enabled: true, checked: false };
    let secure = s.flags.secure_input_pid != 0 && !s.flags.no_permission;
    match cmd {
        Cmd::Problem => l.visible = s.flags.no_permission,
        Cmd::ConflictSource => {
            l.visible = s.flags.conflict_source && !s.flags.no_permission;
            if let Some(name) = s.conflict_source_name.as_deref().filter(|n| !n.trim().is_empty()) {
                l.title = format!("Đang bật {} của macOS, vietype tạm dừng. Bấm để chuyển sang ABC", name.trim());
            }
        }
        Cmd::SecureStuck => {
            l.visible = secure;
            l.enabled = false;
            if let Some(app) = x.secure_app.as_deref().filter(|a| !a.trim().is_empty()) {
                l.title = format!("{} đang khóa bàn phím (Secure Input), vietype tạm dừng", app.trim());
            }
        }
        Cmd::SecureHint => {
            l.visible = secure;
            l.enabled = false;
            if let Some(app) = x.secure_app.as_deref().filter(|a| !a.trim().is_empty()) {
                l.title = format!("Đóng ô mật khẩu hoặc thoát {} để gõ tiếp.", app.trim());
            }
        }
        Cmd::UpdateAvailable => match (&x.update, s.update_check) {
            (Some((v, _)), true) => l.title = format!("Có bản vietype mới: {}. Bấm để tải về", v),
            _ => l.visible = false,
        },
        Cmd::On => {
            l.checked = s.enabled;
            if s.toggle_hotkey == ToggleHotkey::AltZ {
                l.title = "Bật tiếng Việt (Option+Z)".to_string();
            }
        }
        Cmd::HotkeyCtrlShift => l.checked = s.toggle_hotkey == ToggleHotkey::CtrlShift,
        Cmd::HotkeyAltZ => l.checked = s.toggle_hotkey == ToggleHotkey::AltZ,
        Cmd::FlipShift => l.checked = s.flip_key_mode == FlipKeyMode::DoubleShift,
        Cmd::FlipCtrl => l.checked = s.flip_key_mode == FlipKeyMode::DoubleCtrl,
        Cmd::FlipOff => l.checked = s.flip_key_mode == FlipKeyMode::Off,
        Cmd::ShortcutsInEnglish => {
            l.checked = s.shortcuts_in_english;
            l.enabled = s.shortcuts_enabled;
        }
        Cmd::Telex => l.checked = s.method == InputMethod::Telex,
        Cmd::Vni => l.checked = s.method == InputMethod::Vni,
        Cmd::NewStyle => l.checked = s.new_style,
        Cmd::AutoDetect => l.checked = s.auto_detect,
        Cmd::PerApp => l.checked = s.per_app,
        Cmd::Shortcuts => l.checked = s.shortcuts_enabled,
        Cmd::StartAtLogin => l.checked = x.login_on,
        Cmd::UpdateCheck => l.checked = s.update_check,
        Cmd::EditShortcuts | Cmd::EnglishWords | Cmd::HotkeyMenu | Cmd::FlipMenu | Cmd::About | Cmd::Quit => {}
    }
    l
}

/// True if any status line shows (its separator shows with it).
pub fn any_status_line(s: &AppState, x: &Extra) -> bool {
    GROUPS[0].iter().any(|&c| line(c, s, x).visible)
}

// ---------------------------------------------------------------- indicator

/// The menu-bar indicator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// Vietnamese on: filled box, "VI" cut out.
    Vi,
    /// Vietnamese off: outlined box, "EN".
    En,
    /// No permission: outlined box, "VI", warning triangle.
    NoPermission,
}

impl Icon {
    pub const ALL: [Icon; 3] = [Icon::Vi, Icon::En, Icon::NoPermission];

    pub fn name(self) -> &'static str {
        match self {
            Icon::Vi => "vi",
            Icon::En => "en",
            Icon::NoPermission => "no-permission",
        }
    }

    /// Size in points.
    pub fn size(self) -> (f64, f64) {
        match self {
            Icon::NoPermission => (38.0, 16.0),
            _ => (24.0, 16.0),
        }
    }

    /// The text shown instead when no image can be made, and the
    /// accessibility description.
    pub fn text(self) -> &'static str {
        match self {
            Icon::Vi => "VI",
            Icon::En => "EN",
            Icon::NoPermission => "VI!",
        }
    }
}

pub fn icon_for(s: &AppState) -> Icon {
    match (s.flags.no_permission, s.enabled) {
        (true, _) => Icon::NoPermission,
        (false, true) => Icon::Vi,
        (false, false) => Icon::En,
    }
}

/// Status-item text: what the icon says (fallback title, tests, live checks).
pub fn title_for(s: &AppState) -> &'static str {
    icon_for(s).text()
}

/// Tooltip, from the Windows tray tooltip.
pub fn tooltip_for(s: &AppState, x: &Extra) -> String {
    let mut t = if s.flags.no_permission {
        "vietype: chưa có quyền Trợ năng, chưa gõ được".to_string()
    } else if s.flags.conflict_source {
        match s.conflict_source_name.as_deref().filter(|n| !n.trim().is_empty()) {
            Some(n) => format!("vietype: tạm dừng, đang bật {} của macOS", n.trim()),
            None => "vietype: tạm dừng, đang bật bộ gõ Tiếng Việt của macOS".to_string(),
        }
    } else if s.flags.secure_input_pid != 0 {
        match x.secure_app.as_deref().filter(|a| !a.trim().is_empty()) {
            Some(a) => format!("vietype: tạm dừng, {} đang khóa bàn phím (Secure Input)", a.trim()),
            None => "vietype: tạm dừng, một ứng dụng đang khóa bàn phím (Secure Input)".to_string(),
        }
    } else if !s.enabled {
        "vietype: tắt (tiếng Anh)".to_string()
    } else if s.method == InputMethod::Telex {
        "vietype: tiếng Việt, Telex".to_string()
    } else {
        "vietype: tiếng Việt, VNI".to_string()
    };
    if s.flags.tables_failed {
        t.push_str(" (thiếu bảng từ)");
    }
    if let (Some((v, _)), true) = (&x.update, s.update_check) {
        t.push_str(&format!(" (có bản mới {})", v));
    }
    t
}

/// Draws `icon` in the current AppKit context (points, origin bottom
/// left) in `color`. `cg` is the CGContext, for cutting letters out.
fn draw_icon(icon: Icon, color: Id, cg: *mut std::ffi::c_void) {
    unsafe {
        msg0::<()>(color, sel("set"));
        let filled = icon == Icon::Vi;
        // Outer edge 1..23 x 1..15 for both styles; the stroke sits on
        // half points so it is crisp at 1x.
        let path: Id = if filled {
            msg3(class("NSBezierPath"), sel("bezierPathWithRoundedRect:xRadius:yRadius:"), NSRect::new(1.0, 1.0, 22.0, 14.0), 3.5f64, 3.5f64)
        } else {
            msg3(class("NSBezierPath"), sel("bezierPathWithRoundedRect:xRadius:yRadius:"), NSRect::new(1.5, 1.5, 21.0, 13.0), 3.0f64, 3.0f64)
        };
        if filled {
            msg0::<()>(path, sel("fill"));
        } else {
            msg1::<(), f64>(path, sel("setLineWidth:"), 1.0);
            msg0::<()>(path, sel("stroke"));
        }
        let text = if icon == Icon::En { "EN" } else { "VI" };
        let font: Id = msg2(class("NSFont"), sel("systemFontOfSize:weight:"), 10.0f64, 0.4f64);
        draw_centered(text, font, color, NSRect::new(1.0, 1.0, 22.0, 14.0), cg, filled);
        if icon == Icon::NoPermission {
            // Warning triangle right of the box, "!" cut out.
            let t: Id = msg0(class("NSBezierPath"), sel("bezierPath"));
            msg1::<(), NSPoint>(t, sel("moveToPoint:"), NSPoint { x: 25.0, y: 1.5 });
            msg1::<(), NSPoint>(t, sel("lineToPoint:"), NSPoint { x: 37.0, y: 1.5 });
            msg1::<(), NSPoint>(t, sel("lineToPoint:"), NSPoint { x: 31.0, y: 13.5 });
            msg0::<()>(t, sel("closePath"));
            msg1::<(), isize>(t, sel("setLineJoinStyle:"), 1); // round
            msg1::<(), f64>(t, sel("setLineWidth:"), 1.5);
            msg0::<()>(t, sel("fill"));
            msg0::<()>(t, sel("stroke"));
            ui::set_blend(cg, ui::kCGBlendModeDestinationOut);
            let bar: Id = msg3(class("NSBezierPath"), sel("bezierPathWithRoundedRect:xRadius:yRadius:"), NSRect::new(30.25, 5.5, 1.5, 5.0), 0.75f64, 0.75f64);
            msg0::<()>(bar, sel("fill"));
            let dot: Id = msg1(class("NSBezierPath"), sel("bezierPathWithOvalInRect:"), NSRect::new(30.2, 2.7, 1.6, 1.6));
            msg0::<()>(dot, sel("fill"));
            ui::set_blend(cg, ui::kCGBlendModeNormal);
        }
    }
}

/// Draws `text` with its capitals centred in `r`; `cut` cuts it out of
/// what is already drawn instead of painting it.
unsafe fn draw_centered(text: &str, font: Id, color: Id, r: NSRect, cg: *mut std::ffi::c_void, cut: bool) {
    let s = ui::attributed(text, font, color);
    let sz: NSSize = msg0(s, sel("size"));
    let cap: f64 = msg0(font, sel("capHeight"));
    let desc: f64 = msg0(font, sel("descender")); // negative
    let x = r.origin.x + (r.size.width - sz.width) / 2.0;
    let baseline = r.origin.y + (r.size.height - cap) / 2.0;
    let y = baseline + desc;
    if cut {
        ui::set_blend(cg, ui::kCGBlendModeDestinationOut);
    }
    msg1::<(), NSPoint>(s, sel("drawAtPoint:"), NSPoint { x, y });
    if cut {
        ui::set_blend(cg, ui::kCGBlendModeNormal);
    }
}

/// A CGImage (+1) of the icon at `scale`, in `color`.
fn icon_bitmap(icon: Icon, scale: f64, color: Id) -> *mut std::ffi::c_void {
    let (w, h) = icon.size();
    ui::draw_bitmap(w, h, scale, |cg| draw_icon(icon, color, cg))
}

/// The template NSImage (+1) for the status item, with 1x and 2x bitmaps.
pub fn icon_image(icon: Icon) -> Id {
    let (w, h) = icon.size();
    unsafe {
        let img: Id = msg0(class("NSImage"), sel("alloc"));
        let img: Id = msg1(img, sel("initWithSize:"), NSSize { width: w, height: h });
        for scale in [1.0, 2.0] {
            let cg = icon_bitmap(icon, scale, ui::rgb(0.0, 0.0, 0.0, 1.0));
            if cg.is_null() {
                continue;
            }
            let rep = ui::rep_for_image(cg, w, h);
            ui::release_image(cg);
            if !rep.is_null() {
                msg1::<(), Id>(img, sel("addRepresentation:"), rep);
                objc::release(rep);
            }
        }
        msg1::<(), Bool>(img, sel("setTemplate:"), YES);
        msg1::<(), Id>(img, sel("setAccessibilityDescription:"), nsstring(icon.text()));
        img
    }
}

/// An image of the icon in a colour, not a template (onboarding, About).
pub fn icon_image_colored(icon: Icon, color: Id) -> Id {
    let (w, h) = icon.size();
    unsafe {
        let img: Id = msg0(class("NSImage"), sel("alloc"));
        let img: Id = msg1(img, sel("initWithSize:"), NSSize { width: w, height: h });
        for scale in [1.0, 2.0] {
            let cg = icon_bitmap(icon, scale, color);
            if cg.is_null() {
                continue;
            }
            let rep = ui::rep_for_image(cg, w, h);
            ui::release_image(cg);
            if !rep.is_null() {
                msg1::<(), Id>(img, sel("addRepresentation:"), rep);
                objc::release(rep);
            }
        }
        objc::autorelease(img)
    }
}

// ---------------------------------------------------------------- commands

/// What a menu command does to the state. False: not a state command.
pub fn apply(cmd: Cmd, s: &mut AppState) -> bool {
    match cmd {
        Cmd::On => s.toggle(),
        Cmd::Telex => s.method = InputMethod::Telex,
        Cmd::Vni => s.method = InputMethod::Vni,
        Cmd::NewStyle => s.new_style = !s.new_style,
        Cmd::AutoDetect => s.auto_detect = !s.auto_detect,
        Cmd::HotkeyCtrlShift => s.toggle_hotkey = ToggleHotkey::CtrlShift,
        Cmd::HotkeyAltZ => s.toggle_hotkey = ToggleHotkey::AltZ,
        Cmd::FlipShift => s.flip_key_mode = FlipKeyMode::DoubleShift,
        Cmd::FlipCtrl => s.flip_key_mode = FlipKeyMode::DoubleCtrl,
        Cmd::FlipOff => s.flip_key_mode = FlipKeyMode::Off,
        Cmd::ShortcutsInEnglish => s.shortcuts_in_english = !s.shortcuts_in_english,
        Cmd::PerApp => s.per_app = !s.per_app,
        Cmd::Shortcuts => s.shortcuts_enabled = !s.shortcuts_enabled,
        Cmd::UpdateCheck => s.update_check = !s.update_check,
        _ => return false,
    }
    true
}

fn run_command(cmd: Cmd) {
    let mut is_state = false;
    state::update(|s| is_state = apply(cmd, s));
    if is_state {
        if cmd == Cmd::On && state::with(|s| s.enabled) {
            app::switch_away_from_vietnamese_im();
        }
        if cmd == Cmd::UpdateCheck {
            if state::with(|s| s.update_check) {
                update::check_in_background();
            } else {
                update::cancel();
            }
        }
        return;
    }
    match cmd {
        Cmd::Problem => onboarding::show(),
        Cmd::ConflictSource => app::switch_away_from_vietnamese_im(),
        Cmd::EditShortcuts => shortcuts_window::open(),
        Cmd::EnglishWords => english_words_window::open(),
        Cmd::StartAtLogin => {
            let on = !login_item::is_enabled();
            let result = login_item::set_enabled(on);
            // The check mark follows what macOS says, not what was asked.
            EXTRA.with(|e| e.borrow_mut().login_on = login_item::is_enabled());
            refresh();
            if let Err(e) = result {
                eprintln!("vietype: start at login: {}", e);
                ui::alert(LOGIN_ERROR_TITLE, &e);
            }
        }
        Cmd::UpdateAvailable => {
            if let Some((_, url)) = update_available() {
                ui::open_url(&url);
            }
        }
        Cmd::About => about::show(),
        Cmd::Quit => app::quit(),
        _ => {}
    }
}

/// Alert title when "Khởi động cùng macOS" cannot be changed; the text is
/// login_item's message.
pub const LOGIN_ERROR_TITLE: &str = "Không đổi được Khởi động cùng macOS.\nCould not change Start at login.";

// ---------------------------------------------------------------- AppKit

struct Menu {
    status_item: Id,
    menu: Id,
    items: Vec<(Cmd, Id)>,
    /// The separator under the status lines.
    status_sep: Id,
    /// Template images by Icon::ALL index (+1, kept for the app's life).
    images: Vec<Id>,
    shown: Option<Icon>,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static EXTRA: RefCell<Extra> = RefCell::new(Extra::default());
}

/// P4: a newer release exists. Shows a menu line (while "Tự kiểm tra bản
/// mới" is on) that opens `url`, and a note in the tooltip and About.
pub fn set_update_available(version: &str, url: &str) {
    EXTRA.with(|e| e.borrow_mut().update = Some((version.to_string(), url.to_string())));
    refresh();
}

/// P4: no newer release (or the user updated).
pub fn clear_update_available() {
    EXTRA.with(|e| e.borrow_mut().update = None);
    refresh();
}

/// The newer release set by P4: (version, URL).
pub fn update_available() -> Option<(String, String)> {
    EXTRA.with(|e| e.borrow().update.clone())
}

/// P2: the name of the app holding secure input (shown while
/// flags.secure_input_pid is set), or None when unknown or released.
/// app.rs calls it from a FLAGS listener with state.secure_input_app.
pub fn set_secure_input_app(name: Option<&str>) {
    EXTRA.with(|e| e.borrow_mut().secure_app = name.map(|n| n.to_string()));
    refresh();
}

/// The name set by `set_secure_input_app`.
pub fn secure_input_app() -> Option<String> {
    EXTRA.with(|e| e.borrow().secure_app.clone())
}

extern "C" fn menu_action(_this: Id, _cmd: Sel, sender: Id) {
    let _ = std::panic::catch_unwind(|| {
        let tag: NSInteger = unsafe { msg0(sender, sel("tag")) };
        if let Some(c) = Cmd::from_tag(tag) {
            // After the menu closed and this callback returned: a command may
            // open a window or quit.
            app::defer(move || run_command(c));
        }
    });
}

extern "C" fn menu_needs_update(_this: Id, _cmd: Sel, _menu: Id) {
    let _ = std::panic::catch_unwind(|| {
        EXTRA.with(|e| e.borrow_mut().login_on = login_item::is_enabled());
        refresh();
    });
}

fn controller() -> Id {
    let name = "VietypeMenuController";
    let mut cls = class(name);
    if cls.is_null() {
        let mut d = ClassDecl::new(name, "NSObject").expect("VietypeMenuController class");
        d.add_protocol("NSMenuDelegate");
        d.add_method("menuAction:", menu_action as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
        d.add_method("menuNeedsUpdate:", menu_needs_update as extern "C" fn(Id, Sel, Id) as Imp, "v@:@");
        cls = d.register();
    }
    unsafe {
        let o: Id = msg0(cls, sel("alloc"));
        msg0(o, sel("init"))
    }
}

unsafe fn add_item(menu: Id, target: Id, cmd: Cmd, key: &str) -> Id {
    let item: Id = msg0(class("NSMenuItem"), sel("alloc"));
    let item: Id = msg3(item, sel("initWithTitle:action:keyEquivalent:"), nsstring(cmd.title()), sel("menuAction:"), nsstring(key));
    msg1::<(), Id>(item, sel("setTarget:"), target);
    msg1::<(), NSInteger>(item, sel("setTag:"), cmd as NSInteger);
    msg1::<(), Id>(menu, sel("addItem:"), item);
    item // the menu retains it; our +1 is kept with the menu for its life
}

unsafe fn add_separator(menu: Id) -> Id {
    let sep: Id = msg0(class("NSMenuItem"), sel("separatorItem"));
    msg1::<(), Id>(menu, sel("addItem:"), sep);
    sep
}

/// Creates the status item and its menu (main thread, after NSApplication).
pub fn install() {
    if MENU.with(|m| m.borrow().is_some()) {
        return;
    }
    EXTRA.with(|e| e.borrow_mut().login_on = login_item::is_enabled());
    unsafe {
        let bar: Id = msg0(class("NSStatusBar"), sel("systemStatusBar"));
        // NSVariableStatusItemLength = -1.
        let item: Id = msg1(bar, sel("statusItemWithLength:"), -1.0f64);
        let item = objc::retain(item);
        let target = controller();
        let menu: Id = msg1(msg0::<Id>(class("NSMenu"), sel("alloc")), sel("initWithTitle:"), nsstring("vietype"));
        msg1::<(), Bool>(menu, sel("setAutoenablesItems:"), NO);
        msg1::<(), Id>(menu, sel("setDelegate:"), target);
        let mut items = Vec::new();
        let mut status_sep = NIL;
        for (i, g) in GROUPS.iter().enumerate() {
            if i > 0 {
                let sep = add_separator(menu);
                if i == 1 {
                    status_sep = sep;
                }
            }
            for &c in g.iter() {
                let key = if c == Cmd::Quit { "q" } else { "" };
                let item = add_item(menu, target, c, key);
                items.push((c, item));
                let children = submenu(c);
                if !children.is_empty() {
                    let sub: Id = msg1(msg0::<Id>(class("NSMenu"), sel("alloc")), sel("initWithTitle:"), nsstring(c.title()));
                    msg1::<(), Bool>(sub, sel("setAutoenablesItems:"), NO);
                    for &k in children {
                        items.push((k, add_item(sub, target, k, "")));
                    }
                    msg1::<(), Id>(item, sel("setSubmenu:"), sub);
                    objc::release(sub); // the item keeps it
                }
            }
        }
        msg1::<(), Id>(item, sel("setMenu:"), menu);
        let images: Vec<Id> = Icon::ALL.iter().map(|&i| icon_image(i)).collect();
        MENU.with(|m| *m.borrow_mut() = Some(Menu { status_item: item, menu, items, status_sep, images, shown: None }));
    }
    state::subscribe(|_, ch| {
        if ch.has(Changes::ENABLED | Changes::METHOD | Changes::OPTIONS | Changes::FLAGS) {
            refresh();
        }
    });
    refresh();
}

/// Updates the icon, tooltip, status lines and check marks from the state.
pub fn refresh() {
    if !state::is_ready() {
        return;
    }
    let s = state::get();
    let x = EXTRA.with(|e| e.borrow().clone());
    MENU.with(|m| {
        let mut m = m.borrow_mut();
        let Some(m) = m.as_mut() else { return };
        objc::autoreleasepool(|| unsafe {
            let button: Id = msg0(m.status_item, sel("button"));
            let icon = icon_for(&s);
            if !button.is_null() {
                if m.shown != Some(icon) {
                    let idx = Icon::ALL.iter().position(|&i| i == icon).unwrap_or(0);
                    let img = m.images.get(idx).copied().unwrap_or(NIL);
                    if img.is_null() {
                        msg1::<(), Id>(button, sel("setTitle:"), nsstring(icon.text()));
                    } else {
                        msg1::<(), Id>(button, sel("setImage:"), img);
                        msg1::<(), Id>(button, sel("setTitle:"), nsstring(""));
                    }
                    m.shown = Some(icon);
                }
                msg1::<(), Id>(button, sel("setToolTip:"), nsstring(&tooltip_for(&s, &x)));
                let label = format!("vietype {}", icon.text());
                msg1::<(), Id>(button, sel("setAccessibilityLabel:"), nsstring(&label));
            }
            for &(c, item) in &m.items {
                let l = line(c, &s, &x);
                msg1::<(), Id>(item, sel("setTitle:"), nsstring(&l.title));
                msg1::<(), Bool>(item, sel("setHidden:"), if l.visible { NO } else { YES });
                msg1::<(), Bool>(item, sel("setEnabled:"), if l.enabled { YES } else { NO });
                msg1::<(), NSInteger>(item, sel("setState:"), l.checked as NSInteger);
            }
            if !m.status_sep.is_null() {
                let show = any_status_line(&s, &x);
                msg1::<(), Bool>(m.status_sep, sel("setHidden:"), if show { NO } else { YES });
            }
        });
    });
}

/// The status item. NIL before `install`.
pub fn status_item() -> Id {
    MENU.with(|m| m.borrow().as_ref().map_or(NIL, |m| m.status_item))
}

// ---------------------------------------------------------------- previews

/// Writes PNG previews of the indicator into `dir`: each icon as its
/// template mask (2x), and a light and a dark menu-bar strip at 1x and 2x.
pub fn write_icon_previews(dir: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for icon in Icon::ALL {
        let cg = icon_bitmap(icon, 4.0, ui::rgb(0.0, 0.0, 0.0, 1.0));
        let p = format!("{}/icon-{}@4x.png", dir, icon.name());
        let r = ui::write_image_png(cg, &p);
        ui::release_image(cg);
        r?;
        out.push(p);
    }
    for (dark, name) in [(false, "light"), (true, "dark")] {
        for scale in [1.0, 2.0] {
            let p = format!("{}/menubar-{}@{}x.png", dir, name, scale as u32);
            strip(dark, scale, &p)?;
            out.push(p);
        }
    }
    Ok(out)
}

/// A menu-bar strip: the three icons at real size, with captions.
fn strip(dark: bool, scale: f64, path: &str) -> Result<(), String> {
    let (w, h) = (260.0, 48.0);
    let (bg, fg, cap_bg) = if dark {
        (ui::rgb(0.16, 0.16, 0.17, 1.0), ui::rgb(1.0, 1.0, 1.0, 1.0), ui::rgb(0.11, 0.11, 0.12, 1.0))
    } else {
        (ui::rgb(0.93, 0.93, 0.94, 1.0), ui::rgb(0.0, 0.0, 0.0, 0.85), ui::rgb(1.0, 1.0, 1.0, 1.0))
    };
    let captions = ["Tiếng Việt", "Tiếng Anh", "Chưa có quyền"];
    let xs = [24.0, 104.0, 180.0];
    let img = ui::draw_bitmap(w, h, scale, |cg| unsafe {
        msg0::<()>(cap_bg, sel("set"));
        let r: Id = msg1(class("NSBezierPath"), sel("bezierPathWithRect:"), NSRect::new(0.0, 0.0, w, h));
        msg0::<()>(r, sel("fill"));
        // The bar: 24 points high at the top.
        msg0::<()>(bg, sel("set"));
        let r: Id = msg1(class("NSBezierPath"), sel("bezierPathWithRect:"), NSRect::new(0.0, h - 24.0, w, 24.0));
        msg0::<()>(r, sel("fill"));
        for (i, icon) in Icon::ALL.iter().enumerate() {
            let (iw, ih) = icon.size();
            let cgi = icon_bitmap(*icon, scale, fg);
            if cgi.is_null() {
                continue;
            }
            let rep = ui::rep_for_image(cgi, iw, ih);
            ui::release_image(cgi);
            let y = h - 24.0 + (24.0 - ih) / 2.0;
            // NSImage drawInRect: composites source-over (an image rep copies).
            let img: Id = msg1(msg0::<Id>(class("NSImage"), sel("alloc")), sel("initWithSize:"), NSSize { width: iw, height: ih });
            msg1::<(), Id>(img, sel("addRepresentation:"), rep);
            msg1::<(), NSRect>(img, sel("drawInRect:"), NSRect::new(xs[i], y, iw, ih));
            objc::release(img);
            objc::release(rep);
            let _ = cg;
            let font = ui::system_font(10.0, false);
            let s = ui::attributed(captions[i], font, fg);
            msg1::<(), NSPoint>(s, sel("drawAtPoint:"), NSPoint { x: xs[i] - 8.0, y: 5.0 });
        }
    });
    let r = ui::write_image_png(img, path);
    ui::release_image(img);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(s: &AppState, x: &Extra) -> Vec<String> {
        GROUPS.iter().flat_map(|g| g.iter()).map(|&c| line(c, s, x)).filter(|l| l.visible).map(|l| l.title).collect()
    }

    #[test]
    fn titles_and_tags() {
        for c in ALL {
            assert_eq!(Cmd::from_tag(c as NSInteger), Some(c));
            assert!(!c.title().is_empty());
        }
        assert_eq!(Cmd::from_tag(0), None);
        // Every command is in exactly one group or one submenu.
        let subs: Vec<Cmd> = GROUPS.iter().flat_map(|g| g.iter()).flat_map(|&c| submenu(c).iter().copied()).collect();
        for c in ALL {
            let n = GROUPS.iter().filter(|g| g.contains(&c)).count() + subs.iter().filter(|&&k| k == c).count();
            assert_eq!(n, 1, "{:?}", c);
            assert!(submenu(c).iter().all(|k| submenu(*k).is_empty()), "one level only");
        }
        assert_eq!(ALL.len(), GROUPS.iter().map(|g| g.len()).sum::<usize>() + subs.len());
    }

    #[test]
    fn default_menu_matches_windows() {
        let s = AppState::default();
        let x = Extra::default();
        assert_eq!(
            titles(&s, &x),
            [
                "Bật tiếng Việt (Control+Shift)",
                "Phím bật/tắt",
                "Telex",
                "VNI",
                "Đặt dấu kiểu mới (oà, uý)",
                "Tự nhận tiếng Anh và tiếng Việt",
                "Từ luôn giữ tiếng Anh…",
                "Phím đổi chữ vừa gõ",
                "Nhớ bật/tắt theo từng ứng dụng",
                "Gõ tắt",
                "Gõ tắt cả khi tắt tiếng Việt",
                "Sửa gõ tắt...",
                "Khởi động cùng macOS",
                "Tự kiểm tra bản mới",
                "Giới thiệu",
                "Thoát",
            ]
        );
        assert!(!any_status_line(&s, &x));
        // Windows defaults: on, Telex, auto, per-app, shortcuts, update,
        // Control+Shift toggles, two Shift taps flip.
        let checked: Vec<Cmd> = ALL.iter().copied().filter(|&c| line(c, &s, &x).checked).collect();
        assert_eq!(
            checked,
            [
                Cmd::On,
                Cmd::Telex,
                Cmd::AutoDetect,
                Cmd::PerApp,
                Cmd::Shortcuts,
                Cmd::UpdateCheck,
                Cmd::HotkeyCtrlShift,
                Cmd::FlipShift
            ]
        );
        let sub = |c: Cmd| submenu(c).iter().map(|&k| line(k, &s, &x).title).collect::<Vec<_>>();
        assert_eq!(sub(Cmd::HotkeyMenu), ["Control+Shift", "Option+Z"]);
        assert_eq!(sub(Cmd::FlipMenu), ["Shift hai lần", "Control hai lần", "Tắt"]);
    }

    #[test]
    fn commands_change_state_and_marks() {
        let mut s = AppState::default();
        let x = Extra::default();
        assert_eq!(title_for(&s), "VI");
        assert_eq!(icon_for(&s), Icon::Vi);
        assert!(apply(Cmd::On, &mut s));
        assert!(!s.enabled && !line(Cmd::On, &s, &x).checked);
        assert_eq!(icon_for(&s), Icon::En);
        assert_eq!(tooltip_for(&s, &x), "vietype: tắt (tiếng Anh)");
        assert!(apply(Cmd::Vni, &mut s));
        assert_eq!(s.method, InputMethod::Vni);
        assert!(line(Cmd::Vni, &s, &x).checked && !line(Cmd::Telex, &s, &x).checked);
        for (c, get) in [
            (Cmd::NewStyle, (|s: &AppState| s.new_style) as fn(&AppState) -> bool),
            (Cmd::AutoDetect, |s| s.auto_detect),
            (Cmd::ShortcutsInEnglish, |s| s.shortcuts_in_english),
            (Cmd::PerApp, |s| s.per_app),
            (Cmd::Shortcuts, |s| s.shortcuts_enabled),
            (Cmd::UpdateCheck, |s| s.update_check),
        ] {
            let before = get(&s);
            assert!(apply(c, &mut s));
            assert_eq!(get(&s), !before, "{:?}", c);
            assert_eq!(line(c, &s, &x).checked, !before, "{:?}", c);
        }
        for c in [
            Cmd::About,
            Cmd::Quit,
            Cmd::Problem,
            Cmd::ConflictSource,
            Cmd::EditShortcuts,
            Cmd::EnglishWords,
            Cmd::HotkeyMenu,
            Cmd::FlipMenu,
            Cmd::StartAtLogin,
            Cmd::UpdateAvailable,
        ] {
            assert!(!apply(c, &mut s), "{:?}", c);
        }
        let x = Extra { login_on: true, ..Extra::default() };
        assert!(line(Cmd::StartAtLogin, &s, &x).checked);
    }

    #[test]
    fn hotkey_and_flip_choices_are_radio_items() {
        let mut s = AppState::default();
        let x = Extra::default();
        assert!(apply(Cmd::HotkeyAltZ, &mut s));
        assert_eq!(s.toggle_hotkey, ToggleHotkey::AltZ);
        assert_eq!(line(Cmd::On, &s, &x).title, "Bật tiếng Việt (Option+Z)");
        assert!(line(Cmd::HotkeyAltZ, &s, &x).checked && !line(Cmd::HotkeyCtrlShift, &s, &x).checked);
        assert!(apply(Cmd::HotkeyCtrlShift, &mut s));
        assert_eq!(line(Cmd::On, &s, &x).title, "Bật tiếng Việt (Control+Shift)");
        for (c, m) in [
            (Cmd::FlipCtrl, FlipKeyMode::DoubleCtrl),
            (Cmd::FlipOff, FlipKeyMode::Off),
            (Cmd::FlipShift, FlipKeyMode::DoubleShift),
        ] {
            assert!(apply(c, &mut s));
            assert_eq!(s.flip_key_mode, m);
            let marks: Vec<bool> = submenu(Cmd::FlipMenu).iter().map(|&k| line(k, &s, &x).checked).collect();
            assert_eq!(marks.iter().filter(|&&b| b).count(), 1, "{:?}", c);
            assert!(line(c, &s, &x).checked);
        }
        // "Gõ tắt cả khi tắt tiếng Việt" needs shortcuts on.
        assert!(line(Cmd::ShortcutsInEnglish, &s, &x).enabled);
        s.shortcuts_enabled = false;
        assert!(!line(Cmd::ShortcutsInEnglish, &s, &x).enabled);
    }

    #[test]
    fn permission_line_and_icon() {
        let mut s = AppState::default();
        s.flags.no_permission = true;
        let x = Extra::default();
        assert_eq!(icon_for(&s), Icon::NoPermission);
        assert_eq!(title_for(&s), "VI!");
        s.enabled = false;
        assert_eq!(icon_for(&s), Icon::NoPermission, "the problem wins over EN");
        let l = line(Cmd::Problem, &s, &x);
        assert!(l.visible && l.enabled);
        assert!(any_status_line(&s, &x));
        assert_eq!(titles(&s, &x)[0], Cmd::Problem.title());
        assert_eq!(tooltip_for(&s, &x), "vietype: chưa có quyền Trợ năng, chưa gõ được");
    }

    #[test]
    fn secure_input_lines_name_the_app() {
        let mut s = AppState::default();
        let mut x = Extra::default();
        s.flags.secure_input = true;
        s.flags.secure_input_stuck = true;
        assert!(!line(Cmd::SecureStuck, &s, &x).visible, "no holder: a password field in front is normal");
        assert!(!any_status_line(&s, &x));
        s.flags.secure_input_pid = 177;
        let a = line(Cmd::SecureStuck, &s, &x);
        let b = line(Cmd::SecureHint, &s, &x);
        assert!(a.visible && !a.enabled && b.visible && !b.enabled);
        assert_eq!(a.title, "Một ứng dụng đang khóa bàn phím (Secure Input), vietype tạm dừng");
        x.secure_app = Some("Terminal".into());
        assert_eq!(line(Cmd::SecureStuck, &s, &x).title, "Terminal đang khóa bàn phím (Secure Input), vietype tạm dừng");
        assert_eq!(line(Cmd::SecureHint, &s, &x).title, "Đóng ô mật khẩu hoặc thoát Terminal để gõ tiếp.");
        assert_eq!(tooltip_for(&s, &x), "vietype: tạm dừng, Terminal đang khóa bàn phím (Secure Input)");
        x.secure_app = Some("  ".into());
        assert_eq!(line(Cmd::SecureStuck, &s, &x).title, Cmd::SecureStuck.title());
        // The permission problem hides the secure lines (no keys either way).
        s.flags.no_permission = true;
        assert!(!line(Cmd::SecureStuck, &s, &x).visible);
        // Released: the lines go.
        s.flags.no_permission = false;
        s.flags.secure_input_pid = 0;
        assert!(!line(Cmd::SecureHint, &s, &x).visible);
    }

    #[test]
    fn update_line_follows_the_setting() {
        let mut s = AppState::default();
        let mut x = Extra::default();
        assert!(!line(Cmd::UpdateAvailable, &s, &x).visible);
        x.update = Some(("0.8.0".into(), "https://github.com/tuanopoly/vietype/releases".into()));
        let l = line(Cmd::UpdateAvailable, &s, &x);
        assert!(l.visible && l.enabled);
        assert_eq!(l.title, "Có bản vietype mới: 0.8.0. Bấm để tải về");
        assert_eq!(tooltip_for(&s, &x), "vietype: tiếng Việt, Telex (có bản mới 0.8.0)");
        s.update_check = false;
        assert!(!line(Cmd::UpdateAvailable, &s, &x).visible, "hidden when the check is off, like Windows");
        assert!(!any_status_line(&s, &x));
        s.flags.tables_failed = true;
        assert_eq!(tooltip_for(&s, &x), "vietype: tiếng Việt, Telex (thiếu bảng từ)");
    }

    #[test]
    fn conflict_source_line_and_tooltip() {
        let mut s = AppState::default();
        let x = Extra::default();
        assert!(!line(Cmd::ConflictSource, &s, &x).visible);
        s.flags.conflict_source = true;
        let l = line(Cmd::ConflictSource, &s, &x);
        assert!(l.visible && l.enabled);
        assert_eq!(l.title, Cmd::ConflictSource.title());
        assert_eq!(tooltip_for(&s, &x), "vietype: tạm dừng, đang bật bộ gõ Tiếng Việt của macOS");
        s.conflict_source_name = Some("Simple Telex".into());
        assert_eq!(
            line(Cmd::ConflictSource, &s, &x).title,
            "Đang bật Simple Telex của macOS, vietype tạm dừng. Bấm để chuyển sang ABC"
        );
        assert_eq!(tooltip_for(&s, &x), "vietype: tạm dừng, đang bật Simple Telex của macOS");
        // No permission hides the conflict line.
        s.flags.no_permission = true;
        assert!(!line(Cmd::ConflictSource, &s, &x).visible);
    }

    #[test]
    fn icon_sizes_fit_the_menu_bar() {
        for i in Icon::ALL {
            let (w, h) = i.size();
            assert!(h <= 18.0 && w <= 40.0, "{:?}", i);
            assert!(!i.text().is_empty() && !i.name().is_empty());
        }
    }
}
