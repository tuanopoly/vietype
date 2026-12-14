"""Packs data/en-freq.tsv, data/vi-freq.tsv and data/vi-pairs.tsv into
assets/lang-data.txt.gz (text table for eval/Eval.cs and probes) and
assets/lang-data.bin.gz (compact VTL2 binary table embedded in vietype.exe by build.cmd).

Text lines are "e<TAB>word<TAB>zipf", "v<TAB>token<TAB>zipf" or
"p<TAB>syllable<TAB>syllable".

VTL2 binary format (inside gzip, deterministic compresslevel=9, mtime=0):
  - 4-byte header magic: b"VTL2"
  - 7 little-endian int32s: enCount, viCount, pairCount, enPoolLen, viPoolLen, enPalCount, viPalCount
  - float32[enPalCount] (frequency-ordered unique English Zipf scores)
  - float32[viPalCount] (frequency-ordered unique Vietnamese Zipf scores)
  - enPool[enPoolLen]: UTF-8 keys sorted ascending by unsigned byte order, front-coded in blocks of 16:
      entry 0 of each block: [uint8 len][utf8 bytes]
      entries 1..15:         [uint8 sharedPrefixLen][uint8 suffixLen][suffix utf8 bytes]
  - viPool[viPoolLen]: all vi-freq tokens + any pair-only tokens, sorted and front-coded in blocks of 16
  - enLo[enCount], enHi[enCount]: byte-split uint16 palette indices for en entries
  - viLo[viCount], viHi[viCount]: byte-split uint16 palette indices for vi entries (0xFFFF = pair-only)
  - pairDeltas: pairCount unsigned LEB128 varint deltas of strictly ascending uint32 ((id1 << 16) | id2)

Fails on duplicate keys or any key longer than 255 UTF-8 bytes. Frequencies from
wordfreq, pairs from English Wiktionary (both CC BY-SA 4.0). Uses only the
standard library, so any Python 3 works.
Run with: python scripts\\pack-lang-data.py
"""
from collections import Counter
import gzip
import math
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

MAGIC = b"VTL2"
MAX_KEY_BYTES = 255
BLOCK_SIZE = 16


def read_scored(path):
    entries = {}
    for lineno, row in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not row:
            continue
        parts = row.split("\t")
        if len(parts) != 2:
            raise SystemExit(f"{path.name}:{lineno}: expected 2 tab-separated fields, got {len(parts)}")
        key, val_str = parts
        encoded = key.encode("utf-8")
        if encoded in entries:
            raise SystemExit(f"{path.name}:{lineno}: duplicate key {key!r}")
        if len(encoded) > MAX_KEY_BYTES:
            raise SystemExit(f"{path.name}:{lineno}: key {key!r} is {len(encoded)} UTF-8 bytes (max {MAX_KEY_BYTES})")
        val = float(val_str)
        if not math.isfinite(val):
            raise SystemExit(f"{path.name}:{lineno}: non-finite score {val_str!r} for {key!r}")
        # Match float32 rounding so palette deduplicates identical IEEE-754 float32 scores
        val_f32 = struct.unpack("<f", struct.pack("<f", val))[0]
        entries[encoded] = val_f32
    return entries


def read_pairs(path):
    pairs = []
    seen = set()
    for lineno, row in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not row:
            continue
        parts = row.split("\t")
        if len(parts) != 2:
            raise SystemExit(f"{path.name}:{lineno}: expected 2 tab-separated fields, got {len(parts)}")
        a = parts[0].encode("utf-8")
        b = parts[1].encode("utf-8")
        full_len = len(a) + 1 + len(b)
        if full_len > MAX_KEY_BYTES:
            raise SystemExit(f"{path.name}:{lineno}: pair {parts[0]!r} {parts[1]!r} exceeds {MAX_KEY_BYTES} UTF-8 bytes")
        if (a, b) in seen:
            raise SystemExit(f"{path.name}:{lineno}: duplicate pair {parts[0]!r} {parts[1]!r}")
        seen.add((a, b))
        pairs.append((a, b))
    return pairs


def front_code(sorted_keys):
    pool = bytearray()
    for i, k in enumerate(sorted_keys):
        if i % BLOCK_SIZE == 0:
            pool.append(len(k))
            pool.extend(k)
        else:
            prev = sorted_keys[i - 1]
            p = 0
            limit = min(len(prev), len(k), 255)
            while p < limit and prev[p] == k[p]:
                p += 1
            pool.append(p)
            pool.append(len(k) - p)
            pool.extend(k[p:])
    return bytes(pool)


