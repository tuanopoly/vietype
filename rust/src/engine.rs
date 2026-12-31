use std::mem::MaybeUninit;
use std::ops::{Deref, DerefMut};

// Vietnamese input engine. Pure functions, no I/O.
// process(word, key, method, new_style) takes the word currently on screen and one typed key,
// and returns what the word should become.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMethod {
    Telex,
    Vni,
}

const MOD_NONE: u8 = 0;
const MOD_CIRC: u8 = 1;
const MOD_BREVE: u8 = 2;
const MOD_HORN: u8 = 3;
const MOD_STROKE: u8 = 4;

// 12 vowel rows x 6 tones: none, sac, huyen, hoi, nga, nang.
pub const LOWER_STR: &str = concat!(
    "aáàảãạ",
    "ăắằẳẵặ",
    "âấầẩẫậ",
    "eéèẻẽẹ",
    "êếềểễệ",
    "iíìỉĩị",
    "oóòỏõọ",
    "ôốồổỗộ",
    "ơớờởỡợ",
    "uúùủũụ",
    "ưứừửữự",
    "yýỳỷỹỵ"
);

pub const UPPER_STR: &str = concat!(
    "AÁÀẢÃẠ",
    "ĂẮẰẲẴẶ",
    "ÂẤẦẨẪẬ",
    "EÉÈẺẼẸ",
    "ÊẾỀỂỄỆ",
    "IÍÌỈĨỊ",
    "OÓÒỎÕỌ",
    "ÔỐỒỔỖỘ",
    "ƠỚỜỞỠỢ",
    "UÚÙỦŨỤ",
    "ƯỨỪỬỮỰ",
    "YÝỲỶỸỴ"
);

const LOWER_CHARS: [char; 72] = [
    'a', 'á', 'à', 'ả', 'ã', 'ạ', 'ă', 'ắ', 'ằ', 'ẳ', 'ẵ', 'ặ', 'â', 'ấ', 'ầ', 'ẩ', 'ẫ', 'ậ',
    'e', 'é', 'è', 'ẻ', 'ẽ', 'ẹ', 'ê', 'ế', 'ề', 'ể', 'ễ', 'ệ', 'i', 'í', 'ì', 'ỉ', 'ĩ', 'ị',
    'o', 'ó', 'ò', 'ỏ', 'õ', 'ọ', 'ô', 'ố', 'ồ', 'ổ', 'ỗ', 'ộ', 'ơ', 'ớ', 'ờ', 'ở', 'ỡ', 'ợ',
    'u', 'ú', 'ù', 'ủ', 'ũ', 'ụ', 'ư', 'ứ', 'ừ', 'ử', 'ữ', 'ự', 'y', 'ý', 'ỳ', 'ỷ', 'ỹ', 'ỵ',
];

const UPPER_CHARS: [char; 72] = [
    'A', 'Á', 'À', 'Ả', 'Ã', 'Ạ', 'Ă', 'Ắ', 'Ằ', 'Ẳ', 'Ẵ', 'Ặ', 'Â', 'Ấ', 'Ầ', 'Ẩ', 'Ẫ', 'Ậ',
    'E', 'É', 'È', 'Ẻ', 'Ẽ', 'Ẹ', 'Ê', 'Ế', 'Ề', 'Ể', 'Ễ', 'Ệ', 'I', 'Í', 'Ì', 'Ỉ', 'Ĩ', 'Ị',
    'O', 'Ó', 'Ò', 'Ỏ', 'Õ', 'Ọ', 'Ô', 'Ố', 'Ồ', 'Ổ', 'Ỗ', 'Ộ', 'Ơ', 'Ớ', 'Ờ', 'Ở', 'Ỡ', 'Ợ',
    'U', 'Ú', 'Ù', 'Ủ', 'Ũ', 'Ụ', 'Ư', 'Ứ', 'Ừ', 'Ử', 'Ữ', 'Ự', 'Y', 'Ý', 'Ỳ', 'Ỷ', 'Ỹ', 'Ỵ',
];

const ROW_BASE: [char; 12] = ['a', 'a', 'a', 'e', 'e', 'i', 'o', 'o', 'o', 'u', 'u', 'y'];
const ROW_MOD: [u8; 12] = [
    MOD_NONE, MOD_BREVE, MOD_CIRC, MOD_NONE, MOD_CIRC, MOD_NONE, MOD_NONE, MOD_CIRC, MOD_HORN,
    MOD_NONE, MOD_HORN, MOD_NONE,
];

// Direct lookup for every Vietnamese vowel and đ/Đ in two tiny tables (529 bytes total,
// fits in L1 cache instead of a 7.9 KB sparse array):
//   0x0000..=0x01B0 (ASCII, Latin-1, ă/Ă, đ/Đ, ĩ/Ĩ, ũ/Ũ, ơ/Ơ, ư/Ư)
//   0x1EA0..=0x1EFF (Vietnamese precomposed vowels)
// 0 = other, 1..72 = LOWER_CHARS[info-1], 73..144 = UPPER_CHARS[info-73], 254 = 'đ', 255 = 'Đ'.
const CHAR_INFO_LO_LEN: usize = 0x01B1;
const CHAR_INFO_VN_BASE: usize = 0x1EA0;
const CHAR_INFO_VN_LEN: usize = 0x0060;

const CHAR_INFO_LO: [u8; CHAR_INFO_LO_LEN] = build_char_info_lo();
const CHAR_INFO_VN: [u8; CHAR_INFO_VN_LEN] = build_char_info_vn();

const fn build_char_info_lo() -> [u8; CHAR_INFO_LO_LEN] {
    let mut t = [0u8; CHAR_INFO_LO_LEN];
    let mut i = 0;
    while i < 72 {
        let lc = LOWER_CHARS[i] as usize;
        if lc < CHAR_INFO_LO_LEN {
            t[lc] = (i + 1) as u8;
        } else {
            assert!(lc >= CHAR_INFO_VN_BASE && lc < CHAR_INFO_VN_BASE + CHAR_INFO_VN_LEN);
        }
        let uc = UPPER_CHARS[i] as usize;
        if uc < CHAR_INFO_LO_LEN {
            t[uc] = (i + 73) as u8;
        } else {
            assert!(uc >= CHAR_INFO_VN_BASE && uc < CHAR_INFO_VN_BASE + CHAR_INFO_VN_LEN);
        }
        i += 1;
    }
    t['đ' as usize] = 254;
    t['Đ' as usize] = 255;
    t
}

