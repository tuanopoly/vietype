// The word-level typing logic, with no Win32 calls.

use std::sync::Arc;

use crate::engine::{self, InputMethod};
use crate::features::ShortcutMap;
use crate::lang_model::{self, LangContext, LangModel};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub backspaces: usize,
    pub text: String,
}

impl Edit {
    pub fn diff_chars(old_buf: &[char], new_buf: &[char]) -> Option<Self> {
        let mut p = 0usize;
        let min = old_buf.len().min(new_buf.len());
        while p < min && old_buf[p] == new_buf[p] {
            p += 1;
        }
        if p == old_buf.len() && p == new_buf.len() {
            return None;
        }
        let byte_len: usize = new_buf[p..].iter().map(|c| c.len_utf8()).sum();
        let mut text = String::with_capacity(byte_len);
        for &c in &new_buf[p..] {
            text.push(c);
        }
        Some(Self {
            backspaces: old_buf.len() - p,
            text,
        })
    }

    pub fn diff_chars_str(old_buf: &[char], new_text: &str) -> Option<Self> {
        let mut p = 0usize;
        let mut new_iter = new_text.char_indices();
        let mut rest_byte = new_text.len();
        for &oc in old_buf {
            match new_iter.next() {
                Some((bi, nc)) if nc == oc => {
                    p += 1;
                    rest_byte = bi + nc.len_utf8();
                }
                Some((bi, _)) => {
                    rest_byte = bi;
                    break;
                }
                None => {
                    rest_byte = new_text.len();
                    break;
                }
            }
        }
        if p == old_buf.len() {
            match new_iter.next() {
                None => return None,
                Some((bi, _)) => rest_byte = bi,
            }
        }
        Some(Self {
            backspaces: old_buf.len() - p,
            text: new_text[rest_byte..].to_string(),
        })
    }

    pub fn diff_with_space(old_buf: &[char], new_buf: &[char]) -> Option<Self> {
        let a_len = old_buf.len() + 1;
        let b_len = new_buf.len() + 1;
        let min = a_len.min(b_len);
        let mut p = 0usize;
        while p < min {
            let ca = if p < old_buf.len() { old_buf[p] } else { ' ' };
            let cb = if p < new_buf.len() { new_buf[p] } else { ' ' };
            if ca != cb {
                break;
            }
            p += 1;
        }
        if p == a_len && p == b_len {
            return None;
        }
        let byte_len: usize = new_buf[p.min(new_buf.len())..]
            .iter()
            .map(|c| c.len_utf8())
            .sum::<usize>()
            + 1;
        let mut text = String::with_capacity(byte_len);
        for idx in p..b_len {
            text.push(if idx < new_buf.len() { new_buf[idx] } else { ' ' });
        }
        Some(Self {
            backspaces: a_len - p,
            text,
        })
    }

    pub fn diff_pair_sep(
        prev_old: &[char],
        sep_ch: char,
        cur_old: &[char],
        prev_new: &[char],
        cur_new: &[char],
    ) -> Option<Self> {
        let a_len = prev_old.len() + 1 + cur_old.len();
        let b_len = prev_new.len() + 1 + cur_new.len();
        let min = a_len.min(b_len);
        let mut p = 0usize;
        while p < min {
            let ca = if p < prev_old.len() {
                prev_old[p]
            } else if p == prev_old.len() {
                sep_ch
            } else {
                cur_old[p - prev_old.len() - 1]
            };
            let cb = if p < prev_new.len() {
                prev_new[p]
            } else if p == prev_new.len() {
                sep_ch
            } else {
                cur_new[p - prev_new.len() - 1]
            };
            if ca != cb {
                break;
            }
            p += 1;
        }
        if p == a_len && p == b_len {
            return None;
        }
        let sep_bytes = sep_ch.len_utf8();
        let byte_len: usize = (p..b_len)
            .map(|idx| {
                if idx < prev_new.len() {
                    prev_new[idx].len_utf8()
                } else if idx == prev_new.len() {
                    sep_bytes
                } else {
                    cur_new[idx - prev_new.len() - 1].len_utf8()
                }
            })
            .sum();
        let mut text = String::with_capacity(byte_len);
        for idx in p..b_len {
            let ch = if idx < prev_new.len() {
                prev_new[idx]
            } else if idx == prev_new.len() {
                sep_ch
            } else {
                cur_new[idx - prev_new.len() - 1]
            };
            text.push(ch);
        }
        Some(Self {
            backspaces: a_len - p,
            text,
        })
    }

