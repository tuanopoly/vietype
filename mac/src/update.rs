// The update check (P4). The same rules as Windows (vietype
// rust/src/update_check.rs, decisions D3, D15, D20), reusing the core's
// public decision and parsing functions:
//
// - On by default (state.update_check, setting UpdateCheck).
// - The first time it is due, the app shows a one-time notice and sends
//   nothing; the first request goes out a day later.
// - At most one request a day, and none in the first two minutes after the
//   app starts (core SETTLE_TICKS, one tick = one second here).
// - The request is the one Windows sends, `GET API_URL` with the user agent
//   `vietype` and `Accept: application/vnd.github+json`: no version, no
//   identifier, nothing typed. It runs in a child `/usr/bin/curl` (with
//   `-q`, so no ~/.curlrc adds anything) from a background thread, with
//   timeouts, and the answer comes back to the main thread through
//   `app::run_on_main`.
// - A version counts as an update only if its release has a Mac build: an
//   asset named `vietype-mac-v<version>.zip` (packaging/make-release.sh).
// - A newer version is announced once (an alert with "Mở trang tải về"),
//   is exposed to the menu (`available()`, `publish_to_menu`), and choosing
//   it opens the release page in the browser. The app downloads nothing and
//   installs nothing.
//
// Saved (settings.rs keys): UpdateNotice (bool), UpdateLast (int, Unix
// seconds of the last check or notice), UpdateResult (int, core encoding,
// or NO_MAC_BUILD), UpdateTold (int, the version already announced).
//
// For P1 (menu):
// - `available() -> Option<String>`: the newer version, e.g. "0.8.1", or
//   None. Cheap; read it when the menu opens.
// - `open_release_page()`: what the menu item does.
// - `publish_to_menu()` is the one place that pushes a change to the menu:
//   `menu::set_update_available(version, RELEASE_PAGE)` or
//   `menu::clear_update_available()`.
// - `status_text()`: one line for the About window.
// - The two alerts (`show_notice`, `announce`) may move into P1's UI; they
//   are the only UI here.
#![allow(dead_code)]

use std::cell::Cell;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vietype::update_check as core;

use crate::notice::{self, Style};
use crate::{app, menu, settings, state};

/// The page "Mở trang tải về" opens: GitHub sends it on to the newest release.
pub const RELEASE_PAGE: &str = "https://github.com/tuanopoly/vietype/releases/latest";
pub const CURL: &str = "/usr/bin/curl";
/// Saved result: GitHub answered, but its newest release has no Mac build.
pub const NO_MAC_BUILD: i32 = 1;
/// The JSON of a release lists its assets before the release notes; long
/// notes past this are not read.
pub const MAX_BODY: usize = 512 * 1024;
pub const CONNECT_S: u32 = 10;
pub const CURL_MAX_S: u32 = 20;
/// The thread kills curl after this, whatever curl's own timers do.
pub const WAIT_S: u64 = 25;
/// How often the main thread looks whether a check is due.
pub const TICK_S: f64 = 30.0;

const NOTICE_TITLE: &str = "vietype sẽ tự kiểm tra bản mới";
const NOTICE_TEXT: &str = "Từ mai, mỗi ngày một lần, vietype hỏi GitHub xem có bản mới chưa. \
    Nó không gửi gì khác, và không tự tải hay tự cài gì. \
    Muốn tắt, bấm vào chữ VI hoặc EN trên thanh menu và bỏ chọn \"Tự kiểm tra bản mới\".";
const LATER: &str = "Để sau";
const OPEN: &str = "Mở trang tải về";

// ---------------------------------------------------------------- decisions (pure)

/// .NET ticks (the core's time unit) for Unix seconds; 0 stays 0 (never).
pub fn ticks(unix_s: i64) -> i64 {
    if unix_s <= 0 {
        return 0;
    }
    (unix_s + 62_135_596_800).saturating_mul(10_000_000)
}

