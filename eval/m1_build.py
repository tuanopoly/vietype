"""Builds eval\\m1\\ data files from scratch\\m1\\raw\\ and data\\ frequency tables.

Deterministic: no probabilistic generator; all choices sort by SHA-256 rank.
"""

import bz2
import collections
import email.utils
import gzip
import hashlib
import heapq
import json
import re
import sys
import unicodedata
from pathlib import Path

EVAL_DIR = Path(__file__).resolve().parent
if str(EVAL_DIR) not in sys.path:
    sys.path.insert(0, str(EVAL_DIR))

import m1_split  # noqa: E402

ROOT = EVAL_DIR.parent
RAW_DIR = ROOT / "scratch" / "m1" / "raw"
DATA_DIR = ROOT / "data"
OUT_DIR = EVAL_DIR / "m1"

SET_NAME = "m1-v1"
SEED = "vietype-m1-v1"
MAX_DIR_BYTES = 3_000_000

RAW_FILES = [
    "vie_sentences_detailed.tsv.bz2",
    "eng_sentences_detailed.tsv.bz2",
    "kaikki.org-dictionary-Vietnamese.jsonl",
]

SCORES_HEADER = (
    "set\tversion\tdate\tcommit\tdata\twords\twrong\tpct\t"
    "vi\tvi+en\ten\ten+vi\tinserted\tinserted_unseen\tnot_aligned\tnote\n"
)

ALLOWED_CHARS = m1_split.ALLOWED_CHARS
ALNUM_CHARS = m1_split.ALNUM_CHARS
LOWER_LETTERS = m1_split.LOWER_LETTERS
UPPER_LETTERS = m1_split.UPPER_LETTERS
KEY_TRANS = str.maketrans(
    m1_split.ASCII_UPPER + m1_split.VI_UPPER + m1_split.PUNCT,
    m1_split.ASCII_LOWER + m1_split.VI_LOWER + (" " * len(m1_split.PUNCT)),
)

RE_PARENS = re.compile(r"\([^)]*\)")
RE_SPLIT_GLOSS = re.compile(r"[,;]")


def rank(x: str) -> str:
    return hashlib.sha256((SEED + "|" + x).encode("utf-8")).hexdigest()


def is_locked_only_word(w: str) -> bool:
    return hashlib.sha256(("word:" + w).encode("utf-8")).digest()[0] < 64


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            chunk = f.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def format_mtime(path: Path) -> str:
    return email.utils.formatdate(path.stat().st_mtime, usegmt=True)


def split_token(tok: str) -> tuple[str, str, str]:
    a = 0
    b = len(tok)
    while a < b and tok[a] not in ALNUM_CHARS:
        a += 1
    while b > a and tok[b - 1] not in ALNUM_CHARS:
        b -= 1
    return tok[:a], tok[a:b], tok[b:]


def load_sentences(path: Path) -> tuple[list[tuple[int, str, str]], list[tuple[int, str, str]], dict[str, int]]:
    """Filters Tatoeba bz2 TSV and splits into (tuning, locked) lists of (id, h, text)."""
    best_by_key: dict[str, tuple[int, str]] = {}
    stats = {"rows_in": 0, "dropped_charset": 0, "kept": 0}
    allowed_issuperset = ALLOWED_CHARS.issuperset

    with bz2.open(path, "rt", encoding="utf-8", errors="strict") as f:
        for line in f:
            stats["rows_in"] += 1
            cols = line.rstrip("\r\n").split("\t")
            if len(cols) < 3:
                continue
            sent_id = int(cols[0])
            text = cols[2]
            if not text.isascii():
                text = unicodedata.normalize("NFC", text)
            text = text.strip()
            if "\u2019" in text or "\u201c" in text or "\u201d" in text:
                text = text.replace("\u2019", "'").replace("\u201c", '"').replace("\u201d", '"')
            if not allowed_issuperset(text):
                stats["dropped_charset"] += 1
                continue
            if "  " in text:
                continue
            n_words = text.count(" ") + 1 if text else 0
            if n_words < 3 or n_words > 25:
                continue
            k = " ".join(text.translate(KEY_TRANS).split())
            if not k:
                continue
            prev = best_by_key.get(k)
            if prev is None or sent_id < prev[0]:
                best_by_key[k] = (sent_id, text)

    tuning: list[tuple[int, str, str]] = []
    locked: list[tuple[int, str, str]] = []
    for k, (sent_id, text) in best_by_key.items():
        digest = m1_split.key_sha256_bytes(k)
        h = f"{digest[:6].hex()}:{sent_id}"
        item = (sent_id, h, text)
        if (digest[0] & 1) == 1:
            locked.append(item)
        else:
            tuning.append(item)

    stats["kept"] = len(best_by_key)
    return tuning, locked, stats


