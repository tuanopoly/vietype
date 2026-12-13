// The update check (roadmap U1, decisions D3, D15 and D20). This is the only file of the
// app with network code, and the network code is one function, fetch(). fetch() runs only
// in a process of its own, "vietype.exe --check-update", which main() sends here before it
// starts the app: that process has no keyboard hook, reads no setting and never holds typed
// text. It sends one request, the same for every copy of the app, reads at most 256 KB of the
// answer as bytes, takes three numbers from it and ends. The three numbers are its exit code.

pub const API_URL: &str = "https://api.github.com/repos/tuanopoly/vietype/releases/latest";
pub const RELEASES_URL: &str = "https://github.com/tuanopoly/vietype/releases";
pub const AGENT: &str = "vietype";
pub const CHILD_SWITCH: &str = "--check-update";

pub const NO_ANSWER: i32 = 0;
pub const NO_PLATFORM_BUILD: i32 = 1;
pub const MAX_BODY: usize = 262144;
pub const REQUEST_MS: i32 = 10000;
pub const CHILD_MS: u64 = 20000;
pub const WAIT_MS: u32 = 25000;
pub const SETTLE_TICKS: i32 = 120;
pub const DAY_TICKS: i64 = 864_000_000_000;
pub const HOUR_TICKS: i64 = 36_000_000_000;

pub const WAIT: i32 = 0;
pub const NOTICE: i32 = 1;
pub const ASK: i32 = 2;
pub const RESET: i32 = 3;

pub fn due(now: i64, last: i64) -> bool {
    if last <= 0 {
        return true;
    }
    if last > now {
        return last - now > HOUR_TICKS;
    }
    now - last >= DAY_TICKS
}

pub fn next(on: bool, notice_shown: bool, busy: bool, settled: i32, now: i64, last: i64) -> i32 {
    if !on || busy || settled < SETTLE_TICKS || !due(now, last) {
        return WAIT;
    }
    if !notice_shown {
        return NOTICE;
    }
    if last > now {
        return RESET;
    }
    ASK
}

pub fn encode(major: i32, minor: i32, patch: i32) -> i32 {
    if !(0..=255).contains(&major) || !(0..=255).contains(&minor) || !(0..=255).contains(&patch) {
        return NO_ANSWER;
    }
    0x5600_0000 | (major << 16) | (minor << 8) | patch
}

pub fn is_version(code: i32) -> bool {
    (code >> 24) == 0x56
}

pub fn newer(latest: i32, current: i32) -> bool {
    is_version(latest) && is_version(current) && latest > current
}

pub fn tell(latest: i32, current: i32, told: i32) -> bool {
    newer(latest, current) && latest != told
}

pub fn text(code: i32) -> Option<String> {
    if !is_version(code) {
        return None;
    }
    Some(format!(
        "{}.{}.{}",
        (code >> 16) & 0xFF,
        (code >> 8) & 0xFF,
        code & 0xFF
    ))
}

pub fn status(on: bool, asked: bool, latest: i32, current: i32, when: &str) -> String {
    if !on {
        return "Tự kiểm tra bản mới: đang tắt.".to_string();
    }
    if !asked {
        return "Tự kiểm tra bản mới: đang bật, chưa hỏi GitHub lần nào.".to_string();
    }
    if latest == NO_PLATFORM_BUILD {
        let cur_s = text(current).unwrap_or_default();
        return format!(
            "Lần hỏi gần nhất ({}): bản mới nhất trên GitHub chưa có bản cho Windows. Bạn đang dùng bản {}.",
            when, cur_s
        );
    }
    if !is_version(latest) {
        return format!(
            "Lần hỏi gần nhất ({}) không có câu trả lời. vietype sẽ hỏi lại sau một ngày.",
            when
        );
    }
    let latest_s = text(latest).unwrap_or_default();
    let cur_s = text(current).unwrap_or_default();
    let suffix = if newer(latest, current) {
        " Bấm \"Mở trang tải về\" để lấy bản mới."
    } else {
        ""
    };
    format!(
        "Lần hỏi gần nhất ({}): bản mới nhất trên GitHub là {}, bạn đang dùng bản {}.{}",
        when, latest_s, cur_s, suffix
    )
}

pub fn parse_version(s: &str) -> i32 {
    if s.len() > 11 || !s.is_ascii() {
        return NO_ANSWER;
    }
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let code = read_version(bytes, &mut pos);
    if pos == bytes.len() { code } else { NO_ANSWER }
}