    pub fn diff_pair(
        prev_old: &[char],
        cur_old: &[char],
        prev_new: &[char],
        cur_new: &[char],
    ) -> Option<Self> {
        Self::diff_pair_sep(prev_old, ' ', cur_old, prev_new, cur_new)
    }
}

const SHOWN_MARGIN: f64 = 2.5;
const ABBREVIATION_VI: f64 = 3.0;
const ABBREVIATION_EN: f64 = 3.0;
const NEUTRAL_SHORT_FORMS: bool = true;
const STROKE_EN: f64 = 2.0;
const SPLIT_PENALTY: f64 = 2.6;
const MULTI_TONE_PENALTY: f64 = 3.5;
const PAIR_STRONG_PARTNER_BONUS: f64 = 2.5;
const ACRONYM_BONUS: f64 = 1.5;
const MAX_KEYS: usize = 64;

pub struct Composer {
    pub method: InputMethod,
    pub new_style: bool,
    pub auto_detect: bool,
    pub shortcuts_enabled: bool,
    pub shortcuts: Option<ShortcutMap>,
    pub model: Option<Arc<LangModel>>,
    pub always_english: Option<crate::features::WordList>,

    word_buf: Vec<char>,
    word_vchars: Vec<engine::VChar>,
    digit_prefix: usize,
    raw_buf: Vec<char>,
    next_buf: Vec<char>,
    telex_buf: Vec<char>,

    edited: bool,
    forced: bool,
    pinned: bool,
    literal: bool,
    dropped: bool,
    glued: bool,
    reopened_unmodified: bool,

    last_out_buf: Vec<char>,
    last_keys_buf: Vec<char>,
    last_telex_buf: Vec<char>,
    last_telex_vi_id: i32,
    last_telex_model: Option<Arc<LangModel>>,
    last_choice: bool,
    last_fixable: bool,
    last_locked: bool,
    last_sep: char,
    // Removing the space would join new keys to a token we cannot safely reopen.
    untracked_before_space: bool,
    last_forced: bool,
    last_was_allcaps_vi: bool,
    last_strong_vi: bool,
    last_hyphen_lang: i8, // -1 = strong EN before '-', +1 = marked VI before '-', 0 = none

    ctx: LangContext,

    pub words_ended: i32,
    pub flips: i32,
    pub restores: i32,
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Composer {
    fn drop(&mut self) {
        self.reset();
    }
}

fn scrub_vec(v: &mut Vec<char>) {
    v.fill('\0');
    v.clear();
}

fn scrub_pop<T: Default>(v: &mut Vec<T>) {
    // A later reset only wipes the live prefix of each buffer.
    if let Some(last) = v.last_mut() {
        *last = T::default();
        v.pop();
    }
}

fn can_reopen(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, 'đ' | 'Đ') || engine::is_vowel_char(c)
}

impl Composer {
    pub fn new() -> Self {
        Self {
            method: InputMethod::Telex,
            new_style: false,
            auto_detect: true,
            shortcuts_enabled: true,
            shortcuts: None,
            model: None,
            always_english: None,

            word_buf: Vec::with_capacity(MAX_KEYS + 4),
            word_vchars: Vec::with_capacity(MAX_KEYS + 4),
            digit_prefix: 0,
            raw_buf: Vec::with_capacity(MAX_KEYS + 4),
            next_buf: Vec::with_capacity(MAX_KEYS + 4),
            telex_buf: Vec::with_capacity(MAX_KEYS + 4),

            edited: false,
            forced: false,
            pinned: false,
            literal: false,
            dropped: false,
            glued: false,
            reopened_unmodified: false,

            last_out_buf: Vec::with_capacity(MAX_KEYS + 4),
            last_keys_buf: Vec::with_capacity(MAX_KEYS + 4),
            last_telex_buf: Vec::with_capacity(MAX_KEYS + 4),
            last_telex_vi_id: -2,
            last_telex_model: None,
            last_choice: false,
            last_fixable: false,
            last_locked: false,
            last_sep: ' ',
            untracked_before_space: false,
            last_forced: false,
            last_was_allcaps_vi: false,
            last_strong_vi: false,
            last_hyphen_lang: 0,

            ctx: LangContext::new(),

            words_ended: 0,
            flips: 0,
            restores: 0,
        }
    }

    pub fn word_length(&self) -> usize {
        self.word_buf.len()
    }

    pub fn word(&self) -> String {
        self.word_buf.iter().collect()
    }

    pub fn reset(&mut self) {
        self.clear_word();
        self.forget_last();
        self.glued = false;
        self.ctx.reset();
    }