def pack_binary_v2(en_map, vi_map, pairs):
    all_vi = dict(vi_map)
    for a, b in pairs:
        if a not in all_vi:
            all_vi[a] = None
        if b not in all_vi:
            all_vi[b] = None

    en_keys = sorted(en_map.keys())
    vi_keys = sorted(all_vi.keys())
    if len(vi_keys) > 65535:
        raise SystemExit(f"Too many Vietnamese tokens for 16-bit IDs: {len(vi_keys)}")

    vi_id = {k: i for i, k in enumerate(vi_keys)}

    # Order palettes by descending frequency (tie-break by value for determinism)
    en_counts = Counter(en_map.values())
    en_pal = [v for v, _ in sorted(en_counts.items(), key=lambda kv: (-kv[1], kv[0]))]
    en_pal_idx = {v: i for i, v in enumerate(en_pal)}

    vi_counts = Counter(vi_map.values())
    vi_pal = [v for v, _ in sorted(vi_counts.items(), key=lambda kv: (-kv[1], kv[0]))]
    vi_pal_idx = {v: i for i, v in enumerate(vi_pal)}

    if len(en_pal) > 65535 or len(vi_pal) > 65534:
        raise SystemExit("Too many unique float scores for 16-bit palette")

    en_pool = front_code(en_keys)
    vi_pool = front_code(vi_keys)

    en_indices = [en_pal_idx[en_map[k]] for k in en_keys]
    en_lo = bytes(x & 0xFF for x in en_indices)
    en_hi = bytes(x >> 8 for x in en_indices)

    vi_indices = [vi_pal_idx[all_vi[k]] if all_vi[k] is not None else 0xFFFF for k in vi_keys]
    vi_lo = bytes(x & 0xFF for x in vi_indices)
    vi_hi = bytes(x >> 8 for x in vi_indices)

    packed_pairs = sorted((vi_id[a] << 16) | vi_id[b] for a, b in pairs)
    pair_deltas = bytearray()
    prev = 0
    for val in packed_pairs:
        d = val - prev
        prev = val
        while d >= 0x80:
            pair_deltas.append((d & 0x7F) | 0x80)
            d >>= 7
        pair_deltas.append(d)

    header = MAGIC + struct.pack(
        "<7i",
        len(en_keys),
        len(vi_keys),
        len(packed_pairs),
        len(en_pool),
        len(vi_pool),
        len(en_pal),
        len(vi_pal),
    )
    en_pal_bytes = struct.pack(f"<{len(en_pal)}f", *en_pal)
    vi_pal_bytes = struct.pack(f"<{len(vi_pal)}f", *vi_pal)

    return (
        header
        + en_pal_bytes
        + vi_pal_bytes
        + en_pool
        + vi_pool
        + en_lo
        + en_hi
        + vi_lo
        + vi_hi
        + bytes(pair_deltas)
    )


def gzip_best(raw: bytes) -> bytes:
    """Deterministic maximum-compression RFC-1952 gzip (uses 7-Zip deflate if available)."""
    seven_zip = shutil.which("7z") or r"C:\Program Files\7-Zip\7z.exe"
    if Path(seven_zip).is_file():
        with tempfile.TemporaryDirectory() as tmp:
            raw_path = Path(tmp) / "vtl2.bin"
            gz_path = Path(tmp) / "vtl2.bin.gz"
            raw_path.write_bytes(raw)
            res = subprocess.run(
                [seven_zip, "a", "-tgzip", "-mx=9", "-mfb=258", "-mpass=15", str(gz_path), str(raw_path)],
                capture_output=True,
                check=False,
            )
            if res.returncode == 0 and gz_path.is_file():
                src = gz_path.read_bytes()
                # Strip FNAME header (bit 3) and zero mtime + OS=255 for deterministic output.
                if len(src) >= 18 and src[:2] == b"\x1f\x8b":
                    flg = src[3]
                    pos = 10
                    if flg & 0x04:
                        xlen = src[pos] | (src[pos + 1] << 8)
                        pos += 2 + xlen
                    if flg & 0x08:
                        pos = src.index(0, pos) + 1
                    if flg & 0x10:
                        pos = src.index(0, pos) + 1
                    if flg & 0x02:
                        pos += 2
                    out = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\xff" + src[pos:]
                    if gzip.decompress(out) == raw:
                        return out
    return gzip.compress(raw, compresslevel=9, mtime=0)


def main():
    root = Path(__file__).resolve().parent.parent
    data_dir = root / "data"
    assets_dir = root / "assets"

    lines = []
    for tag, name in (("e", "en-freq.tsv"), ("v", "vi-freq.tsv"), ("p", "vi-pairs.tsv")):
        for row in (data_dir / name).read_text(encoding="utf-8").splitlines():
            if row:
                lines.append(f"{tag}\t{row}")
    body = ("\n".join(lines) + "\n").encode("utf-8")
    txt_out = assets_dir / "lang-data.txt.gz"
    txt_out.write_bytes(gzip.compress(body, compresslevel=9, mtime=0))
    print(f"{txt_out.name}: {len(lines)} lines, {txt_out.stat().st_size // 1024} KB")

    en_map = read_scored(data_dir / "en-freq.tsv")
    vi_map = read_scored(data_dir / "vi-freq.tsv")
    pairs = read_pairs(data_dir / "vi-pairs.tsv")
    bin_body = pack_binary_v2(en_map, vi_map, pairs)
    bin_out = assets_dir / "lang-data.bin.gz"
    bin_out.write_bytes(gzip_best(bin_body))
    print(
        f"{bin_out.name}: {len(en_map)} en, {len(vi_map)} vi, {len(pairs)} pairs, "
        f"{bin_out.stat().st_size // 1024} KB ({bin_out.stat().st_size} bytes)"
    )


if __name__ == "__main__":
    main()
