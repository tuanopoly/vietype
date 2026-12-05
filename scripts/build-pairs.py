"""Writes data/vi-pairs.tsv: every pair of syllables that stand next to each other inside a
Vietnamese word or phrase of English Wiktionary ("bún chả" gives "bún<TAB>chả"; "cà phê sữa"
gives "cà<TAB>phê" and "phê<TAB>sữa"). The app uses the pairs to keep a Vietnamese phrase
together inside an English line.

Source: the Vietnamese extract of English Wiktionary from kaikki.org (wiktextract),
https://kaikki.org/dictionary/Vietnamese/kaikki.org-dictionary-Vietnamese.jsonl
Wiktionary text is CC BY-SA 4.0. The download is 83 MB and is not kept in the repo.
Run with: python scripts\build-pairs.py <path to the .jsonl>
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
pairs = set()
entries = 0
for line in open(sys.argv[1], encoding="utf-8"):
    word = json.loads(line).get("word", "")
    syllables = word.lower().split()
    if len(syllables) < 2 or not all(s.isalpha() for s in syllables):
        continue
    entries += 1
    pairs.update(zip(syllables, syllables[1:]))
out = ROOT / "data" / "vi-pairs.tsv"
out.write_text("".join(f"{a}\t{b}\n" for a, b in sorted(pairs)), encoding="utf-8")
print(f"{out.name}: {len(pairs)} pairs from {entries} entries")