/// The release page for a specific version, e.g. `.../releases/tag/v0.8.1`.
pub fn release_url(version: &str) -> String {
    if version.is_empty() {
        RELEASE_PAGE.to_string()
    } else {
        format!("https://github.com/tuanopoly/vietype/releases/tag/v{}", version)
    }
}

/// The Mac release asset for a version code: `vietype-mac-v0.8.1.zip`.
pub fn asset_name(code: i32) -> Option<String> {
    core::text(code).map(|v| format!("vietype-mac-v{}.zip", v))
}

/// True if the release JSON lists an asset named exactly `name` in its
/// top-level `"assets"` array. A small scanner, like the core's
/// parse_tag: it looks for `"name"` keys of the objects in that array.
pub fn has_asset(body: &[u8], name: &str) -> bool {
    let Some(mut pos) = find_key(body, b"\"assets\"") else {
        return false;
    };
    pos = skip_ws(body, pos);
    if body.get(pos) != Some(&b':') {
        return false;
    }
    pos = skip_ws(body, pos + 1);
    if body.get(pos) != Some(&b'[') {
        return false;
    }
    pos += 1;
    let mut depth = 1usize; // inside the array; its objects are depth 2
    let mut last_key_name = false;
    while pos < body.len() {
        match body[pos] {
            b'"' => {
                let start = pos + 1;
                let mut i = start;
                while i < body.len() && body[i] != b'"' {
                    if body[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if i >= body.len() {
                    return false; // cut off
                }
                let s = &body[start..i];
                pos = i + 1;
                let after = skip_ws(body, pos);
                if body.get(after) == Some(&b':') {
                    last_key_name = depth == 2 && s == b"name";
                } else {
                    if last_key_name && depth == 2 && s == name.as_bytes() {
                        return true;
                    }
                    last_key_name = false;
                }
                continue;
            }
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return false;
                }
            }
            _ => {}
        }
        pos += 1;
    }
    false
}

fn find_key(body: &[u8], key: &[u8]) -> Option<usize> {
    if body.len() < key.len() {
        return None;
    }
    (0..=body.len() - key.len())
        .find(|&i| {
            (i == 0 || matches!(body[i - 1], b'{' | b',' | b' ' | b'\t' | b'\r' | b'\n'))
                && &body[i..i + key.len()] == key
        })
        .map(|i| i + key.len())
}

