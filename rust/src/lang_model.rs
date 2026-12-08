// Decides whether a finished word was meant as English or Vietnamese.
// LangModel holds word frequencies (Zipf values from wordfreq, CC BY-SA 4.0).
// LangContext tracks whether the line being typed is English or Vietnamese.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::BufRead;

use crate::engine::{self, to_lower_invariant};

pub const BIAS: f64 = 0.0;
pub const EN_FLOOR: f64 = 1.0;
pub const VI_FLOOR: f64 = 3.25;
pub const INVALID: f64 = -20.0;
pub const CHAT_FLOOR: f64 = 1.5;
pub const CHAT_PENALTY: f64 = 1.5;
pub const PAIR_BONUS: f64 = 3.0;
pub const SHORT_WORD_MIN: f64 = 3.5;

const MAX_KEY_BYTES: usize = 255;
const MAX_ENTRIES: usize = 8_000_000;
const MAX_POOL_BYTES: usize = 64 * 1024 * 1024;
const V2_BLOCK_SHIFT: usize = 4;
const V2_BLOCK_SIZE: usize = 1 << V2_BLOCK_SHIFT;

const CHAT_Z: [&str; 4] = ["v", "d", "gi", "g"];

const EMBEDDED_LANG_DATA: &[u8] = include_bytes!("../../assets/lang-data.bin.gz");

thread_local! {
    static LOOKUP_BUF: RefCell<[u8; MAX_KEY_BYTES + 1]> = const { RefCell::new([0u8; MAX_KEY_BYTES + 1]) };
}

pub fn scrub() {
    LOOKUP_BUF.with(|cell| {
        cell.borrow_mut().fill(0);
    });
}

enum Storage {
    Dict {
        en: HashMap<String, f32>,
        vi: HashMap<String, f32>,
        pairs: HashSet<String>,
    },
    V2 {
        data: Vec<u8>,
        en_count: usize,
        vi_count: usize,
        en_lo_off: usize,
        en_hi_off: usize,
        vi_lo_off: usize,
        vi_hi_off: usize,
        en_blocks: Vec<usize>,
        vi_blocks: Vec<usize>,
        en_first: [usize; 257],
        vi_first: [usize; 257],
        en_pal: Vec<f32>,
        vi_pal: Vec<f32>,
        pairs: Vec<u32>,
    },
}

pub struct LangModel {
    storage: Storage,
}

impl LangModel {
    pub fn from_dicts(
        en: HashMap<String, f32>,
        vi: HashMap<String, f32>,
        pairs: HashSet<String>,
    ) -> Self {
        Self {
            storage: Storage::Dict { en, vi, pairs },
        }
    }

