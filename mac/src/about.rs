// The About window (P1): version, the GitHub page, the MIT licence, the
// privacy promise in one line, where settings live, the word-list credits
// (from the Windows about text), and a newer release when update.rs found
// one (menu::update_available). Vietnamese first, English below.
//
// Opened from the menu after it closed (app::defer). Not modal; one window,
// rebuilt each time it opens.
#![allow(dead_code)]

use std::cell::RefCell;

use crate::objc::{self, sel, Id, NSRect, NIL};
use crate::{app, menu, settings, state, ui, update};

pub const GITHUB_URL: &str = "https://github.com/tuanopoly/vietype";
pub const RELEASES_URL: &str = "https://github.com/tuanopoly/vietype/releases";

const WIDTH: f64 = 480.0;
const PAD: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Title,
    Version,
    Body,
    Accent,
    Small,
    Rule,
    EnBody,
}

/// The About text, top to bottom. `update`: a newer version, if the update
/// check is on and found one.
pub fn blocks(version: &str, update_check: bool, update: Option<&str>) -> Vec<(Kind, String)> {
    use Kind::*;
    let mut v = vec![
        (Title, "vietype".to_string()),
        (Version, format!("Phiên bản {} (version {})", version, version)),
        (Body, "Gõ tiếng Việt bằng Telex hoặc VNI, tự nhận tiếng Anh và tiếng Việt.".to_string()),
    ];
    if let Some(u) = update {
        v.push((Accent, format!("Có bản mới: vietype {}. Bấm Tải bản mới để mở trang tải về. vietype không tự tải hay tự cài gì.", u)));
    }
    v.push((
        Body,
        if update_check {
            "vietype không lưu và không gửi phím bạn gõ. Việc duy nhất cần mạng là kiểm tra bản mới mỗi ngày một lần, đang bật.".to_string()
        } else {
            "vietype không lưu và không gửi phím bạn gõ. Việc duy nhất cần mạng là kiểm tra bản mới mỗi ngày một lần, đang tắt.".to_string()
        },
    ));
    v.push((Small, format!("Trang của vietype: {}", GITHUB_URL.trim_start_matches("https://"))));
    v.push((Small, "Giấy phép MIT.".to_string()));
    v.push((Small, format!("Cài đặt nằm ở ~/Library/Preferences/{}.plist.", settings::BUNDLE_ID)));
    v.push((
        Small,
        "Bảng tần suất từ tiếng Anh và tiếng Việt lấy từ wordfreq của Robyn Speer (github.com/rspeer/wordfreq), giấy phép CC BY-SA 4.0. Danh sách từ ghép tiếng Việt lấy từ Wiktionary tiếng Anh (en.wiktionary.org, qua kaikki.org), giấy phép CC BY-SA 4.0.".to_string(),
    ));
    v.push((Rule, String::new()));
    v.push((EnBody, "Vietnamese typing with Telex or VNI, with automatic English and Vietnamese detection.".to_string()));
    if let Some(u) = update {
        v.push((EnBody, format!("vietype {} is available. Click Download to open the download page. vietype never downloads or installs anything by itself.", u)));
    }
    v.push((
        EnBody,
        format!(
            "No keystrokes are stored or sent. The only network request is the daily update check, which is {}.",
            if update_check { "on" } else { "off" }
        ),
    ));
    v.push((EnBody, "MIT License. Word frequencies: wordfreq by Robyn Speer, CC BY-SA 4.0. Compound words: English Wiktionary via kaikki.org, CC BY-SA 4.0.".to_string()));
    v
}

