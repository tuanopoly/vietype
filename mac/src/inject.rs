// How an edit is delivered to a WebKit web page field.
//
// Safari's web content runs Backspace and arrow keys as editing commands that
// wait for the web process, while typed text takes a faster path. Posted back
// to back, text overtakes the last command(s): `tieengs` became `tieng`, and
// even 5 ms between events was not enough. So for those fields an edit
// "filler + Backspace x n + text" becomes: select the n characters before the
// caret through Accessibility, then post ONE key event whose Unicode string is
// the whole replacement. No command is left to be overtaken.
//
// Everything here is pure, so it is unit-tested without macOS permissions.

use crate::hook::{Out, FILLER};

/// CGEventKeyboardSetUnicodeString takes at most 20 UTF-16 units per event.
pub const MAX_UNITS: usize = 20;

/// An edit that replaces the `delete` characters before the caret with `text`,
/// then re-posts the original key if `replay` is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replace {
    pub delete: usize,
    pub text: String,
    pub replay: bool,
}

/// Recognizes the shape Hook::edit_outs produces: [FILLER] Backspace* Char* [Replay].
/// Returns None when nothing is deleted (plain text has no command to race)
/// or the shape is anything else; the caller then posts the keys as they are.
pub fn as_replace(outs: &[Out]) -> Option<Replace> {
    let filler = outs.first() == Some(&Out::Char(FILLER));
    let mut i = usize::from(filler);
    let mut backspaces: usize = 0;
    while outs.get(i) == Some(&Out::Backspace) {
        backspaces += 1;
        i += 1;
    }
    let mut text = String::new();
    while let Some(Out::Char(c)) = outs.get(i) {
        text.push(*c);
        i += 1;
    }
    let replay = outs.get(i) == Some(&Out::Replay);
    if replay {
        i += 1;
    }
    if i != outs.len() {
        return None;
    }
    // The filler's own Backspace deletes the filler, not a character.
    let delete = if filler { backspaces.checked_sub(1)? } else { backspaces };
    if delete == 0 {
        return None;
    }
    Some(Replace { delete, text, replay })
}

/// The range to select: the `delete` characters before the caret plus any
/// current selection (the filler would have replaced that selection too).
/// None if the caret is too close to the start of the field.
pub fn select_range(caret: (isize, isize), delete: usize) -> Option<(isize, isize)> {
    let (loc, len) = caret;
    let d = isize::try_from(delete).ok()?;
    if loc < d || len < 0 {
        return None;
    }
    Some((loc - d, len + d))
}

/// The last `delete` characters of `word` as UTF-16, when `word` is long
/// enough. The tap passes the text the probe read before the caret, so the
/// selection covers exactly the units those characters take in the field.
pub fn expected_tail(word: &[char], delete: usize) -> Option<Vec<u16>> {
    if delete == 0 || delete > word.len() {
        return None;
    }
    let mut v = Vec::with_capacity(delete);
    let mut b = [0u16; 2];
    for c in &word[word.len() - delete..] {
        v.extend_from_slice(c.encode_utf16(&mut b));
    }
    Some(v)
}

/// The range to select for an edit that deletes `delete` characters, from
/// the caret and the text before it that one probe read. None: the field
/// does not hold that many characters before the caret.
pub fn web_range(caret: (isize, isize), before: &str, delete: usize) -> Option<(isize, isize)> {
    let chars: Vec<char> = before.chars().collect();
    let units = expected_tail(&chars, delete)?.len();
    select_range(caret, units)
}

/// UTF-16 units of `text` in chunks of at most MAX_UNITS, never splitting a
/// surrogate pair.
pub fn utf16_chunks(text: &str) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    let mut cur: Vec<u16> = Vec::with_capacity(MAX_UNITS);
    let mut b = [0u16; 2];
    for c in text.chars() {
        let u = c.encode_utf16(&mut b);
        if cur.len() + u.len() > MAX_UNITS {
            out.push(std::mem::take(&mut cur));
        }
        cur.extend_from_slice(u);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// What the tap posts after the selection is set: one event pair per chunk of
/// text, or one Backspace (deletes the selection) when there is no text, then
/// the original key if it is replayed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Post {
    Units(Vec<u16>),
    Backspace,
    Replay,
}

