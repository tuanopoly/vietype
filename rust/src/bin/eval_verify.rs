// Verifies the Rust Composer + LangModel against eval/m1/tuning.tsv,
// scratch/public-text (ViLexNorm + SMS), and benchmarks word-end speed.

use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use vietype::composer::{Composer, Edit};
use vietype::engine::{self, vowel_index, InputMethod, LOWER_STR, UPPER_STR};
use vietype::lang_model::LangModel;

const ROW_KEYS: [&str; 12] = ["a", "aw", "aa", "e", "ee", "i", "o", "oo", "ow", "u", "uw", "y"];
const TONE_KEYS: [char; 6] = [' ', 's', 'f', 'r', 'x', 'j'];

const MARKED: usize = 0;
const AT_RISK: usize = 1;
const SAFE: usize = 2;
const NO_LETTERS: usize = 3;
const ENGINE_OTHER: usize = 4;
const OFF_KEYBOARD: usize = 5;

fn typeable(run: &str) -> bool {
    run.chars()
        .all(|c| c.is_ascii_alphabetic() || c == 'đ' || c == 'Đ' || engine::is_vowel_char(c))
}

fn has_marks(s: &str) -> bool {
    s.chars().any(|c| (c as u32) > 127)
}

fn keys_for(run: &str, order: usize) -> String {
    let mut sb = String::with_capacity(run.len() * 2);
    let mut tone = 0usize;
    for c in run.chars() {
        if let Some((i, up)) = vowel_index(c) {
            let k = ROW_KEYS[i / 6];
            if up {
                let mut chs = k.chars();
                if let Some(first) = chs.next() {
                    sb.push(first.to_ascii_uppercase());
                    sb.push_str(chs.as_str());
                }
            } else {
                sb.push_str(k);
            }
            if i % 6 != 0 {
                if order == 1 {
                    sb.push(TONE_KEYS[i % 6]);
                } else {
                    tone = i % 6;
                }
            }
        } else if c == 'đ' {
            sb.push_str("dd");
        } else if c == 'Đ' {
            sb.push_str("Dd");
        } else {
            sb.push(c);
        }
    }
    if tone != 0 {
        sb.push(TONE_KEYS[tone]);
    }
    sb
}

fn engine_only(keys: &str) -> String {
    let keys: Vec<_> = keys.chars().collect();
    let mut word = Vec::with_capacity(keys.len());
    engine::fold_into(&keys, InputMethod::Telex, false, &mut word);
    word.into_iter().collect()
}

fn canon(s: &str) -> String {
    static LOWER: LazyLock<Vec<char>> = LazyLock::new(|| LOWER_STR.chars().collect());
    static UPPER: LazyLock<Vec<char>> = LazyLock::new(|| UPPER_STR.chars().collect());
    let mut letters = String::with_capacity(s.len());
    let mut tones = String::new();
    for c in s.chars() {
        match vowel_index(c) {
            None => letters.push(c),
            Some((i, up)) => {
                letters.push(if up { UPPER[(i / 6) * 6] } else { LOWER[(i / 6) * 6] });
                if i % 6 != 0 {
                    tones.push((b'0' + (i % 6) as u8) as char);
                }
            }
        }
    }
    letters.push('|');
    letters.push_str(&tones);
    letters
}

fn sep(c: char) -> char {
    match c {
        ' ' => ' ',
        '\n' => '\n',
        '\t' => '\t',
        '.' | ',' | ';' | ':' | '?' | '!' => '.',
        '\'' => '\'',
        '-' | '=' | '/' | '`' | '[' | ']' | '\\' | '"' | '<' | '>' | '_' | '+' | '{' | '}'
        | '|' | '~' | '@' | '#' | '$' | '%' | '^' | '&' | '*' | '(' | ')' => '#',
        _ => '\0',
    }
}

fn is_dotnet_letter(c: char) -> bool {
    c.is_alphabetic()
}

