# Decodes the payload of an Omaha offline installer (what 7-Zip takes out of the .exe as
# "102~") back into a tar file. The payload is a 20-byte header with five sizes, then the four
# streams of the x86 "BCJ2" filter of the LZMA SDK 9.20: the main bytes, the targets of CALL,
# the targets of JMP and Jcc, and a range-coded stream of yes/no bits.
# Usage: python -I unbcj2.py <payload> <tar to write>
import re
import struct
import sys

src, dst = sys.argv[1], sys.argv[2]
data = open(src, 'rb').read()
out_size, s0, s1, s2, s3 = struct.unpack('<5I', data[:20])
pos = 20
main = data[pos:pos + s0]; pos += s0
call = data[pos:pos + s1]; pos += s1
jump = data[pos:pos + s2]; pos += s2
rc = data[pos:pos + s3]
print('sizes', out_size, s0, s1, s2, s3)

prob = [1024] * 258
code = 0
for i in range(5):
    code = ((code << 8) | rc[i]) & 0xFFFFFFFF
rng = 0xFFFFFFFF
rcp = 5
callp = jumpp = 0
out = bytearray()
inp = 0
prev = 0
# A byte that may start a jump: E8, E9, or 80..8F right after 0F.
marker = re.compile(rb'[\xE8\xE9]|(?<=\x0F)[\x80-\x8F]')
n_main = len(main)
while inp < n_main and len(out) < out_size:
    b = main[inp]
    if (b & 0xFE) == 0xE8 or (prev == 0x0F and (b & 0xF0) == 0x80):
        hit = inp
    else:
        m = marker.search(main, inp + 1)
        hit = m.start() if m else n_main
        if hit > inp + 1 or not m:
            pass
    if hit > inp:
        out += main[inp:hit]
        inp = hit
        if inp >= n_main:
            break
        prev = main[inp - 1]
        b = main[inp]
    out.append(b)
    inp += 1
    if len(out) >= out_size:
        break
    idx = prev if b == 0xE8 else 256 if b == 0xE9 else 257
    p = prob[idx]
    bound = (rng >> 11) * p
    if code < bound:
        rng = bound
        prob[idx] = p + ((2048 - p) >> 5)
        prev = b
        bit = 0
    else:
        rng -= bound
        code -= bound
        prob[idx] = p - (p >> 5)
        bit = 1
    if rng < 0x1000000:
        rng = (rng << 8) & 0xFFFFFFFF
        code = ((code << 8) | rc[rcp]) & 0xFFFFFFFF
        rcp += 1
    if bit:
        if b == 0xE8:
            v = int.from_bytes(call[callp:callp + 4], 'big'); callp += 4
        else:
            v = int.from_bytes(jump[jumpp:jumpp + 4], 'big'); jumpp += 4
        dest = (v - (len(out) + 4)) & 0xFFFFFFFF
        out += dest.to_bytes(4, 'little')
        prev = dest >> 24
out = out[:out_size]
open(dst, 'wb').write(out)
print('wrote', len(out), 'call used', callp, 'of', s1, 'jump used', jumpp, 'of', s2, 'rc used', rcp, 'of', s3)