const fn build_char_info_vn() -> [u8; CHAR_INFO_VN_LEN] {
    let mut t = [0u8; CHAR_INFO_VN_LEN];
    let mut i = 0;
    while i < 72 {
        let lc = LOWER_CHARS[i] as usize;
        if lc >= CHAR_INFO_VN_BASE && lc < CHAR_INFO_VN_BASE + CHAR_INFO_VN_LEN {
            t[lc - CHAR_INFO_VN_BASE] = (i + 1) as u8;
        }
        let uc = UPPER_CHARS[i] as usize;
        if uc >= CHAR_INFO_VN_BASE && uc < CHAR_INFO_VN_BASE + CHAR_INFO_VN_LEN {
            t[uc - CHAR_INFO_VN_BASE] = (i + 73) as u8;
        }
        i += 1;
    }
    t
}

#[inline(always)]
fn char_info(c: char) -> u8 {
    let u = c as usize;
    if u < CHAR_INFO_LO_LEN {
        CHAR_INFO_LO[u]
    } else if (CHAR_INFO_VN_BASE..CHAR_INFO_VN_BASE + CHAR_INFO_VN_LEN).contains(&u) {
        CHAR_INFO_VN[u - CHAR_INFO_VN_BASE]
    } else {
        0
    }
}

// Single-letter initials: b c d g h k l m n p q r s t v x z
const INIT1_MASK: u32 = (1 << (b'b' - b'a'))
    | (1 << (b'c' - b'a'))
    | (1 << (b'd' - b'a'))
    | (1 << (b'g' - b'a'))
    | (1 << (b'h' - b'a'))
    | (1 << (b'k' - b'a'))
    | (1 << (b'l' - b'a'))
    | (1 << (b'm' - b'a'))
    | (1 << (b'n' - b'a'))
    | (1 << (b'p' - b'a'))
    | (1 << (b'q' - b'a'))
    | (1 << (b'r' - b'a'))
    | (1 << (b's' - b'a'))
    | (1 << (b't' - b'a'))
    | (1 << (b'v' - b'a'))
    | (1 << (b'x' - b'a'))
    | (1 << (b'z' - b'a'));

// Vowel rows encoded 1..12 so 1-3 vowels pack cleanly into 12 bits (no collisions).
const R_A: u32 = 1;
const R_AW: u32 = 2;
const R_AA: u32 = 3;
const R_E: u32 = 4;
const R_EE: u32 = 5;
const R_I: u32 = 6;
const R_O: u32 = 7;
const R_OO: u32 = 8;
const R_OW: u32 = 9;
const R_U: u32 = 10;
const R_UW: u32 = 11;
const R_Y: u32 = 12;

// How many more times the last letter must be typed before a tone key reaches back
// over it. 2 means three of the same letter in all.
const DRAWN_OUT_MIN: usize = 2;

#[derive(Clone, Copy, Default)]
pub struct VChar {
    b: char,  // base letter, lower case
    m: u8,    // MOD_*
    tone: u8, // 0..5
    up: bool, // upper case
}

#[inline(always)]
pub fn scrub_vchars(v: &mut Vec<VChar>) {
    v.fill(VChar::default());
    v.clear();
}

pub fn decompose_slice_into(chars: &[char], out: &mut Vec<VChar>) {
    scrub_vchars(out);
    for &c in chars {
        out.push(decompose_char(c));
    }
}

pub fn is_valid_vietnamese_vchars(w: &[VChar]) -> bool {
    !w.is_empty() && is_valid_vietnamese_core(w)
}

pub fn is_chat_spelling_vchars(w: &[VChar]) -> bool {
    !w.is_empty() && is_chat_spelling_core(w)
}

pub fn with_decomposed_slice<R>(slice: &[char], f: impl FnOnce(&[VChar]) -> R) -> R {
    with_decomposed(slice, f)
}

const STACK_CAP: usize = 72;

trait VCharBuf: DerefMut<Target = [VChar]> {
    fn push(&mut self, v: VChar);
    fn pop(&mut self) -> Option<VChar>;
}

impl VCharBuf for Vec<VChar> {
    #[inline(always)]
    fn push(&mut self, v: VChar) {
        Vec::push(self, v);
    }

    #[inline(always)]
    fn pop(&mut self) -> Option<VChar> {
        Vec::pop(self)
    }
}

struct StackVChars {
    buf: [MaybeUninit<VChar>; STACK_CAP],
    len: usize,
}

impl StackVChars {
    #[inline(always)]
    fn new() -> Self {
        Self {
            buf: [const { MaybeUninit::uninit() }; STACK_CAP],
            len: 0,
        }
    }
}

impl Deref for StackVChars {
    type Target = [VChar];

    #[inline(always)]
    fn deref(&self) -> &[VChar] {
        // SAFETY: 0..self.len are always initialized.
        unsafe { std::slice::from_raw_parts(self.buf.as_ptr() as *const VChar, self.len) }
    }
}

impl DerefMut for StackVChars {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [VChar] {
        // SAFETY: 0..self.len are always initialized.
        unsafe { std::slice::from_raw_parts_mut(self.buf.as_mut_ptr() as *mut VChar, self.len) }
    }
}

impl VCharBuf for StackVChars {
    #[inline(always)]
    fn push(&mut self, v: VChar) {
        debug_assert!(self.len < STACK_CAP);
        if self.len < STACK_CAP {
            self.buf[self.len].write(v);
            self.len += 1;
        }
    }

    #[inline(always)]
    fn pop(&mut self) -> Option<VChar> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        // SAFETY: self.len was initialized.
        let v = unsafe { self.buf[self.len].assume_init() };
        self.buf[self.len].write(VChar::default());
        Some(v)
    }
}

impl Drop for StackVChars {
    #[inline(always)]
    fn drop(&mut self) {
        for slot in &mut self.buf[..self.len] {
            slot.write(VChar::default());
        }
    }
}

// Decomposes `slice` into a stack buffer (falling back to a Vec only for > 72 chars),
// runs `f`, and scrubs the initialized prefix to zero before returning.
#[inline]
fn with_decomposed<R>(slice: &[char], f: impl FnOnce(&[VChar]) -> R) -> R {
    if slice.len() <= STACK_CAP {
        let mut buf = [const { MaybeUninit::<VChar>::uninit() }; STACK_CAP];
        for (slot, &c) in buf.iter_mut().zip(slice.iter()) {
            slot.write(decompose_char(c));
        }
        // SAFETY: 0..slice.len() were just initialized.
        let view = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const VChar, slice.len()) };
        let res = f(view);
        for slot in &mut buf[..slice.len()] {
            slot.write(VChar::default());
        }
        res
    } else {
        let mut vec: Vec<VChar> = slice.iter().map(|&c| decompose_char(c)).collect();
        let res = f(&vec);
        scrub_vchars(&mut vec);
        res
    }
}

// Buffers are scrubbed on every return; kept for API compatibility.
#[inline(always)]
pub fn scrub() {}

