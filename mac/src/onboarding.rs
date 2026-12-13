// The first-run and permission guide (P1): one small window, Vietnamese
// first, English below.
//
// Pages (`Page`):
//   Welcome     first start with permission already there: Control+Shift,
//               what VI and EN mean, the privacy promise.
//   Permission  Accessibility missing: why vietype needs it (three plain
//               sentences), one button that calls
//               AXIsProcessTrustedWithOptions with the prompt on (once, so
//               macOS lists vietype) and opens Privacy & Security >
//               Accessibility, the steps, and the "remove and add again"
//               fix for a grant that broke.
//   Relist      Accessibility missing although vietype had it before
//               (settings HadPermission): a grant broken by an update. The
//               steps say to remove vietype from the list and add it again.
//   Done        the tap started: a short confirmation, closes after
//               DONE_CLOSE_S.
//
// Every second while the window is open, `Guide::tick` reads
// AXIsProcessTrusted and whether the tap runs (app.rs retries the tap every
// 2 s, so no restart is needed) and moves to Done. Permission needs only
// Accessibility: vietype's tap is an active filter (kCGEventTapOptionDefault),
// which WindowServer checks against kTCCServicePostEvent (the Accessibility
// list); Input Monitoring (kTCCServiceListenEvent) is only checked for
// listen-only taps. Evidence in ARCHITECTURE.md, "Permissions".
//
// Called from app.rs (`show_if_needed`, once at start, not in dev mode) and
// from the menu line shown while permission is missing (`show`).
#![allow(dead_code)]

use std::cell::RefCell;

use crate::objc::{self, sel, Id, NIL};
use crate::state::{self, Changes};
use crate::{app, ffi, menu, settings, ui};

/// System Settings > Privacy & Security > Accessibility.
pub const SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
/// Seconds after "Mở Cài đặt" before the guide points at the remove-and-add fix.
pub const RELIST_HINT_S: u32 = 40;
/// Seconds the Done page stays.
pub const DONE_CLOSE_S: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Welcome,
    Permission,
    Relist,
    Done,
}

/// The line under the steps while waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Waiting,
    /// The user opened Settings a while ago and nothing happened yet.
    StillWaiting,
    /// Accessibility is granted; the tap starts on the next retry.
    Starting,
}

/// What the window should do after a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Redraw,
    /// Show the window in front (the Done page after a grant).
    Raise,
    Close,
}

/// The page to open at start, if any.
pub fn start_page(welcome_shown: bool, no_permission: bool, had_permission: bool) -> Option<Page> {
    if no_permission {
        Some(if had_permission { Page::Relist } else { Page::Permission })
    } else if !welcome_shown {
        Some(Page::Welcome)
    } else {
        None
    }
}

/// The page for the menu's "how to grant" line.
pub fn page_for(no_permission: bool, had_permission: bool) -> Page {
    start_page(true, no_permission, had_permission).unwrap_or(Page::Welcome)
}

/// The guide's logic, without AppKit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guide {
    pub page: Page,
    /// Seconds on this page.
    pub ticks: u32,
    /// `ticks` when "Mở Cài đặt" was pressed.
    pub settings_opened: Option<u32>,
    /// AXIsProcessTrustedWithOptions(prompt) already called (once per run).
    pub prompted: bool,
    pub status: Status,
}

impl Guide {
    pub fn new(page: Page) -> Guide {
        Guide { page, ticks: 0, settings_opened: None, prompted: false, status: Status::Waiting }
    }

    pub fn goto(&mut self, page: Page) {
        self.page = page;
        self.ticks = 0;
        self.settings_opened = None;
        self.status = Status::Waiting;
    }

    /// The "open settings" button. True: call the prompt now (first time).
    pub fn open_settings(&mut self) -> bool {
        self.settings_opened = Some(self.ticks);
        !std::mem::replace(&mut self.prompted, true)
    }

    fn status_for(&self, trusted: bool) -> Status {
        if trusted {
            Status::Starting
        } else if self.page == Page::Permission
            && self.settings_opened.is_some_and(|t| self.ticks.saturating_sub(t) >= RELIST_HINT_S)
        {
            Status::StillWaiting
        } else {
            Status::Waiting
        }
    }

