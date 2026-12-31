// Shortcut files for "Nhập từ file..." and "Xuất ra file...": the same two formats as the
// macOS shortcuts window (mac/src/shortcuts_window.rs). Pure text and bytes only: the dialog
// reads and writes the file the user picked, this module never touches a file.
//
// Text (.txt): one shortcut per line, `key = text`. A line splits at the first `=` or tab,
// so a pasted two-column table works. Blank lines are skipped and
// there is no comment syntax. Written as UTF-8, sorted like the list; read as UTF-8 or
// UTF-16 (with or without a BOM).
//
// Registry (.reg): what `reg export HKCU\Software\vietype\Shortcuts` writes. UTF-16 LE with a
// BOM, the "Windows Registry Editor Version 5.00" (or REGEDIT4) header, the
// [HKEY_CURRENT_USER\Software\vietype\Shortcuts] section and `"ko"="không"` lines with \\ and
// \" escapes. Other sections, values that are not strings and bad names are skipped.

use std::collections::HashMap;

use crate::engine::to_lower_invariant;
use crate::features::{self, ShortcutMap};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub pairs: Vec<(String, String)>,
    // Lines or values left out.
    pub skipped: usize,
    // First five rejected line numbers for the text editor's import message.
    pub bad_lines: Vec<usize>,
    // It was a Windows .reg file.
    pub from_windows: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub added: usize,
    pub updated: usize,
    pub same: usize,
    // New keys left out because the list was full.
    pub over_limit: usize,
}

fn fold(k: &str) -> String {
    k.chars().map(to_lower_invariant).collect()
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

// \n, \r\n, \r, U+2028 and U+2029 each end a line.
pub fn lines(text: &str) -> Vec<&str> {
    iter_lines(text).collect()
}

pub fn iter_lines(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let Some((at, sep)) = text.match_indices(['\n', '\r', '\u{2028}', '\u{2029}']).next() else {
            return Some(std::mem::take(&mut text));
        };
        let line = &text[..at];
        text = &text[at + sep.len()..];
        if sep == "\r" {
            text = text.strip_prefix('\n').unwrap_or(text);
        }
        Some(line)
    })
}

// A shortcut can start with đ or another non-ASCII letter. For BOM-less
// files look for the byte order of the separators, not just the first key.
fn utf16_le(bytes: &[u8]) -> Option<bool> {
    let sample = bytes.as_chunks::<2>().0.iter().take(128);
    let (mut le, mut be) = (0, 0);
    for pair in sample {
        match pair {
            [b'=' | b'\t' | b'\n' | b'\r', 0] => return Some(true),
            [0, b'=' | b'\t' | b'\n' | b'\r'] => return Some(false),
            [1..=127, 0] => le += 1,
            [0, 1..=127] => be += 1,
            _ => {}
        }
    }
    (le.max(be) >= 2 && le != be).then_some(le > be)
}

// Bytes to text: UTF-16 LE/BE (BOM, or a NUL-pattern guess for files without one), UTF-8
// with or without a BOM.
pub fn decode(b: &[u8]) -> String {
    fn utf16(b: &[u8], le: bool) -> String {
        let decode = if le { u16::from_le_bytes } else { u16::from_be_bytes };
        let units = b.as_chunks::<2>().0.iter().copied().map(decode);
        char::decode_utf16(units).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
    }
    let s = if b.starts_with(&[0xFF, 0xFE]) {
        utf16(&b[2..], true)
    } else if b.starts_with(&[0xFE, 0xFF]) {
        utf16(&b[2..], false)
    } else if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&b[3..]).into_owned()
    } else if let Some(le) = utf16_le(b) {
        utf16(b, le)
    } else {
        String::from_utf8_lossy(b).into_owned()
    };
    if s.starts_with('\u{FEFF}') {
        s.trim_start_matches('\u{FEFF}').to_string()
    } else {
        s
    }
}