#[inline]
pub fn to_lower_invariant(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let info = char_info(c);
    if (73..=144).contains(&info) {
        return LOWER_CHARS[(info - 73) as usize];
    }
    if info == 255 {
        return 'đ';
    }
    let mut it = c.to_lowercase();
    let first = it.next().unwrap_or(c);
    // Match .NET char.ToLowerInvariant (1-to-1 simple lowercase)
    if it.next().is_some() && c != '\u{0130}' {
        c
    } else {
        first
    }
}

#[inline]
pub fn to_upper_invariant(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    let info = char_info(c);
    if (1..=72).contains(&info) {
        return UPPER_CHARS[(info - 1) as usize];
    }
    if info == 254 {
        return 'Đ';
    }
    let mut it = c.to_uppercase();
    let first = it.next().unwrap_or(c);
    if it.next().is_some() {
        c
    } else {
        first
    }
}

#[inline]
pub fn is_vowel_char(c: char) -> bool {
    let info = char_info(c);
    info != 0 && info <= 144
}

/// Index in LOWER_STR or UPPER_STR (row * 6 + tone), and whether uppercase.
#[inline]
pub fn vowel_index(c: char) -> Option<(usize, bool)> {
    match char_info(c) {
        n @ 1..=72 => Some(((n - 1) as usize, false)),
        n @ 73..=144 => Some(((n - 73) as usize, true)),
        _ => None,
    }
}

// Returns 0..11 vowel row for any Vietnamese vowel (upper or lower), or -1 otherwise.
#[inline]
pub fn vowel_row(c: char) -> i32 {
    vowel_index(c).map_or(-1, |(idx, _)| (idx / 6) as i32)
}

#[inline]
pub fn has_vowel_chars(buf: &[char]) -> bool {
    buf.iter().any(|&c| is_vowel_char(c))
}

#[inline]
pub fn has_marks_chars(buf: &[char]) -> bool {
    buf.iter().any(|&c| (c as u32) > 127)
}

// The count of digits at the start: 3 in "100củ". A number stuck to the front of a word
// is not part of the syllable, so the rules below see only what follows it.
#[inline]
pub fn digit_prefix(word: &[char]) -> usize {
    let mut p = 0;
    while p < word.len() && word[p].is_ascii_digit() {
        p += 1;
    }
    p
}

pub fn process(word: &str, key: char, method: InputMethod, new_style: bool) -> String {
    let chars: Vec<char> = word.chars().collect();
    let p = digit_prefix(&chars);
    let mut w: Vec<VChar> = Vec::with_capacity(chars.len() - p + 2);
    for &c in &chars[p..] {
        w.push(decompose_char(c));
    }
    step_key(&mut w, key, method, new_style);
    let mut out = String::with_capacity(word.len() + 4);
    for &c in &chars[..p] {
        out.push(c);
    }
    for &vc in &w {
        out.push(compose_char(vc));
    }
    scrub_vchars(&mut w);
    out
}

pub struct StepResult {
    pub unchanged_append: bool,
    pub has_vowel: bool,
    pub can_start: bool,
    pub has_marks: bool,
}

// Incremental step for Composer::letter using a persistent Vec<VChar> (avoids
// re-decomposing the word on every keystroke and skips recomposing on plain appends).
#[allow(clippy::too_many_arguments)]
pub fn step_in_place(
    w: &mut Vec<VChar>,
    digit_prefix_slice: &[char],
    word_buf: &[char],
    key: char,
    method: InputMethod,
    new_style: bool,
    check_can_start: bool,
    out_buf: &mut Vec<char>,
) -> StepResult {
    let mut has_vowel = false;
    let mut has_marks = false;
    let mut can_start = true;

    let modified = step_key(w, key, method, new_style);

    if check_can_start {
        for vc in w.iter() {
            if is_vowel(vc.b) {
                has_vowel = true;
                break;
            }
        }
        if has_vowel {
            can_start = valid_prefix(w);
            if !can_start {
                for vc in w.iter() {
                    if vc.m != MOD_NONE || vc.tone != 0 {
                        has_marks = true;
                        break;
                    }
                }
            }
        }
    }

    let unchanged_append = if !modified && key.is_ascii() {
        true
    } else {
        out_buf.clear();
        out_buf.extend_from_slice(digit_prefix_slice);
        for &vc in w.iter() {
            out_buf.push(compose_char(vc));
        }
        out_buf.len() == word_buf.len() + 1
            && out_buf[word_buf.len()] == key
            && &out_buf[..word_buf.len()] == word_buf
    };

    StepResult {
        unchanged_append,
        has_vowel,
        can_start,
        has_marks,
    }
}

// Folds raw keys into their Telex/VNI form in a single buffer with no intermediate strings.
pub fn fold_into(keys: &[char], method: InputMethod, new_style: bool, out_buf: &mut Vec<char>) {
    let p = digit_prefix(keys);
    let tail = &keys[p..];
    out_buf.clear();
    out_buf.extend_from_slice(&keys[..p]);
    if tail.len() <= STACK_CAP {
        let mut w = StackVChars::new();
        for &k in tail {
            step_key(&mut w, k, method, new_style);
        }
        for &vc in w.iter() {
            out_buf.push(compose_char(vc));
        }
    } else {
        let mut w: Vec<VChar> = Vec::with_capacity(tail.len() + 2);
        for &k in tail {
            step_key(&mut w, k, method, new_style);
        }
        for &vc in &w {
            out_buf.push(compose_char(vc));
        }
        scrub_vchars(&mut w);
    }
}

pub fn count_telex_tone_overwrites(keys: &[char], new_style: bool) -> usize {
    let p = digit_prefix(keys);
    let tail = &keys[p..];
    // Tone overwrite requires at least two Telex tone keys (s/f/r/x/j).
    let mut tone_keys = 0usize;
    for &k in tail {
        if matches!(k.to_ascii_lowercase(), 's' | 'f' | 'r' | 'x' | 'j') {
            tone_keys += 1;
            if tone_keys >= 2 {
                break;
            }
        }
    }
    if tone_keys < 2 {
        return 0;
    }

    fn count_in<B: VCharBuf>(w: &mut B, tail: &[char], new_style: bool) -> usize {
        let mut overwrites = 0usize;
        for &k in tail {
            let lk = if k.is_ascii_uppercase() {
                k.to_ascii_lowercase()
            } else {
                k
            };
            let prev_tone = w
                .iter()
                .find_map(|vc| if vc.tone != 0 { Some(vc.tone) } else { None })
                .unwrap_or(0);
            let done = telex(w, k, new_style);
            if !done {
                w.push(lit(k));
                normalize(w, new_style);
            } else if matches!(lk, 's' | 'f' | 'r' | 'x' | 'j') && prev_tone != 0 {
                let new_tone = w
                    .iter()
                    .find_map(|vc| if vc.tone != 0 { Some(vc.tone) } else { None })
                    .unwrap_or(0);
                if new_tone != 0 && new_tone != prev_tone {
                    overwrites += 1;
                }
            }
        }
        overwrites
    }

    if tail.len() <= STACK_CAP {
        let mut w = StackVChars::new();
        count_in(&mut w, tail, new_style)
    } else {
        let mut w: Vec<VChar> = Vec::with_capacity(tail.len() + 2);
        let overwrites = count_in(&mut w, tail, new_style);
        scrub_vchars(&mut w);
        overwrites
    }
}