fn on_keyboard(c: char) -> bool {
    is_dotnet_letter(c) || c.is_ascii_digit() || sep(c) != '\0'
}

fn letter_runs(token: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in token.char_indices() {
        if is_dotnet_letter(c) {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            runs.push(&token[s..i]);
        }
    }
    if let Some(s) = start {
        runs.push(&token[s..]);
    }
    runs
}

fn group(token: &str, order: usize) -> usize {
    for c in token.chars() {
        if !on_keyboard(c) {
            return OFF_KEYBOARD;
        }
    }
    let runs = letter_runs(token);
    for r in &runs {
        if !typeable(r) {
            return OFF_KEYBOARD;
        }
    }
    let mut marked = false;
    let mut risk = false;
    for r in &runs {
        if has_marks(r) {
            marked = true;
            if canon(&engine_only(&keys_for(r, order))) != canon(r) {
                return ENGINE_OTHER;
            }
        } else if engine_only(r) != *r {
            risk = true;
        }
    }
    if marked {
        MARKED
    } else if risk {
        AT_RISK
    } else if !runs.is_empty() {
        SAFE
    } else {
        NO_LETTERS
    }
}

fn apply_edit(text: &mut Vec<char>, e: Option<Edit>, broken: &mut bool) {
    if let Some(ed) = e {
        if ed.backspaces > text.len() {
            *broken = true;
            text.clear();
        } else {
            text.truncate(text.len() - ed.backspaces);
        }
        text.extend(ed.text.chars());
    }
}

fn type_line(line: &str, model: &Arc<LangModel>, order: usize, detect: bool) -> (String, bool) {
    let mut c = Composer::new();
    c.model = Some(model.clone());
    c.shortcuts_enabled = false;
    c.auto_detect = detect;

    let mut text: Vec<char> = Vec::with_capacity(line.len() + 8);
    let mut broken = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if is_dotnet_letter(ch) {
            let mut j = i;
            while j < chars.len() && is_dotnet_letter(chars[j]) {
                j += 1;
            }
            let run: String = chars[i..j].iter().collect();
            if !typeable(&run) {
                c.reset();
                text.extend(chars[i..j].iter().copied());
            } else {
                for k in keys_for(&run, order).chars() {
                    let e = c.letter(k);
                    if e.is_some() {
                        apply_edit(&mut text, e, &mut broken);
                    } else {
                        text.push(k);
                    }
                }
            }
            i = j;
            continue;
        }
        if ch.is_ascii_digit() {
            let e = c.letter(ch);
            if e.is_some() {
                apply_edit(&mut text, e, &mut broken);
            } else {
                text.push(ch);
            }
        } else {
            let s = sep(ch);
            if s == '\0' {
                c.reset();
            } else {
                let e = c.word_end(s);
                if e.is_some() {
                    apply_edit(&mut text, e, &mut broken);
                }
            }
            text.push(ch);
        }
        i += 1;
    }
    let end = c.word_end('\n');
    if end.is_some() {
        apply_edit(&mut text, end, &mut broken);
    }
    (text.into_iter().collect(), broken)
}

fn tokens_equal(want: &str, have: &str) -> bool {
    want == have || canon(want) == canon(have)
}

