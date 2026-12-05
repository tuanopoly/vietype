"""Downloads the raw M1 source files into scratch\\m1\\raw\\.

Skips files already present. Copies scratch\\wiktionary\\kaikki-vietnamese.jsonl
instead of downloading Wiktionary again when that file exists. Sentences
downloaded here are split by eval\\m1_split.py during eval\\m1_build.py.
"""

import email.utils
import hashlib
import os
import shutil
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RAW_DIR = ROOT / "scratch" / "m1" / "raw"
TMP_DIR = ROOT / "scratch" / "m1"
WIKTIONARY_LOCAL = ROOT / "scratch" / "wiktionary" / "kaikki-vietnamese.jsonl"

SOURCES = [
    (
        "vie_sentences_detailed.tsv.bz2",
        "https://downloads.tatoeba.org/exports/per_language/vie/vie_sentences_detailed.tsv.bz2",
    ),
    (
        "eng_sentences_detailed.tsv.bz2",
        "https://downloads.tatoeba.org/exports/per_language/eng/eng_sentences_detailed.tsv.bz2",
    ),
    (
        "kaikki.org-dictionary-Vietnamese.jsonl",
        "https://kaikki.org/dictionary/Vietnamese/kaikki.org-dictionary-Vietnamese.jsonl",
    ),
]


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


def download(url: str, dest: Path) -> str:
    req = urllib.request.Request(url, headers={"User-Agent": "vietype-eval"})
    tmp = TMP_DIR / (dest.name + ".part")
    last_modified = ""
    try:
        with urllib.request.urlopen(req) as resp:
            last_modified = resp.headers.get("Last-Modified", "") or ""
            with open(tmp, "wb") as out:
                shutil.copyfileobj(resp, out, length=1024 * 1024)
        if last_modified:
            try:
                ts = email.utils.parsedate_to_datetime(last_modified).timestamp()
                os.utime(tmp, (ts, ts))
            except (TypeError, ValueError):
                pass
        os.replace(tmp, dest)
    except Exception:
        if tmp.exists():
            tmp.unlink()
        raise
    return last_modified or format_mtime(dest)


def main() -> None:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    RAW_DIR.mkdir(parents=True, exist_ok=True)
    for name, url in SOURCES:
        dest = RAW_DIR / name
        last_modified = ""
        if dest.exists():
            last_modified = format_mtime(dest)
        elif name == "kaikki.org-dictionary-Vietnamese.jsonl" and WIKTIONARY_LOCAL.exists():
            shutil.copy2(WIKTIONARY_LOCAL, dest)
            last_modified = format_mtime(dest)
        else:
            last_modified = download(url, dest)
        size = dest.stat().st_size
        digest = sha256_file(dest)
        print(f"{name}\t{size}\t{digest}\t{last_modified}")


if __name__ == "__main__":
    main()