#[inline]
fn step_key<B: VCharBuf>(w: &mut B, key: char, method: InputMethod, new_style: bool) -> bool {
    let done = match method {
        InputMethod::Telex => telex(w, key, new_style),
        InputMethod::Vni => vni(w, key, new_style),
    };
    if !done {
        w.push(lit(key));
        return normalize(w, new_style);
    }
    true
}

pub fn can_start_vietnamese_str(word: &str) -> bool {
    if word.is_empty() {
        return true;
    }
    let chars: Vec<char> = word.chars().collect();
    can_start_vietnamese(&chars)
}

pub fn can_start_vietnamese(word: &[char]) -> bool {
    let p = digit_prefix(word);
    let slice = &word[p..];
    if slice.is_empty() {
        return true;
    }
    with_decomposed(slice, valid_prefix)
}

fn valid_prefix(w: &[VChar]) -> bool {
    let (mut vs, mut ve) = (0, 0);
    parse(w, &mut vs, &mut ve, false, true)
}

/// With no vowels yet the composer still has to wait for one. Otherwise
/// the same prefix check as step_in_place decides whether to leave literal mode.
pub(crate) fn can_resume(w: &[VChar]) -> bool {
    !w.iter().any(|v| is_vowel(v.b)) || valid_prefix(w)
}

pub fn is_chat_spelling_str(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let chars: Vec<char> = word.chars().collect();
    is_chat_spelling(&chars)
}

pub fn is_chat_spelling(word: &[char]) -> bool {
    let p = digit_prefix(word);
    let slice = &word[p..];
    if slice.is_empty() {
        return false;
    }
    with_decomposed(slice, is_chat_spelling_core)
}

fn is_chat_spelling_core(w: &[VChar]) -> bool {
    let n = w.len();
    let mut vs = 0;
    let mut ve = 0;
    let mut ce = 0;
    let mut fe = 0;
    if !parse_full(w, &mut vs, &mut ve, &mut ce, &mut fe, true, true) || ve == vs {
        return false;
    }
    // If stretched, require at least DRAWN_OUT_MIN (2) extra repeated chars (3+ in all,
    // e.g. ơiii, gìii, lắmmm), rejecting accidental 2-letter vowel repeats like "zỉi".
    let stretch = (ve - ce) + (n - fe);
    if stretch > 0 && stretch < DRAWN_OUT_MIN {
        return false;
    }
    let mut tone = 0u8;
    let mut tones = 0usize;
    for i in 0..vs {
        if w[i].tone != 0 {
            return false;
        }
        if w[i].m != MOD_NONE && !(i == 0 && vs == 1 && w[0].b == 'd' && w[0].m == MOD_STROKE) {
            return false;
        }
    }
    for vc in &w[ve..n] {
        if vc.tone != 0 || vc.m != MOD_NONE {
            return false;
        }
    }
    let mut v_key = 0u32;
    for vc in &w[vs..ce] {
        if vc.tone != 0 {
            tone = vc.tone;
            tones += 1;
        }
        let row = vowel_row_for(vc.b, vc.m);
        if row < 0 {
            return false;
        }
        v_key = (v_key << 4) | ((row + 1) as u32);
    }
    for vc in &w[ce..ve] {
        if vc.tone != 0 || vc.m != MOD_NONE {
            return false;
        }
    }
    if tones > 1 {
        return false;
    }
    // "nhaa", "saoo", "hoaa": a last vowel typed twice is drawn out, not "nhâ" or "saô".
    let last = w[n - 1];
    if tones == 0 && last.m == MOD_CIRC && (last.b == 'a' || ve - vs > 1) {
        return false;
    }

    // Enforce valid Vietnamese vowel nuclei (plus chat open-only diphthongs).
    let flen = fe - ve;
    let has_final = flen > 0;
    let vk = vowel_kind(v_key);
    let is_chat_open = matches!(
        v_key,
        x if x == vk2(R_O, R_Y)
            || x == vk2(R_OO, R_Y)
            || x == vk2(R_OW, R_Y)
            || x == vk2(R_E, R_Y)
            || x == vk2(R_EE, R_Y)
            || x == vk2(R_E, R_I)
            || x == vk2(R_EE, R_I)
            || x == vk2(R_O, R_U)
            || x == vk2(R_OO, R_U)
    );
    if v_key == ((R_O << 4) | R_O) {
        if !((flen == 1 && (w[ve].b == 'c' || w[ve].b == 'k'))
            || (flen == 2 && w[ve].b == 'n' && w[ve + 1].b == 'g'))
        {
            return false;
        }
    } else if (vk & VK_OPEN_OR_CLOSED) != 0 {
        // valid open or closed
    } else if (vk & VK_CLOSED_ONLY) != 0 {
        if !has_final {
            return false;
        }
    } else if (vk & VK_OPEN_ONLY) != 0 || is_chat_open {
        if has_final {
            return false;
        }
    } else {
        return false;
    }

    // Standard stopped finals (c, ch, p, t) cannot take huyen(2), hoi(3), or nga(4).
    // Tone 0 is allowed only when the nucleus already has a Vietnamese modifier (e.g. "môt", "tiêc").
    // Chat final 'k' is allowed any tone (e.g. "hoàk", "khók", "đượk").
    let is_std_stopped = (flen == 1 && (w[ve].b == 'c' || w[ve].b == 'p' || w[ve].b == 't'))
        || (flen == 2 && w[ve].b == 'c' && w[ve + 1].b == 'h');
    if is_std_stopped && (tone == 2 || tone == 3 || tone == 4) {
        return false;
    }
    if is_std_stopped && tone == 0 && !w[vs..ce].iter().any(|vc| vc.m != MOD_NONE) {
        return false;
    }
    true
}

pub fn is_valid_vietnamese_str(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let chars: Vec<char> = word.chars().collect();
    is_valid_vietnamese(&chars)
}