pub fn parse_tag(body: &[u8]) -> i32 {
    let key = b"\"tag_name\"";
    let mut at: Option<usize> = None;
    if body.len() >= key.len() {
        for i in 0..=(body.len() - key.len()) {
            if i > 0
                && !matches!(
                    body[i - 1],
                    b'{' | b',' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                continue;
            }
            if &body[i..i + key.len()] == key {
                at = Some(i + key.len());
                break;
            }
        }
    }
    let Some(at) = at else {
        return NO_ANSWER;
    };
    let mut pos = skip_space(body, at);
    if pos >= body.len() || body[pos] != b':' {
        return NO_ANSWER;
    }
    pos = skip_space(body, pos + 1);
    if pos >= body.len() || body[pos] != b'"' {
        return NO_ANSWER;
    }
    pos += 1;
    if pos < body.len() && body[pos] == b'v' {
        pos += 1;
    }
    let code = read_version(body, &mut pos);
    if pos >= body.len() || body[pos] != b'"' {
        return NO_ANSWER;
    }
    code
}

pub fn merge_result(prev: i32, code: i32, current: i32) -> i32 {
    if is_version(code) || code == NO_PLATFORM_BUILD {
        code
    } else if newer(prev, current) {
        prev
    } else {
        NO_ANSWER
    }
}

/// True if the release JSON lists an asset named exactly `expected_name` in its
/// top-level `"assets"` array. Tracks JSON string boundaries, escapes, and
/// brace/bracket depth so `"assets"` inside another string or nested object
/// cannot match.
pub fn has_asset(body: &[u8], expected_name: &str) -> bool {
    let mut pos = skip_ws(body, 0);
    if body.get(pos) != Some(&b'{') {
        return false;
    }
    pos += 1;
    let mut depth = 1usize; // 1 = top-level release object
    let mut in_assets_array = false;
    let mut last_key_assets = false;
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
                    return false;
                }
                let s = &body[start..i];
                pos = i + 1;
                let after = skip_ws(body, pos);
                let is_key = body.get(after) == Some(&b':');
                if !in_assets_array {
                    if is_key {
                        last_key_assets = depth == 1 && s == b"assets";
                    } else {
                        last_key_assets = false;
                    }
                } else if is_key {
                    // depth 1 = release object, depth 2 = "assets" array, depth 3 = asset object
                    last_key_name = depth == 3 && s == b"name";
                } else {
                    if last_key_name && depth == 3 && s == expected_name.as_bytes() {
                        return true;
                    }
                    last_key_name = false;
                }
                continue;
            }
            b'[' => {
                if !in_assets_array && depth == 1 && last_key_assets {
                    in_assets_array = true;
                }
                last_key_assets = false;
                last_key_name = false;
                depth += 1;
            }
            b'{' => {
                last_key_assets = false;
                last_key_name = false;
                depth += 1;
            }
            b']' | b'}' => {
                last_key_assets = false;
                last_key_name = false;
                if depth == 0 {
                    return false;
                }
                depth -= 1;
                if in_assets_array && depth == 1 {
                    return false;
                }
                if depth == 0 {
                    return false;
                }
            }
            b':' | b' ' | b'\t' | b'\r' | b'\n' => {}
            _ => {
                last_key_assets = false;
                last_key_name = false;
            }
        }
        pos += 1;
    }
    false
}

pub fn parse_release(body: &[u8], asset_prefix: &str) -> i32 {
    let code = parse_tag(body);
    let Some(ver) = text(code) else {
        return NO_ANSWER;
    };
    let expected = format!("{}{}.zip", asset_prefix, ver);
    if has_asset(body, &expected) {
        code
    } else {
        NO_PLATFORM_BUILD
    }
}

