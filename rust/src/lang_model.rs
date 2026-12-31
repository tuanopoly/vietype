// Decides whether a finished word was meant as English or Vietnamese.
// LangModel holds word frequencies (Zipf values from wordfreq, CC BY-SA 4.0).
// LangContext tracks whether the line being typed is English or Vietnamese.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::mem::MaybeUninit;
use std::sync::LazyLock;

use crate::engine::{self, to_lower_invariant};

pub const BIAS: f64 = 0.0;
pub const EN_FLOOR: f64 = 1.0;
pub const VI_FLOOR: f64 = 2.0;
pub const INVALID: f64 = -20.0;
pub const CHAT_FLOOR: f64 = 1.5;
pub const CHAT_PENALTY: f64 = 1.5;
pub const PAIR_BONUS: f64 = 4.0;
pub const SHORT_WORD_MIN: f64 = 3.5;

const MAX_KEY_BYTES: usize = 255;
const MAX_ENTRIES: usize = 8_000_000;
const MAX_POOL_BYTES: usize = 64 * 1024 * 1024;
const V2_BLOCK_SHIFT: usize = 4;
const V2_BLOCK_SIZE: usize = 1 << V2_BLOCK_SHIFT;

const CHAT_Z: [&str; 4] = ["v", "d", "gi", "g"];

#[cfg(not(feature = "external-lang-data"))]
const EMBEDDED_LANG_DATA: &[u8] = include_bytes!("../../assets/lang-data.bin.gz");

// Stack-backed lowercase UTF-8 key buffer. Uses MaybeUninit so unused bytes are
// never zeroed on entry; Drop scrubs only the written prefix `0..len`.
struct StackKeyBuf {
    buf: [MaybeUninit<u8>; MAX_KEY_BYTES + 1],
    len: usize,
}

impl StackKeyBuf {
    #[inline(always)]
    fn new() -> Self {
        Self {
            buf: [const { MaybeUninit::uninit() }; MAX_KEY_BYTES + 1],
            len: 0,
        }
    }

    #[inline(always)]
    fn write_lower(&mut self, start: usize, s: &[char]) -> Option<usize> {
        let n = encode_lower_utf8_uninit(s, &mut self.buf[start..MAX_KEY_BYTES])?;
        let total = start + n;
        if total > self.len {
            self.len = total;
        }
        Some(n)
    }

    #[inline(always)]
    fn write_prefix(&mut self, prefix: &[u8]) {
        for (slot, &b) in self.buf[..prefix.len()].iter_mut().zip(prefix.iter()) {
            slot.write(b);
        }
        if prefix.len() > self.len {
            self.len = prefix.len();
        }
    }

    #[inline(always)]
    fn slice(&self, n: usize) -> &[u8] {
        // SAFETY: callers only pass n <= self.len where 0..self.len are initialized.
        unsafe { std::slice::from_raw_parts(self.buf.as_ptr() as *const u8, n) }
    }
}

impl Drop for StackKeyBuf {
    #[inline(always)]
    fn drop(&mut self) {
        for slot in &mut self.buf[..self.len] {
            slot.write(0);
        }
    }
}

#[inline(always)]
pub fn scrub() {}

const HT_EMPTY: u32 = u32::MAX;
const HT_ID_BITS: u32 = 18;
const HT_ID_MASK: u32 = (1 << HT_ID_BITS) - 1;
const HT_TAG_MASK: u32 = (1 << (32 - HT_ID_BITS)) - 1;