struct Ui {
    win: Id,
    github: Id,
    download: Id,
    close: Id,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn layout(
    win: Id,
    update_check: bool,
    update: Option<&str>,
    status: Option<&str>,
    github: Id,
    download: Id,
    close: Id,
) -> f64 {
    let view: Id = unsafe { objc::msg0(win, sel("contentView")) };
    ui::clear(view);
    let w = WIDTH - 2.0 * PAD;
    let mut y = PAD - 4.0;
    // The menu-bar mark as a logo.
    let img = menu::icon_image(menu::Icon::Vi);
    let sz = ui::image_view(view, img, PAD, y + 4.0);
    unsafe { objc::release(img) };
    let tx = PAD + sz.width + 10.0;
    let mut prev: Option<Kind> = None;
    let mut rows = blocks(app::VERSION, update_check, update);
    if let Some(st) = status.filter(|s| !s.is_empty()) {
        if let Some(rule_pos) = rows.iter().position(|(k, _)| *k == Kind::Rule) {
            rows.insert(rule_pos, (Kind::Small, st.to_string()));
        }
    }
    for (kind, text) in rows {
        let gap = match (prev, kind) {
            (None, _) => 0.0,
            (Some(Kind::Title), _) => 2.0,
            (_, Kind::Rule) | (Some(Kind::Rule), _) => 14.0,
            (Some(Kind::Small), Kind::Small) => 4.0,
            _ => 10.0,
        };
        y += gap;
        let (x, ww) = if matches!(kind, Kind::Title | Kind::Version) { (tx, w - (tx - PAD)) } else { (PAD, w) };
        y += match kind {
            Kind::Title => ui::label(view, &text, x, y, ww, ui::Style(20.0, true, ui::Tone::Primary)),
            Kind::Version => ui::selectable_label(view, &text, x, y, ww, ui::Style(12.0, false, ui::Tone::Secondary)),
            Kind::Body => ui::label(view, &text, x, y, ww, ui::Style(13.0, false, ui::Tone::Primary)),
            Kind::Accent => ui::label(view, &text, x, y, ww, ui::Style(13.0, true, ui::Tone::Accent)),
            Kind::Small => ui::selectable_label(view, &text, x, y, ww, ui::Style(11.0, false, ui::Tone::Secondary)),
            Kind::EnBody => ui::label(view, &text, x, y, ww, ui::Style(11.0, false, ui::Tone::Secondary)),
            Kind::Rule => ui::separator(view, x, y, ww),
        };
        prev = Some(kind);
    }
    y += 20.0;
    let b_close = ui::button(view, "Đóng (Close)", close, true);
    ui::set_escape(b_close);
    let s = ui::button_size(b_close);
    let bw = s.width.max(90.0);
    let mut right = WIDTH - PAD;
    ui::set_frame(b_close, NSRect::new(right - bw, y, bw, s.height));
    right -= bw + 12.0;
    if update.is_some() {
        let b = ui::button(view, "Tải bản mới (Download)", download, false);
        let s2 = ui::button_size(b);
        ui::set_frame(b, NSRect::new(right - s2.width, y, s2.width, s2.height));
    }
    let b_gh = ui::button(view, "Trang GitHub", github, false);
    let s3 = ui::button_size(b_gh);
    ui::set_frame(b_gh, NSRect::new(PAD, y, s3.width, s3.height));
    y + s.height + PAD - 4.0
}

fn targets() -> (Id, Id, Id) {
    let github = objc::action_target(|_| {
        ui::open_url(GITHUB_URL);
    });
    let download = objc::action_target(|_| {
        let url = menu::update_available().map(|(_, u)| u).unwrap_or_else(|| RELEASES_URL.to_string());
        ui::open_url(&url);
    });
    let close = objc::action_target(|_| {
        app::defer(|| {
            let win = UI.with(|u| u.borrow().as_ref().map_or(NIL, |u| u.win));
            if !win.is_null() {
                unsafe { objc::msg1::<(), Id>(win, sel("orderOut:"), NIL) };
            }
        })
    });
    (github, download, close)
}

/// Opens the About window.
pub fn show() {
    objc::autoreleasepool(|| {
        if UI.with(|u| u.borrow().is_none()) {
            let win = ui::window("Giới thiệu vietype", WIDTH, 300.0);
            let (github, download, close) = targets();
            UI.with(|u| *u.borrow_mut() = Some(Ui { win, github, download, close }));
        }
        let update_check = state::with(|s| s.update_check);
        let update_ver = menu::update_available().map(|(v, _)| v).filter(|_| update_check);
        let status = update::status_text();
        let Some((win, g, d, c)) = UI.with(|u| u.borrow().as_ref().map(|u| (u.win, u.github, u.download, u.close))) else {
            return;
        };
        let was_visible = ui::is_visible(win);
        let h = layout(win, update_check, update_ver.as_deref(), Some(&status), g, d, c);
        ui::set_content_height(win, WIDTH, h);
        if !was_visible {
            unsafe { objc::msg0::<()>(win, sel("center")) };
        }
        ui::bring_to_front(win);
    });
}

/// Renders the window to PNG in `dir`: light, dark, and with an update.
pub fn write_previews(dir: &str) -> Result<Vec<String>, String> {
    let (g, d, c) = targets();
    let mut out = Vec::new();
    for (dark, look) in [(false, "light"), (true, "dark")] {
        for (update, name) in [(None, "about"), (Some("0.8.2"), "about-update")] {
            let win = ui::window("Giới thiệu vietype", WIDTH, 300.0);
            ui::set_appearance(win, dark);
            let h = layout(win, true, update, None, g, d, c);
            ui::set_content_height(win, WIDTH, h);
            let view: Id = unsafe { objc::msg0(win, sel("contentView")) };
            let p = format!("{}/{}-{}.png", dir, name, look);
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
    fn about_says_what_it_must() {
        let b = blocks("0.1.0", true, None);
        let all: String = b.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
        assert!(all.contains("Phiên bản 0.1.0"));
        assert!(all.contains("github.com/tuanopoly/vietype"));
        assert!(all.contains("Giấy phép MIT") && all.contains("MIT License"));
        assert!(all.contains("No keystrokes are stored or sent. The only network request is the daily update check, which is on."));
        assert!(all.contains("không lưu và không gửi phím"));
        assert!(!all.contains("Có bản mới"));
        assert!(!all.contains('—'));
        let off = blocks("0.1.0", false, None);
        assert!(off.iter().any(|(_, t)| t.ends_with("which is off.")));
        let up = blocks("0.1.0", true, Some("0.8.0"));
        assert!(up.iter().any(|(k, t)| *k == Kind::Accent && t.contains("0.8.0")));
        // Vietnamese first, English after the rule.
        let r = up.iter().position(|(k, _)| *k == Kind::Rule).unwrap();
        assert!(up[r + 1..].iter().all(|(k, _)| *k == Kind::EnBody));
    }
}