    pub fn read_text<R: BufRead>(mut reader: R) -> Result<Self, String> {
        let mut en = HashMap::with_capacity(100_000);
        let mut vi = HashMap::with_capacity(12_000);
        let mut pairs = HashSet::with_capacity(25_000);
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            let mut it = trimmed.split('\t');
            let f0 = match it.next() {
                Some(s) => s,
                None => continue,
            };
            let f1 = match it.next() {
                Some(s) => s,
                None => continue,
            };
            let f2 = match it.next() {
                Some(s) => s,
                None => continue,
            };
            if it.next().is_some() {
                continue;
            }
            if f0 == "p" {
                let mut pair = String::with_capacity(f1.len() + 1 + f2.len());
                pair.push_str(f1);
                pair.push(' ');
                pair.push_str(f2);
                pairs.insert(pair);
                continue;
            }
            let z: f32 = f2.parse().map_err(|_| "Invalid float in table.".to_string())?;
            if f0 == "e" {
                en.insert(f1.to_string(), z);
            } else if f0 == "v" {
                vi.insert(f1.to_string(), z);
            }
        }
        Ok(Self::from_dicts(en, vi, pairs))
    }

    pub fn from_resource() -> Result<Self, String> {
        let raw = tiny_gzip_decompress(EMBEDDED_LANG_DATA, MAX_POOL_BYTES)?;
        Self::read_binary_v2(raw)
    }

    pub fn from_gzip_bytes(gz: &[u8]) -> Result<Self, String> {
        let raw = tiny_gzip_decompress(gz, MAX_POOL_BYTES)?;
        Self::read_binary_v2(raw)
    }

    pub fn read_binary_bytes(data: Vec<u8>) -> Result<Self, String> {
        if data.len() > MAX_POOL_BYTES {
            return Err("Language table too large.".to_string());
        }
        Self::read_binary_v2(data)
    }

    fn read_binary_v2(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < 32 {
            return Err("Truncated VTL2 header.".to_string());
        }
        if &data[0..4] != b"VTL2" {
            return Err("Invalid VTL2 header.".to_string());
        }

        let en_count = read_i32_le(&data, 4);
        let vi_count = read_i32_le(&data, 8);
        let pair_count = read_i32_le(&data, 12);
        let en_pool_len = read_i32_le(&data, 16);
        let vi_pool_len = read_i32_le(&data, 20);
        let en_pal_count = read_i32_le(&data, 24);
        let vi_pal_count = read_i32_le(&data, 28);

        if en_count < 0
            || vi_count < 0
            || pair_count < 0
            || en_pool_len < 0
            || vi_pool_len < 0
            || en_pal_count < 0
            || vi_pal_count < 0
            || (en_count as usize) > MAX_ENTRIES
            || vi_count > 65535
            || (pair_count as usize) > MAX_ENTRIES
            || (en_pool_len as usize) > MAX_POOL_BYTES
            || (vi_pool_len as usize) > MAX_POOL_BYTES
            || en_pal_count > 65535
            || vi_pal_count > 65534
        {
            return Err("Invalid VTL2 counts.".to_string());
        }

        let en_count = en_count as usize;
        let vi_count = vi_count as usize;
        let pair_count = pair_count as usize;
        let en_pool_len = en_pool_len as usize;
        let vi_pool_len = vi_pool_len as usize;
        let en_pal_count = en_pal_count as usize;
        let vi_pal_count = vi_pal_count as usize;

        let fixed_bytes = 32u64
            + (en_pal_count as u64) * 4
            + (vi_pal_count as u64) * 4
            + (en_pool_len as u64)
            + (vi_pool_len as u64)
            + (en_count as u64) * 2
            + (vi_count as u64) * 2;
        if fixed_bytes > data.len() as u64 {
            return Err("Truncated VTL2 payload.".to_string());
        }

        let mut pos = 32usize;
        let en_pal = read_floats(&data, &mut pos, en_pal_count)?;
        let vi_pal = read_floats(&data, &mut pos, vi_pal_count)?;

        let en_pool_off = pos;
        let (en_blocks, en_first) = index_front_coded_pool(&data, en_pool_off, en_pool_len, en_count)?;
        pos += en_pool_len;

        let vi_pool_off = pos;
        let (vi_blocks, vi_first) = index_front_coded_pool(&data, vi_pool_off, vi_pool_len, vi_count)?;
        pos += vi_pool_len;

        let en_lo_off = pos;
        pos += en_count;
        let en_hi_off = pos;
        pos += en_count;
        let vi_lo_off = pos;
        pos += vi_count;
        let vi_hi_off = pos;
        pos += vi_count;

        for i in 0..en_count {
            let idx = (data[en_lo_off + i] as usize) | ((data[en_hi_off + i] as usize) << 8);
            if idx >= en_pal_count {
                return Err("Invalid English palette index.".to_string());
            }
        }
        for i in 0..vi_count {
            let idx = (data[vi_lo_off + i] as usize) | ((data[vi_hi_off + i] as usize) << 8);
            if idx != 0xFFFF && idx >= vi_pal_count {
                return Err("Invalid Vietnamese palette index.".to_string());
            }
        }

        let mut pairs = Vec::with_capacity(pair_count);
        let mut prev = 0u32;
        for i in 0..pair_count {
            let mut delta = 0u32;
            let mut shift = 0u32;
            loop {
                if pos >= data.len() {
                    return Err("Truncated pair deltas.".to_string());
                }
                let b = data[pos];
                pos += 1;
                if shift > 28 || (shift == 28 && (b & 0xF0) != 0) {
                    return Err("Varint overflow.".to_string());
                }
                delta |= ((b & 0x7F) as u32) << shift;
                if (b & 0x80) == 0 {
                    break;
                }
                shift += 7;
            }
            if i > 0 && delta == 0 {
                return Err("Duplicate or unsorted pair.".to_string());
            }
            let val = prev.checked_add(delta).ok_or_else(|| "Pair value overflow.".to_string())?;
            if ((val >> 16) as usize) >= vi_count || ((val & 0xFFFF) as usize) >= vi_count {
                return Err("Pair references invalid token id.".to_string());
            }
            pairs.push(val);
            prev = val;
        }
        if pos != data.len() {
            return Err("Trailing data in VTL2 table.".to_string());
        }

        Ok(Self {
            storage: Storage::V2 {
                data,
                en_count,
                vi_count,
                en_lo_off,
                en_hi_off,
                vi_lo_off,
                vi_hi_off,
                en_blocks,
                vi_blocks,
                en_first,
                vi_first,
                en_pal,
                vi_pal,
                pairs,
            },
        })
    }

    pub fn is_pair_str(&self, first: &str, second: &str) -> bool {
        let a: Vec<char> = first.chars().collect();
        let b: Vec<char> = second.chars().collect();
        self.is_pair(&a, &b)
    }

    pub fn is_pair(&self, first: &[char], second: &[char]) -> bool {
        if first.is_empty() || second.is_empty() {
            return false;
        }
        match &self.storage {
            Storage::V2 {
                data,
                vi_count,
                vi_blocks,
                vi_first,
                pairs,
                ..
            } => {
                if pairs.is_empty() || first.len() > MAX_KEY_BYTES || second.len() > MAX_KEY_BYTES {
                    return false;
                }
                LOOKUP_BUF.with(|cell| {
                    let mut buf = cell.borrow_mut();
                    let Some(l1) = encode_lower_utf8(first, &mut buf[..MAX_KEY_BYTES]) else {
                        return false;
                    };
                    let id1 = find_key_v2(data, vi_blocks, vi_first, *vi_count, &buf[..l1]);
                    if id1 < 0 {
                        return false;
                    }
                    let Some(l2) = encode_lower_utf8(second, &mut buf[..MAX_KEY_BYTES]) else {
                        return false;
                    };
                    let id2 = find_key_v2(data, vi_blocks, vi_first, *vi_count, &buf[..l2]);
                    if id2 < 0 {
                        return false;
                    }
                    contains_pair_v2(pairs, id1 as u32, id2 as u32)
                })
            }
            Storage::Dict { pairs, .. } => {
                let mut key = String::with_capacity(first.len() + second.len() + 1);
                for &c in first {
                    key.push(to_lower_invariant(c));
                }
                key.push(' ');
                for &c in second {
                    key.push(to_lower_invariant(c));
                }
                pairs.contains(&key)
            }
        }
    }

    pub fn find_vi_id(&self, word: &[char]) -> i32 {
        match &self.storage {
            Storage::V2 {
                data,
                vi_count,
                vi_blocks,
                vi_first,
                ..
            } => {
                if word.is_empty() || word.len() > MAX_KEY_BYTES {
                    return -1;
                }
                LOOKUP_BUF.with(|cell| {
                    let mut buf = cell.borrow_mut();
                    let Some(len) = encode_lower_utf8(word, &mut buf[..MAX_KEY_BYTES]) else {
                        return -1;
                    };
                    find_key_v2(data, vi_blocks, vi_first, *vi_count, &buf[..len])
                })
            }
            Storage::Dict { .. } => -2,
        }
    }

    pub fn is_pair_with_ids(
        &self,
        first: &[char],
        first_id: &mut i32,
        second: &[char],
        second_id: &mut i32,
    ) -> bool {
        if first.is_empty() || second.is_empty() {
            return false;
        }
        match &self.storage {
            Storage::V2 { pairs, .. } => {
                if pairs.is_empty() {
                    return false;
                }
                if *first_id == -2 {
                    *first_id = self.find_vi_id(first);
                }
                if *first_id < 0 {
                    return false;
                }
                if *second_id == -2 {
                    *second_id = self.find_vi_id(second);
                }
                if *second_id < 0 {
                    return false;
                }
                contains_pair_v2(pairs, *first_id as u32, *second_id as u32)
            }
            Storage::Dict { .. } => self.is_pair(first, second),
        }
    }

    fn try_en(&self, word: &[char]) -> Option<f32> {
        let utf16_len: usize = word.iter().map(|c| c.len_utf16()).sum();
        match &self.storage {
            Storage::V2 {
                data,
                en_count,
                en_lo_off,
                en_hi_off,
                en_blocks,
                en_first,
                en_pal,
                ..
            } => {
                if word.len() > MAX_KEY_BYTES {
                    return None;
                }
                LOOKUP_BUF.with(|cell| {
                    let mut buf = cell.borrow_mut();
                    let len = encode_lower_utf8(word, &mut buf[..MAX_KEY_BYTES])?;
                    let id = find_key_v2(data, en_blocks, en_first, *en_count, &buf[..len]);
                    if id < 0 {
                        return None;
                    }
                    let id = id as usize;
                    let pal_idx = (data[en_lo_off + id] as usize) | ((data[en_hi_off + id] as usize) << 8);
                    let z = en_pal[pal_idx];
                    if utf16_len > 2 || (z as f64) >= SHORT_WORD_MIN {
                        Some(z)
                    } else {
                        None
                    }
                })
            }
            Storage::Dict { en, .. } => {
                let low: String = word.iter().copied().map(to_lower_invariant).collect();
                let &z = en.get(&low)?;
                if utf16_len > 2 || (z as f64) >= SHORT_WORD_MIN {
                    Some(z)
                } else {
                    None
                }
            }
        }
    }

    fn try_vi(&self, word: &[char]) -> Option<f32> {
        match &self.storage {
            Storage::V2 {
                data,
                vi_count,
                vi_lo_off,
                vi_hi_off,
                vi_blocks,
                vi_first,
                vi_pal,
                ..
            } => {
                if word.len() > MAX_KEY_BYTES {
                    return None;
                }
                LOOKUP_BUF.with(|cell| {
                    let mut buf = cell.borrow_mut();
                    let len = encode_lower_utf8(word, &mut buf[..MAX_KEY_BYTES])?;
                    let id = find_key_v2(data, vi_blocks, vi_first, *vi_count, &buf[..len]);
                    if id < 0 {
                        return None;
                    }
                    let id = id as usize;
                    let pal_idx = (data[vi_lo_off + id] as usize) | ((data[vi_hi_off + id] as usize) << 8);
                    if pal_idx == 0xFFFF {
                        return None;
                    }
                    Some(vi_pal[pal_idx])
                })
            }
            Storage::Dict { vi, .. } => {
                let low: String = word.iter().copied().map(to_lower_invariant).collect();
                vi.get(&low).copied()
            }
        }
    }

    fn try_vi_prefixed(&self, prefix: &str, rest: &[char]) -> Option<f32> {
        match &self.storage {
            Storage::V2 {
                data,
                vi_count,
                vi_lo_off,
                vi_hi_off,
                vi_blocks,
                vi_first,
                vi_pal,
                ..
            } => {
                let p_len = prefix.len();
                if p_len + rest.len() > MAX_KEY_BYTES {
                    return None;
                }
                LOOKUP_BUF.with(|cell| {
                    let mut buf = cell.borrow_mut();
                    buf[..p_len].copy_from_slice(prefix.as_bytes());
                    let len = encode_lower_utf8(rest, &mut buf[p_len..MAX_KEY_BYTES])?;
                    let id = find_key_v2(data, vi_blocks, vi_first, *vi_count, &buf[..p_len + len]);
                    if id < 0 {
                        return None;
                    }
                    let id = id as usize;
                    let pal_idx = (data[vi_lo_off + id] as usize) | ((data[vi_hi_off + id] as usize) << 8);
                    if pal_idx == 0xFFFF {
                        return None;
                    }
                    Some(vi_pal[pal_idx])
                })
            }
            Storage::Dict { vi, .. } => {
                let mut key = String::with_capacity(prefix.len() + rest.len() * 2);
                key.push_str(prefix);
                for &c in rest {
                    key.push(to_lower_invariant(c));
                }
                vi.get(&key).copied()
            }
        }
    }

    pub fn knows_en_str(&self, word: &str) -> bool {
        let a: Vec<char> = word.chars().collect();
        self.knows_en(&a)
    }

    pub fn knows_en(&self, word: &[char]) -> bool {
        self.try_en(word).is_some()
    }

    pub fn emit_en_str(&self, keys: &str) -> f64 {
        let a: Vec<char> = keys.chars().collect();
        self.emit_en(&a)
    }

    pub fn emit_en(&self, keys: &[char]) -> f64 {
        let mut best = self.try_en(keys).map(|z| z as f64).unwrap_or(EN_FLOOR);
        let p = engine::digit_prefix(keys);
        if p > 0 && p < keys.len() {
            if let Some(z) = self.try_en(&keys[p..]) {
                if (z as f64) > best {
                    best = z as f64;
                }
            }
        }
        best + BIAS
    }

    pub fn emit_vi_str(&self, telex: &str) -> f64 {
        let a: Vec<char> = telex.chars().collect();
        let mut ignored = -2;
        self.emit_vi(&a, &mut ignored)
    }

    pub fn emit_vi(&self, telex: &[char], vi_id: &mut i32) -> f64 {
        let p = engine::digit_prefix(telex);
        if p > 0 && p < telex.len() {
            return self.emit_vi_core(&telex[p..], vi_id);
        }
        self.emit_vi_core(telex, vi_id)
    }

    fn emit_vi_core(&self, telex: &[char], vi_id: &mut i32) -> f64 {
        *vi_id = -2;
        if engine::is_valid_vietnamese(telex) {
            let floor = if telex.len() > 1 { VI_FLOOR } else { CHAT_FLOOR };
            match &self.storage {
                Storage::V2 {
                    data,
                    vi_lo_off,
                    vi_hi_off,
                    vi_pal,
                    ..
                } => {
                    *vi_id = self.find_vi_id(telex);
                    if *vi_id < 0 {
                        return floor;
                    }
                    let id = *vi_id as usize;
                    let pal_idx = (data[vi_lo_off + id] as usize) | ((data[vi_hi_off + id] as usize) << 8);
                    return if pal_idx == 0xFFFF { floor } else { vi_pal[pal_idx] as f64 };
                }
                Storage::Dict { .. } => {
                    return self.try_vi(telex).map(|z| z as f64).unwrap_or(floor);
                }
            }
        }
        if telex.is_empty() || !engine::has_marks_chars(telex) {
            return INVALID;
        }
        if !engine::is_chat_spelling(telex) {
            let stroke = telex.len() > 1
                && (telex[0] == 'đ' || telex[0] == 'Đ')
                && !has_marks_from(telex, 1);
            return if stroke { CHAT_FLOOR } else { INVALID };
        }
        let mut best = CHAT_FLOOR;
        let first = to_lower_invariant(telex[0]);
        if first == 'q' {
            if let Some(z) = self.try_vi_prefixed("qu", &telex[1..]) {
                best = best.max((z as f64) - CHAT_PENALTY);
            }
        } else if first == 'z'
            || (first == 'd' && telex.len() > 1 && to_lower_invariant(telex[1]) == 'z')
        {
            let rest_start = if first == 'z' { 1 } else { 2 };
            let rest = &telex[rest_start..];
            for prefix in CHAT_Z {
                if let Some(z) = self.try_vi_prefixed(prefix, rest) {
                    best = best.max((z as f64) - CHAT_PENALTY);
                }
            }
        }
        best
    }

    pub fn vi_score_str(&self, word: &str) -> f64 {
        let a: Vec<char> = word.chars().collect();
        self.vi_score(&a)
    }

    pub fn vi_score(&self, word: &[char]) -> f64 {
        let p = engine::digit_prefix(word);
        if p > 0 && p < word.len() {
            if let Some(z) = self.try_vi(&word[p..]) {
                return z as f64;
            }
        }
        self.try_vi(word).map(|z| z as f64).unwrap_or(INVALID)
    }
}