enum Storage {
    Dict {
        en: HashMap<String, f32>,
        vi: HashMap<String, f32>,
        pairs: HashSet<String>,
    },
    V2 {
        en_pool: Vec<u8>,
        en_count: usize,
        en_max_len: usize,
        en_pal_idx: Vec<u16>,
        vi_pal_idx: Vec<u16>,
        en_blocks: Vec<u32>,
        en_ht: Vec<u32>,
        vi_keys: Vec<u8>,
        vi_key_off: Vec<u32>,
        vi_ht: Vec<u32>,
        en_pal: Vec<f32>,
        vi_pal: Vec<f32>,
        pair_off: Vec<u32>,
        pair_id2: Vec<u16>,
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

    #[cfg(not(feature = "external-lang-data"))]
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

        let en_pool = data[pos..pos + en_pool_len].to_vec();
        let (en_blocks, en_ht, en_max_len) = index_front_coded_en(&en_pool, en_count)?;
        pos += en_pool_len;

        let vi_pool_off = pos;
        let (mut vi_keys, vi_key_off, vi_ht) = unpack_vi_pool(&data, vi_pool_off, vi_pool_len, vi_count)?;
        vi_keys.shrink_to_fit();
        pos += vi_pool_len;

        let en_lo_off = pos;
        pos += en_count;
        let en_hi_off = pos;
        pos += en_count;
        let vi_lo_off = pos;
        pos += vi_count;
        let vi_hi_off = pos;
        pos += vi_count;

        let mut en_pal_idx = Vec::with_capacity(en_count);
        for i in 0..en_count {
            let idx = (data[en_lo_off + i] as usize) | ((data[en_hi_off + i] as usize) << 8);
            if idx >= en_pal_count {
                return Err("Invalid English palette index.".to_string());
            }
            en_pal_idx.push(idx as u16);
        }
        let mut vi_pal_idx = Vec::with_capacity(vi_count);
        for i in 0..vi_count {
            let idx = (data[vi_lo_off + i] as usize) | ((data[vi_hi_off + i] as usize) << 8);
            if idx != 0xFFFF && idx >= vi_pal_count {
                return Err("Invalid Vietnamese palette index.".to_string());
            }
            vi_pal_idx.push(idx as u16);
        }

        let mut pair_id2 = Vec::with_capacity(pair_count);
        let mut pair_off = vec![0u32; vi_count + 1];
        let mut prev = 0u32;
        let mut cur_id1 = 0usize;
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
            let id1 = (val >> 16) as usize;
            let id2 = (val & 0xFFFF) as usize;
            if id1 >= vi_count || id2 >= vi_count {
                return Err("Pair references invalid token id.".to_string());
            }
            while cur_id1 <= id1 {
                pair_off[cur_id1] = i as u32;
                cur_id1 += 1;
            }
            pair_id2.push(id2 as u16);
            prev = val;
        }
        while cur_id1 <= vi_count {
            pair_off[cur_id1] = pair_count as u32;
            cur_id1 += 1;
        }
        if pos != data.len() {
            return Err("Trailing data in VTL2 table.".to_string());
        }

        drop(data);