pub fn is_valid_vietnamese(word: &[char]) -> bool {
    let p = digit_prefix(word);
    let slice = &word[p..];
    if slice.is_empty() {
        return false;
    }
    with_decomposed(slice, is_valid_vietnamese_core)
}

fn is_valid_vietnamese_core(w: &[VChar]) -> bool {
    let n = w.len();
    let mut vs = 0;
    let mut ve = 0;
    if !parse(w, &mut vs, &mut ve, false, false) || ve == vs {
        return false;
    }

    for i in 0..vs {
        if w[i].tone != 0 {
            return false;
        }
        if w[i].m != MOD_NONE && !(i == 0 && vs == 1 && w[0].b == 'd' && w[0].m == MOD_STROKE) {
            return false;
        }
    }
    for vc in &w[ve..n] {
        if vc.tone != 0 || vc.m != MOD_NONE {
            return false;
        }
    }

    let mut tone = 0u8;
    let mut tone_count = 0usize;
    let mut v_key = 0u32;
    for vc in &w[vs..ve] {
        if vc.tone != 0 {
            tone = vc.tone;
            tone_count += 1;
        }
        let row = vowel_row_for(vc.b, vc.m);
        if row < 0 {
            return false;
        }
        v_key = (v_key << 4) | ((row + 1) as u32);
    }
    if tone_count > 1 {
        return false;
    }

    // Chat initials are not dictionary Vietnamese.
    if vs == 1 && (w[0].b == 'z' || w[0].b == 'q') {
        return false;
    }
    if vs == 2 && w[0].b == 'd' && w[1].b == 'z' {
        return false;
    }

    let flen = n - ve;
    let has_final = flen > 0;

    // Stopped finals (c, ch, p, t) only take sac (1) or nang (5).
    let is_stopped = (flen == 1 && (w[ve].b == 'c' || w[ve].b == 'p' || w[ve].b == 't'))
        || (flen == 2 && w[ve].b == 'c' && w[ve + 1].b == 'h');
    if is_stopped && tone != 1 && tone != 5 {
        return false;
    }

    // Initial spelling rules (c/k, g/gh, ng/ngh, gi, qu).
    let fv = w[vs].b;
    if vs == 1 {
        let i0 = w[0].b;
        if i0 == 'c' && (fv == 'e' || fv == 'i' || fv == 'y') {
            return false;
        }
        if i0 == 'g' && (fv == 'e' || fv == 'y') {
            return false;
        }
    } else if vs == 2 {
        let (i0, i1) = (w[0].b, w[1].b);
        if i0 == 'n' && i1 == 'g' && (fv == 'e' || fv == 'i' || fv == 'y') {
            return false;
        }
        if i0 == 'g' && i1 == 'h' && fv != 'e' && fv != 'i' {
            return false;
        }
        if i0 == 'g' && i1 == 'i' && (fv == 'i' || fv == 'y') {
            return false;
        }
        if i0 == 'q' && i1 == 'u' && (fv == 'u' || is_disallowed_after_qu(w, vs, ve - vs)) {
            return false;
        }
    } else if vs == 3 {
        // Only 3-letter initial is "ngh".
        if fv != 'e' && fv != 'i' {
            return false;
        }
    }

    // Allowed vowel clusters and open/closed syllable constraints.
    let vk = vowel_kind(v_key);
    if v_key == ((R_O << 4) | R_O) {
        if !((flen == 1 && w[ve].b == 'c') || (flen == 2 && w[ve].b == 'n' && w[ve + 1].b == 'g')) {
            return false;
        }
    } else if (vk & VK_OPEN_OR_CLOSED) != 0 {
        // Valid with or without a final consonant.
    } else if (vk & VK_CLOSED_ONLY) != 0 {
        if !has_final {
            return false;
        }
        if v_key == ((R_Y << 4) | R_EE) && vs != 0 && !(vs == 2 && w[0].b == 'q' && w[1].b == 'u') {
            return false;
        }
    } else if (vk & VK_OPEN_ONLY) != 0 {
        if has_final {
            return false;
        }
        if v_key == ((R_Y << 8) | (R_EE << 4) | R_U) && vs != 0 {
            return false;
        }
        if v_key == ((R_U << 4) | R_OW)
            && !((vs == 1 && w[0].b == 'h')
                || (vs == 2 && w[1].b == 'h' && (w[0].b == 'k' || w[0].b == 't')))
        {
            return false; // huơ, khuơ, thuở
        }
    } else {
        return false;
    }

    // Palatal finals ch and nh only follow front/unrounded vowel nuclei.
    flen != 2
        || w[ve + 1].b != 'h'
        || !matches!(w[ve].b, 'c' | 'n')
        || (vk & VK_PALATAL) != 0
}

const VK_OPEN_OR_CLOSED: u8 = 1;
const VK_CLOSED_ONLY: u8 = 2;
const VK_OPEN_ONLY: u8 = 4;
const VK_PALATAL: u8 = 8;

const fn vk2(a: u32, b: u32) -> u32 {
    (a << 4) | b
}

const fn vk3(a: u32, b: u32, c: u32) -> u32 {
    (a << 8) | (b << 4) | c
}

// Compact classification of all 48 valid Vietnamese vowel nuclei (replaces a 4 KB sparse table).
#[inline]
fn vowel_kind(k: u32) -> u8 {
    match k {
        R_A | R_EE | R_I | R_Y => VK_OPEN_OR_CLOSED | VK_PALATAL,
        R_E | R_O | R_OO | R_OW | R_U | R_UW => VK_OPEN_OR_CLOSED,
        x if x == vk2(R_O, R_A) || x == vk2(R_U, R_EE) || x == vk2(R_U, R_Y) => {
            VK_OPEN_OR_CLOSED | VK_PALATAL
        }
        x if x == vk2(R_O, R_E) => VK_OPEN_OR_CLOSED,

        R_AW | R_AA => VK_CLOSED_ONLY,
        x if x == vk2(R_I, R_EE)
            || x == vk2(R_O, R_AW)
            || x == vk2(R_U, R_AA)
            || x == vk2(R_U, R_OO)
            || x == vk2(R_UW, R_OW)
            || x == vk2(R_Y, R_EE)
            || x == vk3(R_U, R_Y, R_EE) =>
        {
            VK_CLOSED_ONLY
        }

        x if x == vk2(R_A, R_I)
            || x == vk2(R_A, R_O)
            || x == vk2(R_A, R_U)
            || x == vk2(R_AA, R_U)
            || x == vk2(R_A, R_Y)
            || x == vk2(R_AA, R_Y)
            || x == vk2(R_E, R_O)
            || x == vk2(R_EE, R_U)
            || x == vk2(R_I, R_A)
            || x == vk2(R_I, R_U)
            || x == vk2(R_O, R_I)
            || x == vk2(R_OO, R_I)
            || x == vk2(R_OW, R_I)
            || x == vk2(R_U, R_A)
            || x == vk2(R_UW, R_A)
            || x == vk2(R_U, R_I)
            || x == vk2(R_UW, R_I)
            || x == vk2(R_U, R_OW)
            || x == vk2(R_UW, R_U)
            || x == vk2(R_Y, R_U)
            || x == vk3(R_O, R_A, R_I)
            || x == vk3(R_O, R_A, R_Y)
            || x == vk3(R_O, R_E, R_O)
            || x == vk3(R_U, R_AA, R_Y)
            || x == vk3(R_U, R_OO, R_I)
            || x == vk3(R_UW, R_OW, R_I)
            || x == vk3(R_UW, R_OW, R_U)
            || x == vk3(R_U, R_Y, R_A)
            || x == vk3(R_U, R_Y, R_U)
            || x == vk3(R_I, R_EE, R_U)
            || x == vk3(R_Y, R_EE, R_U) =>
        {
            VK_OPEN_ONLY
        }
        _ => 0,
    }
}