    fn clear_word(&mut self) {
        self.edited = false;
        self.forced = false;
        self.pinned = false;
        self.literal = false;
        self.dropped = false;
        self.reopened_unmodified = false;
        self.digit_prefix = 0;
        scrub_vec(&mut self.word_buf);
        engine::scrub_vchars(&mut self.word_vchars);
        scrub_vec(&mut self.raw_buf);
        scrub_vec(&mut self.next_buf);
        scrub_vec(&mut self.telex_buf);
        engine::scrub();
        lang_model::scrub();
    }

    fn forget_last(&mut self) {
        self.last_telex_vi_id = -2;
        self.last_telex_model = None;
        self.last_choice = false;
        self.last_fixable = false;
        self.last_locked = false;
        self.last_sep = ' ';
        self.untracked_before_space = false;
        self.last_forced = false;
        self.last_was_allcaps_vi = false;
        self.last_strong_vi = false;
        self.last_hyphen_lang = 0;
        scrub_vec(&mut self.last_out_buf);
        scrub_vec(&mut self.last_keys_buf);
        scrub_vec(&mut self.last_telex_buf);
        lang_model::scrub();
    }

    /// The caret is inside an existing token, but there is no safe word to
    /// reopen. Keep new letters from acting as a standalone shortcut.
    pub fn resume_inside_token(&mut self) {
        self.reset();
        self.glued = true;
    }

    /// Loads an existing word right before the caret (e.g. after backspacing
    /// across a space, or clicking/arrowing back to a word's end) so the next
    /// tone/mark key can edit it. Returns true if loaded.
    pub fn reopen_word(&mut self, word: &str) -> bool {
        if word.is_empty() || word.chars().take(MAX_KEYS).count() >= MAX_KEYS {
            return false;
        }
        if !word.chars().all(can_reopen) {
            return false;
        }
        self.clear_word();
        self.forget_last();
        self.word_buf.extend(word.chars());
        self.finish_reopen();
        true
    }

    fn finish_reopen(&mut self) {
        self.glued = false;
        self.reopened_unmodified = true;
        self.raw_buf.extend_from_slice(&self.word_buf);
        self.digit_prefix = engine::digit_prefix(&self.word_buf);
        engine::decompose_slice_into(&self.word_buf[self.digit_prefix..], &mut self.word_vchars);
        // If the word already carries Vietnamese marks, keep auto-detect from
        // reverting it to raw keys on the next word end.
        self.edited = engine::has_marks_chars(&self.word_buf);
    }

    fn modifying_reopened_word(&mut self) {
        if self.reopened_unmodified {
            self.reopened_unmodified = false;
            self.forget_last();
        }
    }

    fn accept_next(&mut self) {
        std::mem::swap(&mut self.word_buf, &mut self.next_buf);
        scrub_vec(&mut self.next_buf);
    }

    pub fn letter(&mut self, ch: char) -> Option<Edit> {
        if self.dropped {
            return None;
        }
        if self.raw_buf.len() >= MAX_KEYS {
            self.clear_word();
            self.forget_last();
            self.dropped = true;
            return None;
        }
        self.modifying_reopened_word();
        self.raw_buf.push(ch);
        if self.forced || self.literal {
            self.word_buf.push(ch);
            return None;
        }
        if self.word_vchars.is_empty() && ch.is_ascii_digit() {
            self.word_buf.push(ch);
            self.digit_prefix += 1;
            return None;
        }
        let check_can_start = self.auto_detect && !self.edited && !self.pinned;
        let step = engine::step_in_place(
            &mut self.word_vchars,
            &self.word_buf[..self.digit_prefix],
            &self.word_buf,
            ch,
            self.method,
            self.new_style,
            check_can_start,
            &mut self.next_buf,
        );
        let mut unchanged_append = step.unchanged_append;

        if check_can_start && step.has_vowel && !step.can_start {
            self.literal = true;
            if step.has_marks {
                self.next_buf.clear();
                self.next_buf.extend_from_slice(&self.raw_buf);
                unchanged_append = self.next_buf.len() == self.word_buf.len() + 1
                    && self.next_buf[self.word_buf.len()] == ch
                    && self.next_buf[..self.word_buf.len()] == self.word_buf[..];
                if !unchanged_append {
                    self.restores = self.restores.wrapping_add(1);
                }
            }
        }

        if unchanged_append {
            self.word_buf.push(ch);
            return None;
        }

        let edit = Edit::diff_chars(&self.word_buf, &self.next_buf);
        self.accept_next();
        edit
    }