fn has_marks_from(s: &[char], start: usize) -> bool {
    s[start..].iter().any(|&c| (c as u32) > 127)
}

fn read_i32_le(buf: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
    ])
}

fn read_floats(data: &[u8], pos: &mut usize, count: usize) -> Result<Vec<f32>, String> {
    let mut res = Vec::with_capacity(count);
    for _ in 0..count {
        let o = *pos;
        let f = f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
        if f.is_nan() || f.is_infinite() {
            return Err("Invalid score in VTL2 palette.".to_string());
        }
        res.push(f);
        *pos += 4;
    }
    Ok(res)
}

fn index_front_coded_pool(
    data: &[u8],
    pool_off: usize,
    pool_len: usize,
    count: usize,
) -> Result<(Vec<usize>, [usize; 257]), String> {
    let mut first_byte = [0usize; 257];
    if count == 0 {
        if pool_len != 0 {
            return Err("Non-empty pool for zero entries.".to_string());
        }
        return Ok((Vec::new(), first_byte));
    }
    let num_blocks = (count + V2_BLOCK_SIZE - 1) >> V2_BLOCK_SHIFT;
    let mut blocks = vec![0usize; num_blocks];
    let mut p = pool_off;
    let end = pool_off + pool_len;
    let mut prev_len = 0usize;
    let mut cur_first = 0usize;
    for i in 0..count {
        if (i & (V2_BLOCK_SIZE - 1)) == 0 {
            if p >= end {
                return Err("VTL2 pool truncated at block head.".to_string());
            }
            let blk = i >> V2_BLOCK_SHIFT;
            blocks[blk] = p;
            let len = data[p] as usize;
            p += 1;
            if len > end - p {
                return Err("VTL2 block head exceeds pool.".to_string());
            }
            let fb = if len > 0 { data[p] as usize } else { 0 };
            while cur_first <= fb {
                first_byte[cur_first] = blk;
                cur_first += 1;
            }
            p += len;
            prev_len = len;
        } else {
            if p + 2 > end {
                return Err("VTL2 pool truncated at entry.".to_string());
            }
            let shared = data[p] as usize;
            let suff_len = data[p + 1] as usize;
            p += 2;
            if shared > prev_len || shared + suff_len > MAX_KEY_BYTES || suff_len > end - p {
                return Err("Invalid VTL2 front-coded entry.".to_string());
            }
            p += suff_len;
            prev_len = shared + suff_len;
        }
    }
    while cur_first <= 256 {
        first_byte[cur_first] = num_blocks;
        cur_first += 1;
    }
    if p != end {
        return Err("VTL2 pool length mismatch.".to_string());
    }
    Ok((blocks, first_byte))
}

