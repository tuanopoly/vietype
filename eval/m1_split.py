"""Deterministic train/tuning vs locked split for M1.

Any script that reads Tatoeba text to build tables (e.g. W1) must import this
module and drop every sentence where is_locked(text) is True.
"""

import hashlib
import unicodedata

ENGINE_LOWER = (
    "aáàảãạ" "ăắằẳẵặ" "âấầẩẫậ" "eéèẻẽẹ" "êếềểễệ" "iíìỉĩị"
    "oóòỏõọ" "ôốồổỗộ" "ơớờởỡợ" "uúùủũụ" "ưứừửữự" "yýỳỷỹỵ"
)
ENGINE_UPPER = (
    "AÁÀẢÃẠ" "ĂẮẰẲẴẶ" "ÂẤẦẨẪẬ" "EÉÈẺẼẸ" "ÊẾỀỂỄỆ" "IÍÌỈĨỊ"
    "OÓÒỎÕỌ" "ÔỐỒỔỖỘ" "ƠỚỜỞỠỢ" "UÚÙỦŨỤ" "ƯỨỪỬỮỰ" "YÝỲỶỸỴ"
)

VI_LOWER = ENGINE_LOWER + "đ"
VI_UPPER = ENGINE_UPPER + "Đ"
ASCII_LOWER = "abcdefghijklmnopqrstuvwxyz"
ASCII_UPPER = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
DIGITS = "0123456789"
PUNCT = ".,;:?!'\"-()"

LOWER_LETTERS = frozenset(ASCII_LOWER + VI_LOWER)
UPPER_LETTERS = frozenset(ASCII_UPPER + VI_UPPER)
ALL_LETTERS = LOWER_LETTERS | UPPER_LETTERS
ALNUM_CHARS = ALL_LETTERS | frozenset(DIGITS)
ALLOWED_CHARS = ALNUM_CHARS | frozenset(" " + PUNCT)
KEY_CHARS = frozenset(ASCII_LOWER + DIGITS + VI_LOWER)

UPPER_TO_LOWER = dict(zip(ASCII_UPPER + VI_UPPER, ASCII_LOWER + VI_LOWER))
LOWER_TO_UPPER = dict(zip(ASCII_LOWER + VI_LOWER, ASCII_UPPER + VI_UPPER))


def to_lower(text: str) -> str:
    return "".join(UPPER_TO_LOWER.get(c, c) for c in text)


def capitalize_first(text: str) -> str:
    if not text:
        return text
    return LOWER_TO_UPPER.get(text[0], text[0]) + text[1:]


def key(text: str) -> str:
    s = unicodedata.normalize("NFC", text)
    chars = []
    for c in s:
        lc = UPPER_TO_LOWER.get(c, c)
        chars.append(lc if lc in KEY_CHARS else " ")
    return " ".join("".join(chars).split())


def key_sha256_bytes(k: str) -> bytes:
    return hashlib.sha256(k.encode("utf-8")).digest()


def bucket(text: str) -> int:
    return key_sha256_bytes(key(text))[0]


def is_locked(text: str) -> bool:
    return (bucket(text) & 1) == 1