        Ok(Self {
            storage: Storage::V2 {
                en_pool,
                en_count,
                en_max_len,
                en_pal_idx,
                vi_pal_idx,
                en_blocks,
                en_ht,
                vi_keys,
                vi_key_off,
                vi_ht,
                en_pal,
                vi_pal,
                pair_off,
                pair_id2,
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
                vi_keys,
                vi_key_off,
                vi_ht,
                pair_off,
                pair_id2,
                ..
            } => {
                if pair_id2.is_empty() || first.len() > MAX_KEY_BYTES || second.len() > MAX_KEY_BYTES {
                    return false;
                }
                let mut kb = StackKeyBuf::new();
                let Some(l1) = kb.write_lower(0, first) else {
                    return false;
                };
                let id1 = find_vi_flat(vi_keys, vi_key_off, vi_ht, kb.slice(l1));
                if id1 < 0 {
                    return false;
                }
                let id1 = id1 as usize;
                if pair_off[id1] == pair_off[id1 + 1] {
                    return false;
                }
                let Some(l2) = kb.write_lower(0, second) else {
                    return false;
                };
                let id2 = find_vi_flat(vi_keys, vi_key_off, vi_ht, kb.slice(l2));
                if id2 < 0 {
                    return false;
                }
                contains_pair_v2(pair_off, pair_id2, id1, id2 as u16)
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
                vi_keys,
                vi_key_off,
                vi_ht,
                ..
            } => {
                if word.is_empty() || word.len() > MAX_KEY_BYTES {
                    return -1;
                }
                let mut kb = StackKeyBuf::new();
                let Some(len) = kb.write_lower(0, word) else {
                    return -1;
                };
                find_vi_flat(vi_keys, vi_key_off, vi_ht, kb.slice(len))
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
            Storage::V2 {
                pair_off, pair_id2, ..
            } => {
                if pair_id2.is_empty() {
                    return false;
                }
                if *first_id == -2 {
                    *first_id = self.find_vi_id(first);
                }
                if *first_id < 0 {
                    return false;
                }
                let id1 = *first_id as usize;
                if id1 + 1 >= pair_off.len() || pair_off[id1] == pair_off[id1 + 1] {
                    return false;
                }
                if *second_id == -2 {
                    *second_id = self.find_vi_id(second);
                }
                if *second_id < 0 || *second_id as usize + 1 >= pair_off.len() {
                    return false;
                }
                contains_pair_v2(pair_off, pair_id2, id1, *second_id as u16)
            }
            Storage::Dict { .. } => self.is_pair(first, second),
        }
    }

    fn try_en(&self, word: &[char]) -> Option<f32> {
        match &self.storage {
            Storage::V2 {
                en_pool,
                en_count,
                en_max_len,
                en_pal_idx,
                en_blocks,
                en_ht,
                en_pal,
                ..
            } => {
                if word.len() > *en_max_len || word.len() > MAX_KEY_BYTES {
                    return None;
                }
                let mut kb = StackKeyBuf::new();
                let len = kb.write_lower(0, word)?;
                if len > *en_max_len {
                    return None;
                }
                let id = find_en_v2(en_pool, en_blocks, en_ht, *en_count, kb.slice(len));
                if id < 0 {
                    return None;
                }
                let z = en_pal[en_pal_idx[id as usize] as usize];
                if word.len() > 2
                    || (z as f64) >= SHORT_WORD_MIN
                    || word.iter().map(|c| c.len_utf16()).sum::<usize>() > 2
                {
                    Some(z)
                } else {
                    None
                }
            }
            Storage::Dict { en, .. } => {
                let low: String = word.iter().copied().map(to_lower_invariant).collect();
                let &z = en.get(&low)?;
                if word.len() > 2
                    || (z as f64) >= SHORT_WORD_MIN
                    || word.iter().map(|c| c.len_utf16()).sum::<usize>() > 2
                {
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
                vi_pal_idx,
                vi_keys,
                vi_key_off,
                vi_ht,
                vi_pal,
                ..
            } => {
                if word.len() > MAX_KEY_BYTES {
                    return None;
                }
                let mut kb = StackKeyBuf::new();
                let len = kb.write_lower(0, word)?;
                let id = find_vi_flat(vi_keys, vi_key_off, vi_ht, kb.slice(len));
                if id < 0 {
                    return None;
                }
                let pal_idx = vi_pal_idx[id as usize] as usize;
                if pal_idx == 0xFFFF {
                    return None;
                }
                Some(vi_pal[pal_idx])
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
                vi_pal_idx,
                vi_keys,
                vi_key_off,
                vi_ht,
                vi_pal,
                ..
            } => {
                let p_len = prefix.len();
                if p_len + rest.len() > MAX_KEY_BYTES {
                    return None;
                }
                let mut kb = StackKeyBuf::new();
                kb.write_prefix(prefix.as_bytes());
                let len = kb.write_lower(p_len, rest)?;
                let id = find_vi_flat(vi_keys, vi_key_off, vi_ht, kb.slice(p_len + len));
                if id < 0 {
                    return None;
                }
                let pal_idx = vi_pal_idx[id as usize] as usize;
                if pal_idx == 0xFFFF {
                    return None;
                }
                Some(vi_pal[pal_idx])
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

    pub fn try_emit_en(&self, keys: &[char]) -> Option<f64> {
        let mut best = self.try_en(keys)? as f64;
        let p = engine::digit_prefix(keys);
        if p > 0 && p < keys.len() {
            if let Some(z) = self.try_en(&keys[p..]) {
                if (z as f64) > best {
                    best = z as f64;
                }
            }
        }
        Some(best + BIAS)
    }

    pub fn emit_en_with_known(&self, keys: &[char]) -> (f64, bool) {
        let direct = self.try_en(keys);
        let known = direct.is_some();
        let mut best = direct.map(|z| z as f64).unwrap_or(EN_FLOOR);
        let p = engine::digit_prefix(keys);
        if p > 0 && p < keys.len() {
            if let Some(z) = self.try_en(&keys[p..]) {
                if (z as f64) > best {
                    best = z as f64;
                }
            }
        }
        (best + BIAS, known)
    }

    pub fn emit_en_str(&self, keys: &str) -> f64 {
        let a: Vec<char> = keys.chars().collect();
        self.emit_en(&a)
    }

    pub fn emit_en(&self, keys: &[char]) -> f64 {
        self.emit_en_with_known(keys).0
    }

    pub fn emit_vi_str(&self, telex: &str) -> f64 {
        let a: Vec<char> = telex.chars().collect();
        let mut ignored = -2;
        self.emit_vi(&a, &mut ignored)
    }

    pub fn emit_vi(&self, telex: &[char], vi_id: &mut i32) -> f64 {
        let p = engine::digit_prefix(telex);
        let slice = if p > 0 && p < telex.len() {
            &telex[p..]
        } else {
            telex
        };
        if slice.is_empty() {
            *vi_id = -2;
            return INVALID;
        }
        engine::with_decomposed_slice(slice, |vc| self.emit_vi_core(slice, vc, vi_id))
    }

    pub fn emit_vi_with_vchars(&self, telex: &[char], vchars: &[engine::VChar], vi_id: &mut i32) -> f64 {
        let p = engine::digit_prefix(telex);
        let slice = if p > 0 && p < telex.len() {
            &telex[p..]
        } else {
            telex
        };
        if slice.is_empty() {
            *vi_id = -2;
            return INVALID;
        }
        if vchars.len() == slice.len() {
            self.emit_vi_core(slice, vchars, vi_id)
        } else {
            engine::with_decomposed_slice(slice, |vc| self.emit_vi_core(slice, vc, vi_id))
        }
    }

    fn emit_vi_core(&self, telex: &[char], vchars: &[engine::VChar], vi_id: &mut i32) -> f64 {
        *vi_id = -2;
        if engine::is_valid_vietnamese_vchars(vchars) {
            let floor = if telex.len() > 1 { VI_FLOOR } else { CHAT_FLOOR };
            match &self.storage {
                Storage::V2 {
                    vi_pal_idx,
                    vi_pal,
                    ..
                } => {
                    *vi_id = self.find_vi_id(telex);
                    if *vi_id < 0 {
                        return floor;
                    }
                    let pal_idx = vi_pal_idx[*vi_id as usize] as usize;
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
        if !engine::is_chat_spelling_vchars(vchars) {
            let stroke = telex.len() > 1
                && (telex[0] == 'đ' || telex[0] == 'Đ')
                && !has_marks_from(telex, 1)
                && (telex.len() <= 4 || !engine::has_vowel_chars(telex));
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

#[inline(always)]
fn hash_bytes(q: &[u8]) -> u64 {
    let mut h: u64 = 0x517c_c1b7_2722_0a95 ^ (q.len() as u64);
    let mut i = 0usize;
    let len = q.len();
    while i + 8 <= len {
        let w = u64::from_le_bytes(q[i..i + 8].try_into().unwrap());
        h = (h.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
        i += 8;
    }
    if i + 4 <= len {
        let w = u32::from_le_bytes(q[i..i + 4].try_into().unwrap()) as u64;
        h = (h.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
        i += 4;
    }
    if i < len {
        let mut tail = 0u64;
        let mut shift = 0u32;
        while i < len {
            tail |= (q[i] as u64) << shift;
            shift += 8;
            i += 1;
        }
        h = (h.rotate_left(5) ^ tail).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h
}

#[inline]
fn ht_insert(ht: &mut [u32], id: usize, key: &[u8]) {
    let h = hash_bytes(key);
    let tag = ((h >> 32) as u32) & HT_TAG_MASK;
    let entry = (tag << HT_ID_BITS) | (id as u32);
    let mask = ht.len() - 1;
    let mut slot = (h as usize) & mask;
    while ht[slot] != HT_EMPTY {
        slot = (slot + 1) & mask;
    }
    ht[slot] = entry;
}

fn walk_front_coded_pool(
    data: &[u8],
    pool_off: usize,
    pool_len: usize,
    count: usize,
    mut on_entry: impl FnMut(usize, Option<u32>, &[u8]),
) -> Result<(), String> {
    if count == 0 {
        return if pool_len == 0 {
            Ok(())
        } else {
            Err("Non-empty pool for zero entries.".to_string())
        };
    }
    let mut key_buf = [0u8; MAX_KEY_BYTES];
    let mut p = pool_off;
    let end = pool_off + pool_len;
    let mut prev_len = 0usize;
    for i in 0..count {
        let (blk_off, cur_len) = if (i & (V2_BLOCK_SIZE - 1)) == 0 {
            if p >= end {
                return Err("VTL2 pool truncated at block head.".to_string());
            }
            let head = p as u32;
            let len = data[p] as usize;
            p += 1;
            if len > end - p {
                return Err("VTL2 block head exceeds pool.".to_string());
            }
            key_buf[..len].copy_from_slice(&data[p..p + len]);
            p += len;
            (Some(head), len)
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
            key_buf[shared..shared + suff_len].copy_from_slice(&data[p..p + suff_len]);
            p += suff_len;
            (None, shared + suff_len)
        };
        on_entry(i, blk_off, &key_buf[..cur_len]);
        prev_len = cur_len;
    }
    if p != end {
        return Err("VTL2 pool length mismatch.".to_string());
    }
    Ok(())
}

fn index_front_coded_en(
    en_pool: &[u8],
    count: usize,
) -> Result<(Vec<u32>, Vec<u32>, usize), String> {
    if count == 0 {
        walk_front_coded_pool(en_pool, 0, en_pool.len(), 0, |_, _, _| {})?;
        return Ok((Vec::new(), Vec::new(), 0));
    }
    if count >= (HT_ID_MASK as usize) {
        return Err("Too many English entries for compact index.".to_string());
    }
    let num_blocks = (count + V2_BLOCK_SIZE - 1) >> V2_BLOCK_SHIFT;
    let mut blocks = vec![0u32; num_blocks];
    // Keep at least one slot in four empty. The bundled 94,140 keys then
    // fit in 131,072 slots, saving 512 KiB over a half-full table.
    let cap = (count + count.div_ceil(3)).next_power_of_two().max(16);
    let mut ht = vec![HT_EMPTY; cap];
    let mut max_len = 0usize;
    walk_front_coded_pool(en_pool, 0, en_pool.len(), count, |i, blk_off, key| {
        if let Some(off) = blk_off {
            blocks[i >> V2_BLOCK_SHIFT] = off;
        }
        if key.len() > max_len {
            max_len = key.len();
        }
        ht_insert(&mut ht, i, key);
    })?;
    Ok((blocks, ht, max_len))
}

// Concatenated UTF-8 words, offsets, and hash slots.
type ViIndex = (Vec<u8>, Vec<u32>, Vec<u32>);

fn unpack_vi_pool(
    data: &[u8],
    pool_off: usize,
    pool_len: usize,
    count: usize,
) -> Result<ViIndex, String> {
    if count == 0 {
        walk_front_coded_pool(data, pool_off, pool_len, 0, |_, _, _| {})?;
        return Ok((Vec::new(), vec![0], Vec::new()));
    }
    let mut keys = Vec::with_capacity(pool_len * 2);
    let mut off = Vec::with_capacity(count + 1);
    let mut cap = 16usize;
    let min_cap = count * 2 + 1;
    while cap < min_cap {
        cap <<= 1;
    }
    let mut ht = vec![HT_EMPTY; cap];
    walk_front_coded_pool(data, pool_off, pool_len, count, |i, _, key| {
        off.push(keys.len() as u32);
        keys.extend_from_slice(key);
        ht_insert(&mut ht, i, key);
    })?;
    off.push(keys.len() as u32);
    Ok((keys, off, ht))
}

#[inline]
fn find_vi_flat(keys: &[u8], off: &[u32], ht: &[u32], q: &[u8]) -> i32 {
    if ht.is_empty() {
        return -1;
    }
    let h = hash_bytes(q);
    let mask = ht.len() - 1;
    let want_tag = (((h >> 32) as u32) & HT_TAG_MASK) << HT_ID_BITS;
    let mut slot = (h as usize) & mask;
    loop {
        let entry = ht[slot];
        if entry == HT_EMPTY {
            return -1;
        }
        if (entry & !HT_ID_MASK) == want_tag {
            let id = (entry & HT_ID_MASK) as usize;
            let s = off[id] as usize;
            let e = off[id + 1] as usize;
            if &keys[s..e] == q {
                return id as i32;
            }
        }
        slot = (slot + 1) & mask;
    }
}

#[inline]
fn verify_key_v2(en_pool: &[u8], blocks: &[u32], id: usize, q: &[u8]) -> bool {
    let blk = id >> V2_BLOCK_SHIFT;
    let k = id & (V2_BLOCK_SIZE - 1);
    let mut p = blocks[blk] as usize;
    let e0_len = en_pool[p] as usize;
    p += 1;
    if k == 0 {
        return e0_len == q.len() && &en_pool[p..p + e0_len] == q;
    }
    let mut buf = [const { MaybeUninit::<u8>::uninit() }; MAX_KEY_BYTES];
    let dst = buf.as_mut_ptr() as *mut u8;
    // SAFETY: walk_front_coded_pool validated e0_len <= MAX_KEY_BYTES and all pool bounds
    // at load time, and each subsequent entry has shared <= cur_len and shared + suff_len <= MAX_KEY_BYTES.
    unsafe {
        std::ptr::copy_nonoverlapping(en_pool.as_ptr().add(p), dst, e0_len);
    }
    p += e0_len;
    let mut cur_len = e0_len;
    for _ in 1..=k {
        let shared = en_pool[p] as usize;
        let suff_len = en_pool[p + 1] as usize;
        p += 2;
        unsafe {
            std::ptr::copy_nonoverlapping(en_pool.as_ptr().add(p), dst.add(shared), suff_len);
        }
        p += suff_len;
        cur_len = shared + suff_len;
    }
    if cur_len != q.len() {
        return false;
    }
    // SAFETY: bytes 0..cur_len have all been initialized above.
    let assembled = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, cur_len) };
    assembled == q
}

#[inline]
fn find_en_v2(data: &[u8], blocks: &[u32], ht: &[u32], total_count: usize, q: &[u8]) -> i32 {
    if total_count == 0 || ht.is_empty() {
        return -1;
    }
    let h = hash_bytes(q);
    let mask = ht.len() - 1;
    let want_tag = (((h >> 32) as u32) & HT_TAG_MASK) << HT_ID_BITS;
    let mut slot = (h as usize) & mask;
    loop {
        let entry = ht[slot];
        if entry == HT_EMPTY {
            return -1;
        }
        if (entry & !HT_ID_MASK) == want_tag {
            let id = (entry & HT_ID_MASK) as usize;
            if verify_key_v2(data, blocks, id, q) {
                return id as i32;
            }
        }
        slot = (slot + 1) & mask;
    }
}

#[inline]
fn contains_pair_v2(pair_off: &[u32], pair_id2: &[u16], id1: usize, id2: u16) -> bool {
    let start = pair_off[id1] as usize;
    let end = pair_off[id1 + 1] as usize;
    let slice = &pair_id2[start..end];
    if slice.len() <= 16 {
        for &v in slice {
            if v == id2 {
                return true;
            }
            if v > id2 {
                return false;
            }
        }
        false
    } else {
        slice.binary_search(&id2).is_ok()
    }
}

#[inline]
fn encode_lower_utf8_uninit(s: &[char], dst: &mut [MaybeUninit<u8>]) -> Option<usize> {
    let mut p = 0usize;
    let max_end = dst.len();
    for &c in s {
        if c.is_ascii() {
            if p >= max_end {
                return None;
            }
            dst[p].write(c.to_ascii_lowercase() as u8);
            p += 1;
            continue;
        }
        let lc = to_lower_invariant(c);
        let needed = lc.len_utf8();
        if p + needed > max_end {
            return None;
        }
        let mut tmp = [0u8; 4];
        let enc = lc.encode_utf8(&mut tmp);
        for (slot, &b) in dst[p..p + needed].iter_mut().zip(enc.as_bytes()) {
            slot.write(b);
        }
        p += needed;
    }
    Some(p)
}

// Pure-Rust RFC-1952 (GZip) + RFC-1951 (Deflate) decompressor, zero external crates.
const FAST_BITS: usize = 10;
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
        for &count in &self.count[1..] {
            left = (left << 1) - count;
            if left < 0 {
                return Err("Oversubscribed Huffman tree.".to_string());
            }
        }
        let mut sum = 0usize;
        for (offset, &count) in offs[1..].iter_mut().zip(&self.count[1..]) {
            *offset = sum;
            sum += count as usize;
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
    bit_buf: u64,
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

    #[inline(always)]
    fn ensure_bits(&mut self, n: u32) -> Result<(), String> {
        if self.bit_count < n {
            self.refill();
            if self.bit_count < n {
                return Err("Unexpected end of gzip stream.".to_string());
            }
        }
        Ok(())
    }

    #[inline(always)]
    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure_bits(n)?;
        let v = (self.bit_buf as u32) & ((1u32 << n) - 1);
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

    #[inline(always)]
    fn refill(&mut self) {
        if self.pos + 8 <= self.data.len() {
            let chunk = u64::from_le_bytes(self.data[self.pos..self.pos + 8].try_into().unwrap());
            self.bit_buf &= (1u64 << self.bit_count) - 1;
            self.bit_buf |= chunk << self.bit_count;
            let bytes = ((63 - self.bit_count) >> 3) as usize;
            self.pos += bytes;
            self.bit_count += (bytes as u32) << 3;
        } else {
            self.bit_buf &= (1u64 << self.bit_count) - 1;
            while self.bit_count <= 56 && self.pos < self.data.len() {
                self.bit_buf |= (self.data[self.pos] as u64) << self.bit_count;
                self.pos += 1;
                self.bit_count += 8;
            }
        }
    }

    #[inline(always)]
    fn read_bits_unchecked(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        if self.bit_count < n {
            self.refill();
            if self.bit_count < n {
                return Err("Unexpected end of gzip stream.".to_string());
            }
        }
        let v = (self.bit_buf as u32) & ((1u32 << n) - 1);
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(v)
    }

    #[inline(always)]
    fn decode_fast_refilled(&mut self, t: &HuffTable) -> Result<i32, String> {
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

    #[inline(always)]
    fn decode(&mut self, t: &HuffTable) -> Result<i32, String> {
        if self.bit_count < 15 {
            self.refill();
        }
        self.decode_fast_refilled(t)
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
            // Drain any buffered aligned bytes, then bulk-copy the rest.
            let mut rem = blen;
            while rem > 0 && br.bit_count >= 8 {
                output.push((br.bit_buf & 0xFF) as u8);
                br.bit_buf >>= 8;
                br.bit_count -= 8;
                rem -= 1;
            }
            if rem > 0 {
                br.bit_buf = 0;
                if br.pos + rem > br.data.len() {
                    return Err("Unexpected end of gzip stream.".to_string());
                }
                output.extend_from_slice(&br.data[br.pos..br.pos + rem]);
                br.pos += rem;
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
                // One refill holds up to 56-63 bits, enough for a full literal or match (<= 48 bits).
                if br.bit_count < 48 {
                    br.refill();
                }
                let sym = br.decode_fast_refilled(&lit_table)?;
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
                    let mlen = LEN_BASE[li] + br.read_bits_unchecked(le)? as usize;

                    let di = br.decode_fast_refilled(&dist_table)? as usize;
                    if di >= DIST_BASE.len() {
                        return Err("Invalid distance symbol.".to_string());
                    }
                    let de = DIST_EXTRA[di];
                    let dist = DIST_BASE[di] + br.read_bits_unchecked(de)? as usize;
                    if dist > output.len() {
                        return Err("Invalid match distance.".to_string());
                    }
                    if output.len() + mlen > max_output {
                        return Err("Decompressed language table exceeds limit.".to_string());
                    }
                    let start = output.len() - dist;
                    if dist >= mlen {
                        output.extend_from_within(start..start + mlen);
                    } else if dist == 1 {
                        let b = output[start];
                        output.resize(output.len() + mlen, b);
                    } else {
                        let mut rem = mlen;
                        let mut avail = dist;
                        while rem > 0 {
                            let chunk = rem.min(avail);
                            output.extend_from_within(start..start + chunk);
                            rem -= chunk;
                            avail += chunk;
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

const CRC32_TABS: [[u32; 256]; 4] = build_crc32_tabs();

const fn build_crc32_tabs() -> [[u32; 256]; 4] {
    let mut tabs = [[0u32; 256]; 4];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut b = 0;
        while b < 8 {
            c = if (c & 1) != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            b += 1;
        }
        tabs[0][i] = c;
        i += 1;
    }
    let mut i = 0;
    while i < 256 {
        let mut c = tabs[0][i];
        let mut t = 1;
        while t < 4 {
            c = tabs[0][(c & 0xFF) as usize] ^ (c >> 8);
            tabs[t][i] = c;
            t += 1;
        }
        i += 1;
    }
    tabs
}

fn compute_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    let (chunks, rest) = data.as_chunks::<4>();
    for &chunk in chunks {
        crc ^= u32::from_le_bytes(chunk);
        crc = CRC32_TABS[3][(crc & 0xFF) as usize]
            ^ CRC32_TABS[2][((crc >> 8) & 0xFF) as usize]
            ^ CRC32_TABS[1][((crc >> 16) & 0xFF) as usize]
            ^ CRC32_TABS[0][(crc >> 24) as usize];
    }
    for &b in rest {
        crc = CRC32_TABS[0][((crc ^ (b as u32)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

const ACC_CLAMP: f64 = 6.0;
const LOOKBACK_GUARD: f64 = 1.0;
const HMM_E2V_P: f64 = 0.03;
const HMM_V2E_P: f64 = 0.15;
const HMM_WEIGHT: f64 = 0.30;

pub struct LangContext {
    ins_vi: f64,
    keep_en: f64,
    ins_en: f64,
    keep_vi: f64,
    decay: f64,
    prior_e: f64,
    prior_v: f64,
    cap: f64,
    hmm_e2v: f64,
    hmm_v2e: f64,
    hmm_keep_e: f64,
    hmm_keep_v: f64,
    acc_e: f64,
    acc_v: f64,
    hmm_e: f64,
    hmm_v: f64,
    last_e: f64,
    last_v: f64,
    last_en: f64,
    last_vi: f64,
    last_bonus: f64,
    last_vi_choice: bool,
    has: bool,
}

impl Default for LangContext {
    fn default() -> Self {
        Self::new()
    }
}

impl LangContext {
    pub const DEFAULT_INSERT_VI: f64 = 0.02;
    pub const DEFAULT_INSERT_EN: f64 = 0.17;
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
            hmm_e2v: HMM_E2V_P.log10(),
            hmm_v2e: HMM_V2E_P.log10(),
            hmm_keep_e: (1.0 - HMM_E2V_P).log10(),
            hmm_keep_v: (1.0 - HMM_V2E_P).log10(),
            acc_e: 0.0,
            acc_v: 0.0,
            hmm_e: 0.0,
            hmm_v: 0.0,
            last_e: 0.0,
            last_v: 0.0,
            last_en: 0.0,
            last_vi: 0.0,
            last_bonus: 0.0,
            last_vi_choice: false,
            has: false,
        }
    }

    pub fn reset(&mut self) {
        self.has = false;
        self.acc_e = 0.0;
        self.acc_v = 0.0;
        self.hmm_e = 0.0;
        self.hmm_v = 0.0;
        self.last_vi_choice = false;
    }

    pub fn step(&mut self, emit_en: f64, emit_vi: f64) -> (bool, Option<bool>) {
        self.step_with_bonus(emit_en, emit_vi, 0.0)
    }

    pub fn step_with_bonus(&mut self, emit_en: f64, emit_vi: f64, pair_bonus: f64) -> (bool, Option<bool>) {
        let tab = &*LOG_ADD_TAB;
        let mut prev_vi = None;
        let word_e = log_add(
            tab,
            self.keep_en + emit_en,
            self.ins_vi + emit_vi.min(self.cap),
        );
        let word_v = log_add(
            tab,
            self.keep_vi + emit_vi,
            self.ins_en + emit_en.min(self.cap),
        );
        if self.has {
            let eff_prev_bonus = self.last_bonus + pair_bonus;
            let mut p_vi = self.is_vi(
                tab,
                self.prior_e + self.acc_e + word_e,
                self.prior_v + self.acc_v + word_v,
                self.last_en,
                self.last_vi,
                eff_prev_bonus,
            );
            if !self.last_vi_choice
                && p_vi
                && pair_bonus == 0.0
                && (self.last_en - self.last_vi) >= LOOKBACK_GUARD
            {
                p_vi = false;
            }
            prev_vi = Some(p_vi);
            self.acc_e = self.decay * (self.acc_e + self.last_e);
            self.acc_v = self.decay * (self.acc_v + self.last_v);
            let m = self.acc_e.max(self.acc_v);
            self.acc_e -= m;
            self.acc_v -= m;
            if self.acc_e < -ACC_CLAMP {
                self.acc_e = -ACC_CLAMP;
            }
            if self.acc_v < -ACC_CLAMP {
                self.acc_v = -ACC_CLAMP;
            }
            let next_e = log_add(tab, self.hmm_e + self.hmm_keep_e, self.hmm_v + self.hmm_v2e) + self.last_en;
            let next_v = log_add(tab, self.hmm_v + self.hmm_keep_v, self.hmm_e + self.hmm_e2v) + self.last_vi + self.last_bonus;
            let hm = next_e.max(next_v);
            self.hmm_e = next_e - hm;
            self.hmm_v = next_v - hm;
        }
        let mut line_e = self.prior_e + self.acc_e;
        let mut line_v = self.prior_v + self.acc_v;
        if self.has {
            let pred_e = log_add(tab, self.hmm_e + self.hmm_keep_e, self.hmm_v + self.hmm_v2e);
            let pred_v = log_add(tab, self.hmm_v + self.hmm_keep_v, self.hmm_e + self.hmm_e2v);
            let pm = pred_e.max(pred_v);
            line_e += HMM_WEIGHT * (pred_e - pm);
            line_v += HMM_WEIGHT * (pred_v - pm);
        }
        let vi = self.is_vi(
            tab,
            line_e,
            line_v,
            emit_en,
            emit_vi,
            pair_bonus,
        );
        self.last_e = word_e;
        self.last_v = word_v;
        self.last_en = emit_en;
        self.last_vi = emit_vi;
        self.last_bonus = pair_bonus;
        self.last_vi_choice = vi;
        self.has = true;
        (vi, prev_vi)
    }

    #[inline(always)]
    fn is_vi(
        &self,
        tab: &[[f64; 4]; LOG_ADD_N],
        line_e: f64,
        line_v: f64,
        emit_en: f64,
        emit_vi: f64,
        bonus: f64,
    ) -> bool {
        let vi_in_e = if bonus > 0.0 {
            emit_vi
        } else {
            emit_vi.min(self.cap)
        };
        log_add(
            tab,
            line_e + self.ins_vi + vi_in_e,
            line_v + self.keep_vi + emit_vi,
        ) + bonus
            >= log_add(
                tab,
                line_e + self.keep_en + emit_en,
                line_v + self.ins_en + emit_en,
            )
    }
}

// 128-entry midpoint-cubic table for f(x) = log10(1 + 10^-x) on x in [0, 16].
// Max error < 1e-6 (far below f32 Zipf precision), 0 bytes in binary, ~2 ns per call.
const LOG_ADD_N: usize = 128;
const LOG_ADD_H: f64 = 16.0 / (LOG_ADD_N as f64); // 0.125
const LOG_ADD_INV_H: f64 = (LOG_ADD_N as f64) / 16.0; // 8.0

static LOG_ADD_TAB: LazyLock<[[f64; 4]; LOG_ADD_N]> = LazyLock::new(|| {
    let ln10 = std::f64::consts::LN_10;
    let inv_ln10 = 1.0 / ln10;
    let mut tab = [[0.0f64; 4]; LOG_ADD_N];
    for (i, slot) in tab.iter_mut().enumerate() {
        let xm = ((i as f64) + 0.5) * LOG_ADD_H;
        let p = (-xm * ln10).exp();
        let v = (1.0 + p).ln() * inv_ln10;
        let q = 1.0 / (1.0 + p);
        let s = p * q;
        let c1 = -s;
        let c2 = 0.5 * ln10 * s * q;
        let c3 = -(ln10 * ln10 / 6.0) * s * q * (1.0 - 2.0 * s);
        *slot = [v, c1, c2, c3];
    }
    tab
});

#[inline(always)]
fn log_add(tab: &[[f64; 4]; LOG_ADD_N], a: f64, b: f64) -> f64 {
    let (m, x) = if a >= b { (a, a - b) } else { (b, b - a) };
    if x >= 16.0 {
        return m;
    }
    let idx = ((x * LOG_ADD_INV_H) as usize).min(LOG_ADD_N - 1);
    let xm = ((idx as f64) + 0.5) * LOG_ADD_H;
    let t = x - xm;
    let [v, c1, c2, c3] = tab[idx];
    m + v + t * (c1 + t * (c2 + t * c3))
}

#[cfg(all(test, not(feature = "external-lang-data")))]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_word_round_trips_through_its_index() {
        let model = LangModel::from_resource().unwrap();
        let Storage::V2 {
            en_pool, en_count, en_blocks, en_ht, vi_keys, vi_key_off, vi_ht, ..
        } = &model.storage else { unreachable!() };
        walk_front_coded_pool(en_pool, 0, en_pool.len(), *en_count, |id, _, key| {
            assert_eq!(find_en_v2(en_pool, en_blocks, en_ht, *en_count, key), id as i32);
        }).unwrap();
        for (id, offsets) in vi_key_off.windows(2).enumerate() {
            let key = &vi_keys[offsets[0] as usize..offsets[1] as usize];
            assert_eq!(find_vi_flat(vi_keys, vi_key_off, vi_ht, key), id as i32);
        }
        let mut stale = i32::MAX;
        let mut unknown = -2;
        assert!(!model.is_pair_with_ids(&['a'], &mut stale, &['b'], &mut unknown));
    }
}