fn find_key_v2(
    data: &[u8],
    blocks: &[usize],
    first_byte: &[usize; 257],
    total_count: usize,
    q: &[u8],
) -> i32 {
    if total_count == 0 {
        return -1;
    }
    let fb = if !q.is_empty() { q[0] as usize } else { 0 };
    let mut lo = first_byte[fb] as isize;
    if lo > 0 {
        lo -= 1;
    }
    let mut hi = (first_byte[fb + 1] as isize) - 1;
    if hi < lo {
        hi = lo;
    }
    if hi >= blocks.len() as isize {
        hi = (blocks.len() as isize) - 1;
    }

    let mut blk: isize = -1;
    while lo <= hi {
        let mid = (lo + hi) >> 1;
        let off = blocks[mid as usize];
        let a_len = data[off] as usize;
        let cmp = data[off + 1..off + 1 + a_len].cmp(q);
        match cmp {
            std::cmp::Ordering::Equal => return (mid << V2_BLOCK_SHIFT) as i32,
            std::cmp::Ordering::Less => {
                blk = mid;
                lo = mid + 1;
            }
            std::cmp::Ordering::Greater => {
                hi = mid - 1;
            }
        }
    }
    if blk < 0 {
        return -1;
    }

    let blk = blk as usize;
    let base_idx = blk << V2_BLOCK_SHIFT;
    let count_in_blk = (total_count - base_idx).min(V2_BLOCK_SIZE);

    let mut p = blocks[blk];
    let e0_len = data[p] as usize;
    p += 1;
    let mut common = 0usize;
    let min0 = e0_len.min(q.len());
    while common < min0 && data[p + common] == q[common] {
        common += 1;
    }
    p += e0_len;

    for k in 1..count_in_blk {
        let shared = data[p] as usize;
        let suff_len = data[p + 1] as usize;
        p += 2;
        if shared > common {
            p += suff_len;
            continue;
        }
        if shared < common {
            return -1;
        }

        let rem_q = q.len() - common;
        let min_s = suff_len.min(rem_q);
        let mut j = 0usize;
        while j < min_s && data[p + j] == q[common + j] {
            j += 1;
        }
        if j == min_s {
            if suff_len == rem_q {
                return (base_idx + k) as i32;
            }
            if suff_len > rem_q {
                return -1;
            }
            common += suff_len;
        } else {
            if data[p + j] > q[common + j] {
                return -1;
            }
            common += j;
        }
        p += suff_len;
    }
    -1
}