    pub fn backspace(&mut self) -> Option<Edit> {
        if self.word_buf.is_empty() {
            // Backspacing across the trailing space re-opens the previous word
            // so a forgotten tone/mark key (e.g. "đươc " + Backspace + "j")
            // edits it instead of appending literally.
            if self.untracked_before_space {
                self.dropped = true;
            } else if self.last_sep == ' ' && !self.last_out_buf.is_empty() {
                let start = self
                    .last_out_buf
                    .iter()
                    .rposition(|&c| c == ' ')
                    .map(|i| i + 1)
                    .unwrap_or(0);
                let tail = &self.last_out_buf[start..];
                if !tail.is_empty() && tail.len() < MAX_KEYS && tail.iter().copied().all(can_reopen) {
                    self.clear_word();
                    self.word_buf.extend_from_slice(&self.last_out_buf[start..]);
                    self.finish_reopen();
                    self.forced = self.last_forced;
                    return None;
                }
                self.dropped = true;
            }
            self.forget_last();
            return None;
        }
        self.modifying_reopened_word();
        if self.literal && !self.edited && self.word_buf == self.raw_buf && self.word_buf.len() > 1 {
            let keys_len = self.raw_buf.len() - 1;
            engine::fold_into(
                &self.raw_buf[..keys_len],
                self.method,
                self.new_style,
                &mut self.next_buf,
            );
            // Reuse this decomposition for the next letter, even when the
            // previous text was passed through literally.
            let digits = engine::digit_prefix(&self.next_buf);
            engine::decompose_slice_into(&self.next_buf[digits..], &mut self.word_vchars);
            if engine::can_resume(&self.word_vchars) {
                self.literal = false;
                scrub_pop(&mut self.raw_buf);
                self.digit_prefix = digits;
                if self.next_buf == self.raw_buf {
                    scrub_pop(&mut self.word_buf);
                    scrub_vec(&mut self.next_buf);
                    return None;
                }
                let edit = Edit::diff_chars(&self.word_buf, &self.next_buf);
                self.accept_next();
                return edit;
            }
            scrub_pop(&mut self.raw_buf);
            scrub_pop(&mut self.word_buf);
            scrub_vec(&mut self.next_buf);
            return None;
        }
        let was_bypassed = self.forced || self.literal;
        scrub_pop(&mut self.word_buf);
        if self.word_buf.is_empty() {
            self.clear_word();
        } else {
            self.edited = true;
            self.literal = false;
            // After a visible deletion, raw keystrokes no longer describe the word.
            // Rebase on the surviving text so corrections don't consume MAX_KEYS.
            if let Some(removed) = self.raw_buf.get_mut(self.word_buf.len()..) {
                removed.fill('\0');
            }
            self.raw_buf.clone_from(&self.word_buf);
            if was_bypassed {
                self.digit_prefix = engine::digit_prefix(&self.word_buf);
                engine::decompose_slice_into(&self.word_buf[self.digit_prefix..], &mut self.word_vchars);
            } else if !self.word_vchars.is_empty() {
                scrub_pop(&mut self.word_vchars);
            } else if self.digit_prefix > 0 {
                self.digit_prefix -= 1;
            }
        }
        None
    }