pub fn after_select(r: &Replace) -> Vec<Post> {
    let mut v: Vec<Post> = if r.text.is_empty() {
        vec![Post::Backspace]
    } else {
        utf16_chunks(&r.text).into_iter().map(Post::Units).collect()
    };
    if r.replay {
        v.push(Post::Replay);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::Hook;
    use vietype::composer::Edit;
    use vietype::engine::InputMethod;

    fn u(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn filler_edit_becomes_replace() {
        // tiêng + s: filler, 4 Backspaces (3 + the filler's), "ếng".
        let outs = [
            Out::Char(FILLER),
            Out::Backspace,
            Out::Backspace,
            Out::Backspace,
            Out::Backspace,
            Out::Char('ế'),
            Out::Char('n'),
            Out::Char('g'),
        ];
        let r = as_replace(&outs).unwrap();
        assert_eq!(r, Replace { delete: 3, text: "ếng".into(), replay: false });
        assert_eq!(after_select(&r), vec![Post::Units(u("ếng"))]);
    }

    #[test]
    fn matches_hook_edit_outs_with_and_without_filler() {
        let mut h = Hook::new(InputMethod::Telex, None);
        let ed = Edit { backspaces: 2, text: "ệt".into() };
        let want = Replace { delete: 2, text: "ệt".into(), replay: false };
        assert_eq!(as_replace(&h.edit_outs(&ed)), Some(want.clone()));
        h.filler = false;
        assert_eq!(as_replace(&h.edit_outs(&ed)), Some(want));
    }

    #[test]
    fn replay_goes_last() {
        // "hast " restored on space: the edit, then the original space key.
        let outs = [Out::Char(FILLER), Out::Backspace, Out::Backspace, Out::Char('s'), Out::Char('t'), Out::Replay];
        let r = as_replace(&outs).unwrap();
        assert_eq!(r, Replace { delete: 1, text: "st".into(), replay: true });
        assert_eq!(after_select(&r), vec![Post::Units(u("st")), Post::Replay]);
    }

    #[test]
    fn delete_only_posts_one_backspace() {
        let outs = [Out::Char(FILLER), Out::Backspace, Out::Backspace, Out::Backspace];
        let r = as_replace(&outs).unwrap();
        assert_eq!(r.delete, 2);
        assert_eq!(after_select(&r), vec![Post::Backspace]);
    }

    #[test]
    fn nothing_deleted_stays_on_key_path() {
        assert_eq!(as_replace(&[Out::Char('a')]), None);
        assert_eq!(as_replace(&[Out::Replay]), None);
        assert_eq!(as_replace(&[]), None);
        // A filler with only its own Backspace deletes nothing real.
        assert_eq!(as_replace(&[Out::Char(FILLER), Out::Backspace, Out::Char('a')]), None);
    }

    #[test]
    fn other_shapes_are_rejected() {
        assert_eq!(as_replace(&[Out::Backspace, Out::Char('a'), Out::Backspace]), None);
        assert_eq!(as_replace(&[Out::Replay, Out::Backspace]), None);
        assert_eq!(as_replace(&[Out::Backspace, Out::Char(FILLER), Out::Backspace]), None);
    }

    #[test]
    fn select_range_math() {
        assert_eq!(select_range((5, 0), 3), Some((2, 3)));
        // An autocomplete-style selection after the caret is replaced too.
        assert_eq!(select_range((5, 4), 2), Some((3, 6)));
        assert_eq!(select_range((2, 0), 3), None);
        assert_eq!(select_range((3, 0), 3), Some((0, 3)));
        assert_eq!(select_range((3, -1), 1), None);
    }

    #[test]
    fn tail_of_word() {
        let w: Vec<char> = "tiêng".chars().collect();
        assert_eq!(expected_tail(&w, 3), Some(u("êng")));
        assert_eq!(expected_tail(&w, 5), Some(u("tiêng")));
        assert_eq!(expected_tail(&w, 6), None);
        assert_eq!(expected_tail(&w, 0), None);
    }

    #[test]
    fn web_range_from_one_read() {
        // "tiêng" + s in a textarea holding "abc tiêng|": select "êng".
        assert_eq!(web_range((9, 0), "c tiêng", 3), Some((6, 3)));
        // A selection after the caret is replaced as well.
        assert_eq!(web_range((9, 2), "c tiêng", 3), Some((6, 5)));
        // Units, not characters: an emoji before the caret takes two.
        assert_eq!(web_range((10, 0), "a😀b", 2), Some((7, 3)));
        // Not enough text read, or the caret too close to the start.
        assert_eq!(web_range((9, 0), "ng", 3), None);
        assert_eq!(web_range((1, 0), "abc", 3), None);
        assert_eq!(web_range((5, 0), "abc", 0), None);
    }

    #[test]
    fn chunks_respect_limit_and_surrogates() {
        assert_eq!(utf16_chunks(""), Vec::<Vec<u16>>::new());
        assert_eq!(utf16_chunks("việt"), vec![u("việt")]);
        let long = "a".repeat(45);
        let c = utf16_chunks(&long);
        assert_eq!(c.iter().map(Vec::len).collect::<Vec<_>>(), vec![20, 20, 5]);
        // 19 units then an emoji (2 units): the pair moves to the next chunk.
        let s = format!("{}😀b", "x".repeat(19));
        let c = utf16_chunks(&s);
        assert_eq!(c.iter().map(Vec::len).collect::<Vec<_>>(), vec![19, 3]);
        assert_eq!(c.concat(), u(&s));
    }
}
