"""Writes word frequency tables from the wordfreq package (data CC BY-SA 4.0).

data/en-freq.tsv  the 100,000 most common English words, "word<TAB>zipf"
data/vi-freq.tsv  every Vietnamese token wordfreq lists, "token<TAB>zipf"

Zipf is log10 of frequency per billion words: 7 is "the", 3 is about once per million.
Run with: .venv\\Scripts\\python.exe scripts\\build-freq.py
"""
from pathlib import Path

import wordfreq

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "data"
OUT.mkdir(exist_ok=True)


def write(lang: str, n: int, path: Path) -> None:
    rows = []
    for w in wordfreq.top_n_list(lang, n):
        if not w.isalpha():
            continue
        rows.append(f"{w}\t{wordfreq.zipf_frequency(w, lang):.2f}")
    path.write_text("\n".join(rows) + "\n", encoding="utf-8")
    print(f"{path.name}: {len(rows)} entries")


write("en", 100_000, OUT / "en-freq.tsv")
write("vi", 100_000, OUT / "vi-freq.tsv")