    pub fn word_end(&mut self, sep: char) -> Option<Edit> {
        if self.reopened_unmodified && !self.last_out_buf.is_empty() {
            if sep == ' ' {
                // Undoing the deletion of a space should preserve both flip
                // choices and should not feed the same word to the model twice.
                self.clear_word();
                return None;
            }
            self.forget_last();
        }
        let punct = sep == '.' || sep == '#' || sep == '\'';
        let was_glued = self.glued;
        self.glued = punct && (!self.word_buf.is_empty() || self.dropped || self.glued);
        if self.word_buf.is_empty() {
            self.forget_last();
            self.untracked_before_space = sep == ' ' && (self.dropped || was_glued);
            self.dropped = false;
            if sep == '\n' || sep == '\t' {
                self.ctx.reset();
            }
            return None;
        }

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum BufKind {
            Word,
            Raw,
            Telex,
        }

        let mut use_telex_buf = false;
        let mut english_src = BufKind::Raw;
        let mut output_src = BufKind::Word;
        let mut output_str: Option<String> = None;
        let mut prev_new_is_vi: Option<bool> = None;
        let mut has_undo = false;
        let mut cur_telex_vi_id = -2i32;
        let mut kept_english = false;
        let mut cur_strong_vi = false;

        let expansion = if was_glued
            || self.forced
            || self.reopened_unmodified
            || sep == '#'
            || sep == '\''
        {
            None
        } else {
            self.find_shortcut()
        };
        let has_expansion = expansion.is_some();

        if let Some(exp) = expansion {
            let last_idx = exp.rfind(' ').map(|i| i + 1).unwrap_or(0);
            self.telex_buf.clear();
            self.telex_buf.extend(exp[last_idx..].chars());
            use_telex_buf = true;
            if let Some(ref m) = self.model {
                let _ = self.ctx.step(m.emit_en(&self.telex_buf), {
                    let mut ig = -2;
                    m.emit_vi(&self.telex_buf, &mut ig)
                });
            }
            output_str = Some(exp);
        } else if self.edited || !self.auto_detect {
            if let Some(ref m) = self.model {
                let mut ig = -2;
                let vi_s = if self.forced || self.literal {
                    m.emit_vi(&self.word_buf, &mut ig)
                } else {
                    m.emit_vi_with_vchars(&self.word_buf, &self.word_vchars, &mut ig)
                };
                let _ = self.ctx.step(m.emit_en(&self.word_buf), vi_s);
            }
        } else if self.forced {
            let _ = self.ctx.step(7.0, lang_model::INVALID);
        } else if self.pinned {
            let _ = self.ctx.step(lang_model::INVALID, 7.0);
        } else if self
            .always_english
            .as_ref()
            .is_some_and(|w| w.contains_chars(&self.raw_buf))
        {
            // A word on the user's English list: keep the keys, and leave the sentence
            // score alone so the Vietnamese words around it are not pulled to English.
            // The next word may not change it back either; only the flip key does.
            output_src = BufKind::Raw;
            kept_english = true;
        } else if self.model.is_none() {
            if !engine::is_valid_vietnamese(&self.word_buf) {
                output_src = BufKind::Raw;
            }
        } else if let Some(ref m) = self.model {
            if self.forced || self.literal {
                engine::fold_into(&self.raw_buf, self.method, self.new_style, &mut self.telex_buf);
                use_telex_buf = true;
            }
            let prev_vi: Option<bool>;
            if was_glued && self.last_sep == '\'' && is_english_clitic(&self.raw_buf) {
                let _ = self.ctx.step(7.0, lang_model::INVALID);
                prev_vi = Some(false);
                output_src = BufKind::Raw;
            } else if sep == '\'' && is_not_stem(&self.raw_buf) {
                let (_, pv) = self.ctx.step(7.0, lang_model::INVALID);
                prev_vi = pv;
                output_src = BufKind::Raw;
            } else if engine::has_marks_chars(&self.word_buf)
                && !engine::has_vowel_chars(&self.word_buf)
            {
                let en_s = STROKE_EN.max(m.emit_en(&self.raw_buf));
                let vi_s = ABBREVIATION_VI.max(m.vi_score(&self.word_buf));
                let (vi, pv) = self.ctx.step(en_s, vi_s);
                prev_vi = pv;
                output_src = if vi { BufKind::Word } else { BufKind::Raw };
            } else {
                let mut cached_en: Option<f64> = None;
                if self.word_buf != self.raw_buf && !engine::has_marks_chars(&self.word_buf) {
                    if self.method == InputMethod::Vni {
                        english_src = BufKind::Word;
                        has_undo = true;
                    } else if let Some(shown_en) = prefer_shown_score(m, &self.word_buf, &self.raw_buf) {
                        english_src = BufKind::Word;
                        has_undo = true;
                        cached_en = Some(shown_en);
                    }
                }
                let telex_slice: &[char] = if use_telex_buf {
                    &self.telex_buf
                } else {
                    &self.word_buf
                };
                let english_slice: &[char] = match english_src {
                    BufKind::Word => &self.word_buf,
                    BufKind::Raw => &self.raw_buf,
                    BufKind::Telex => &self.telex_buf,
                };
                let choice = english_slice != telex_slice;
                if !choice && NEUTRAL_SHORT_FORMS && !engine::has_vowel_chars(english_slice) {
                    prev_vi = None;
                    output_src = english_src;
                } else {
                    let (mut en, en_known) = match cached_en {
                        Some(s) => (s, true),
                        None => m.emit_en_with_known(english_slice),
                    };
                    if choice && !engine::has_vowel_chars(english_slice) {
                        en = en.max(ABBREVIATION_EN);
                    }
                    if choice
                        && !self.last_was_allcaps_vi
                        && is_all_caps_word(english_slice)
                        && en_known
                    {
                        en += ACRONYM_BONUS;
                    }
                    let mut vi_score = if use_telex_buf {
                        m.emit_vi(telex_slice, &mut cur_telex_vi_id)
                    } else {
                        m.emit_vi_with_vchars(telex_slice, &self.word_vchars, &mut cur_telex_vi_id)
                    };
                    if was_glued && self.last_hyphen_lang != 0 {
                        if self.last_hyphen_lang > 0 && vi_score > lang_model::INVALID {
                            vi_score += 2.5;
                        } else if self.last_hyphen_lang < 0 {
                            en += 2.5;
                        }
                    }
                    if choice
                        && vi_score > lang_model::INVALID
                        && self.method == InputMethod::Telex
                    {
                        if split_double(&self.raw_buf, telex_slice) {
                            vi_score -= SPLIT_PENALTY;
                        }
                        if engine::count_telex_tone_overwrites(&self.raw_buf, self.new_style) > 0 {
                            vi_score -= MULTI_TONE_PENALTY;
                        }
                    }
                    cur_strong_vi = engine::has_marks_chars(telex_slice)
                        && vi_score >= 3.5
                        && (!en_known || vi_score > en);
                    let mut prev_id = match self.last_telex_model {
                        Some(ref lm) if Arc::ptr_eq(lm, m) => self.last_telex_vi_id,
                        _ => -2,
                    };
                    let is_pair_match = self.last_fixable
                        && self.last_sep == ' '
                        && m.is_pair_with_ids(
                            &self.last_telex_buf,
                            &mut prev_id,
                            telex_slice,
                            &mut cur_telex_vi_id,
                        );
                    let pair = if is_pair_match {
                        let extra = if self.last_strong_vi || cur_strong_vi {
                            PAIR_STRONG_PARTNER_BONUS
                        } else {
                            0.0
                        };
                        lang_model::PAIR_BONUS + extra
                    } else {
                        0.0
                    };
                    let (vi, pv) = self.ctx.step_with_bonus(en, vi_score, pair);
                    prev_vi = pv;
                    output_src = if vi {
                        if use_telex_buf { BufKind::Telex } else { BufKind::Word }
                    } else {
                        english_src
                    };
                }
            }
            if let Some(pvi) = prev_vi {
                if self.last_fixable && self.last_choice && !self.last_locked {
                    let p_slice = if pvi {
                        &self.last_telex_buf
                    } else {
                        &self.last_keys_buf
                    };
                    if p_slice != &self.last_out_buf {
                        prev_new_is_vi = Some(pvi);
                    }
                }
            }
        }

        self.words_ended = self.words_ended.wrapping_add(1);
        if output_str.is_none() && output_src == BufKind::Raw && self.word_buf != self.raw_buf {
            self.restores = self.restores.wrapping_add(1);
        }
        if prev_new_is_vi == Some(false) {
            self.restores = self.restores.wrapping_add(1);
        }

        let output_slice: &[char] = match output_src {
            BufKind::Word => &self.word_buf,
            BufKind::Raw => &self.raw_buf,
            BufKind::Telex => &self.telex_buf,
        };

        let edit = if let Some(ref s) = output_str {
            Edit::diff_chars_str(&self.word_buf, s)
        } else if let Some(pvi) = prev_new_is_vi {
            let prev_new = if pvi {
                &self.last_telex_buf
            } else {
                &self.last_keys_buf
            };
            Edit::diff_pair_sep(&self.last_out_buf, self.last_sep, &self.word_buf, prev_new, output_slice)
        } else {
            Edit::diff_chars(&self.word_buf, output_slice)
        };

        if sep == ' ' || sep == '\'' {
            let was_allcaps_vi = output_str.is_none()
                && engine::has_marks_chars(output_slice)
                && output_slice.len() >= 2
                && output_slice.iter().all(|c| !c.is_lowercase());
            if !has_expansion && !use_telex_buf && (self.forced || self.literal) {
                engine::fold_into(&self.raw_buf, self.method, self.new_style, &mut self.telex_buf);
                use_telex_buf = true;
            }
            // Copy directly between pre-allocated buffers (zero heap allocations per space).
            scrub_vec(&mut self.last_out_buf);
            if let Some(ref s) = output_str {
                self.last_out_buf.extend(s.chars());
            } else {
                let src: &[char] = match output_src {
                    BufKind::Word => &self.word_buf,
                    BufKind::Raw => &self.raw_buf,
                    BufKind::Telex => &self.telex_buf,
                };
                self.last_out_buf.extend_from_slice(src);
            }

            scrub_vec(&mut self.last_keys_buf);
            {
                let src: &[char] = match english_src {
                    BufKind::Word => &self.word_buf,
                    BufKind::Raw => &self.raw_buf,
                    BufKind::Telex => &self.telex_buf,
                };
                self.last_keys_buf.extend_from_slice(src);
            }

            scrub_vec(&mut self.last_telex_buf);
            {
                let src: &[char] = if use_telex_buf {
                    &self.telex_buf
                } else {
                    &self.word_buf
                };
                self.last_telex_buf.extend_from_slice(src);
            }

            self.last_telex_vi_id = cur_telex_vi_id;
            let same_model = match (&self.last_telex_model, &self.model) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same_model {
                self.last_telex_model = self.model.clone();
            }
            self.last_choice =
                !has_expansion && !self.edited && self.last_keys_buf != self.last_telex_buf;
            self.last_fixable = true;
            self.last_locked = kept_english || self.forced || self.pinned;
            self.last_sep = sep;
            self.untracked_before_space = sep == ' ' && was_glued;
            self.last_forced = self.forced;
            self.last_was_allcaps_vi = was_allcaps_vi;
            self.last_strong_vi = cur_strong_vi;

            let out_differs_from_raw = output_str.is_some() || self.last_out_buf != self.raw_buf;
            if has_undo && out_differs_from_raw {
                scrub_vec(&mut self.last_keys_buf);
                self.last_keys_buf.extend_from_slice(&self.raw_buf);
                scrub_vec(&mut self.last_telex_buf);
                self.last_telex_buf.extend_from_slice(&self.last_out_buf);
                self.last_telex_vi_id = -2;
                self.last_telex_model = None;
                self.last_choice = true;
                self.last_locked = true;
            }
        } else {
            let hyphen_lang = if sep == '#' {
                if engine::has_marks_chars(output_slice) {
                    1i8
                } else if let Some(ref m) = self.model {
                    if m.knows_en(output_slice) && !engine::is_valid_vietnamese(output_slice) {
                        -1i8
                    } else {
                        0i8
                    }
                } else {
                    0i8
                }
            } else {
                0i8
            };
            self.forget_last();
            self.last_hyphen_lang = hyphen_lang;
        }
        if sep == '\n' || sep == '\t' {
            self.ctx.reset();
        }
        self.clear_word();
        edit
    }