    /// One second passed. `trusted`: AXIsProcessTrusted; `tap_ok`: the tap runs.
    pub fn tick(&mut self, trusted: bool, tap_ok: bool) -> Step {
        self.ticks = self.ticks.saturating_add(1);
        match self.page {
            Page::Welcome => Step::Nothing,
            Page::Done => {
                if self.ticks >= DONE_CLOSE_S {
                    Step::Close
                } else {
                    Step::Nothing
                }
            }
            Page::Permission | Page::Relist => {
                if tap_ok {
                    self.goto(Page::Done);
                    return Step::Raise;
                }
                let st = self.status_for(trusted);
                if st != self.status {
                    self.status = st;
                    Step::Redraw
                } else {
                    Step::Nothing
                }
            }
        }
    }
}

// ---------------------------------------------------------------- wording

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Title,
    Body,
    Step,
    Hint,
    Status,
    Accent,
    EnTitle,
    EnBody,
    Rule,
    Icons,
}

/// The window's text, top to bottom.
pub fn blocks(page: Page, status: Status) -> Vec<(Kind, &'static str)> {
    use Kind::*;
    let mut v: Vec<(Kind, &'static str)> = Vec::new();
    match page {
        Page::Welcome => {
            v.push((Title, "vietype đang chạy"));
            v.push((Body, "Bấm Control+Shift để bật, tắt tiếng Việt. Trên thanh menu, ở góc trên bên phải, VI là đang gõ tiếng Việt, EN là tiếng Anh. Bấm vào đó để chọn Telex hay VNI và các tùy chọn khác."));
            v.push((Icons, ""));
            v.push((Body, "vietype không lưu phím bạn gõ và không gửi gì đi đâu."));
            v.push((Rule, ""));
            v.push((EnTitle, "vietype is running"));
            v.push((EnBody, "Press Control+Shift to switch Vietnamese on or off. In the menu bar, top right, VI means Vietnamese and EN means English. Click it to choose Telex or VNI and other options."));
            v.push((EnBody, "vietype does not store the keys you type and sends nothing anywhere."));
        }
        Page::Permission => {
            v.push((Title, "vietype cần quyền Trợ năng để gõ"));
            v.push((Body, "vietype đọc phím bạn gõ để đổi Telex hoặc VNI thành chữ Việt. Nó không lưu phím nào và không gửi gì đi đâu. macOS chỉ cho làm vậy khi bạn bật vietype trong mục Trợ năng."));
            v.push((Step, "1. Bấm nút Mở Cài đặt ở dưới."));
            v.push((Step, "2. Nếu macOS hỏi, bấm Mở Cài đặt hệ thống. Đừng bấm Từ chối."));
            v.push((Step, "3. Trong danh sách Trợ năng, bật công tắc cạnh vietype. Nhập mật khẩu máy nếu được hỏi."));
            v.push((Step, "4. Quay lại đây. Cửa sổ này tự đóng khi vietype gõ được, không cần mở lại vietype."));
            v.push((Hint, "Nếu vietype đã bật mà vẫn không gõ được (hay gặp sau khi cập nhật vietype): chọn vietype trong danh sách, bấm nút trừ (−) để xóa, rồi bấm nút cộng (+) và chọn lại vietype trong thư mục Ứng dụng."));
            push_status(&mut v, status);
            v.push((Rule, ""));
            v.push((EnTitle, "vietype needs Accessibility permission to type"));
            v.push((EnBody, "vietype reads the keys you type to turn Telex or VNI into Vietnamese. It keeps no keys and sends nothing anywhere. macOS allows this only after you switch vietype on under Accessibility."));
            v.push((EnBody, "1. Click Open Settings below.\n2. If macOS asks, click Open System Settings. Do not click Deny.\n3. In the Accessibility list, switch on vietype. Enter your Mac password if asked.\n4. Come back here. This window closes by itself when vietype can type. You do not need to restart vietype."));
            v.push((EnBody, "If vietype is already on but typing does not work (common after an update): select vietype in the list, click the minus button (−) to remove it, then click plus (+) and choose vietype again in Applications."));
        }
        Page::Relist => {
            v.push((Title, "Hãy thêm lại vietype vào mục Trợ năng"));
            v.push((Body, "Trước đây vietype đã có quyền Trợ năng, nhưng giờ macOS không nhận nữa. Việc này hay xảy ra sau khi cập nhật vietype. vietype đọc phím bạn gõ để đổi thành chữ Việt, không lưu phím nào và không gửi gì đi đâu."));
            v.push((Step, "1. Bấm nút Mở Cài đặt ở dưới."));
            v.push((Step, "2. Trong danh sách Trợ năng, chọn vietype rồi bấm nút trừ (−) để xóa."));
            v.push((Step, "3. Bấm nút cộng (+), chọn vietype trong thư mục Ứng dụng, rồi bật công tắc cạnh nó."));
            v.push((Step, "4. Quay lại đây. Cửa sổ này tự đóng khi vietype gõ được."));
            push_status(&mut v, status);
            v.push((Rule, ""));
            v.push((EnTitle, "Please add vietype to Accessibility again"));
            v.push((EnBody, "vietype had Accessibility permission before, but macOS no longer accepts it. This often happens after vietype is updated. vietype reads the keys you type to turn them into Vietnamese. It keeps no keys and sends nothing anywhere."));
            v.push((EnBody, "1. Click Open Settings below.\n2. In the Accessibility list, select vietype and click the minus button (−) to remove it.\n3. Click plus (+), choose vietype in Applications, then switch it on.\n4. Come back here. This window closes by itself when vietype can type."));
        }
        Page::Done => {
            v.push((Title, "Xong. vietype đã gõ được."));
            v.push((Body, "Bấm Control+Shift để bật, tắt tiếng Việt. Trên thanh menu, VI là đang gõ tiếng Việt, EN là tiếng Anh."));
            v.push((Icons, ""));
            v.push((Rule, ""));
            v.push((EnTitle, "Done. vietype can type now."));
            v.push((EnBody, "Press Control+Shift to switch Vietnamese on or off. In the menu bar, VI means Vietnamese and EN means English."));
        }
    }
    v
}

fn push_status(v: &mut Vec<(Kind, &'static str)>, status: Status) {
    v.push(match status {
        Status::Waiting => (Kind::Status, "Đang chờ quyền... (Waiting for permission)"),
        Status::StillWaiting => (
            Kind::Accent,
            "Vẫn chưa được? Hãy xóa vietype khỏi danh sách rồi thêm lại, như đoạn ngay trên. (Still waiting? Remove vietype from the list and add it again, as described above.)",
        ),
        Status::Starting => (Kind::Status, "Đã có quyền. vietype đang bật... (Permission granted. Starting...)"),
    });
}

/// Button titles: (default, other).
pub fn buttons(page: Page) -> (&'static str, Option<&'static str>) {
    match page {
        Page::Permission | Page::Relist => ("Mở Cài đặt (Open Settings)", Some("Để sau (Later)")),
        Page::Welcome | Page::Done => ("Đóng (Close)", None),
    }
}

// ---------------------------------------------------------------- the window

const WIDTH: f64 = 540.0;
const PAD: f64 = 24.0;

struct Ui {
    win: Id,
    guide: Guide,
    primary: Id,
    secondary: Id,
    timer: bool,
    last_no_permission: bool,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Lays the page out in the window's content view. Returns the height.
fn layout(win: Id, page: Page, status: Status, primary: Id, secondary: Id) -> f64 {
    let view: Id = unsafe { objc::msg0(win, sel("contentView")) };
    ui::clear(view);
    let w = WIDTH - 2.0 * PAD;
    let mut y = PAD - 4.0;
    let mut prev: Option<Kind> = None;
    for (kind, text) in blocks(page, status) {
        let gap = match (prev, kind) {
            (None, _) => 0.0,
            (_, Kind::Rule) | (Some(Kind::Rule), _) => 14.0,
            (Some(Kind::Step), Kind::Step) => 4.0,
            (Some(Kind::Title), _) | (Some(Kind::EnTitle), _) => 8.0,
            _ => 10.0,
        };
        y += gap;
        y += match kind {
            Kind::Title => ui::label(view, text, PAD, y, w, ui::Style(17.0, true, ui::Tone::Primary)),
            Kind::Body | Kind::Step => ui::label(view, text, PAD, y, w, ui::Style(13.0, false, ui::Tone::Primary)),
            Kind::Hint => ui::label(view, text, PAD, y, w, ui::Style(12.0, false, ui::Tone::Secondary)),
            Kind::Status => ui::label(view, text, PAD, y, w, ui::Style(12.0, true, ui::Tone::Primary)),
            Kind::Accent => ui::label(view, text, PAD, y, w, ui::Style(12.0, true, ui::Tone::Accent)),
            Kind::EnTitle => ui::label(view, text, PAD, y, w, ui::Style(13.0, true, ui::Tone::Secondary)),
            Kind::EnBody => ui::label(view, text, PAD, y, w, ui::Style(12.0, false, ui::Tone::Secondary)),
            Kind::Rule => ui::separator(view, PAD, y, w),
            Kind::Icons => icons_row(view, PAD, y),
        };
        prev = Some(kind);
    }
    y += 20.0;
    let (t1, t2) = buttons(page);
    let b1 = ui::button(view, t1, primary, true);
    let s1 = ui::button_size(b1);
    let bw1 = s1.width.max(110.0);
    ui::set_frame(b1, objc::NSRect::new(WIDTH - PAD - bw1, y, bw1, s1.height));
    if let Some(t2) = t2 {
        let b2 = ui::button(view, t2, secondary, false);
        ui::set_escape(b2);
        let s2 = ui::button_size(b2);
        let bw2 = s2.width.max(90.0);
        ui::set_frame(b2, objc::NSRect::new(WIDTH - PAD - bw1 - 12.0 - bw2, y, bw2, s2.height));
    }
    y + s1.height + PAD - 4.0
}

/// "[VI] tiếng Việt   [EN] tiếng Anh" with the real menu-bar images.
fn icons_row(view: Id, x: f64, y: f64) -> f64 {
    let mut cx = x;
    for (icon, cap) in [(menu::Icon::Vi, "tiếng Việt (Vietnamese)"), (menu::Icon::En, "tiếng Anh (English)")] {
        let img = menu::icon_image(icon);
        let sz = ui::image_view(view, img, cx, y + 1.0);
        unsafe { objc::release(img) };
        cx += sz.width + 8.0;
        let h = ui::label(view, cap, cx, y, 170.0, ui::Style(12.0, false, ui::Tone::Primary));
        let _ = h;
        cx += 180.0;
    }
    18.0
}

fn make_targets() -> (Id, Id) {
    let primary = objc::action_target(|_| app::defer(primary_clicked));
    let secondary = objc::action_target(|_| app::defer(close));
    (primary, secondary)
}

fn primary_clicked() {
    let page = UI.with(|u| u.borrow().as_ref().map(|u| u.guide.page));
    match page {
        Some(Page::Permission) | Some(Page::Relist) => {
            let prompt = UI.with(|u| u.borrow_mut().as_mut().map(|u| u.guide.open_settings()).unwrap_or(false));
            if prompt {
                // Makes macOS put vietype in the Accessibility list (and show
                // its own "would like to control this computer" dialog).
                ax_prompt();
            }
            ui::open_url(SETTINGS_URL);
        }
        _ => close(),
    }
}

fn ax_prompt() -> bool {
    unsafe {
        let keys = [ffi::kAXTrustedCheckOptionPrompt];
        let values = [ffi::kCFBooleanTrue];
        let dict = ffi::CFDictionaryCreate(
            ffi::kCFAllocatorDefault,
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &ffi::kCFTypeDictionaryKeyCallBacks,
            &ffi::kCFTypeDictionaryValueCallBacks,
        );
        let ok = ffi::AXIsProcessTrustedWithOptions(dict) != 0;
        if !dict.is_null() {
            ffi::CFRelease(dict);
        }
        ok
    }
}

fn close() {
    let win = UI.with(|u| u.borrow().as_ref().map_or(NIL, |u| u.win));
    if !win.is_null() {
        unsafe { objc::msg1::<(), Id>(win, sel("orderOut:"), NIL) };
    }
}

fn redraw() {
    let parts = UI.with(|u| u.borrow().as_ref().map(|u| (u.win, u.guide.page, u.guide.status, u.primary, u.secondary)));
    if let Some((win, page, status, p, s)) = parts {
        let h = layout(win, page, status, p, s);
        ui::set_content_height(win, WIDTH, h);
    }
}

fn tick() {
    let open = UI.with(|u| u.borrow().as_ref().is_some_and(|u| ui::is_visible(u.win)));
    if !open {
        return;
    }
    let trusted = ffi::ax_trusted_no_prompt();
    let tap_ok = state::with(|s| !s.flags.no_permission && s.flags.tap_running);
    let step = UI.with(|u| u.borrow_mut().as_mut().map_or(Step::Nothing, |u| u.guide.tick(trusted, tap_ok)));
    match step {
        Step::Nothing => {}
        Step::Redraw => redraw(),
        Step::Raise => {
            redraw();
            if let Some(win) = UI.with(|u| u.borrow().as_ref().map(|u| u.win)) {
                ui::bring_to_front(win);
            }
        }
        Step::Close => close(),
    }
}

fn ensure_ui() {
    if UI.with(|u| u.borrow().is_some()) {
        return;
    }
    let win = ui::window("vietype", WIDTH, 300.0);
    let (primary, secondary) = make_targets();
    let no_perm = state::with(|s| s.flags.no_permission);
    UI.with(|u| {
        *u.borrow_mut() = Some(Ui { win, guide: Guide::new(Page::Welcome), primary, secondary, timer: false, last_no_permission: no_perm })
    });
    // Never cancelled; does nothing while the window is closed.
    let _ = app::every(1.0, tick);
    UI.with(|u| {
        if let Some(u) = u.borrow_mut().as_mut() {
            u.timer = true;
        }
    });
}

fn open(page: Page) {
    ensure_ui();
    let win = UI.with(|u| {
        let mut b = u.borrow_mut();
        let u = b.as_mut().expect("ui");
        let visible = ui::is_visible(u.win);
        if !(visible && u.guide.page == page) {
            u.guide.goto(page);
        }
        u.win
    });
    let first = !ui::is_visible(win);
    settings::set_bool(settings::keys::WELCOME_SHOWN, true);
    redraw();
    if first {
        unsafe { objc::msg0::<()>(win, sel("center")) };
    }
    ui::bring_to_front(win);
}

fn had_permission() -> bool {
    settings::get_bool(settings::keys::HAD_PERMISSION, false)
}

/// Remembers that the tap ran once (for telling a broken grant later).
fn note_permission(tap_running: bool) {
    if tap_running && !had_permission() {
        settings::set_bool(settings::keys::HAD_PERMISSION, true);
    }
}

/// Called once at start: shows the first-run / permission window if needed,
/// and from then on shows the permission page when permission goes missing.
pub fn show_if_needed() {
    // Remembers the permission state now, so a later loss reopens the guide.
    ensure_ui();
    let (no_perm, tap) = state::with(|s| (s.flags.no_permission, s.flags.tap_running));
    let had = had_permission();
    note_permission(tap);
    let welcome = settings::get_bool(settings::keys::WELCOME_SHOWN, false);
    if let Some(p) = start_page(welcome, no_perm, had) {
        open(p);
    }
    state::subscribe(|s, ch| {
        if !ch.has(Changes::FLAGS) {
            return;
        }
        let (no_perm, tap) = (s.flags.no_permission, s.flags.tap_running);
        app::defer(move || {
            note_permission(tap);
            ensure_ui();
            let was = UI.with(|u| u.borrow_mut().as_mut().map(|u| std::mem::replace(&mut u.last_no_permission, no_perm)));
            if was == Some(false) && no_perm {
                open(page_for(true, had_permission()));
            }
        });
    });
}

/// Shows the guide now (menu line shown while permission is missing).
pub fn show() {
    let no_perm = state::with(|s| s.flags.no_permission);
    open(page_for(no_perm, had_permission()));
}

/// Renders every page to PNG in `dir` (light and dark). Needs
/// NSApplication; the window is never shown.
pub fn write_previews(dir: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let (primary, secondary) = make_targets();
    let cases = [
        (Page::Welcome, Status::Waiting, "welcome"),
        (Page::Permission, Status::Waiting, "permission"),
        (Page::Permission, Status::StillWaiting, "permission-still-waiting"),
        (Page::Permission, Status::Starting, "permission-starting"),
        (Page::Relist, Status::Waiting, "relist"),
        (Page::Done, Status::Waiting, "done"),
    ];
    for (page, status, name) in cases {
        for (dark, look) in [(false, "light"), (true, "dark")] {
            let win = ui::window("vietype", WIDTH, 300.0);
            ui::set_appearance(win, dark);
            let h = layout(win, page, status, primary, secondary);
            ui::set_content_height(win, WIDTH, h);
            let view: Id = unsafe { objc::msg0(win, sel("contentView")) };
            let p = format!("{}/guide-{}-{}.png", dir, name, look);
            ui::render_view_png(view, &p)?;
            unsafe {
                objc::msg0::<()>(win, sel("close"));
                objc::release(win);
            }
            out.push(p);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_pages() {
        // First run, permission there: welcome.
        assert_eq!(start_page(false, false, false), Some(Page::Welcome));
        // Later runs with permission: nothing.
        assert_eq!(start_page(true, false, true), None);
        // Missing: always the guide, first run or not.
        assert_eq!(start_page(false, true, false), Some(Page::Permission));
        assert_eq!(start_page(true, true, false), Some(Page::Permission));
        // Missing after it worked once: the broken-grant page.
        assert_eq!(start_page(true, true, true), Some(Page::Relist));
        assert_eq!(page_for(true, true), Page::Relist);
        assert_eq!(page_for(false, true), Page::Welcome);
    }

    #[test]
    fn waits_then_closes_after_the_grant() {
        let mut g = Guide::new(Page::Permission);
        assert_eq!(g.tick(false, false), Step::Nothing);
        assert!(g.open_settings(), "first press prompts");
        assert!(!g.open_settings(), "only once");
        for _ in 0..5 {
            assert_eq!(g.tick(false, false), Step::Nothing);
        }
        // Switch turned on: trusted, tap not yet retried.
        assert_eq!(g.tick(true, false), Step::Redraw);
        assert_eq!(g.status, Status::Starting);
        assert_eq!(g.tick(true, false), Step::Nothing);
        // The 2 s retry started the tap.
        assert_eq!(g.tick(true, true), Step::Raise);
        assert_eq!(g.page, Page::Done);
        let mut steps = Vec::new();
        for _ in 0..DONE_CLOSE_S {
            steps.push(g.tick(true, true));
        }
        assert_eq!(steps.last(), Some(&Step::Close));
        assert!(steps[..steps.len() - 1].iter().all(|&s| s == Step::Nothing));
    }

    #[test]
    fn points_at_remove_and_add_when_nothing_happens() {
        let mut g = Guide::new(Page::Permission);
        // Without pressing the button: no nagging.
        for _ in 0..(RELIST_HINT_S * 2) {
            assert_eq!(g.tick(false, false), Step::Nothing);
        }
        g.open_settings();
        let mut redraws = 0;
        for _ in 0..RELIST_HINT_S {
            if g.tick(false, false) == Step::Redraw {
                redraws += 1;
            }
        }
        assert_eq!(redraws, 1);
        assert_eq!(g.status, Status::StillWaiting);
        // The relist page already says it: no extra line there.
        let mut r = Guide::new(Page::Relist);
        r.open_settings();
        for _ in 0..(RELIST_HINT_S * 2) {
            r.tick(false, false);
        }
        assert_eq!(r.status, Status::Waiting);
        // A tap that starts without a trusted answer (deny-tap test) still finishes.
        assert_eq!(r.tick(false, true), Step::Raise);
    }

    #[test]
    fn welcome_stays_until_closed() {
        let mut g = Guide::new(Page::Welcome);
        for _ in 0..100 {
            assert_eq!(g.tick(true, true), Step::Nothing);
        }
    }

    #[test]
    fn wording_rules() {
        for page in [Page::Welcome, Page::Permission, Page::Relist, Page::Done] {
            for st in [Status::Waiting, Status::StillWaiting, Status::Starting] {
                let b = blocks(page, st);
                // Vietnamese first, English after the rule.
                assert_eq!(b[0].0, Kind::Title);
                let rule = b.iter().position(|(k, _)| *k == Kind::Rule).expect("rule");
                assert!(b[rule + 1..].iter().all(|(k, _)| matches!(k, Kind::EnTitle | Kind::EnBody)));
                assert!(b[..rule].iter().all(|(k, _)| !matches!(k, Kind::EnTitle | Kind::EnBody)));
                for (_, t) in &b {
                    assert!(!t.contains('—') && !t.contains('–'), "no dashes: {}", t);
                    assert!(!t.contains('!'), "no exclamations: {}", t);
                }
            }
        }
        let p = blocks(Page::Permission, Status::Waiting);
        let all: String = p.iter().map(|(_, t)| *t).collect::<Vec<_>>().join(" ");
        assert!(all.contains("không lưu") && all.contains("keeps no keys"));
        assert!(all.contains("trừ (−)") && all.contains("minus button (−)"), "remove-and-add fix");
        assert!(!blocks(Page::Permission, Status::Waiting).iter().any(|(k, _)| *k == Kind::Accent));
        assert!(blocks(Page::Permission, Status::StillWaiting).iter().any(|(k, _)| *k == Kind::Accent));
        assert_eq!(buttons(Page::Permission).0, "Mở Cài đặt (Open Settings)");
        assert_eq!(buttons(Page::Done).1, None);
    }
}