fn skip_ws(b: &[u8], mut pos: usize) -> usize {
    while pos < b.len() && matches!(b[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}

fn skip_space(b: &[u8], mut pos: usize) -> usize {
    let end = (pos + 16).min(b.len());
    while pos < end && matches!(b[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}

fn read_version(b: &[u8], pos: &mut usize) -> i32 {
    let major = read_number(b, pos);
    if major < 0 || *pos >= b.len() || b[*pos] != b'.' {
        return NO_ANSWER;
    }
    *pos += 1;
    let minor = read_number(b, pos);
    if minor < 0 || *pos >= b.len() || b[*pos] != b'.' {
        return NO_ANSWER;
    }
    *pos += 1;
    let patch = read_number(b, pos);
    if patch < 0 {
        return NO_ANSWER;
    }
    encode(major, minor, patch)
}

fn read_number(b: &[u8], pos: &mut usize) -> i32 {
    let start = *pos;
    let mut n = 0i32;
    while *pos < b.len() && (*pos - start) < 4 && b[*pos].is_ascii_digit() {
        n = n * 10 + (b[*pos] - b'0') as i32;
        *pos += 1;
    }
    let digits = *pos - start;
    if digits == 0 || digits > 3 || n > 255 || (digits > 1 && b[start] == b'0') {
        return -1;
    }
    n
}

pub fn child() -> i32 {
    std::panic::set_hook(Box::new(|_| {
        std::process::exit(NO_ANSWER);
    }));
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(CHILD_MS));
        std::process::exit(NO_ANSWER);
    });
    std::panic::catch_unwind(fetch).unwrap_or(NO_ANSWER)
}

#[cfg(windows)]
fn fetch() -> i32 {
    use std::ffi::c_void;

    type HInternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const INTERNET_DEFAULT_HTTPS_PORT: u16 = 443;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_OPTION_DISABLE_FEATURE: u32 = 63;
    const WINHTTP_DISABLE_REDIRECTS: u32 = 0x0000_0002;
    const WINHTTP_DISABLE_KEEP_ALIVE: u32 = 0x0000_0008;
    const WINHTTP_OPTION_SECURE_PROTOCOLS: u32 = 84;
    const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2: u32 = 0x0000_0800;
    const WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3: u32 = 0x0000_2000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access_type: u32,
            proxy: *const u16,
            proxy_bypass: *const u16,
            flags: u32,
        ) -> HInternet;
        fn WinHttpSetTimeouts(
            handle: HInternet,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
        fn WinHttpConnect(
            session: HInternet,
            server: *const u16,
            port: u16,
            reserved: u32,
        ) -> HInternet;
        fn WinHttpOpenRequest(
            connect: HInternet,
            verb: *const u16,
            object: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const *const u16,
            flags: u32,
        ) -> HInternet;
        fn WinHttpSetOption(
            handle: HInternet,
            option: u32,
            buffer: *const c_void,
            buffer_len: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            request: HInternet,
            headers: *const u16,
            headers_len: u32,
            optional: *const c_void,
            optional_len: u32,
            total_len: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: HInternet, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: HInternet,
            info_level: u32,
            name: *const u16,
            buffer: *mut c_void,
            buffer_len: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpReadData(
            request: HInternet,
            buffer: *mut c_void,
            to_read: u32,
            read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(handle: HInternet) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // Parse host and path directly from API_URL so API_URL is the single source.
    let bytes = API_URL.as_bytes();
    if bytes.len() <= 8 || bytes[5] != b':' || bytes[6] != b'/' || bytes[7] != b'/' {
        return NO_ANSWER;
    }
    let rest = &API_URL[8..];
    let slash = match rest.find('/') {
        Some(i) => i,
        None => return NO_ANSWER,
    };
    let host_w = wide(&rest[..slash]);
    let path_w = wide(&rest[slash..]);
    let agent_w = wide(AGENT);
    let verb_w = wide("GET");
    let headers_w = wide("Accept: application/vnd.github+json\r\n");

    unsafe {
        let session = WinHttpOpen(
            agent_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return NO_ANSWER;
        }
        let _ = WinHttpSetTimeouts(session, REQUEST_MS, REQUEST_MS, REQUEST_MS, REQUEST_MS);
        let mut protos = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        let _ = WinHttpSetOption(
            session,
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            (&mut protos as *mut u32).cast(),
            4,
        );

        let connect = WinHttpConnect(session, host_w.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0);
        if connect.is_null() {
            WinHttpCloseHandle(session);
            return NO_ANSWER;
        }

        let request = WinHttpOpenRequest(
            connect,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return NO_ANSWER;
        }

        let mut disable = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_KEEP_ALIVE;
        let _ = WinHttpSetOption(
            request,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&mut disable as *mut u32).cast(),
            4,
        );

        let mut code = NO_ANSWER;
        let sent = WinHttpSendRequest(
            request,
            headers_w.as_ptr(),
            (headers_w.len() - 1) as u32,
            std::ptr::null(),
            0,
            0,
            0,
        );
        if sent != 0 && WinHttpReceiveResponse(request, std::ptr::null_mut()) != 0 {
            let mut status: u32 = 0;
            let mut status_len: u32 = 4;
            let ok_status = WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status as *mut u32).cast(),
                &mut status_len,
                std::ptr::null_mut(),
            );
            if ok_status != 0 && status == 200 {
                let mut body = vec![0u8; MAX_BODY];
                let mut total = 0usize;
                while total < body.len() {
                    let mut read: u32 = 0;
                    let ok = WinHttpReadData(
                        request,
                        body[total..].as_mut_ptr().cast(),
                        (body.len() - total) as u32,
                        &mut read,
                    );
                    if ok == 0 || read == 0 {
                        break;
                    }
                    total += read as usize;
                }
                code = parse_release(&body[..total], "vietype-v");
            }
        }

        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);
        code
    }
}

#[cfg(not(windows))]
fn fetch() -> i32 {
    NO_ANSWER
}