    pub fn flip(&mut self) -> Option<Edit> {
        if !self.word_buf.is_empty() {
            if self.edited {
                return None;
            }
            let keys = (self.forced || self.literal) && self.word_buf == self.raw_buf;
            if keys {
                engine::fold_into(&self.raw_buf, self.method, self.new_style, &mut self.telex_buf);
                if self.telex_buf == self.raw_buf {
                    return None;
                }
                let e = Edit::diff_chars(&self.word_buf, &self.telex_buf);
                scrub_vec(&mut self.word_buf);
                self.word_buf.extend_from_slice(&self.telex_buf);
                self.digit_prefix = engine::digit_prefix(&self.word_buf);
                engine::decompose_slice_into(&self.word_buf[self.digit_prefix..], &mut self.word_vchars);
                self.pinned = true;
                self.forced = false;
                self.literal = false;
                self.modifying_reopened_word();
                if e.is_some() {
                    self.flips = self.flips.wrapping_add(1);
                }
                return e;
            } else {
                if self.word_buf == self.raw_buf {
                    return None;
                }
                let e = Edit::diff_chars(&self.word_buf, &self.raw_buf);
                scrub_vec(&mut self.word_buf);
                self.word_buf.extend_from_slice(&self.raw_buf);
                self.pinned = false;
                self.forced = true;
                self.literal = false;
                self.modifying_reopened_word();
                if e.is_some() {
                    self.flips = self.flips.wrapping_add(1);
                }
                return e;
            }
        }
        if self.last_fixable && self.last_choice && self.last_sep == ' ' {
            let show_keys = self.last_out_buf == self.last_telex_buf;
            let target = if show_keys {
                &self.last_keys_buf
            } else {
                &self.last_telex_buf
            };
            let e = Edit::diff_with_space(&self.last_out_buf, target);
            scrub_vec(&mut self.last_out_buf);
            self.last_out_buf.extend_from_slice(target);
            self.last_locked = true;
            self.last_forced = show_keys;
            if e.is_some() {
                self.flips = self.flips.wrapping_add(1);
            }
            return e;
        }
        None
    }