fn skip_ws(b: &[u8], mut pos: usize) -> usize {
    while pos < b.len() && matches!(b[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}

/// The answer to save for a release JSON: the version code when the
/// release has a Mac build, NO_MAC_BUILD when it has none, NO_ANSWER when
/// the body has no version.
pub fn answer(body: &[u8]) -> i32 {
    let code = core::parse_tag(body);
    if !core::is_version(code) {
        return core::NO_ANSWER;
    }
    match asset_name(code) {
        Some(n) if has_asset(body, &n) => code,
        _ => NO_MAC_BUILD,
    }
}

/// The curl command line. `-q` first: no ~/.curlrc. No redirects, HTTPS
/// only, no body on an HTTP error. curl sends Host, User-Agent and Accept
/// only.
pub fn curl_args() -> Vec<String> {
    vec![
        "-q".into(),
        "--silent".into(),
        "--fail".into(),
        "--proto".into(),
        "=https".into(),
        "--tlsv1.2".into(),
        "--max-redirs".into(),
        "0".into(),
        "--connect-timeout".into(),
        CONNECT_S.to_string(),
        "--max-time".into(),
        CURL_MAX_S.to_string(),
        "--user-agent".into(),
        core::AGENT.into(),
        "--header".into(),
        "Accept: application/vnd.github+json".into(),
        "--url".into(),
        core::API_URL.into(),
    ]
}

/// The version running, core encoding.
pub fn current() -> i32 {
    core::parse_version(app::VERSION)
}

/// What the saved state says about a newer version: Some("0.8.1") if the
/// check is on and the last answer is newer than `current`.
pub fn newer_text(on: bool, result: i32, current: i32) -> Option<String> {
    if on && core::newer(result, current) {
        core::text(result)
    } else {
        None
    }
}

/// One line for the About window. `when`: the time of the last check, as
/// the caller formats it.
pub fn status_line(on: bool, asked: bool, result: i32, current: i32, when: &str) -> String {
    if on && asked && result == NO_MAC_BUILD {
        return format!(
            "Lần hỏi gần nhất ({}): bản mới nhất trên GitHub chưa có bản cho Mac. Bạn đang dùng bản {}.",
            when,
            core::text(current).unwrap_or_default()
        );
    }
    let mut s = core::status(on, asked, result, current, when);
    // The Windows text names its About box button; on the Mac the menu has the item.
    s = s.replace(" Bấm \"Mở trang tải về\" để lấy bản mới.", " Chọn \"Mở trang tải về\" để lấy bản mới.");
    s
}

// ---------------------------------------------------------------- saved state

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub notice: bool,
    /// Unix seconds; 0: never.
    pub last: i64,
    /// None: never asked.
    pub result: Option<i32>,
    pub told: i32,
}

fn load() -> Saved {
    Saved {
        notice: settings::get_bool(settings::keys::UPDATE_NOTICE, false),
        last: settings::get_int(settings::keys::UPDATE_LAST).unwrap_or(0),
        result: settings::get_int(settings::keys::UPDATE_RESULT).map(|v| v as i32),
        told: settings::get_int(settings::keys::UPDATE_TOLD).unwrap_or(0) as i32,
    }
}

fn save(s: &Saved) {
    if s.notice {
        settings::set_bool(settings::keys::UPDATE_NOTICE, true);
    }
    if s.last > 0 {
        settings::set_int(settings::keys::UPDATE_LAST, s.last);
    }
    if let Some(r) = s.result {
        settings::set_int(settings::keys::UPDATE_RESULT, r as i64);
    }
    if s.told != 0 {
        settings::set_int(settings::keys::UPDATE_TOLD, s.told as i64);
    }
}

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

// ---------------------------------------------------------------- the check (main thread)

thread_local! {
    static STARTED: Cell<Option<Instant>> = const { Cell::new(None) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn on() -> bool {
    state::with(|s| s.update_check)
}

/// Starts the daily check (idempotent) and runs one step of it now: a check
/// that is due goes out in the background. Returns at once. Called at start
/// when the check is on, and when the user turns it on.
pub fn check_in_background() {
    if STARTED.with(|c| c.get()).is_none() {
        STARTED.with(|c| c.set(Some(Instant::now())));
        // Never cancelled: it does nothing while the check is off.
        let _ = app::every(TICK_S, tick);
    }
    tick();
    publish_to_menu();
}

fn settled() -> i32 {
    let secs = STARTED.with(|c| c.get()).map_or(0, |t| t.elapsed().as_secs());
    secs.min(core::SETTLE_TICKS as u64) as i32
}

fn tick() {
    let mut s = load();
    let now = now_s();
    let step = core::next(on(), s.notice, BUSY.with(|b| b.get()), settled(), ticks(now), ticks(s.last));
    if step == core::WAIT {
        return;
    }
    s.last = now;
    match step {
        core::RESET => save(&s),
        core::NOTICE => {
            s.notice = true;
            save(&s);
            // Not from inside the timer callback: the alert runs a modal loop.
            app::defer(show_notice);
        }
        _ => {
            save(&s);
            start_fetch();
        }
    }
}

fn show_notice() {
    notice::alert(Style::Info, NOTICE_TITLE, NOTICE_TEXT, &[]);
}

fn start_fetch() {
    BUSY.with(|b| b.set(true));
    let spawned = std::thread::Builder::new().name("vietype update check".into()).spawn(|| {
        let code = std::panic::catch_unwind(fetch).unwrap_or(core::NO_ANSWER);
        app::run_on_main(move || on_answer(code));
    });
    if spawned.is_err() {
        BUSY.with(|b| b.set(false));
    }
}

fn on_answer(code: i32) {
    BUSY.with(|b| b.set(false));
    if !on() {
        return; // turned off while asking: forget the answer
    }
    let mut s = load();
    let next = if core::is_version(code) || code == NO_MAC_BUILD {
        code
    } else if s.result.is_some_and(|prev| core::newer(prev, current())) {
        // Transient offline/network error: keep a previously discovered update.
        s.result.unwrap_or(core::NO_ANSWER)
    } else {
        core::NO_ANSWER
    };
    s.result = Some(next);
    let cur = current();
    let tell = core::tell(s.result.unwrap_or(0), cur, s.told);
    if tell {
        s.told = s.result.unwrap_or(0);
    }
    save(&s);
    publish_to_menu();
    if tell {
        let v = core::text(s.told).unwrap_or_default();
        app::defer(move || announce(&v));
    }
}

fn announce(version: &str) {
    let title = format!("Có bản vietype mới: {}", version);
    let text = format!(
        "Bạn đang dùng bản {}. Chọn \"Mở trang tải về\" để mở trang của bản mới trên GitHub. \
         vietype không tự tải hay tự cài gì.",
        app::VERSION
    );
    // "Để sau" first: Return or a stray key does not open the browser.
    if notice::alert(Style::Info, &title, &text, &[LATER, OPEN]) == 1 {
        notice::open_url(&release_url(version));
    }
}

/// The newer version to offer in the menu, e.g. "0.8.1". Main thread.
pub fn available() -> Option<String> {
    let s = load();
    newer_text(on(), s.result.unwrap_or(0), current())
}

/// The menu item: opens the release page in the browser.
pub fn open_release_page() {
    let url = available().map(|v| release_url(&v)).unwrap_or_else(|| RELEASE_PAGE.to_string());
    notice::open_url(&url);
}

/// One line for the About window, from the saved state.
pub fn status_text() -> String {
    let s = load();
    let when = if s.last > 0 { format_utc(s.last) } else { "chưa".into() };
    status_line(on(), s.result.is_some(), s.result.unwrap_or(0), current(), &when)
}

/// The one place that tells the menu about a newer version (or that there
/// is none). Main thread, never inside state::with.
fn publish_to_menu() {
    match available() {
        Some(v) => menu::set_update_available(&v, &release_url(&v)),
        None => menu::clear_update_available(),
    }
}

/// "2026-12-13 08:30 UTC".
pub fn format_utc(unix_s: i64) -> String {
    let days = unix_s.div_euclid(86_400);
    let rem = unix_s.rem_euclid(86_400);
    let (y, m, d) = crate::crash::civil_from_days(days);
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", y, m, d, rem / 3600, rem % 3600 / 60)
}

// ---------------------------------------------------------------- the request (background thread)

/// Runs curl once and returns `answer(body)`, or NO_ANSWER. Any thread;
/// touches no state. Also used by `vietype --check-update`.
pub fn fetch() -> i32 {
    let Ok(mut child) = Command::new(CURL)
        .args(curl_args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return core::NO_ANSWER;
    };
    let Some(mut out) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return core::NO_ANSWER;
    };
    let child = Arc::new(Mutex::new(child));
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    {
        let child = child.clone();
        let done = done.clone();
        let _ = std::thread::Builder::new().name("vietype update watchdog".into()).spawn(move || {
            let (lock, cvar) = &*done;
            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            let (guard, _) = cvar.wait_timeout_while(guard, Duration::from_secs(WAIT_S), |d| !*d).unwrap_or_else(|e| e.into_inner());
            if !*guard {
                if let Ok(mut c) = child.lock() {
                    let _ = c.kill();
                }
            }
        });
    }
    let mut body = Vec::with_capacity(64 * 1024);
    let mut buf = [0u8; 16 * 1024];
    while body.len() < MAX_BODY {
        match out.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&buf[..n.min(MAX_BODY - body.len())]),
        }
    }
    drop(out);
    let status = {
        let mut c = child.lock().unwrap_or_else(|e| e.into_inner());
        if body.len() >= MAX_BODY {
            let _ = c.kill(); // more than we read: stop it
        }
        c.wait()
    };
    {
        let (lock, cvar) = &*done;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cvar.notify_all();
    }
    match status {
        // A full read that was cut on purpose still counts: the assets come first.
        Ok(st) if st.success() || body.len() >= MAX_BODY => answer(&body),
        _ => core::NO_ANSWER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V080: i32 = 0x5600_0800;
    const V081: i32 = 0x5600_0801;

    fn release(tag: &str, assets: &[&str]) -> Vec<u8> {
        let list: Vec<String> = assets
            .iter()
            .map(|a| {
                format!(
                    "{{\"url\":\"https://api.github.com/x\",\"id\":1,\"name\":\"{}\",\"label\":null,\
                     \"uploader\":{{\"login\":\"tuanopoly\",\"id\":2}},\"content_type\":\"application/zip\",\
                     \"browser_download_url\":\"https://github.com/tuanopoly/vietype/releases/download/{}/{}\"}}",
                    a, tag, a
                )
            })
            .collect();
        format!(
            "{{\n  \"url\": \"x\",\n  \"tag_name\": \"{}\",\n  \"name\": \"vietype-mac-v0.9.9.zip\",\n  \
             \"author\": {{\"login\": \"tuanopoly\", \"name\": \"vietype-mac-v0.8.1.zip\"}},\n  \
             \"assets\": [{}],\n  \"body\": \"notes [with] {{braces}} \\\"vietype-mac-v0.8.1.zip\\\"\"\n}}",
            tag,
            list.join(",")
        )
        .into_bytes()
    }

    #[test]
    fn ticks_match_the_core_day() {
        assert_eq!(ticks(0), 0);
        assert_eq!(ticks(-5), 0);
        // 1970-01-01 in .NET ticks.
        assert_eq!(ticks(1), 621_355_968_010_000_000);
        assert_eq!(ticks(1_000_086_400) - ticks(1_000_000_000), core::DAY_TICKS);
        assert_eq!(ticks(1_000_003_600) - ticks(1_000_000_000), core::HOUR_TICKS);
    }

    #[test]
    fn dates_and_notice() {
        let t0 = 1_765_600_000i64; // Dec 2025
        let n = |on, notice, busy, settled, now: i64, last: i64| core::next(on, notice, busy, settled, ticks(now), ticks(last));
        // Off, busy, or too soon after start: nothing.
        assert_eq!(n(false, false, false, 120, t0, 0), core::WAIT);
        assert_eq!(n(true, false, true, 120, t0, 0), core::WAIT);
        assert_eq!(n(true, false, false, 119, t0, 0), core::WAIT);
        // First time: the notice, not a request.
        assert_eq!(n(true, false, false, 120, t0, 0), core::NOTICE);
        // The notice set last = now: the first request a day later.
        assert_eq!(n(true, true, false, 120, t0 + 3600, t0), core::WAIT);
        assert_eq!(n(true, true, false, 120, t0 + 86_399, t0), core::WAIT);
        assert_eq!(n(true, true, false, 120, t0 + 86_400, t0), core::ASK);
        // At most once a day.
        assert_eq!(n(true, true, false, 120, t0 + 86_400 + 60, t0 + 86_400), core::WAIT);
        // Clock moved back by more than an hour: reset, no request.
        assert_eq!(n(true, true, false, 120, t0 - 7200, t0), core::RESET);
        assert_eq!(n(true, true, false, 120, t0 - 1800, t0), core::WAIT);
    }

    #[test]
    fn versions() {
        assert_eq!(core::parse_version("0.8.0"), V080);
        assert_eq!(current(), core::parse_version(env!("CARGO_PKG_VERSION")));
        assert!(core::is_version(current()));
        assert_eq!(newer_text(true, V081, V080).as_deref(), Some("0.8.1"));
        assert_eq!(newer_text(false, V081, V080), None);
        assert_eq!(newer_text(true, V080, V080), None);
        assert_eq!(newer_text(true, NO_MAC_BUILD, V080), None);
        assert_eq!(newer_text(true, core::NO_ANSWER, V080), None);
        assert!(core::tell(V081, V080, 0));
        assert!(!core::tell(V081, V080, V081)); // told once
        assert!(!core::tell(NO_MAC_BUILD, V080, 0));
    }

    #[test]
    fn asset_matching() {
        assert_eq!(asset_name(V081).as_deref(), Some("vietype-mac-v0.8.1.zip"));
        assert_eq!(asset_name(0), None);
        // A Mac build: the version counts.
        let r = release("v0.8.1", &["vietype-v0.8.1.zip", "vietype-mac-v0.8.1.zip"]);
        assert!(has_asset(&r, "vietype-mac-v0.8.1.zip"));
        assert_eq!(answer(&r), V081);
        // Windows only: the name in the release title, the author and the
        // notes does not count.
        let r = release("v0.8.1", &["vietype-v0.8.1.zip"]);
        assert!(!has_asset(&r, "vietype-mac-v0.8.1.zip"));
        assert_eq!(answer(&r), NO_MAC_BUILD);
        // A Mac zip of another version does not count.
        let r = release("v0.8.1", &["vietype-mac-v0.8.0.zip"]);
        assert_eq!(answer(&r), NO_MAC_BUILD);
        // No assets at all, or none listed.
        assert_eq!(answer(&release("0.8.1", &[])), NO_MAC_BUILD);
        assert_eq!(answer(b"{\"tag_name\":\"v0.8.1\"}"), NO_MAC_BUILD);
        // No version.
        assert_eq!(answer(b"{\"message\":\"API rate limit exceeded\"}"), core::NO_ANSWER);
        assert_eq!(answer(b""), core::NO_ANSWER);
        // Cut off inside the assets.
        let r = release("v0.8.1", &["vietype-v0.8.1.zip", "vietype-mac-v0.8.1.zip"]);
        let cut = r.windows(14).position(|w| w == b"vietype-mac-v0").unwrap();
        assert!(!has_asset(&r[..cut + 5], "vietype-mac-v0.8.1.zip"));
        // A "name" key nested deeper (uploader) is not an asset name.
        let nested = b"{\"tag_name\":\"v0.8.1\",\"assets\":[{\"name\":\"a.zip\",\"uploader\":{\"name\":\"vietype-mac-v0.8.1.zip\"}}]}";
        assert_eq!(answer(nested), NO_MAC_BUILD);
        // Whitespace as GitHub pretty-prints it.
        let pretty = b"{\n \"tag_name\" : \"v0.8.1\",\n \"assets\" : [\n  {\n   \"name\" : \"vietype-mac-v0.8.1.zip\"\n  }\n ]\n}";
        assert_eq!(answer(pretty), V081);
    }

    #[test]
    fn request_names_only_vietype() {
        let a = curl_args();
        assert_eq!(a[0], "-q");
        let ua = a.iter().position(|x| x == "--user-agent").unwrap();
        assert_eq!(a[ua + 1], "vietype");
        assert!(a.iter().any(|x| x == core::API_URL));
        assert!(!a.iter().any(|x| x.contains(env!("CARGO_PKG_VERSION"))));
        assert!(!a.iter().any(|x| x == "-L" || x == "--location"));
        assert_eq!(core::API_URL, "https://api.github.com/repos/tuanopoly/vietype/releases/latest");
        assert!(a.iter().any(|x| x == "--tlsv1.2"));
        assert!(RELEASE_PAGE.starts_with(core::RELEASES_URL));
        assert_eq!(release_url("0.8.1"), "https://github.com/tuanopoly/vietype/releases/tag/v0.8.1");
        assert_eq!(release_url(""), RELEASE_PAGE);
    }

    #[test]
    fn status_lines() {
        let s = status_line(true, true, NO_MAC_BUILD, V080, "2026-12-13 08:30 UTC");
        assert!(s.contains("chưa có bản cho Mac") && s.contains("0.8.0"));
        let s = status_line(true, true, V081, V080, "x");
        assert!(s.contains("0.8.1") && s.contains("Chọn \"Mở trang tải về\""));
        assert!(status_line(false, true, V081, V080, "x").contains("đang tắt"));
        assert_eq!(format_utc(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_utc(1_765_615_800), "2025-12-13 08:50 UTC");
    }
}