fn contains_pair_v2(pairs: &[u32], id1: u32, id2: u32) -> bool {
    let target = (id1 << 16) | id2;
    pairs.binary_search(&target).is_ok()
}

fn encode_lower_utf8(s: &[char], dst: &mut [u8]) -> Option<usize> {
    let mut p = 0usize;
    let max_end = dst.len();
    for &c in s {
        let lc = to_lower_invariant(c);
        let needed = lc.len_utf8();
        if p + needed > max_end {
            return None;
        }
        lc.encode_utf8(&mut dst[p..p + needed]);
        p += needed;
    }
    Some(p)
}

// Pure-Rust RFC-1952 (GZip) + RFC-1951 (Deflate) decompressor, zero external crates.
const FAST_BITS: usize = 9;
const FAST_MASK: usize = (1 << FAST_BITS) - 1;

const LEN_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct HuffTable {
    fast: [i32; 1 << FAST_BITS],
    count: [i32; 16],
    symbols: Vec<i32>,
}

impl HuffTable {
    fn new(max_syms: usize) -> Self {
        Self {
            fast: [0; 1 << FAST_BITS],
            count: [0; 16],
            symbols: vec![0; max_syms],
        }
    }

    fn build(&mut self, lengths: &[u8]) -> Result<(), String> {
        self.count.fill(0);
        for &l in lengths {
            self.count[l as usize] += 1;
        }
        self.count[0] = 0;

        let mut offs = [0usize; 16];
        let mut left = 1i32;
        for b in 1..=15 {
            left = (left << 1) - self.count[b];
            if left < 0 {
                return Err("Oversubscribed Huffman tree.".to_string());
            }
        }
        let mut sum = 0usize;
        for b in 1..=15 {
            offs[b] = sum;
            sum += self.count[b] as usize;
        }
        for (i, &l) in lengths.iter().enumerate() {
            if l != 0 {
                let lu = l as usize;
                self.symbols[offs[lu]] = i as i32;
                offs[lu] += 1;
            }
        }

        self.fast.fill(0);
        let mut code = 0usize;
        let mut idx = 0usize;
        for b in 1..=FAST_BITS {
            let c = self.count[b] as usize;
            let step = 1usize << b;
            for _ in 0..c {
                let sym = self.symbols[idx];
                idx += 1;
                let rev = reverse_bits(code, b);
                let val = (sym << 4) | (b as i32);
                let mut k = rev;
                while k < (1 << FAST_BITS) {
                    self.fast[k] = val;
                    k += step;
                }
                code += 1;
            }
            code <<= 1;
        }
        Ok(())
    }
}