    fn find_shortcut(&self) -> Option<String> {
        if !self.shortcuts_enabled {
            return None;
        }
        let map = self.shortcuts.as_ref()?;
        if map.is_empty() {
            return None;
        }
        let key_slice = if self.edited {
            &self.word_buf
        } else {
            &self.raw_buf
        };
        if key_slice.is_empty() {
            return None;
        }
        map.get_chars(key_slice)
            .filter(|v| !v.is_empty())
            .map(|v| crate::features::apply_shortcut_case(key_slice, v))
    }

    // Shortcuts while Vietnamese is off ("Gõ tắt cả khi tắt tiếng Việt"): the keys go
    // through as typed, and only a shortcut at word end changes the text.
    pub fn english_letter(&mut self, ch: char) {
        if self.dropped {
            return;
        }
        if self.raw_buf.len() >= MAX_KEYS {
            self.clear_word();
            self.forget_last();
            self.dropped = true;
            return;
        }
        self.raw_buf.push(ch);
        self.word_buf.push(ch);
    }

    pub fn english_backspace(&mut self) {
        if self.word_buf.is_empty() {
            self.dropped |= self.untracked_before_space;
            self.forget_last();
            return;
        }
        scrub_pop(&mut self.word_buf);
        scrub_pop(&mut self.raw_buf);
        if self.word_buf.is_empty() {
            self.clear_word();
        }
    }