fn run_m1(path: &Path, model: &Arc<LangModel>) {
    let content = fs::read_to_string(path).expect("read tuning.tsv");
    let kinds = ["vi", "vi+en", "en", "en+vi"];
    let mut kind_lines = [0usize; 4];
    let mut kind_words = [0usize; 4];
    let mut kind_wrong = [0usize; 4];
    let mut kind_ins_total = [0usize; 4];
    let mut kind_ins_wrong = [0usize; 4];
    let mut plain_wrong = [0usize; 4];

    let t0 = Instant::now();
    for line in content.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 4 {
            continue;
        }
        let k = kinds.iter().position(|&x| x == fields[1]).unwrap();
        let (span_start, span_count) = if fields[2] == "-" {
            (0usize, 0usize)
        } else {
            let (a, b) = fields[2].split_once(':').unwrap();
            (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())
        };
        let text = fields[3];
        let want: Vec<&str> = text.split(' ').collect();
        kind_lines[k] += 1;

        for order in 0..2 {
            let groups: Vec<Option<usize>> = want
                .iter()
                .map(|w| if w.is_empty() { None } else { Some(group(w, order)) })
                .collect();

            let (got_on, broken_on) = type_line(text, model, order, true);
            let have_on: Vec<&str> = got_on.split(' ').collect();
            let aligned_on = !broken_on && have_on.len() == want.len();

            let (got_off, broken_off) = type_line(text, model, order, false);
            let have_off: Vec<&str> = got_off.split(' ').collect();
            let aligned_off = !broken_off && have_off.len() == want.len();

            for i in 0..want.len() {
                let Some(gi) = groups[i] else { continue };
                if gi > NO_LETTERS {
                    continue;
                }
                kind_words[k] += 1;
                if !(aligned_on && tokens_equal(want[i], have_on[i])) {
                    kind_wrong[k] += 1;
                }
                if !(aligned_off && tokens_equal(want[i], have_off[i])) {
                    plain_wrong[k] += 1;
                }
            }
            if span_count > 0 {
                kind_ins_total[k] += 1;
                let ok = aligned_on
                    && (0..span_count).all(|j| tokens_equal(want[span_start + j], have_on[span_start + j]));
                if !ok {
                    kind_ins_wrong[k] += 1;
                }
            }
        }
    }
    let dt = t0.elapsed();
    println!("=== M1 tuning.tsv ({:.2}s) ===", dt.as_secs_f64());
    for k in 0..4 {
        let pct = 100.0 * (kind_wrong[k] as f64) / (kind_words[k] as f64);
        let ppct = 100.0 * (plain_wrong[k] as f64) / (kind_words[k] as f64);
        let ins = if kind_ins_total[k] > 0 {
            format!("{} / {}", kind_ins_wrong[k], kind_ins_total[k])
        } else {
            "-".to_string()
        };
        println!(
            "run-mixed | {} {} {} {} {:.3}% {:.3}% {}",
            kinds[k], kind_lines[k], kind_words[k], kind_wrong[k], pct, ppct, ins
        );
    }
    let tl: usize = kind_lines.iter().sum();
    let tw: usize = kind_words.iter().sum();
    let twr: usize = kind_wrong.iter().sum();
    let tpw: usize = plain_wrong.iter().sum();
    let tit: usize = kind_ins_total.iter().sum();
    let tiw: usize = kind_ins_wrong.iter().sum();
    println!(
        "run-mixed | all {} {} {} {:.3}% {:.3}% {} / {}",
        tl,
        tw,
        twr,
        100.0 * (twr as f64) / (tw as f64),
        100.0 * (tpw as f64) / (tw as f64),
        tiw,
        tit
    );
}

fn bench_word_end(model: &Arc<LangModel>) {
    let words = [
        "the", "em", "test", "tieengs", "vieetj", "hair", "hats", "khoong", "nguowif",
        "tool", "pass", "buns", "char", "windows", "ddi", "nhajc", "mix", "list",
    ];
    let mut c = Composer::new();
    c.model = Some(model.clone());
    c.shortcuts_enabled = false;

    // Warmup
    for _ in 0..1000 {
        for w in &words {
            for ch in w.chars() {
                let _ = c.letter(ch);
            }
            let _ = c.word_end(' ');
        }
        c.reset();
    }

    let iters = 20_000usize;
    let mut total_word_ends = 0usize;
    let mut total_ns = 0u128;
    for _ in 0..iters {
        for w in &words {
            for ch in w.chars() {
                let _ = c.letter(ch);
            }
            let t0 = Instant::now();
            let _ = std::hint::black_box(c.word_end(' '));
            total_ns += t0.elapsed().as_nanos();
            total_word_ends += 1;
        }
        c.reset();
    }
    println!(
        "=== Bench word_end === {} calls, avg {:.1} ns/word_end",
        total_word_ends,
        (total_ns as f64) / (total_word_ends as f64)
    );
}