fn reverse_bits(mut v: usize, bits: usize) -> usize {
    let mut r = 0usize;
    for _ in 0..bits {
        r = (r << 1) | (v & 1);
        v >>= 1;
    }
    r
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u32,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn read_byte_aligned(&mut self) -> Option<u8> {
        self.bit_buf = 0;
        self.bit_count = 0;
        if self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            Some(b)
        } else {
            None
        }
    }

    fn ensure_bits(&mut self, n: u32) -> Result<(), String> {
        while self.bit_count < n {
            if self.pos >= self.data.len() {
                return Err("Unexpected end of gzip stream.".to_string());
            }
            self.bit_buf |= (self.data[self.pos] as u32) << self.bit_count;
            self.pos += 1;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure_bits(n)?;
        let v = self.bit_buf & ((1u32 << n) - 1);
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(v)
    }

    fn align_to_byte(&mut self) {
        let drop = self.bit_count & 7;
        self.bit_buf >>= drop;
        self.bit_count -= drop;
    }

    fn read_u16_aligned(&mut self) -> Result<u16, String> {
        self.align_to_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }

    fn read_u32_aligned(&mut self) -> Result<u32, String> {
        self.align_to_byte();
        let b0 = self.read_bits(8)?;
        let b1 = self.read_bits(8)?;
        let b2 = self.read_bits(8)?;
        let b3 = self.read_bits(8)?;
        Ok(b0 | (b1 << 8) | (b2 << 16) | (b3 << 24))
    }

    fn refill(&mut self) {
        while self.bit_count <= 24 && self.pos < self.data.len() {
            self.bit_buf |= (self.data[self.pos] as u32) << self.bit_count;
            self.pos += 1;
            self.bit_count += 8;
        }
    }

    fn decode(&mut self, t: &HuffTable) -> Result<i32, String> {
        if self.bit_count < 15 {
            self.refill();
        }
        let entry = t.fast[(self.bit_buf as usize) & FAST_MASK];
        if entry != 0 {
            let blen = (entry & 15) as u32;
            if blen > self.bit_count {
                return Err("Unexpected end of Huffman stream.".to_string());
            }
            self.bit_buf >>= blen;
            self.bit_count -= blen;
            return Ok(entry >> 4);
        }
        self.decode_slow(t)
    }

    fn decode_slow(&mut self, t: &HuffTable) -> Result<i32, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for blen in 1..=15 {
            code |= self.read_bits(1)? as i32;
            let c = t.count[blen];
            if code - c < first {
                return Ok(t.symbols[index + (code - first) as usize]);
            }
            index += c as usize;
            first = (first + c) << 1;
            code <<= 1;
        }
        Err("Invalid Huffman code.".to_string())
    }
}