def load_glossary(wikt_path: Path, always_path: Path) -> tuple[list[tuple[str, str]], set[str], int, dict[str, float]]:
    """Builds sorted (en, vi_phrase) glossary pairs and the set of all Wiktionary words."""
    en_freq: dict[str, float] = {}
    with open(DATA_DIR / "en-freq.tsv", encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\r\n").split("\t")
            if len(parts) >= 2:
                en_freq[parts[0]] = float(parts[1])

    vi_freq: set[str] = set()
    with open(DATA_DIR / "vi-freq.tsv", encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\r\n").split("\t")
            if parts and parts[0]:
                vi_freq.add(parts[0])

    always: set[str] = set()
    if always_path.exists():
        with open(always_path, encoding="utf-8") as f:
            for line in f:
                w = line.strip().lower()
                if w:
                    always.add(w)

    pairs: set[tuple[str, str]] = set()
    all_wikt_words: set[str] = set()
    max_wikt_len = 0

    with open(wikt_path, encoding="utf-8") as f:
        for line in f:
            d = json.loads(line)
            raw_word = d.get("word", "")
            if not raw_word:
                continue
            if not raw_word.isascii():
                raw_word = unicodedata.normalize("NFC", raw_word)
            raw_word = raw_word.strip()
            if not raw_word:
                continue

            low_tokens = raw_word.lower().split()
            if low_tokens:
                if len(low_tokens) >= 2:
                    all_wikt_words.add(" ".join(low_tokens))
                    if len(low_tokens) > max_wikt_len:
                        max_wikt_len = len(low_tokens)

            if d.get("pos") not in ("noun", "verb", "adj"):
                continue

            syls = m1_split.to_lower(raw_word).split()
            if not (2 <= len(syls) <= 4):
                continue
            if not all(all(c in LOWER_LETTERS for c in s) for s in syls):
                continue

            phrase = " ".join(syls)
            for sense in d.get("senses") or ():
                glosses = sense.get("glosses")
                if not glosses:
                    continue
                g = glosses[0].lower()
                g = RE_PARENS.sub("", g)
                for part in RE_SPLIT_GLOSS.split(g):
                    part = part.strip()
                    for prefix in ("to ", "a ", "an ", "the "):
                        if part.startswith(prefix):
                            part = part[len(prefix):].strip()
                            break
                    if part.endswith("."):
                        part = part[:-1].strip()
                    if len(part) >= 3 and part.isascii() and part.isalpha():
                        if part in always or (en_freq.get(part, 0.0) >= 3.5 and part in vi_freq):
                            pairs.add((part, phrase))

    return sorted(pairs), all_wikt_words, max_wikt_len, en_freq


def build_vi_en(
    sents: list[tuple[int, str, str]],
    vi_to_en: dict[str, list[str]],
    all_wikt_words: set[str],
    max_wikt_len: int,
    locked_half: bool,
) -> tuple[list[tuple[str, str, str, str]], set[int], int]:
    """Builds up to 3,000 vi+en rows for one half. Returns (rows, used_ids, possible_count)."""
    by_id: dict[int, tuple[str, list[str], list[tuple[str, str, str]]]] = {}
    cands_by_word: dict[str, list[tuple[int, int, int]]] = collections.defaultdict(list)

    for sent_id, h, text in sents:
        tokens = text.split(" ")
        n_tok = len(tokens)
        if n_tok < 4 or n_tok > 20:
            continue
        parts = [split_token(t) for t in tokens]
        cores_low = [m1_split.to_lower(p[1]) for p in parts]
        pure_alnum = [bool(p[1]) and all(c in ALNUM_CHARS for c in p[1]) for p in parts]
        sent_added = False

        for i in range(n_tok - 1):
            if not pure_alnum[i] or parts[i][2]:
                continue
            for length in (2, 3, 4):
                end = i + length
                if end > n_tok:
                    break
                last = end - 1
                if not pure_alnum[last] or parts[last][0]:
                    break
                phrase = " ".join(cores_low[i:end])
                en_words = vi_to_en.get(phrase)
                if en_words:
                    covered = False
                    a_min = max(0, end - max_wikt_len)
                    for a in range(a_min, i + 1):
                        b_max = min(n_tok, a + max_wikt_len)
                        for b in range(end, b_max + 1):
                            if b - a > length:
                                if " ".join(cores_low[a:b]) in all_wikt_words:
                                    covered = True
                                    break
                        if covered:
                            break
                    if not covered:
                        for en_word in en_words:
                            if not locked_half and is_locked_only_word(en_word):
                                continue
                            cands_by_word[en_word].append((sent_id, i, length))
                            sent_added = True
                if parts[last][2]:
                    break

        if sent_added:
            by_id[sent_id] = (h, tokens, parts)

    ordered_words = sorted(cands_by_word.keys(), key=lambda w: (len(cands_by_word[w]), w))
    used_in_step6: set[int] = set()
    selected: list[tuple[str, int, int, int, str]] = []

    for w in ordered_words:
        ranked = sorted(
            ((rank(f"{sid}|{idx}|{w}"), sid, idx, length) for sid, idx, length in cands_by_word[w])
        )
        taken = 0
        for r, sid, idx, length in ranked:
            if sid in used_in_step6:
                continue
            used_in_step6.add(sid)
            selected.append((r, sid, idx, length, w))
            taken += 1
            if taken == 12:
                break

    possible_count = len(selected)
    selected.sort(key=lambda x: x[0])
    kept = selected[:3000]

    rows: list[tuple[str, str, str, str]] = []
    used_ids: set[int] = set()
    for _, sid, idx, length, w in kept:
        used_ids.add(sid)
        h, tokens, parts = by_id[sid]
        prefix_first = parts[idx][0]
        core_first = parts[idx][1]
        suffix_last = parts[idx + length - 1][2]
        rep = m1_split.capitalize_first(w) if core_first[0] in UPPER_LETTERS else w
        new_tokens = tokens[:idx] + [prefix_first + rep + suffix_last] + tokens[idx + length:]
        rows.append((h, "vi+en", f"{idx}:1", " ".join(new_tokens)))

    return rows, used_ids, possible_count


def build_en_vi(
    sents: list[tuple[int, str, str]],
    en_to_vi: dict[str, list[str]],
    en_freq: dict[str, float],
    locked_half: bool,
) -> tuple[list[tuple[str, str, str, str]], set[int], int]:
    """Builds up to 2,000 en+vi rows for one half. Returns (rows, used_ids, possible_count)."""
    eligible = []
    for sent_id, h, text in sents:
        n_words = text.count(" ") + 1
        if 4 <= n_words <= 20:
            eligible.append((rank(str(sent_id)), sent_id, h, text))
    pool = heapq.nsmallest(60000, eligible, key=lambda x: x[0])

    by_id: dict[int, tuple[str, list[str], list[tuple[str, str, str]]]] = {}
    cands_by_phrase: dict[str, list[tuple[int, int, str]]] = collections.defaultdict(list)

    for _, sent_id, h, text in pool:
        tokens = text.split(" ")
        parts = [split_token(t) for t in tokens]
        sent_added = False
        for idx, (_, core, _) in enumerate(parts):
            if not core:
                continue
            core_low = m1_split.to_lower(core)
            if en_freq.get(core_low, 0.0) >= 6.0:
                continue
            phrases = en_to_vi.get(core_low)
            if not phrases:
                continue
            for phrase in phrases:
                if not locked_half and is_locked_only_word(phrase):
                    continue
                cands_by_phrase[phrase].append((sent_id, idx, core_low))
                sent_added = True
        if sent_added:
            by_id[sent_id] = (h, tokens, parts)

    ordered_phrases = sorted(cands_by_phrase.keys(), key=lambda p: (len(cands_by_phrase[p]), p))
    used_in_step4: set[int] = set()
    en_word_taken: collections.Counter = collections.Counter()
    selected: list[tuple[str, int, int, str]] = []

    for phrase in ordered_phrases:
        ranked = sorted(
            ((rank(f"{sid}|{idx}|{phrase}"), sid, idx, en_w) for sid, idx, en_w in cands_by_phrase[phrase])
        )
        taken = 0
        for r, sid, idx, en_w in ranked:
            if sid in used_in_step4 or en_word_taken[en_w] >= 12:
                continue
            used_in_step4.add(sid)
            en_word_taken[en_w] += 1
            selected.append((r, sid, idx, phrase))
            taken += 1
            if taken == 12:
                break

    possible_count = len(selected)
    selected.sort(key=lambda x: x[0])
    kept = selected[:2000]

    rows: list[tuple[str, str, str, str]] = []
    used_ids: set[int] = set()
    for _, sid, idx, phrase in kept:
        used_ids.add(sid)
        h, tokens, parts = by_id[sid]
        prefix, core, suffix = parts[idx]
        rep_phrase = m1_split.capitalize_first(phrase) if core[0] in UPPER_LETTERS else phrase
        phrase_words = rep_phrase.split(" ")
        inserted = [prefix + phrase_words[0]] + phrase_words[1:-1] + [phrase_words[-1] + suffix]
        new_tokens = tokens[:idx] + inserted + tokens[idx + 1:]
        rows.append((h, "en+vi", f"{idx}:{len(phrase_words)}", " ".join(new_tokens)))

    return rows, used_ids, possible_count


def build_pure_en(
    sents: list[tuple[int, str, str]],
    used_ids: set[int],
) -> list[tuple[str, str, str, str]]:
    candidates = ((rank(str(sent_id)), h, text) for sent_id, h, text in sents if sent_id not in used_ids)
    kept = heapq.nsmallest(6000, candidates, key=lambda x: x[0])
    return [(h, "en", "-", text) for _, h, text in kept]


def verify_and_count(
    tuning_path: Path,
    locked_path: Path,
) -> tuple[collections.Counter, collections.Counter]:
    seen_h: set[str] = set()
    tuning_counts: collections.Counter = collections.Counter()
    locked_counts: collections.Counter = collections.Counter()

    def check_stream(lines, expect_locked: bool, counts: collections.Counter, label: str) -> None:
        prev_h = ""
        for lineno, line in enumerate(lines, 1):
            if not line.endswith("\n"):
                raise SystemExit(f"FAIL {label}:{lineno}: missing trailing LF")
            raw = line[:-1]
            if "\r" in raw:
                raise SystemExit(f"FAIL {label}:{lineno}: CR in line")
            fields = raw.split("\t")
            if len(fields) != 4:
                raise SystemExit(f"FAIL {label}:{lineno}: expected 4 fields, got {len(fields)}")
            h, kind, span, text = fields
            if h < prev_h:
                raise SystemExit(f"FAIL {label}:{lineno}: rows not sorted by h")
            prev_h = h
            if h in seen_h:
                raise SystemExit(f"FAIL {label}:{lineno}: duplicate h {h}")
            seen_h.add(h)
            if ":" not in h:
                raise SystemExit(f"FAIL {label}:{lineno}: malformed h")
            hex12, sid_str = h.split(":", 1)
            if len(hex12) != 12 or not sid_str.isdigit():
                raise SystemExit(f"FAIL {label}:{lineno}: malformed h")
            first_byte = int(hex12[:2], 16)
            is_odd = (first_byte & 1) == 1
            if is_odd != expect_locked:
                raise SystemExit(f"FAIL {label}:{lineno}: wrong half bucket {first_byte}")
            if kind not in ("vi", "vi+en", "en", "en+vi"):
                raise SystemExit(f"FAIL {label}:{lineno}: invalid kind {kind}")
            if kind in ("vi", "en"):
                if span != "-":
                    raise SystemExit(f"FAIL {label}:{lineno}: pure row has span {span}")
                recomputed = m1_split.key_sha256_bytes(m1_split.key(text))[:6].hex()
                if recomputed != hex12:
                    raise SystemExit(f"FAIL {label}:{lineno}: hash mismatch for pure row")
            else:
                if ":" not in span:
                    raise SystemExit(f"FAIL {label}:{lineno}: invalid span {span}")
                s_start, s_count = (int(x) for x in span.split(":", 1))
                tokens = text.split(" ")
                if s_start < 0 or s_count <= 0 or s_start + s_count > len(tokens):
                    raise SystemExit(f"FAIL {label}:{lineno}: span out of range")
                if not expect_locked:
                    span_cores = [m1_split.to_lower(split_token(t)[1]) for t in tokens[s_start:s_start + s_count]]
                    span_word = " ".join(span_cores)
                    if is_locked_only_word(span_word):
                        raise SystemExit(f"FAIL {label}:{lineno}: locked-only word in tuning span")
            counts[kind] += 1

    with open(tuning_path, encoding="utf-8", newline="") as f:
        check_stream(f, expect_locked=False, counts=tuning_counts, label="tuning.tsv")
    with gzip.open(locked_path, "rt", encoding="utf-8", newline="") as f:
        check_stream(f, expect_locked=True, counts=locked_counts, label="locked.tsv.gz")

    for name, c in (("tuning", tuning_counts), ("locked", locked_counts)):
        if c["vi+en"] != 3000 or c["en"] != 6000 or c["en+vi"] != 2000:
            raise SystemExit(f"FAIL {name} counts unexpected: {dict(c)}")

    return tuning_counts, locked_counts


def main() -> None:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")

    for fname in RAW_FILES:
        p = RAW_DIR / fname
        if not p.exists():
            raise SystemExit(f"Missing raw file: {p}. Run eval\\m1_fetch.py first.")

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    always_path = OUT_DIR / "always.txt"
    if not always_path.exists():
        raise SystemExit(f"Missing {always_path}")

    glossary_pairs, all_wikt_words, max_wikt_len, en_freq = load_glossary(
        RAW_DIR / "kaikki.org-dictionary-Vietnamese.jsonl",
        always_path,
    )
    vi_to_en: dict[str, list[str]] = collections.defaultdict(list)
    en_to_vi: dict[str, list[str]] = collections.defaultdict(list)
    for en_w, vi_p in glossary_pairs:
        vi_to_en[vi_p].append(en_w)
        en_to_vi[en_w].append(vi_p)

    glossary_path = OUT_DIR / "glossary.tsv"
    with open(glossary_path, "w", encoding="utf-8", newline="\n") as f:
        for en_w, vi_p in glossary_pairs:
            f.write(f"{en_w}\t{vi_p}\n")

    print(
        f"glossary: {len(glossary_pairs)} pairs, "
        f"{len(en_to_vi)} en words, {len(vi_to_en)} vi phrases"
    )

    vi_tuning, vi_locked, vi_stats = load_sentences(RAW_DIR / "vie_sentences_detailed.tsv.bz2")
    print(
        f"vie: {vi_stats['rows_in']} in, {vi_stats['dropped_charset']} dropped by charset, "
        f"{vi_stats['kept']} kept ({len(vi_tuning)} tuning, {len(vi_locked)} locked)"
    )

    en_tuning, en_locked, en_stats = load_sentences(RAW_DIR / "eng_sentences_detailed.tsv.bz2")
    print(
        f"eng: {en_stats['rows_in']} in, {en_stats['dropped_charset']} dropped by charset, "
        f"{en_stats['kept']} kept ({len(en_tuning)} tuning, {len(en_locked)} locked)"
    )

    t_vien, t_vi_used, t_vien_poss = build_vi_en(vi_tuning, vi_to_en, all_wikt_words, max_wikt_len, False)
    l_vien, l_vi_used, l_vien_poss = build_vi_en(vi_locked, vi_to_en, all_wikt_words, max_wikt_len, True)
    print(f"vi+en possible: {t_vien_poss} tuning, {l_vien_poss} locked")

    t_envi, t_en_used, t_envi_poss = build_en_vi(en_tuning, en_to_vi, en_freq, False)
    l_envi, l_en_used, l_envi_poss = build_en_vi(en_locked, en_to_vi, en_freq, True)
    print(f"en+vi possible: {t_envi_poss} tuning, {l_envi_poss} locked")

    t_vi = [(h, "vi", "-", text) for sid, h, text in vi_tuning if sid not in t_vi_used]
    l_vi = [(h, "vi", "-", text) for sid, h, text in vi_locked if sid not in l_vi_used]

    t_en = build_pure_en(en_tuning, t_en_used)
    l_en = build_pure_en(en_locked, l_en_used)

    tuning_rows = sorted(t_vi + t_vien + t_en + t_envi, key=lambda r: r[0])
    locked_rows = sorted(l_vi + l_vien + l_en + l_envi, key=lambda r: r[0])

    tuning_path = OUT_DIR / "tuning.tsv"
    with open(tuning_path, "w", encoding="utf-8", newline="\n") as f:
        for h, kind, span, text in tuning_rows:
            f.write(f"{h}\t{kind}\t{span}\t{text}\n")

    locked_path = OUT_DIR / "locked.tsv.gz"
    with open(locked_path, "wb") as raw_out:
        with gzip.GzipFile(filename="locked.tsv", mode="wb", compresslevel=9, fileobj=raw_out, mtime=0) as gz:
            for h, kind, span, text in locked_rows:
                gz.write(f"{h}\t{kind}\t{span}\t{text}\n".encode("utf-8"))

    gitattr_path = OUT_DIR / ".gitattributes"
    with open(gitattr_path, "w", encoding="utf-8", newline="\n") as f:
        f.write("* -text\n")

    scores_path = OUT_DIR / "scores.tsv"
    if not scores_path.exists():
        with open(scores_path, "w", encoding="utf-8", newline="\n") as f:
            f.write(SCORES_HEADER)

    tuning_counts, locked_counts = verify_and_count(tuning_path, locked_path)

    manifest_lines = [
        f"set: {SET_NAME}",
        f"seed: {SEED}",
        "",
        "raw:",
    ]
    for fname in RAW_FILES:
        p = RAW_DIR / fname
        manifest_lines.append(f"{fname}\t{p.stat().st_size}\t{sha256_file(p)}\t{format_mtime(p)}")

    manifest_lines.append("")
    manifest_lines.append("counts:")
    for half_name, c in (("tuning", tuning_counts), ("locked", locked_counts)):
        total = 0
        for kind in ("vi", "vi+en", "en", "en+vi"):
            n = c[kind]
            total += n
            manifest_lines.append(f"{half_name}\t{kind}\t{n}")
        manifest_lines.append(f"{half_name}\tall\t{total}")

    manifest_lines.append("")
    manifest_lines.append("outputs:")
    for out_name in ("tuning.tsv", "locked.tsv.gz", "glossary.tsv"):
        p = OUT_DIR / out_name
        manifest_lines.append(f"{out_name}\t{p.stat().st_size}\t{sha256_file(p)}")

    manifest_path = OUT_DIR / "MANIFEST.txt"
    with open(manifest_path, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(manifest_lines) + "\n")

    total_bytes = sum(p.stat().st_size for p in OUT_DIR.iterdir() if p.is_file())
    if total_bytes >= MAX_DIR_BYTES:
        raise SystemExit(f"FAIL eval\\m1\\ size {total_bytes} bytes exceeds 3 MB limit ({MAX_DIR_BYTES})")

    print(f"build ok: eval\\m1\\ total {total_bytes:,} bytes ({total_bytes / (1024 * 1024):.2f} MiB)")
    for half_name, c in (("tuning", tuning_counts), ("locked", locked_counts)):
        total = sum(c.values())
        print(
            f"  {half_name}: vi={c['vi']} vi+en={c['vi+en']} "
            f"en={c['en']} en+vi={c['en+vi']} all={total}"
        )


if __name__ == "__main__":
    main()