fn csv_rows(s: &str) -> Vec<Vec<String>> {
    let mut chars = s.trim_start_matches('\u{feff}').chars().peekable();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut f = String::new();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' && chars.next_if_eq(&'"').is_some() {
                f.push('"');
            } else if c == '"' {
                quoted = false;
            } else {
                f.push(c);
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            row.push(std::mem::take(&mut f));
        } else if c == '\n' || c == '\r' {
            if c == '\r' {
                chars.next_if_eq(&'\n');
            }
            row.push(std::mem::take(&mut f));
            rows.push(std::mem::take(&mut row));
        } else {
            f.push(c);
        }
    }
    assert!(!quoted, "unterminated quoted CSV field");
    if !f.is_empty() || !row.is_empty() {
        row.push(f);
        rows.push(row);
    }
    rows
}

fn clean_line(s: &str) -> String {
    s.replace("\r\n", " ")
        .replace(['\n', '\r', '\t'], " ")
        .trim()
        .to_string()
}

fn score_public_lines(label: &str, lines: &[String], model: &Arc<LangModel>, order: usize) {
    let mut total_on = [0usize; 6];
    let mut wrong_on = [0usize; 6];
    let mut wrong_off = [0usize; 6];
    let mut lines_right_on = 0usize;
    let mut lines_right_off = 0usize;
    let mut unaligned = 0usize;
    for line in lines {
        let want: Vec<&str> = line.split(' ').collect();
        let (got_on, broken_on) = type_line(line, model, order, true);
        let (got_off, broken_off) = type_line(line, model, order, false);
        let have_on: Vec<&str> = got_on.split(' ').collect();
        let have_off: Vec<&str> = got_off.split(' ').collect();

        // Both modes need the same denominator. Report unusable lines
        // rather than counting errors from one mode against the other's total.
        if broken_on || broken_off || have_on.len() != want.len() || have_off.len() != want.len() {
            unaligned += 1;
            continue;
        }
        let (mut right_on, mut right_off) = (true, true);
        for (i, word) in want.iter().enumerate() {
            if word.is_empty() { continue; }
            let g = group(word, order);
            total_on[g] += 1;
            if !tokens_equal(word, have_on[i]) {
                wrong_on[g] += 1;
                if g != OFF_KEYBOARD { right_on = false; }
            }
            if !tokens_equal(word, have_off[i]) {
                wrong_off[g] += 1;
                if g != OFF_KEYBOARD { right_off = false; }
            }
        }
        lines_right_on += usize::from(right_on);
        lines_right_off += usize::from(right_off);
    }
    if unaligned > 0 {
        eprintln!("run-public-text ({label}) | {unaligned} broken or misaligned lines excluded from word totals");
    }
    let t: usize = total_on[..=NO_LETTERS].iter().sum();
    let a: usize = wrong_on[..=NO_LETTERS].iter().sum();
    let b: usize = wrong_off[..=NO_LETTERS].iter().sum();
    println!(
        "run-public-text ({}) | first four groups together {} {} {:.2}% {} {:.2}%",
        label,
        t,
        a,
        100.0 * (a as f64) / (t.max(1) as f64),
        b,
        100.0 * (b as f64) / (t.max(1) as f64)
    );
    println!(
        "run-public-text ({}) | comments: {}, with every word right: {} ({:.1}%), plain Telex: {} ({:.1}%)",
        label,
        lines.len(),
        lines_right_on,
        100.0 * (lines_right_on as f64) / (lines.len().max(1) as f64),
        lines_right_off,
        100.0 * (lines_right_off as f64) / (lines.len().max(1) as f64)
    );
}