pub fn tiny_gzip_decompress(src: &[u8], max_output: usize) -> Result<Vec<u8>, String> {
    let mut expected_cap = 65536usize;
    if src.len() >= 18 {
        let isz = u32::from_le_bytes([
            src[src.len() - 4],
            src[src.len() - 3],
            src[src.len() - 2],
            src[src.len() - 1],
        ]) as u64;
        if isz <= max_output as u64 && isz <= (src.len() as u64).saturating_mul(1032) {
            expected_cap = isz as usize;
        }
    }

    let mut br = BitReader::new(src);
    let id1 = br.read_byte_aligned().ok_or("Invalid gzip header.")?;
    let id2 = br.read_byte_aligned().ok_or("Invalid gzip header.")?;
    let cm = br.read_byte_aligned().ok_or("Invalid gzip header.")?;
    let flg = br.read_byte_aligned().ok_or("Invalid gzip header.")?;
    if id1 != 0x1F || id2 != 0x8B || cm != 0x08 || (flg & 0xE0) != 0 {
        return Err("Invalid gzip header.".to_string());
    }
    for _ in 0..6 {
        br.read_byte_aligned().ok_or("Truncated gzip header.")?;
    }
    if (flg & 0x04) != 0 {
        let lo = br.read_byte_aligned().ok_or("Truncated gzip extra.")? as usize;
        let hi = br.read_byte_aligned().ok_or("Truncated gzip extra.")? as usize;
        let xlen = lo | (hi << 8);
        for _ in 0..xlen {
            br.read_byte_aligned().ok_or("Truncated gzip extra.")?;
        }
    }
    if (flg & 0x08) != 0 {
        while br.read_byte_aligned().unwrap_or(0) != 0 {}
    }
    if (flg & 0x10) != 0 {
        while br.read_byte_aligned().unwrap_or(0) != 0 {}
    }
    if (flg & 0x02) != 0 {
        let _ = br.read_byte_aligned();
        let _ = br.read_byte_aligned();
    }

    let mut output = Vec::with_capacity(expected_cap);
    let mut lit_table = HuffTable::new(288);
    let mut dist_table = HuffTable::new(32);
    let mut cl_table = HuffTable::new(19);
    let mut code_lens = [0u8; 320];
    let mut cl_lens = [0u8; 19];

    let mut final_block = false;
    while !final_block {
        final_block = br.read_bits(1)? != 0;
        let btype = br.read_bits(2)?;
        if btype == 0 {
            let blen = br.read_u16_aligned()?;
            let nlen = br.read_u16_aligned()?;
            if (blen ^ 0xFFFF) != nlen {
                return Err("Invalid stored deflate block.".to_string());
            }
            let blen = blen as usize;
            if output.len() + blen > max_output {
                return Err("Decompressed language table exceeds limit.".to_string());
            }
            for _ in 0..blen {
                output.push(br.read_bits(8)? as u8);
            }
        } else if btype == 1 || btype == 2 {
            if btype == 1 {
                for b in &mut code_lens[0..=143] {
                    *b = 8;
                }
                for b in &mut code_lens[144..=255] {
                    *b = 9;
                }
                for b in &mut code_lens[256..=279] {
                    *b = 7;
                }
                for b in &mut code_lens[280..=287] {
                    *b = 8;
                }
                for b in &mut code_lens[288..320] {
                    *b = 5;
                }
                lit_table.build(&code_lens[0..288])?;
                dist_table.build(&code_lens[288..320])?;
            } else {
                let hlit = (br.read_bits(5)? + 257) as usize;
                let hdist = (br.read_bits(5)? + 1) as usize;
                let hclen = (br.read_bits(4)? + 4) as usize;
                if hlit > 286 || hdist > 30 {
                    return Err("Invalid dynamic Huffman header.".to_string());
                }
                cl_lens.fill(0);
                for i in 0..hclen {
                    cl_lens[CODE_LEN_ORDER[i]] = br.read_bits(3)? as u8;
                }
                cl_table.build(&cl_lens)?;
                let total = hlit + hdist;
                let mut idx = 0usize;
                while idx < total {
                    let sym = br.decode(&cl_table)?;
                    if sym < 16 {
                        code_lens[idx] = sym as u8;
                        idx += 1;
                    } else {
                        let (val, rep) = if sym == 16 {
                            if idx == 0 {
                                return Err("Invalid repeat code.".to_string());
                            }
                            (code_lens[idx - 1], 3 + br.read_bits(2)? as usize)
                        } else if sym == 17 {
                            (0u8, 3 + br.read_bits(3)? as usize)
                        } else {
                            (0u8, 11 + br.read_bits(7)? as usize)
                        };
                        if idx + rep > total {
                            return Err("Code lengths exceed header.".to_string());
                        }
                        for _ in 0..rep {
                            code_lens[idx] = val;
                            idx += 1;
                        }
                    }
                }
                lit_table.build(&code_lens[0..hlit])?;
                dist_table.build(&code_lens[hlit..hlit + hdist])?;
            }

            loop {
                let sym = br.decode(&lit_table)?;
                if sym < 256 {
                    if output.len() + 1 > max_output {
                        return Err("Decompressed language table exceeds limit.".to_string());
                    }
                    output.push(sym as u8);
                } else if sym == 256 {
                    break;
                } else {
                    let li = (sym - 257) as usize;
                    if li >= LEN_BASE.len() {
                        return Err("Invalid length symbol.".to_string());
                    }
                    let le = LEN_EXTRA[li];
                    let mlen = LEN_BASE[li] + br.read_bits(le)? as usize;

                    let di = br.decode(&dist_table)? as usize;
                    if di >= DIST_BASE.len() {
                        return Err("Invalid distance symbol.".to_string());
                    }
                    let de = DIST_EXTRA[di];
                    let dist = DIST_BASE[di] + br.read_bits(de)? as usize;
                    if dist > output.len() {
                        return Err("Invalid match distance.".to_string());
                    }
                    if output.len() + mlen > max_output {
                        return Err("Decompressed language table exceeds limit.".to_string());
                    }
                    let start = output.len() - dist;
                    if dist >= mlen {
                        output.extend_from_within(start..start + mlen);
                    } else {
                        for k in 0..mlen {
                            let b = output[start + k];
                            output.push(b);
                        }
                    }
                }
            }
        } else {
            return Err("Invalid deflate block type.".to_string());
        }
    }

    let expected_crc = br.read_u32_aligned()?;
    let trailer_size = br.read_u32_aligned()?;
    if (output.len() as u32) != trailer_size {
        return Err("GZip size mismatch.".to_string());
    }
    if compute_crc32(&output) != expected_crc {
        return Err("GZip CRC mismatch.".to_string());
    }
    Ok(output)
}