fn separator_at(line: &str) -> Option<usize> {
    match (line.find('='), line.find('\t')) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

// One text line as a shortcut, or None for a blank or bad line (`Some(Err)` for bad).
fn read_line(raw: &str) -> Option<Result<(String, String), ()>> {
    let line = raw.trim_start_matches('\u{FEFF}').trim();
    if line.is_empty() {
        return None;
    }
    let Some(at) = separator_at(line) else {
        return Some(Err(()));
    };
    let key = line[..at].trim();
    Some(checked_pair(key, &line[at + 1..]).ok_or(()))
}

fn checked_pair(key: &str, text: &str) -> Option<(String, String)> {
    if !features::is_shortcut_key(key) || key.contains('=') {
        return None;
    }
    let value: String = text
        .chars()
        .filter(|&c| !c.is_control() && c != '\u{2028}' && c != '\u{2029}')
        .collect();
    let value = value.trim();
    if value.is_empty() || utf16_len(value) > features::MAX_EXPANSION {
        return None;
    }
    Some((key.to_string(), value.to_string()))
}

fn is_reg(text: &str) -> bool {
    iter_lines(text)
        .map(str::trim)
        .find(|l| !l.is_empty())
        .is_some_and(|l| {
            l.eq_ignore_ascii_case("Windows Registry Editor Version 5.00") || l.eq_ignore_ascii_case("REGEDIT4")
        })
}

// A regedit string: `"..."` with \\ and \" escapes. Returns the text and what follows it.
fn reg_quoted(s: &str) -> Option<(String, &str)> {
    let mut it = s.char_indices();
    if it.next()?.1 != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some((i, c)) = it.next() {
        match c {
            '\\' => match it.next()?.1 {
                c @ ('\\' | '"') => out.push(c),
                _ => return None,
            },
            '"' => return Some((out, &s[i + 1..])),
            _ => out.push(c),
        }
    }
    None
}

fn reg_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn parse_reg(text: &str) -> Imported {
    let mut im = Imported {
        from_windows: true,
        ..Default::default()
    };
    let mut inside = false;
    for raw in iter_lines(text) {
        let l = raw.trim();
        if l.starts_with('[') {
            inside = l.eq_ignore_ascii_case(r"[HKEY_CURRENT_USER\Software\vietype\Shortcuts]")
                || l.eq_ignore_ascii_case(r"[HKCU\Software\vietype\Shortcuts]");
            continue;
        }
        if !inside || !l.starts_with('"') {
            continue;
        }
        let Some((name, rest)) = reg_quoted(l) else {
            im.skipped += 1;
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            im.skipped += 1;
            continue;
        };
        let Some((value, tail)) = reg_quoted(rest.trim_start()) else {
            im.skipped += 1;
            continue;
        };
        let tail = tail.trim_start();
        if !tail.is_empty() && !tail.starts_with(';') {
            im.skipped += 1;
            continue;
        }
        match checked_pair(&name, &value) {
            Some(pair) => im.pairs.push(pair),
            None => im.skipped += 1,
        }
    }
    im
}

// Reads a picked file: a Windows .reg export or the text format. `pairs` is empty when the
// file holds no shortcut that vietype can read.
pub fn import(bytes: &[u8]) -> Imported {
    let text = decode(bytes);
    if is_reg(&text) {
        return parse_reg(&text);
    }
    let mut im = Imported::default();
    for (i, raw) in iter_lines(&text).enumerate() {
        match read_line(raw) {
            None => {}
            Some(Ok(pair)) => im.pairs.push(pair),
            Some(Err(())) => {
                im.skipped += 1;
                if im.bad_lines.len() < 5 {
                    im.bad_lines.push(i + 1);
                }
            }
        }
    }
    im
}

// A key with `=` cannot be written in this format (and never fires, since `=` ends a word).
pub fn to_text(map: &ShortcutMap) -> String {
    let mut s = String::new();
    for (k, v) in map.sorted_entries() {
        if k.contains('=') {
            continue;
        }
        s.push_str(&k);
        s.push_str(" = ");
        s.push_str(&v);
        s.push('\n');
    }
    s
}

// The text format, UTF-8 without a BOM, as the Mac writes it.
pub fn export_text(map: &ShortcutMap) -> Vec<u8> {
    to_text(map).into_bytes()
}

// A registry file as regedit writes it (UTF-16 LE with a BOM, CRLF). Opening it on a PC puts
// the shortcuts where vietype for Windows reads them, at its next start.
pub fn export_reg(map: &ShortcutMap) -> Vec<u8> {
    let mut s = String::from(
        "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\vietype\\Shortcuts]\r\n",
    );
    for (k, v) in map.sorted_entries() {
        s.push_str(&format!("\"{}\"=\"{}\"\r\n", reg_escape(&k), reg_escape(&v)));
    }
    s.push_str("\r\n");
    let mut out = vec![0xFF, 0xFE];
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

// Merges imported pairs into the dialog's rows: a row with the same key (without case) gets
// the new text, other keys go at the end while the list has room (MAX_SHORTCUTS).
pub fn merge_rows(rows: &mut Vec<(String, String)>, pairs: &[(String, String)]) -> Merged {
    let mut at: HashMap<String, usize> = HashMap::new();
    for (i, (k, _)) in rows.iter().enumerate() {
        at.entry(fold(k)).or_insert(i);
    }
    let mut m = Merged::default();
    for (k, v) in pairs {
        let folded = fold(k);
        match at.get(&folded) {
            Some(&i) => {
                if rows[i].0 == *k && rows[i].1 == *v {
                    m.same += 1;
                } else {
                    rows[i] = (k.clone(), v.clone());
                    m.updated += 1;
                }
            }
            None => {
                if rows.len() >= features::MAX_SHORTCUTS {
                    m.over_limit += 1;
                    continue;
                }
                at.insert(folded, rows.len());
                rows.push((k.clone(), v.clone()));
                m.added += 1;
            }
        }
    }
    m
}

// Rows to a map, for export and save; later rows with a key already seen are dropped.
pub fn rows_to_map(rows: &[(String, String)]) -> ShortcutMap {
    let mut map = ShortcutMap::new();
    for (k, v) in rows {
        let k = k.trim();
        let v = features::clean_expansion(v);
        if features::is_shortcut_key(k) && !v.is_empty() && !map.contains_key(k) {
            map.insert(k.to_string(), v);
        }
    }
    map
}