    pub fn english_word_end(&mut self, sep: char) -> Option<Edit> {
        let punct = sep == '.' || sep == '#' || sep == '\'';
        let was_glued = self.glued;
        self.glued = punct && (!self.word_buf.is_empty() || self.dropped || self.glued);
        self.forget_last();
        self.untracked_before_space = sep == ' ' && (!self.word_buf.is_empty() || self.dropped || was_glued);
        if self.word_buf.is_empty() {
            self.dropped = false;
            return None;
        }
        let expansion = if !was_glued && sep != '#' && sep != '\'' {
            self.find_shortcut()
        } else {
            None
        };
        let edit = expansion.and_then(|exp| Edit::diff_chars_str(&self.word_buf, &exp));
        self.clear_word();
        edit
    }
}

fn split_double(keys: &[char], telex: &[char]) -> bool {
    for &c in telex {
        if c == 'đ' || c == 'Đ' {
            if !has_double_ascii(keys, 'd') {
                return true;
            }
            continue;
        }
        let row = engine::vowel_row(c);
        let target = match row {
            2 => 'a',
            4 => 'e',
            7 => 'o',
            _ => continue,
        };
        if !has_double_ascii(keys, target) {
            return true;
        }
    }
    false
}

fn is_all_caps_word(buf: &[char]) -> bool {
    buf.len() >= 2 && buf.iter().all(|c| c.is_ascii_uppercase())
}

fn is_english_clitic(buf: &[char]) -> bool {
    match buf.len() {
        1 => matches!(buf[0].to_ascii_lowercase(), 's' | 't' | 'd' | 'm'),
        2 => eq_ignore_ascii(buf, "re") || eq_ignore_ascii(buf, "ve") || eq_ignore_ascii(buf, "ll"),
        _ => false,
    }
}

fn has_double_ascii(keys: &[char], lower_target: char) -> bool {
    let upper_target = lower_target.to_ascii_uppercase();
    for w in keys.windows(2) {
        if (w[0] == lower_target || w[0] == upper_target)
            && (w[1] == lower_target || w[1] == upper_target)
        {
            return true;
        }
    }
    false
}

fn prefer_shown_score(m: &LangModel, shown: &[char], keys: &[char]) -> Option<f64> {
    let shown_en = m.try_emit_en(shown)?;
    if shown_en - m.emit_en(keys) >= SHOWN_MARGIN {
        Some(shown_en)
    } else {
        None
    }
}

fn is_not_stem(buf: &[char]) -> bool {
    let len = buf.len();
    if !(3..=7).contains(&len) {
        return false;
    }
    let last = buf[len - 1];
    if last != 'n' && last != 'N' {
        return false;
    }
    match len {
        3 => {
            eq_ignore_ascii(buf, "isn")
                || eq_ignore_ascii(buf, "don")
                || eq_ignore_ascii(buf, "won")
                || eq_ignore_ascii(buf, "ain")
        }
        4 => {
            eq_ignore_ascii(buf, "aren")
                || eq_ignore_ascii(buf, "wasn")
                || eq_ignore_ascii(buf, "hasn")
                || eq_ignore_ascii(buf, "hadn")
                || eq_ignore_ascii(buf, "didn")
        }
        5 => {
            eq_ignore_ascii(buf, "weren")
                || eq_ignore_ascii(buf, "haven")
                || eq_ignore_ascii(buf, "doesn")
                || eq_ignore_ascii(buf, "mustn")
                || eq_ignore_ascii(buf, "needn")
        }
        6 => {
            eq_ignore_ascii(buf, "wouldn")
                || eq_ignore_ascii(buf, "couldn")
                || eq_ignore_ascii(buf, "mightn")
        }
        _ => eq_ignore_ascii(buf, "shouldn"),
    }
}

fn eq_ignore_ascii(buf: &[char], lower: &str) -> bool {
    buf.iter()
        .zip(lower.bytes())
        .all(|(&c, b)| c.is_ascii() && c.to_ascii_lowercase() as u8 == b)
}