fn compute_crc32(data: &[u8]) -> u32 {
    let mut tab = [0u32; 256];
    for i in 0..256u32 {
        let mut c = i;
        for _ in 0..8 {
            c = if (c & 1) != 0 {
                0xEDB88320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        tab[i as usize] = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = tab[((crc ^ (b as u32)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

pub struct LangContext {
    ins_vi: f64,
    keep_en: f64,
    ins_en: f64,
    keep_vi: f64,
    decay: f64,
    prior_e: f64,
    prior_v: f64,
    cap: f64,
    acc_e: f64,
    acc_v: f64,
    last_e: f64,
    last_v: f64,
    last_en: f64,
    last_vi: f64,
    last_bonus: f64,
    has: bool,
}

impl Default for LangContext {
    fn default() -> Self {
        Self::new()
    }
}

impl LangContext {
    pub const DEFAULT_INSERT_VI: f64 = 0.02;
    pub const DEFAULT_INSERT_EN: f64 = 0.2;
    pub const DEFAULT_DECAY: f64 = 0.9;
    pub const DEFAULT_PRIOR_VI: f64 = 0.5;
    pub const DEFAULT_CAP: f64 = 4.0;

    pub fn new() -> Self {
        Self::with_params(
            Self::DEFAULT_INSERT_VI,
            Self::DEFAULT_INSERT_EN,
            Self::DEFAULT_DECAY,
            Self::DEFAULT_PRIOR_VI,
            Self::DEFAULT_CAP,
        )
    }

    pub fn with_params(insert_vi: f64, insert_en: f64, decay: f64, prior_vi: f64, cap: f64) -> Self {
        Self {
            ins_vi: insert_vi.log10(),
            keep_en: (1.0 - insert_vi).log10(),
            ins_en: insert_en.log10(),
            keep_vi: (1.0 - insert_en).log10(),
            decay,
            prior_e: (1.0 - prior_vi).log10(),
            prior_v: prior_vi.log10(),
            cap,
            acc_e: 0.0,
            acc_v: 0.0,
            last_e: 0.0,
            last_v: 0.0,
            last_en: 0.0,
            last_vi: 0.0,
            last_bonus: 0.0,
            has: false,
        }
    }

    pub fn reset(&mut self) {
        self.has = false;
        self.acc_e = 0.0;
        self.acc_v = 0.0;
    }

    pub fn step(&mut self, emit_en: f64, emit_vi: f64) -> (bool, Option<bool>) {
        self.step_with_bonus(emit_en, emit_vi, 0.0)
    }

    pub fn step_with_bonus(&mut self, emit_en: f64, emit_vi: f64, pair_bonus: f64) -> (bool, Option<bool>) {
        let mut prev_vi = None;
        let word_e = log_add(
            self.keep_en + emit_en,
            self.ins_vi + emit_vi.min(self.cap) + pair_bonus,
        );
        let word_v = log_add(
            self.keep_vi + emit_vi + pair_bonus,
            self.ins_en + emit_en.min(self.cap),
        );
        if self.has {
            prev_vi = Some(self.is_vi(
                self.prior_e + self.acc_e + word_e,
                self.prior_v + self.acc_v + word_v,
                self.last_en,
                self.last_vi,
                self.last_bonus.max(pair_bonus),
            ));
            self.acc_e = self.decay * (self.acc_e + self.last_e);
            self.acc_v = self.decay * (self.acc_v + self.last_v);
            let m = self.acc_e.max(self.acc_v);
            self.acc_e -= m;
            self.acc_v -= m;
        }
        let vi = self.is_vi(
            self.prior_e + self.acc_e,
            self.prior_v + self.acc_v,
            emit_en,
            emit_vi,
            pair_bonus,
        );
        self.last_e = word_e;
        self.last_v = word_v;
        self.last_en = emit_en;
        self.last_vi = emit_vi;
        self.last_bonus = pair_bonus;
        self.has = true;
        (vi, prev_vi)
    }

    fn is_vi(&self, line_e: f64, line_v: f64, emit_en: f64, emit_vi: f64, bonus: f64) -> bool {
        log_add(
            line_e + self.ins_vi + emit_vi.min(self.cap),
            line_v + self.keep_vi + emit_vi,
        ) + bonus
            >= log_add(
                line_e + self.keep_en + emit_en,
                line_v + self.ins_en + emit_en.min(self.cap),
            )
    }
}

fn log_add(a: f64, b: f64) -> f64 {
    let (m, diff) = if a >= b { (a, b - a) } else { (b, a - b) };
    if diff <= -16.0 {
        return m;
    }
    m + (1.0 + 10.0f64.powf(diff)).log10()
}