fn bench_composer_apples_to_apples(root: &Path, model: &Arc<LangModel>) {
    let sent_path = root.join("eval").join("sentences.txt");
    let raw = fs::read_to_string(&sent_path).expect("read sentences.txt");
    let row_telex = ["a", "aw", "aa", "e", "ee", "i", "o", "oo", "ow", "u", "uw", "y"];
    let row_vni = ["a", "a8", "a6", "e", "e6", "i", "o", "o6", "o7", "u", "u7", "y"];
    let tone_telex = [' ', 's', 'f', 'r', 'x', 'j'];
    let tone_vni = [' ', '1', '2', '3', '4', '5'];

    let word_to_keys = |word: &str, vni: bool| -> String {
        let mut sb = String::new();
        let mut tone = 0usize;
        let rows = if vni { &row_vni } else { &row_telex };
        let tones = if vni { &tone_vni } else { &tone_telex };
        for c in word.chars() {
            if let Some((idx, up)) = vowel_index(c) {
                let k = rows[idx / 6];
                if up {
                    let mut chs = k.chars();
                    if let Some(f) = chs.next() {
                        sb.push(f.to_ascii_uppercase());
                        sb.push_str(chs.as_str());
                    }
                } else {
                    sb.push_str(k);
                }
                if idx % 6 != 0 {
                    tone = idx % 6;
                }
            } else if c == 'đ' {
                sb.push_str(if vni { "d9" } else { "dd" });
            } else if c == 'Đ' {
                sb.push_str(if vni { "D9" } else { "Dd" });
            } else {
                sb.push(c);
            }
        }
        if tone != 0 {
            sb.push(tones[tone]);
        }
        sb
    };

    #[derive(Clone, Copy)]
    struct Ev { kind: u8, ch: char }

    let build_sent = |vni: bool| -> Vec<Ev> {
        let mut list = Vec::with_capacity(32768);
        let mut rng: u64 = if vni { 102 } else { 101 };
        for raw_line in raw.lines() {
            let mut line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            if let Some(bar) = line.find('|') { line = line[bar + 1..].trim(); }
            let words: Vec<&str> = line.split_whitespace().collect();
            for (wi, w) in words.iter().enumerate() {
                for c in word_to_keys(w, vni).chars() {
                    if c.is_ascii_alphanumeric() {
                        list.push(Ev { kind: 0, ch: c });
                        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                        if (rng >> 33).is_multiple_of(35) {
                            list.push(Ev { kind: 0, ch: 'x' });
                            list.push(Ev { kind: 2, ch: '\0' });
                        }
                    }
                }
                list.push(Ev { kind: 1, ch: if wi + 1 == words.len() { '\n' } else { ' ' } });
            }
            list.push(Ev { kind: 4, ch: '\0' });
        }
        list
    };

    // Cold first key + first word_end before warmup
    let mut cold_c = Composer::new();
    cold_c.model = Some(model.clone());
    cold_c.shortcuts = Some(vietype::features::default_shortcuts());
    let t_fk = Instant::now();
    let _ = std::hint::black_box(cold_c.letter('t'));
    let cold_first_key_us = t_fk.elapsed().as_secs_f64() * 1e6;
    for ch in "ieengs".chars() { let _ = cold_c.letter(ch); }
    let t_fw = Instant::now();
    let _ = std::hint::black_box(cold_c.word_end(' '));
    let cold_first_we_us = t_fw.elapsed().as_secs_f64() * 1e6;

    let sent_telex = build_sent(false);
    let sent_vni = build_sent(true);

    // Calibrate Instant::now() overhead
    let mut sw_dummy = 0u128;
    for _ in 0..200_000 {
        let a = Instant::now();
        sw_dummy += std::hint::black_box(a.elapsed().as_nanos());
    }
    let sw_overhead_ns = (sw_dummy as f64) / 200_000.0;

    let mut c_telex = Composer::new();
    c_telex.model = Some(model.clone());
    c_telex.shortcuts = Some(vietype::features::default_shortcuts());
    c_telex.method = InputMethod::Telex;

    let mut c_vni = Composer::new();
    c_vni.model = Some(model.clone());
    c_vni.shortcuts = Some(vietype::features::default_shortcuts());
    c_vni.method = InputMethod::Vni;

    // Warmup
    for _ in 0..5 {
        for ev in &sent_telex {
            match ev.kind {
                0 => { let _ = c_telex.letter(ev.ch); }
                1 => { let _ = c_telex.word_end(ev.ch); }
                2 => { let _ = c_telex.backspace(); }
                _ => c_telex.reset(),
            }
        }
        for ev in &sent_vni {
            match ev.kind {
                0 => { let _ = c_vni.letter(ev.ch); }
                1 => { let _ = c_vni.word_end(ev.ch); }
                2 => { let _ = c_vni.backspace(); }
                _ => c_vni.reset(),
            }
        }
    }

    let measure = |c: &mut Composer, evs: &[Ev], reps: usize, samples: &mut Vec<u64>| {
        let (mut lt, mut lc, mut et, mut ec, mut bt, mut bc) = (0u128, 0u64, 0u128, 0u64, 0u128, 0u64);
        for _ in 0..reps {
            for ev in evs {
                match ev.kind {
                    0 => {
                        let t0 = Instant::now();
                        let _ = std::hint::black_box(c.letter(ev.ch));
                        let dt = t0.elapsed().as_nanos();
                        lt += dt; lc += 1;
                        samples.push(dt as u64);
                    }
                    1 => {
                        let t0 = Instant::now();
                        let _ = std::hint::black_box(c.word_end(ev.ch));
                        et += t0.elapsed().as_nanos(); ec += 1;
                    }
                    2 => {
                        let t0 = Instant::now();
                        let _ = std::hint::black_box(c.backspace());
                        bt += t0.elapsed().as_nanos(); bc += 1;
                    }
                    _ => c.reset(),
                }
            }
        }
        (lt, lc, et, ec, bt, bc)
    };

    println!(
        "RUST_COLD: coldFirstKeyUs={:.2} coldFirstWordEndUs={:.2} swOverheadNs={:.2}",
        cold_first_key_us, cold_first_we_us, sw_overhead_ns
    );
    for run in 1..=3 {
        let mut samples = Vec::with_capacity(200_000);
        let (lt1, lc1, et1, ec1, bt1, bc1) = measure(&mut c_telex, &sent_telex, 10, &mut samples);
        let (lt2, lc2, et2, ec2, bt2, bc2) = measure(&mut c_vni, &sent_vni, 10, &mut samples);
        samples.sort_unstable();
        let p99 = samples[(samples.len() * 99 / 100).min(samples.len() - 1)] as f64;
        let letter_ns = (((lt1 + lt2) as f64) / ((lc1 + lc2) as f64) - sw_overhead_ns).max(0.0);
        let telex_ns = ((lt1 as f64) / (lc1 as f64) - sw_overhead_ns).max(0.0);
        let vni_ns = ((lt2 as f64) / (lc2 as f64) - sw_overhead_ns).max(0.0);
        let p99_ns = (p99 - sw_overhead_ns).max(0.0);
        let we_ns = (((et1 + et2) as f64) / ((ec1 + ec2) as f64) - sw_overhead_ns).max(0.0);
        let bs_ns = (((bt1 + bt2) as f64) / ((bc1 + bc2) as f64) - sw_overhead_ns).max(0.0);
        println!(
            "RUST_RUN {}: letterKeyNs={:.1} (telex={:.1} vni={:.1}) letterP99Ns={:.1} wordEndNs={:.1} backspaceNs={:.1}",
            run, letter_ns, telex_ns, vni_ns, p99_ns, we_ns, bs_ns
        );
    }

    // 157 sentences accuracy check (same as eval/Eval.cs)
    let mut decisions = 0usize;
    let mut wrong = 0usize;
    let mut lines_count = 0usize;
    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        lines_count += 1;
        let (got, broken) = type_line(line, model, 0, true);
        let want_w: Vec<&str> = line.split_whitespace().collect();
        let got_w: Vec<&str> = got.split_whitespace().collect();
        let aligned = !broken && got_w.len() == want_w.len();
        for (i, w) in want_w.iter().enumerate() {
            let k = keys_for(w, 0);
            if engine_only(&k) != k {
                decisions += 1;
                if !aligned || !tokens_equal(w, got_w[i]) {
                    wrong += 1;
                }
            }
        }
    }
    println!(
        "RUST_EVAL_157: {} sentences, {} wrong of {} decisions ({:.1}%)",
        lines_count,
        wrong,
        decisions,
        100.0 * ((decisions - wrong) as f64) / (decisions.max(1) as f64)
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bench_only = args.iter().any(|a| a == "--bench");

    let t_load = Instant::now();
    let model = Arc::new(LangModel::from_resource().expect("load embedded tables"));
    println!("Table load time: {:.2} ms", t_load.elapsed().as_secs_f64() * 1000.0);

    // Support both the repository root and the Rust crate as working directories.
    let root = if Path::new("eval").is_dir() { Path::new(".") } else { Path::new("..") };
    if bench_only {
        bench_composer_apples_to_apples(root, &model);
        return;
    }
    let tuning = root.join("eval").join("m1").join("tuning.tsv");
    if tuning.exists() {
        run_m1(&tuning, &model);
    } else {
        eprintln!("M1 skipped, missing {}", tuning.display());
    }

    let vn_dir = root.join("scratch").join("public-text").join("vilexnorm");
    let files = [vn_dir.join("train.csv"), vn_dir.join("dev.csv"), vn_dir.join("test.csv")];
    if files.iter().all(|f| f.exists()) {
        let mut original = Vec::new();
        let mut normalized = Vec::new();
        for f in &files {
            let rows = csv_rows(&fs::read_to_string(f).expect("read csv"));
            let co = rows[0].iter().position(|c| c == "original").unwrap();
            let cn = rows[0].iter().position(|c| c == "normalized").unwrap();
            for r in &rows[1..] {
                if r.len() <= co.max(cn) { continue; }
                original.push(clean_line(&r[co]));
                normalized.push(clean_line(&r[cn]));
            }
        }
        score_public_lines("orig/end", &original, &model, 0);
        score_public_lines("orig/vowel", &original, &model, 1);
        score_public_lines("norm/end", &normalized, &model, 0);
        score_public_lines("norm/vowel", &normalized, &model, 1);
    }

    let sms_path = root.join("scratch").join("public-text").join("sms").join("SMSSpamCollection.txt");
    if sms_path.exists() {
        let content = fs::read_to_string(&sms_path).expect("read sms");
        let sms: Vec<String> = content
            .lines()
            .filter_map(|l| l.strip_prefix("ham\t"))
            .map(clean_line)
            .collect();
        score_public_lines("sms", &sms, &model, 0);
    }

    bench_word_end(&model);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_public_text_and_non_ascii_headers() {
        let rows = csv_rows("\u{feff}original,normalized\r\n\"a,\"\"b\"\"\",\"được\nrồi\"\r\nko,không");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], ["original", "normalized"]);
        assert_eq!(rows[1], ["a,\"b\"", "được\nrồi"]);
        assert_eq!(rows[2], ["ko", "không"]);
    }

    #[test]
    fn vowel_positions_match_the_reference_alphabets() {
        for (alphabet, upper) in [(LOWER_STR, false), (UPPER_STR, true)] {
            for (index, vowel) in alphabet.chars().enumerate() {
                assert_eq!(vowel_index(vowel), Some((index, upper)));
            }
        }
    }
}