fn is_disallowed_after_qu(w: &[VChar], s: usize, len: usize) -> bool {
    if len == 2 {
        matches!(
            (w[s].b, w[s + 1].b),
            ('o', 'a') | ('o', 'e') | ('e', 'u')
        )
    } else if len == 3 {
        matches!(
            (w[s].b, w[s + 1].b, w[s + 2].b),
            ('o', 'a', 'i')
                | ('o', 'a', 'y')
                | ('o', 'e', 'o')
                | ('i', 'e', 'u')
                | ('y', 'e', 'u')
        )
    } else {
        false
    }
}

fn vowel_row_for(b: char, m: u8) -> i32 {
    match b {
        'a' => match m {
            MOD_NONE => 0,
            MOD_BREVE => 1,
            MOD_CIRC => 2,
            _ => -1,
        },
        'e' => match m {
            MOD_NONE => 3,
            MOD_CIRC => 4,
            _ => -1,
        },
        'i' if m == MOD_NONE => 5,
        'o' => match m {
            MOD_NONE => 6,
            MOD_CIRC => 7,
            MOD_HORN => 8,
            _ => -1,
        },
        'u' => match m {
            MOD_NONE => 9,
            MOD_HORN => 10,
            _ => -1,
        },
        'y' if m == MOD_NONE => 11,
        _ => -1,
    }
}

fn telex<B: VCharBuf>(w: &mut B, key: char, ns: bool) -> bool {
    let lk = if key.is_ascii_uppercase() {
        key.to_ascii_lowercase()
    } else {
        key
    };
    match lk {
        's' => apply_tone(w, 1, key, ns),
        'f' => apply_tone(w, 2, key, ns),
        'r' => apply_tone(w, 3, key, ns),
        'x' => apply_tone(w, 4, key, ns),
        'j' => apply_tone(w, 5, key, ns),
        'z' => apply_tone(w, 0, key, ns),
        'a' => apply_circ(w, 'a', key, ns),
        'e' => apply_circ(w, 'e', key, ns),
        'o' => apply_circ(w, 'o', key, ns),
        'w' => apply_w(w, key, ns),
        'd' => apply_stroke(w, key),
        _ => false,
    }
}

fn vni<B: VCharBuf>(w: &mut B, key: char, ns: bool) -> bool {
    match key {
        '1' => apply_tone(w, 1, key, ns),
        '2' => apply_tone(w, 2, key, ns),
        '3' => apply_tone(w, 3, key, ns),
        '4' => apply_tone(w, 4, key, ns),
        '5' => apply_tone(w, 5, key, ns),
        '0' => apply_tone(w, 0, key, ns),
        '6' => apply_circ(w, '*', key, ns),
        '7' => {
            let mut vs = 0;
            let mut ve = 0;
            if !parse(w, &mut vs, &mut ve, false, false) || ve == vs {
                return false;
            }
            apply_horn(w, vs, ve, key, false, ns)
        }
        '8' => apply_breve(w, key, ns),
        '9' => apply_stroke(w, key),
        _ => false,
    }
}

fn apply_tone<B: VCharBuf>(w: &mut B, tone: u8, key: char, ns: bool) -> bool {
    let n = w.len();
    let mut vs = 0;
    let mut ve = 0;
    let mut ce = 0;
    let mut fe = 0;
    if !parse_full(w, &mut vs, &mut ve, &mut ce, &mut fe, true, true) || ve == vs {
        return false;
    }
    let stretch = (ve - ce) + (n - fe);
    if stretch != 0 && stretch < DRAWN_OUT_MIN {
        return false;
    }
    let cn = if ce < ve { ce } else { n };
    let mut cur = 0u8;
    for vc in w.iter() {
        if vc.tone != 0 {
            cur = vc.tone;
        }
    }
    if tone == 0 {
        if cur == 0 {
            return false;
        }
        clear_tones(w);
        return true;
    }
    if cur != 0 {
        clear_tones(w);
        if cur == tone {
            w.push(lit(key));
            return true;
        }
    }
    let pos = tone_pos(w, cn, vs, ce, ns);
    w[pos].tone = tone;
    true
}

fn apply_circ<B: VCharBuf>(w: &mut B, target: char, key: char, ns: bool) -> bool {
    let mut vs = 0;
    let mut ve = 0;
    if !parse(w, &mut vs, &mut ve, false, false) || ve == vs {
        return false;
    }
    let mut idx = None;
    for i in (vs..ve).rev() {
        let b = w[i].b;
        let hit = if target == '*' {
            b == 'a' || b == 'e' || b == 'o'
        } else {
            b == target
        };
        if hit {
            idx = Some(i);
            break;
        }
    }
    let idx = match idx {
        Some(i) => i,
        None => return false,
    };
    if w[idx].m == MOD_CIRC {
        w[idx].m = MOD_NONE;
        w.push(lit(key));
    } else {
        w[idx].m = MOD_CIRC;
    }
    normalize(w, ns);
    true
}

fn apply_breve<B: VCharBuf>(w: &mut B, key: char, ns: bool) -> bool {
    let mut vs = 0;
    let mut ve = 0;
    if !parse(w, &mut vs, &mut ve, false, false) || ve == vs {
        return false;
    }
    let mut idx = None;
    for i in (vs..ve).rev() {
        if w[i].b == 'a' {
            idx = Some(i);
            break;
        }
    }
    let idx = match idx {
        Some(i) => i,
        None => return false,
    };
    if w[idx].m == MOD_BREVE {
        w[idx].m = MOD_NONE;
        w.push(lit(key));
    } else {
        w[idx].m = MOD_BREVE;
    }
    normalize(w, ns);
    true
}

fn apply_w<B: VCharBuf>(w: &mut B, key: char, ns: bool) -> bool {
    let mut vs = 0;
    let mut ve = 0;
    if !parse(w, &mut vs, &mut ve, false, false) {
        return false;
    }
    if ve == vs {
        if w.iter().any(|vc| is_vowel(vc.b)) {
            return false;
        }
        w.push(VChar {
            b: 'u',
            m: MOD_HORN,
            tone: 0,
            up: key.is_ascii_uppercase(),
        });
        return true;
    }
    apply_horn(w, vs, ve, key, true, ns)
}

fn apply_horn<B: VCharBuf>(w: &mut B, vs: usize, ve: usize, key: char, telex: bool, ns: bool) -> bool {
    let n = w.len();
    for i in vs..ve.saturating_sub(1) {
        if w[i].b == 'u' && w[i + 1].b == 'o' {
            let open = i + 2 == n && w[i].m == MOD_NONE;
            if w[i + 1].m == MOD_HORN && (w[i].m == MOD_HORN || open) {
                w[i].m = MOD_NONE;
                w[i + 1].m = MOD_NONE;
                w.push(lit(key));
            } else {
                w[i].m = if open { MOD_NONE } else { MOD_HORN };
                w[i + 1].m = MOD_HORN;
            }
            normalize(w, ns);
            return true;
        }
    }

    let idx = if telex && ve - vs >= 2 && w[vs].b == 'o' && w[vs + 1].b == 'a' {
        Some(vs + 1) // "oa" + w gives "oă", as in "hoặc"
    } else {
        (vs..ve).find(|&i| {
            let b = w[i].b;
            b == 'u' || b == 'o' || (telex && b == 'a')
        })
    };
    let idx = match idx {
        Some(i) => i,
        None => return false,
    };

    let m = if w[idx].b == 'a' { MOD_BREVE } else { MOD_HORN };
    if w[idx].m == m {
        if telex && w[idx].b == 'u' && idx == n - 1 && ve - vs == 1 {
            w.pop(); // "ww" gives "w"
        } else {
            w[idx].m = MOD_NONE;
        }
        w.push(lit(key));
    } else {
        w[idx].m = m;
    }
    normalize(w, ns);
    true
}

fn apply_stroke<B: VCharBuf>(w: &mut B, key: char) -> bool {
    let n = w.len();
    if n == 0 {
        return false;
    }
    let mut d_idx = 0usize;
    let mut vs = 0;
    let mut ve = 0;
    if w[0].b != 'd' || !parse(w, &mut vs, &mut ve, false, false) || vs != 1 {
        d_idx = n - 1;
        if w[d_idx].b != 'd' {
            return false;
        }
        for i in 0..n {
            if is_vowel(w[i].b) {
                return false;
            }
            if i < n - 1 && w[i].m == MOD_STROKE {
                return false;
            }
        }
    }
    if w[d_idx].m == MOD_STROKE {
        w[d_idx].m = MOD_NONE;
        w.push(lit(key));
    } else {
        w[d_idx].m = MOD_STROKE;
    }
    true
}

fn normalize(w: &mut [VChar], ns: bool) -> bool {
    if !w.iter().any(|vc| vc.tone != 0 || vc.m == MOD_HORN) {
        return false;
    }
    let n = w.len();
    let mut vs = 0;
    let mut ve = 0;
    if !parse(w, &mut vs, &mut ve, true, false) || ve == vs {
        return false;
    }
    let mut changed = false;
    for i in vs..ve.saturating_sub(1) {
        if w[i].b == 'u'
            && w[i].m == MOD_NONE
            && w[i + 1].b == 'o'
            && w[i + 1].m == MOD_HORN
            && i + 2 < n
        {
            w[i].m = MOD_HORN;
            changed = true;
        }
    }
    let mut tone = 0u8;
    let mut tone_idx = usize::MAX;
    let mut tone_count = 0usize;
    for (i, vc) in w.iter().enumerate() {
        if vc.tone != 0 {
            tone = vc.tone;
            tone_idx = i;
            tone_count += 1;
        }
    }
    if tone == 0 {
        return changed;
    }
    let pos = tone_pos(w, n, vs, ve, ns);
    if tone_count == 1 && tone_idx == pos {
        return changed;
    }
    clear_tones(w);
    w[pos].tone = tone;
    true
}

fn tone_pos(w: &[VChar], n: usize, vs: usize, ve: usize, ns: bool) -> usize {
    if let Some(i) = w[vs..ve].iter().rposition(|vc| vc.m != MOD_NONE) {
        return vs + i;
    }
    let vlen = ve - vs;
    if vlen == 1 {
        return vs;
    }
    if ve < n {
        return ve - 1; // has a final consonant: hoán, tuyết
    }
    if vlen >= 3 {
        return vs + 1; // oái, khuỷu
    }
    if ns {
        let (a, b) = (w[vs].b, w[vs + 1].b);
        if (a == 'o' && (b == 'a' || b == 'e')) || (a == 'u' && b == 'y') {
            return vs + 1; // hoà, khoẻ, thuý
        }
    }
    vs // hòa, mùa, kìa
}

fn parse(w: &[VChar], vs: &mut usize, ve: &mut usize, chat: bool, stretched: bool) -> bool {
    let mut ce = 0;
    let mut fe = 0;
    parse_full(w, vs, ve, &mut ce, &mut fe, chat, stretched)
}

fn parse_full(
    w: &[VChar],
    vs: &mut usize,
    ve: &mut usize,
    ce: &mut usize,
    fe: &mut usize,
    chat: bool,
    stretched: bool,
) -> bool {
    let n = w.len();
    *vs = 0;
    *ve = 0;
    *ce = 0;
    *fe = n;
    // Each part accepts only its own letters. In particular is_final and
    // stretches_cons reject vowels and non-letters after the nucleus.
    let mut i = 0;
    while i < n && !is_vowel(w[i].b) {
        i += 1;
    }
    if i == 1 && i < n {
        let qu = w[0].b == 'q' && w[1].b == 'u';
        let gi = w[0].b == 'g' && w[1].b == 'i' && n > 2 && matches!(w[2].b, 'a' | 'e' | 'o' | 'u');
        if qu || gi {
            i += 1;
        }
    }
    *vs = i;
    if !is_initial(w, i) {
        return false;
    }
    while i < n && is_vowel(w[i].b) {
        i += 1;
    }
    *ve = i;
    *ce = i;
    if *ve > *vs {
        let mut clen = *ve - *vs;
        while !is_cluster(w, *vs, clen, chat) {
            if !stretched || *ve != n || clen <= 1 || !stretches_vowel(w, *vs + clen - 1) {
                return false;
            }
            clen -= 1;
        }
        *ce = *vs + clen;
        if clen == 2
            && w[*vs].b == 'y'
            && w[*vs + 1].b == 'u'
            && !(*vs == 2 && w[0].b == 'q' && w[1].b == 'u')
        {
            return false; // only "quỵu"
        }
    }
    let mut flen = n - *ve;
    while !is_final(w, *ve, flen, chat) {
        if !stretched || *ve == *vs || flen <= 1 || !stretches_cons(w, *ve + flen - 1) {
            return false;
        }
        flen -= 1;
    }
    *fe = *ve + flen;
    true
}

fn is_initial(w: &[VChar], len: usize) -> bool {
    match len {
        0 => true,
        1 => w[0].b.is_ascii_lowercase()
            && (INIT1_MASK & (1u32 << ((w[0].b as u32) - ('a' as u32)))) != 0,
        2 => matches!(
            (w[0].b, w[1].b),
            ('c', 'h')
                | ('d', 'z')
                | ('g', 'h')
                | ('g', 'i')
                | ('k', 'h')
                | ('n', 'g')
                | ('n', 'h')
                | ('p', 'h')
                | ('q', 'u')
                | ('t', 'h')
                | ('t', 'r')
        ),
        3 => w[0].b == 'n' && w[1].b == 'g' && w[2].b == 'h',
        _ => false,
    }
}

fn is_cluster(w: &[VChar], s: usize, len: usize, chat: bool) -> bool {
    match len {
        1 => true,
        2 => match (w[s].b, w[s + 1].b) {
            ('a', 'i')
            | ('a', 'o')
            | ('a', 'u')
            | ('a', 'y')
            | ('e', 'o')
            | ('e', 'u')
            | ('i', 'a')
            | ('i', 'e')
            | ('i', 'u')
            | ('o', 'a')
            | ('o', 'e')
            | ('o', 'i')
            | ('o', 'o')
            | ('u', 'a')
            | ('u', 'e')
            | ('u', 'i')
            | ('u', 'o')
            | ('u', 'u')
            | ('u', 'y')
            | ('y', 'e')
            | ('y', 'u') => true,
            ('e', 'i') | ('e', 'y') | ('o', 'u') | ('o', 'y') => chat,
            _ => false,
        },
        3 => matches!(
            (w[s].b, w[s + 1].b, w[s + 2].b),
            ('o', 'a', 'i')
                | ('o', 'a', 'y')
                | ('o', 'e', 'o')
                | ('u', 'a', 'y')
                | ('u', 'o', 'i')
                | ('u', 'o', 'u')
                | ('u', 'y', 'a')
                | ('u', 'y', 'e')
                | ('u', 'y', 'u')
                | ('i', 'e', 'u')
                | ('y', 'e', 'u')
        ),
        _ => false,
    }
}

fn is_final(w: &[VChar], s: usize, len: usize, chat: bool) -> bool {
    match len {
        0 => true,
        1 => match w[s].b {
            'c' | 'm' | 'n' | 'p' | 't' => true,
            'k' | 'g' | 'h' => chat,
            _ => false,
        },
        2 => match (w[s].b, w[s + 1].b) {
            ('c', 'h') | ('n', 'g') | ('n', 'h') => true,
            ('n', 'k') => chat,
            _ => false,
        },
        _ => false,
    }
}

fn stretches_vowel(w: &[VChar], last_idx: usize) -> bool {
    let last = w[last_idx].b;
    last == w[last_idx - 1].b && (last == 'i' || last == 'u' || last == 'y')
}

fn stretches_cons(w: &[VChar], last_idx: usize) -> bool {
    let last = w[last_idx].b;
    last == w[last_idx - 1].b
        && matches!(last, 'c' | 'g' | 'h' | 'k' | 'm' | 'n' | 'p' | 't')
}

fn clear_tones(w: &mut [VChar]) {
    for vc in w.iter_mut() {
        vc.tone = 0;
    }
}

#[inline]
fn is_vowel(b: char) -> bool {
    matches!(b, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

#[inline]
fn lit(key: char) -> VChar {
    if key.is_ascii() {
        if key.is_ascii_uppercase() {
            VChar {
                b: key.to_ascii_lowercase(),
                m: MOD_NONE,
                tone: 0,
                up: true,
            }
        } else {
            VChar {
                b: key,
                m: MOD_NONE,
                tone: 0,
                up: false,
            }
        }
    } else {
        VChar {
            b: to_lower_invariant(key),
            m: MOD_NONE,
            tone: 0,
            up: key.is_uppercase(),
        }
    }
}

#[inline(always)]
fn decompose_char(c: char) -> VChar {
    if c.is_ascii() {
        return if c.is_ascii_uppercase() {
            VChar {
                b: c.to_ascii_lowercase(),
                m: MOD_NONE,
                tone: 0,
                up: true,
            }
        } else {
            VChar {
                b: c,
                m: MOD_NONE,
                tone: 0,
                up: false,
            }
        };
    }
    let info = char_info(c);
    if info != 0 {
        if info <= 72 {
            let idx = (info - 1) as usize;
            let row = idx / 6;
            return VChar {
                b: ROW_BASE[row],
                m: ROW_MOD[row],
                tone: (idx % 6) as u8,
                up: false,
            };
        }
        if info <= 144 {
            let idx = (info - 73) as usize;
            let row = idx / 6;
            return VChar {
                b: ROW_BASE[row],
                m: ROW_MOD[row],
                tone: (idx % 6) as u8,
                up: true,
            };
        }
        return VChar {
            b: 'd',
            m: MOD_STROKE,
            tone: 0,
            up: info == 255,
        };
    }
    VChar {
        b: to_lower_invariant(c),
        m: MOD_NONE,
        tone: 0,
        up: c.is_uppercase(),
    }
}

#[inline]
fn compose_char(vc: VChar) -> char {
    if vc.m == MOD_NONE && vc.tone == 0 {
        if vc.up {
            if vc.b.is_ascii_lowercase() {
                vc.b.to_ascii_uppercase()
            } else {
                to_upper_invariant(vc.b)
            }
        } else {
            vc.b
        }
    } else if vc.b == 'd' && vc.m == MOD_STROKE {
        if vc.up { 'Đ' } else { 'đ' }
    } else {
        let r = vowel_row_for(vc.b, vc.m);
        if r >= 0 {
            let idx = (r as usize) * 6 + (vc.tone as usize);
            if vc.up { UPPER_CHARS[idx] } else { LOWER_CHARS[idx] }
        } else if vc.up {
            if vc.b.is_ascii_lowercase() {
                vc.b.to_ascii_uppercase()
            } else {
                to_upper_invariant(vc.b)
            }
        } else {
            vc.b
        }
    }
}
