// Decides whether a finished word was meant as English or Vietnamese.
// LangModel holds word frequencies (Zipf values from wordfreq, CC BY-SA 4.0).
// LangContext tracks whether the line being typed is English or Vietnamese. The methods and
// their numbers come from eval\Eval.cs
// (method F). No I/O except reading the embedded table, so tests can build a model from strings.

using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.CompilerServices;
using System.Text;

namespace Vietype
{
    public sealed class LangModel
    {
        // EnFloor: keys that are no known English word. ViFloor: a correct Vietnamese syllable
        // that is no known word ("pà", "ún", "dô"). It was 1.5 until v0.3.9, and rare table
        // entries such as "paf", "uns" and "doo" then beat it in a Vietnamese line.
        public const double Bias = 0.0, EnFloor = 1.0, ViFloor = 3.25, Invalid = -20;

        // A word with marks in chat spelling ("khók", "ơiii", "mắ") that is no known word.
        public const double ChatFloor = 1.5;
        // "zậy" scores as "vậy" less this much, and "qá" as "quá". It was 0.5 in v0.4.0, and
        // "zest" alone then gave "zét" and "the zaps" gave "the záp". The public comments come
        // out the same for every value from 0.5 to 2.
        public const double ChatPenalty = 1.5;

        // Two syllables that stand next to each other inside a Vietnamese word ("bún chả")
        // count this much more (log10) as Vietnamese, both of them. Without it, a Vietnamese
        // phrase inside an English line lost to its keys: "try buns char".
        public const double PairBonus = 3.0;

        // The table's rare one- and two-letter entries are letter pairs from other languages
        // and abbreviations ("ij", "uj", "wf"), not English words, and they beat real
        // Vietnamese words such as "ị". Real two-letter English words are all above this.
        public const double ShortWordMin = 3.5;

        const int MaxKeyBytes = 255;
        const int MaxEntries = 8000000;
        const int MaxPoolBytes = 64 * 1024 * 1024;
        const int V2BlockShift = 4;
        const int V2BlockSize = 1 << V2BlockShift;

        // Dictionary-backed storage for small hand-built models and Read(TextReader).
        // Uses Dictionary<string, byte> instead of HashSet<string> so loading LangModel
        // does not pull System.Core.dll or System.dll into memory.
        readonly Dictionary<string, float> en, vi;
        readonly Dictionary<string, byte> pairs;   // "bún chả": syllable, space, syllable; from Wiktionary

        // Compact VTL2 storage (front-coded 16-entry sorted blocks + float palettes + 32-bit pair IDs).
        // Slices directly into a single decompressed byte[] buffer to minimize allocations and LOH size.
        readonly byte[] v2Data;
        readonly int v2EnCount, v2ViCount;
        readonly int v2EnLoOff, v2EnHiOff, v2ViLoOff, v2ViHiOff;
        readonly int[] v2EnBlocks, v2ViBlocks;
        readonly int[] v2EnFirst, v2ViFirst; // 257-entry block-range index by first UTF-8 byte
        readonly float[] v2EnPal, v2ViPal;
        readonly uint[] v2Pairs;

        [ThreadStatic]
        static byte[] lookupBuf;

        public LangModel(Dictionary<string, float> en, Dictionary<string, float> vi)
        {
            this.en = en ?? new Dictionary<string, float>();
            this.vi = vi ?? new Dictionary<string, float>();
            this.pairs = new Dictionary<string, byte>();
        }

        public LangModel(Dictionary<string, float> en, Dictionary<string, float> vi, HashSet<string> pairs)
        {
            this.en = en ?? new Dictionary<string, float>();
            this.vi = vi ?? new Dictionary<string, float>();
            this.pairs = new Dictionary<string, byte>(pairs != null ? pairs.Count : 0);
            if (pairs != null)
                foreach (string p in pairs) this.pairs[p] = 1;
        }

        LangModel(Dictionary<string, float> en, Dictionary<string, float> vi, Dictionary<string, byte> pairs)
        {
            this.en = en ?? new Dictionary<string, float>();
            this.vi = vi ?? new Dictionary<string, float>();
            this.pairs = pairs ?? new Dictionary<string, byte>();
        }

        LangModel(byte[] v2Data, int enCount, int viCount, int[] enBlocks, int[] viBlocks,
            int[] enFirst, int[] viFirst, float[] enPal, float[] viPal,
            int enLoOff, int enHiOff, int viLoOff, int viHiOff, uint[] v2Pairs)
        {
            this.v2Data = v2Data;
            this.v2EnCount = enCount;
            this.v2ViCount = viCount;
            this.v2EnBlocks = enBlocks;
            this.v2ViBlocks = viBlocks;
            this.v2EnFirst = enFirst;
            this.v2ViFirst = viFirst;
            this.v2EnPal = enPal;
            this.v2ViPal = viPal;
            this.v2EnLoOff = enLoOff;
            this.v2EnHiOff = enHiOff;
            this.v2ViLoOff = viLoOff;
            this.v2ViHiOff = viHiOff;
            this.v2Pairs = v2Pairs;
        }

        // Keep System.IO.InvalidDataException out of the JITted happy path so valid loads
        // do not pull System.dll into memory.
        [MethodImpl(MethodImplOptions.NoInlining)]
        static void ThrowInvalid(string message)
        {
            throw new InvalidDataException(message);
        }

        // Reads lines "e<TAB>word<TAB>zipf", "v<TAB>token<TAB>zipf" and "p<TAB>syllable<TAB>syllable".
        public static LangModel Read(TextReader r)
        {
            var en = new Dictionary<string, float>(100000);
            var vi = new Dictionary<string, float>(12000);
            var pairs = new Dictionary<string, byte>(25000);
            string line;
            while ((line = r.ReadLine()) != null)
            {
                string[] f = line.Split('\t');
                if (f.Length != 3) continue;
                if (f[0] == "p") { pairs[f[1] + " " + f[2]] = 1; continue; }
                float z = float.Parse(f[2], System.Globalization.CultureInfo.InvariantCulture);
                if (f[0] == "e") en[f[1]] = z;
                else if (f[0] == "v") vi[f[1]] = z;
            }
            return new LangModel(en, vi, pairs);
        }

        // Reads a table that scripts\pack-lang-data.py made, not compressed. The app does not
        // call this: it reads the table inside the .exe with FromResource. Tests and tools do.
        public static LangModel ReadBinary(Stream s)
        {
            if (s == null) throw new ArgumentNullException("s");
            using (var ms = new MemoryStream())
            {
                byte[] buf = new byte[8192];
                int n;
                while ((n = s.Read(buf, 0, buf.Length)) > 0)
                {
                    if (ms.Length + n > MaxPoolBytes) ThrowInvalid("Language table too large.");
                    ms.Write(buf, 0, n);
                }
                return ReadBinaryV2(ms.ToArray());
            }
        }

        // Loads the gzip table that build.cmd embeds as "vietype.lang-data.gz". The gzip reader
        // is the app's own, so System.dll is not loaded at start.
        public static LangModel FromResource()
        {
            using (Stream s = typeof(LangModel).Assembly.GetManifestResourceStream("vietype.lang-data.gz"))
            {
                if (s == null) return null;
                return ReadBinaryV2(TinyGzip.Decompress(s, MaxPoolBytes));
            }
        }

        static LangModel ReadBinaryV2(byte[] data)
        {
            if (data.Length < 32) ThrowInvalid("Truncated VTL2 header.");
            if (data[0] != (byte)'V' || data[1] != (byte)'T' || data[2] != (byte)'L' || data[3] != (byte)'2')
                ThrowInvalid("Invalid VTL2 header.");

            int enCount = ReadInt32LE(data, 4);
            int viCount = ReadInt32LE(data, 8);
            int pairCount = ReadInt32LE(data, 12);
            int enPoolLen = ReadInt32LE(data, 16);
            int viPoolLen = ReadInt32LE(data, 20);
            int enPalCount = ReadInt32LE(data, 24);
            int viPalCount = ReadInt32LE(data, 28);

            if (enCount < 0 || viCount < 0 || pairCount < 0 || enPoolLen < 0 || viPoolLen < 0 ||
                enPalCount < 0 || viPalCount < 0 ||
                enCount > MaxEntries || viCount > 65535 || pairCount > MaxEntries ||
                enPoolLen > MaxPoolBytes || viPoolLen > MaxPoolBytes ||
                enPalCount > 65535 || viPalCount > 65534)
                ThrowInvalid("Invalid VTL2 counts.");

            long fixedBytes = 32L + (long)enPalCount * 4 + (long)viPalCount * 4 +
                              enPoolLen + viPoolLen + (long)enCount * 2 + (long)viCount * 2;
            if (fixedBytes > data.Length) ThrowInvalid("Truncated VTL2 payload.");

            int pos = 32;
            float[] enPal = ReadFloats(data, ref pos, enPalCount);
            float[] viPal = ReadFloats(data, ref pos, viPalCount);

            int enPoolOff = pos;
            int[] enFirst;
            int[] enBlocks = IndexFrontCodedPool(data, enPoolOff, enPoolLen, enCount, out enFirst);
            pos += enPoolLen;

            int viPoolOff = pos;
            int[] viFirst;
            int[] viBlocks = IndexFrontCodedPool(data, viPoolOff, viPoolLen, viCount, out viFirst);
            pos += viPoolLen;

            int enLoOff = pos; pos += enCount;
            int enHiOff = pos; pos += enCount;
            int viLoOff = pos; pos += viCount;
            int viHiOff = pos; pos += viCount;

            for (int i = 0; i < enCount; i++)
            {
                int idx = data[enLoOff + i] | (data[enHiOff + i] << 8);
                if (idx >= enPalCount) ThrowInvalid("Invalid English palette index.");
            }
            for (int i = 0; i < viCount; i++)
            {
                int idx = data[viLoOff + i] | (data[viHiOff + i] << 8);
                if (idx != 0xFFFF && idx >= viPalCount) ThrowInvalid("Invalid Vietnamese palette index.");
            }

            var v2Pairs = new uint[pairCount];
            uint prev = 0;
            for (int i = 0; i < pairCount; i++)
            {
                uint delta = 0;
                int shift = 0;
                while (true)
                {
                    if (pos >= data.Length) ThrowInvalid("Truncated pair deltas.");
                    byte b = data[pos++];
                    if (shift > 28 || (shift == 28 && (b & 0xF0) != 0)) ThrowInvalid("Varint overflow.");
                    delta |= (uint)(b & 0x7F) << shift;
                    if ((b & 0x80) == 0) break;
                    shift += 7;
                }
                if (i > 0 && delta == 0) ThrowInvalid("Duplicate or unsorted pair.");
                uint val = prev + delta;
                if (val < prev) ThrowInvalid("Pair value overflow.");
                if ((int)(val >> 16) >= viCount || (int)(val & 0xFFFF) >= viCount)
                    ThrowInvalid("Pair references invalid token id.");
                v2Pairs[i] = val;
                prev = val;
            }
            if (pos != data.Length) ThrowInvalid("Trailing data in VTL2 table.");

            return new LangModel(data, enCount, viCount, enBlocks, viBlocks, enFirst, viFirst, enPal, viPal,
                enLoOff, enHiOff, viLoOff, viHiOff, v2Pairs);
        }

        static float[] ReadFloats(byte[] data, ref int pos, int count)
        {
            var res = new float[count];
            if (count == 0) return res;
            int bytes = count * 4;
            if (BitConverter.IsLittleEndian)
            {
                Buffer.BlockCopy(data, pos, res, 0, bytes);
            }
            else
            {
                byte[] tmp = new byte[4];
                for (int i = 0; i < count; i++)
                {
                    int o = pos + i * 4;
                    tmp[0] = data[o + 3]; tmp[1] = data[o + 2]; tmp[2] = data[o + 1]; tmp[3] = data[o];
                    res[i] = BitConverter.ToSingle(tmp, 0);
                }
            }
            for (int i = 0; i < count; i++)
                if (float.IsNaN(res[i]) || float.IsInfinity(res[i]))
                    ThrowInvalid("Invalid score in VTL2 palette.");
            pos += bytes;
            return res;
        }

        static int[] IndexFrontCodedPool(byte[] data, int poolOff, int poolLen, int count, out int[] firstByte)
        {
            firstByte = new int[257];
            if (count == 0)
            {
                if (poolLen != 0) ThrowInvalid("Non-empty pool for zero entries.");
                return new int[0];
            }
            int numBlocks = (count + V2BlockSize - 1) >> V2BlockShift;
            var blocks = new int[numBlocks];
            int p = poolOff;
            int end = poolOff + poolLen;
            int prevLen = 0;
            int curFirst = 0;
            // The lookup is a binary search, so the keys must be in order. This reader does not
            // check that: the check cost 1.3 ms at every start. scripts\pack-lang-data.py sorts
            // the keys, and a unit test looks up every key of the table the app ships.
            for (int i = 0; i < count; i++)
            {
                if ((i & (V2BlockSize - 1)) == 0)
                {
                    if (p >= end) ThrowInvalid("VTL2 pool truncated at block head.");
                    int blk = i >> V2BlockShift;
                    blocks[blk] = p;
                    int len = data[p++];
                    if (len > end - p) ThrowInvalid("VTL2 block head exceeds pool.");
                    int fb = len > 0 ? data[p] : 0;
                    while (curFirst <= fb) firstByte[curFirst++] = blk;
                    p += len;
                    prevLen = len;
                }
                else
                {
                    if (p + 2 > end) ThrowInvalid("VTL2 pool truncated at entry.");
                    int shared = data[p++];
                    int suffLen = data[p++];
                    if (shared > prevLen || shared + suffLen > MaxKeyBytes || suffLen > end - p)
                        ThrowInvalid("Invalid VTL2 front-coded entry.");
                    p += suffLen;
                    prevLen = shared + suffLen;
                }
            }
            while (curFirst <= 256) firstByte[curFirst++] = numBlocks;
            if (p != end) ThrowInvalid("VTL2 pool length mismatch.");
            return blocks;
        }

        // Front-coded binary search (narrowed by first UTF-8 byte) + LCP-tracked block scan.
        static int FindKeyV2(byte[] data, int[] blocks, int[] firstByte, int totalCount, byte[] q, int qLen)
        {
            if (totalCount == 0) return -1;
            int fb = qLen > 0 ? q[0] : 0;
            // A key starting with fb could live in block firstByte[fb]-1 (whose head started with < fb)
            // up through block firstByte[fb+1]-1.
            int lo = firstByte[fb];
            if (lo > 0) lo--;
            int hi = firstByte[fb + 1] - 1;
            if (hi < lo) hi = lo;
            if (hi >= blocks.Length) hi = blocks.Length - 1;

            int blk = -1;
            while (lo <= hi)
            {
                int mid = (lo + hi) >> 1;
                int off = blocks[mid];
                int cmp = CompareBytes(data, off + 1, data[off], q, qLen);
                if (cmp == 0) return mid << V2BlockShift;
                if (cmp < 0) { blk = mid; lo = mid + 1; }
                else hi = mid - 1;
            }
            if (blk < 0) return -1;

            int baseIdx = blk << V2BlockShift;
            int countInBlk = totalCount - baseIdx;
            if (countInBlk > V2BlockSize) countInBlk = V2BlockSize;

            int p = blocks[blk];
            int e0Len = data[p++];
            int common = 0;
            int min0 = e0Len < qLen ? e0Len : qLen;
            while (common < min0 && data[p + common] == q[common]) common++;
            p += e0Len;

            for (int k = 1; k < countInBlk; k++)
            {
                int shared = data[p++];
                int suffLen = data[p++];
                if (shared > common)
                {
                    p += suffLen;
                    continue;
                }
                if (shared < common) return -1;

                int remQ = qLen - common;
                int minS = suffLen < remQ ? suffLen : remQ;
                int j = 0;
                while (j < minS && data[p + j] == q[common + j]) j++;
                if (j == minS)
                {
                    if (suffLen == remQ) return baseIdx + k;
                    if (suffLen > remQ) return -1;
                    common += suffLen;
                }
                else
                {
                    if (data[p + j] > q[common + j]) return -1;
                    common += j;
                }
                p += suffLen;
            }
            return -1;
        }

        static int CompareBytes(byte[] a, int aOff, int aLen, byte[] b, int bLen)
        {
            int min = aLen < bLen ? aLen : bLen;
            for (int i = 0; i < min; i++)
            {
                int diff = a[aOff + i] - b[i];
                if (diff != 0) return diff;
            }
            return aLen - bLen;
        }

        bool ContainsPairV2(int id1, int id2)
        {
            uint target = ((uint)id1 << 16) | (uint)id2;
            uint[] arr = v2Pairs;
            int lo = 0, hi = arr.Length - 1;
            while (lo <= hi)
            {
                int mid = (lo + hi) >> 1;
                uint v = arr[mid];
                if (v == target) return true;
                if (v < target) lo = mid + 1;
                else hi = mid - 1;
            }
            return false;
        }

        static readonly char[] NoChars = new char[0];

        // The public forms take strings. They hand the text to the array forms below, which
        // are the ones the app calls, so there is one copy of each rule.
        static char[] Chars(string s) { return string.IsNullOrEmpty(s) ? NoChars : s.ToCharArray(); }

        // True when the two Vietnamese forms stand next to each other in a known word.
        public bool IsPair(string first, string second)
        {
            char[] a = Chars(first), b = Chars(second);
            return IsPair(a, a.Length, b, b.Length);
        }

        internal bool IsPair(char[] first, int firstLen, char[] second, int secondLen)
        {
            if (firstLen == 0 || secondLen == 0) return false;
            if (v2Data != null)
            {
                if (v2Pairs.Length == 0 || firstLen > MaxKeyBytes || secondLen > MaxKeyBytes) return false;
                byte[] buf = GetLookupBuffer();
                int l1 = EncodeLowerUtf8(first, 0, firstLen, buf, 0, MaxKeyBytes);
                if (l1 < 0) return false;
                int id1 = FindKeyV2(v2Data, v2ViBlocks, v2ViFirst, v2ViCount, buf, l1);
                if (id1 < 0) return false;
                int l2 = EncodeLowerUtf8(second, 0, secondLen, buf, 0, MaxKeyBytes);
                if (l2 < 0) return false;
                int id2 = FindKeyV2(v2Data, v2ViBlocks, v2ViFirst, v2ViCount, buf, l2);
                if (id2 < 0) return false;
                return ContainsPairV2(id1, id2);
            }
            return DictPair(new string(first, 0, firstLen), new string(second, 0, secondLen));
        }

        // The two lookups in the packed table. Only a model read from a packed table calls them.
        bool TryEnBytes(byte[] buf, int len, int charLen, out float z)
        {
            int id = FindKeyV2(v2Data, v2EnBlocks, v2EnFirst, v2EnCount, buf, len);
            if (id < 0) { z = 0; return false; }
            int palIdx = v2Data[v2EnLoOff + id] | (v2Data[v2EnHiOff + id] << 8);
            z = v2EnPal[palIdx];
            return charLen > 2 || z >= ShortWordMin;
        }

        bool TryViBytes(byte[] buf, int len, out float z)
        {
            int id = FindKeyV2(v2Data, v2ViBlocks, v2ViFirst, v2ViCount, buf, len);
            if (id < 0) { z = 0; return false; }
            int palIdx = v2Data[v2ViLoOff + id] | (v2Data[v2ViHiOff + id] << 8);
            if (palIdx == 0xFFFF) { z = 0; return false; }
            z = v2ViPal[palIdx];
            return true;
        }

        bool TryEn(char[] word, int wordLen, out float z)
        {
            return TryEn(word, 0, wordLen, out z);
        }

        bool TryEn(char[] word, int start, int wordLen, out float z)
        {
            if (v2Data != null)
            {
                if (wordLen > MaxKeyBytes) { z = 0; return false; }
                byte[] buf = GetLookupBuffer();
                int len = EncodeLowerUtf8(word, start, wordLen, buf, 0, MaxKeyBytes);
                if (len < 0) { z = 0; return false; }
                return TryEnBytes(buf, len, wordLen, out z);
            }
            return DictEn(new string(word, start, wordLen), out z);
        }

        bool TryVi(char[] word, int wordLen, out float z)
        {
            return TryVi(word, 0, wordLen, out z);
        }

        bool TryVi(char[] word, int start, int wordLen, out float z)
        {
            if (v2Data != null)
            {
                if (wordLen > MaxKeyBytes) { z = 0; return false; }
                byte[] buf = GetLookupBuffer();
                int len = EncodeLowerUtf8(word, start, wordLen, buf, 0, MaxKeyBytes);
                if (len < 0) { z = 0; return false; }
                return TryViBytes(buf, len, out z);
            }
            return DictVi(new string(word, start, wordLen), out z);
        }

        bool TryViPrefixed(string prefix, char[] word, int start, int count, out float z)
        {
            if (v2Data != null)
            {
                int pLen = prefix.Length;
                if (pLen + count > MaxKeyBytes) { z = 0; return false; }
                byte[] buf = GetLookupBuffer();
                for (int i = 0; i < pLen; i++) buf[i] = (byte)prefix[i];
                int len = EncodeLowerUtf8(word, start, count, buf, pLen, MaxKeyBytes);
                if (len < 0) { z = 0; return false; }
                return TryViBytes(buf, pLen + len, out z);
            }
            return DictVi(prefix + new string(word, start, count), out z);
        }

        // The lookups of a model built from dictionaries: the small models in the tests and
        // the text table that eval\ reads. They are methods of their own so that the code
        // above, which the app runs, has no dictionary call for the JIT to prepare.
        [MethodImpl(MethodImplOptions.NoInlining)]
        bool DictEn(string word, out float z)
        {
            return en.TryGetValue(word.ToLowerInvariant(), out z) && (word.Length > 2 || z >= ShortWordMin);
        }

        [MethodImpl(MethodImplOptions.NoInlining)]
        bool DictVi(string word, out float z)
        {
            return vi.TryGetValue(word.ToLowerInvariant(), out z);
        }

        [MethodImpl(MethodImplOptions.NoInlining)]
        bool DictPair(string first, string second)
        {
            return pairs.ContainsKey(first.ToLowerInvariant() + " " + second.ToLowerInvariant());
        }

        public bool KnowsEn(string word)
        {
            char[] a = Chars(word);
            return KnowsEn(a, a.Length);
        }

        internal bool KnowsEn(char[] word, int wordLen)
        {
            float z;
            return TryEn(word, wordLen, out z);
        }

        // How strongly the typed keys look like an English word (log10 scale).
        public double EmitEn(string keys)
        {
            char[] a = Chars(keys);
            return EmitEn(a, a.Length);
        }

        internal double EmitEn(char[] keys, int len)
        {
            float z;
            double best = TryEn(keys, len, out z) ? z : EnFloor;
            // A number in front is not part of the word: "20mins" counts as "mins".
            int p = Engine.DigitPrefix(keys, len);
            if (p > 0 && p < len && TryEn(keys, p, len - p, out z) && z > best) best = z;
            return best + Bias;
        }

        // How strongly the Telex result looks like a Vietnamese syllable (log10 scale).
        public double EmitVi(string telex)
        {
            char[] a = Chars(telex);
            return EmitVi(a, a.Length);
        }

        internal int FindViId(char[] word, int wordLen)
        {
            if (v2Data == null) return -2;
            if (wordLen == 0 || wordLen > MaxKeyBytes) return -1;
            byte[] buf = GetLookupBuffer();
            int len = EncodeLowerUtf8(word, 0, wordLen, buf, 0, MaxKeyBytes);
            if (len < 0) return -1;
            return FindKeyV2(v2Data, v2ViBlocks, v2ViFirst, v2ViCount, buf, len);
        }

        internal bool IsPairWithIds(char[] first, int firstLen, ref int firstId,
            char[] second, int secondLen, ref int secondId)
        {
            if (firstLen == 0 || secondLen == 0) return false;
            if (v2Data != null)
            {
                if (v2Pairs.Length == 0) return false;
                if (firstId == -2) firstId = FindViId(first, firstLen);
                if (firstId < 0) return false;
                if (secondId == -2) secondId = FindViId(second, secondLen);
                if (secondId < 0) return false;
                return ContainsPairV2(firstId, secondId);
            }
            return IsPair(first, firstLen, second, secondLen);
        }

        [ThreadStatic]
        static char[] restBuf; // the part of a word after the number in front of it

        internal double EmitVi(char[] telex, int len, out int viId)
        {
            // "100củ" scores as "củ", and viId is the id of "củ".
            int p = Engine.DigitPrefix(telex, len);
            if (p > 0 && p < len)
            {
                char[] rest = restBuf;
                if (rest == null || rest.Length < len) restBuf = rest = new char[Math.Max(128, len)];
                Array.Copy(telex, p, rest, 0, len - p);
                return EmitViCore(rest, len - p, out viId);
            }
            return EmitViCore(telex, len, out viId);
        }

        double EmitViCore(char[] telex, int len, out int viId)
        {
            viId = -2;
            float z;
            if (Engine.IsValidVietnamese(telex, len))
            {
                // One letter that is no known word ("ũ" from "ux", "õ" from "ox") gets the low floor.
                double floor = len > 1 ? ViFloor : ChatFloor;
                if (v2Data != null)
                {
                    viId = FindViId(telex, len);
                    if (viId < 0) return floor;
                    int palIdx = v2Data[v2ViLoOff + viId] | (v2Data[v2ViHiOff + viId] << 8);
                    return palIdx == 0xFFFF ? floor : v2ViPal[palIdx];
                }
                return TryVi(telex, len, out z) ? z : floor;
            }
            if (len == 0 || !Engine.HasMarksChars(telex, len)) return Invalid;
            if (!Engine.IsChatSpelling(telex, len))
            {
                // No English word starts with "dd", so "đki", "đtrai" and "đell" were meant.
                bool stroke = len > 1 && (telex[0] == 'đ' || telex[0] == 'Đ') && !HasMarksFrom(telex, 1, len);
                return stroke ? ChatFloor : Invalid;
            }
            double best = ChatFloor;
            char first = char.ToLowerInvariant(telex[0]);
            if (first == 'q')
            {
                if (TryViPrefixed("qu", telex, 1, len - 1, out z)) best = Math.Max(best, z - ChatPenalty);
            }
            else if (first == 'z' || (first == 'd' && len > 1 && char.ToLowerInvariant(telex[1]) == 'z'))
            {
                int restStart = first == 'z' ? 1 : 2;
                int restLen = len - restStart;
                for (int i = 0; i < ChatZ.Length; i++)
                    if (TryViPrefixed(ChatZ[i], telex, restStart, restLen, out z)) best = Math.Max(best, z - ChatPenalty);
            }
            return best;
        }

        internal double EmitVi(char[] telex, int len)
        {
            int ignored;
            return EmitVi(telex, len, out ignored);
        }

        // The table's score of a Vietnamese word, or Invalid when the word is not in it.
        public double ViScore(string word)
        {
            char[] a = Chars(word);
            return ViScore(a, a.Length);
        }

        internal double ViScore(char[] word, int len)
        {
            float z;
            int p = Engine.DigitPrefix(word, len);
            if (p > 0 && p < len && TryVi(word, p, len - p, out z)) return z; // "10đ" scores as "đ"
            return TryVi(word, len, out z) ? z : Invalid;
        }

        static readonly string[] ChatZ = { "v", "d", "gi", "g" }; // what a chat "z" or "dz" stands for

        static bool HasMarksFrom(char[] s, int start, int len)
        {
            for (int i = start; i < len; i++) if (s[i] > 127) return true;
            return false;
        }

        // Composer calls this when it drops a word, so the lookup buffer holds no typed text.
        internal static void Scrub()
        {
            byte[] buf = lookupBuf;
            if (buf != null) Array.Clear(buf, 0, buf.Length);
            char[] rest = restBuf;
            if (rest != null) Array.Clear(rest, 0, rest.Length);
        }

        static byte[] GetLookupBuffer()
        {
            byte[] buf = lookupBuf;
            if (buf == null)
            {
                buf = new byte[MaxKeyBytes + 1];
                lookupBuf = buf;
            }
            return buf;
        }

        static void ReadExact(Stream s, byte[] buf, int offset, int count)
        {
            int read = 0;
            while (read < count)
            {
                int n = s.Read(buf, offset + read, count - read);
                if (n <= 0) ThrowInvalid("Unexpected end of language table.");
                read += n;
            }
        }

        static int ReadInt32LE(byte[] buf, int offset)
        {
            return buf[offset]
                | (buf[offset + 1] << 8)
                | (buf[offset + 2] << 16)
                | (buf[offset + 3] << 24);
        }

        // Writes the lower-case form of s[start .. start+count-1] as UTF-8 into
        // dst[offset .. maxEnd-1]. Returns the number of bytes, or -1 when they do not fit or
        // the text has half of a surrogate pair.
        static int EncodeLowerUtf8(char[] s, int start, int count, byte[] dst, int offset, int maxEnd)
        {
            int p = offset;
            int end = start + count;
            for (int i = start; i < end; i++)
            {
                char c = s[i];
                if (c < 0x80)
                {
                    if (p >= maxEnd) return -1;
                    if (c >= 'A' && c <= 'Z') c = (char)(c + 32);
                    dst[p++] = (byte)c;
                }
                else if (c >= 0xD800 && c <= 0xDFFF)
                {
                    return EncodeLowerUtf8WithSurrogates(new string(s, start, count), dst, offset, maxEnd);
                }
                else
                {
                    char lc = char.ToLowerInvariant(c);
                    if (lc < 0x80)
                    {
                        if (p >= maxEnd) return -1;
                        dst[p++] = (byte)lc;
                    }
                    else if (lc < 0x800)
                    {
                        if (p + 2 > maxEnd) return -1;
                        dst[p++] = (byte)(0xC0 | (lc >> 6));
                        dst[p++] = (byte)(0x80 | (lc & 0x3F));
                    }
                    else
                    {
                        if (p + 3 > maxEnd) return -1;
                        dst[p++] = (byte)(0xE0 | (lc >> 12));
                        dst[p++] = (byte)(0x80 | ((lc >> 6) & 0x3F));
                        dst[p++] = (byte)(0x80 | (lc & 0x3F));
                    }
                }
            }
            return p - offset;
        }

        static int EncodeLowerUtf8WithSurrogates(string s, byte[] dst, int offset, int maxEnd)
        {
            for (int i = 0; i < s.Length; i++)
            {
                char c = s[i];
                if (char.IsHighSurrogate(c))
                {
                    if (i + 1 >= s.Length || !char.IsLowSurrogate(s[i + 1])) return -1;
                    i++;
                }
                else if (char.IsLowSurrogate(c))
                {
                    return -1;
                }
            }
            string lower = s.ToLowerInvariant();
            int byteCount = Encoding.UTF8.GetByteCount(lower);
            if (byteCount > maxEnd - offset) return -1;
            return Encoding.UTF8.GetBytes(lower, 0, lower.Length, dst, offset);
        }

        // Pure-mscorlib RFC-1952 (GZip) + RFC-1951 (Deflate) decompressor so loading the
        // embedded language table does not pull System.dll (~2.8 MB private memory) into the process.
        static class TinyGzip
        {
            const int FastBits = 9;
            const int FastMask = (1 << FastBits) - 1;

            static readonly int[] LenBase = {
                3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31,
                35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258 };
            static readonly int[] LenExtra = {
                0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2,
                3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0 };
            static readonly int[] DistBase = {
                1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193,
                257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577 };
            static readonly int[] DistExtra = {
                0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6,
                7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13 };
            static readonly int[] CodeLenOrder = {
                16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };

            sealed class HuffTable
            {
                public int[] Fast;
                public int[] Count;
                public int[] Symbols;
            }

            sealed class BitReader
            {
                public readonly Stream S;
                public readonly byte[] Buf = new byte[16384];
                public int Pos, Len;
                public uint BitBuf;
                public int BitCount;

                public BitReader(Stream s) { this.S = s; }

                public int ReadByteAligned()
                {
                    BitBuf = 0;
                    BitCount = 0;
                    if (Pos < Len) return Buf[Pos++];
                    Pos = 0;
                    Len = S.Read(Buf, 0, Buf.Length);
                    if (Len <= 0) { Len = 0; return -1; }
                    return Buf[Pos++];
                }

                public void EnsureBits(int n)
                {
                    while (BitCount < n)
                    {
                        if (Pos >= Len)
                        {
                            Pos = 0;
                            Len = S.Read(Buf, 0, Buf.Length);
                            if (Len <= 0) { Len = 0; ThrowInvalid("Unexpected end of gzip stream."); }
                        }
                        BitBuf |= (uint)Buf[Pos++] << BitCount;
                        BitCount += 8;
                    }
                }

                public int ReadBits(int n)
                {
                    if (n == 0) return 0;
                    EnsureBits(n);
                    int v = (int)(BitBuf & ((1u << n) - 1u));
                    BitBuf >>= n;
                    BitCount -= n;
                    return v;
                }

                public void AlignToByte()
                {
                    int drop = BitCount & 7;
                    BitBuf >>= drop;
                    BitCount -= drop;
                }

                public int ReadUInt16Aligned()
                {
                    AlignToByte();
                    int lo = ReadBits(8);
                    int hi = ReadBits(8);
                    return lo | (hi << 8);
                }

                public uint ReadUInt32Aligned()
                {
                    AlignToByte();
                    uint b0 = (uint)ReadBits(8);
                    uint b1 = (uint)ReadBits(8);
                    uint b2 = (uint)ReadBits(8);
                    uint b3 = (uint)ReadBits(8);
                    return b0 | (b1 << 8) | (b2 << 16) | (b3 << 24);
                }

                public int Decode(HuffTable t)
                {
                    if (BitCount < 15)
                    {
                        while (BitCount <= 24)
                        {
                            if (Pos >= Len)
                            {
                                Pos = 0;
                                Len = S.Read(Buf, 0, Buf.Length);
                                if (Len <= 0) { Len = 0; break; }
                            }
                            BitBuf |= (uint)Buf[Pos++] << BitCount;
                            BitCount += 8;
                        }
                    }
                    int entry = t.Fast[BitBuf & FastMask];
                    if (entry != 0)
                    {
                        int blen = entry & 15;
                        if (blen > BitCount) ThrowInvalid("Unexpected end of Huffman stream.");
                        BitBuf >>= blen;
                        BitCount -= blen;
                        return entry >> 4;
                    }
                    return DecodeSlow(t);
                }

                public int DecodeSlow(HuffTable t)
                {
                    int code = 0, first = 0, index = 0;
                    for (int blen = 1; blen <= 15; blen++)
                    {
                        code |= ReadBits(1);
                        int c = t.Count[blen];
                        if (code - c < first)
                            return t.Symbols[index + (code - first)];
                        index += c;
                        first = (first + c) << 1;
                        code <<= 1;
                    }
                    ThrowInvalid("Invalid Huffman code.");
                    return -1;
                }
            }

            static HuffTable BuildTable(byte[] lengths, int offset, int numSyms, int[] fastBuf, int[] countBuf, int[] symBuf)
            {
                Array.Clear(countBuf, 0, 16);
                for (int i = 0; i < numSyms; i++) countBuf[lengths[offset + i]]++;
                countBuf[0] = 0;

                int[] offs = new int[16];
                int left = 1;
                for (int b = 1; b <= 15; b++)
                {
                    left = (left << 1) - countBuf[b];
                    if (left < 0) ThrowInvalid("Oversubscribed Huffman tree.");
                }
                int sum = 0;
                for (int b = 1; b <= 15; b++)
                {
                    offs[b] = sum;
                    sum += countBuf[b];
                }
                for (int i = 0; i < numSyms; i++)
                {
                    int l = lengths[offset + i];
                    if (l != 0) symBuf[offs[l]++] = i;
                }

                Array.Clear(fastBuf, 0, 1 << FastBits);
                int code = 0;
                int idx = 0;
                for (int b = 1; b <= FastBits; b++)
                {
                    int c = countBuf[b];
                    int step = 1 << b;
                    for (int j = 0; j < c; j++)
                    {
                        int sym = symBuf[idx++];
                        int rev = ReverseBits(code, b);
                        int val = (sym << 4) | b;
                        for (int k = rev; k < (1 << FastBits); k += step)
                            fastBuf[k] = val;
                        code++;
                    }
                    code <<= 1;
                }

                return new HuffTable { Fast = fastBuf, Count = countBuf, Symbols = symBuf };
            }

            static int ReverseBits(int v, int bits)
            {
                int r = 0;
                for (int i = 0; i < bits; i++) { r = (r << 1) | (v & 1); v >>= 1; }
                return r;
            }

            public static byte[] Decompress(Stream s, int maxOutput)
            {
                int expectedSize = -1;
                if (s.CanSeek && s.Length >= 18)
                {
                    long save = s.Position;
                    s.Position = s.Length - 4;
                    byte[] sz = new byte[4];
                    ReadExact(s, sz, 0, 4);
                    uint isz = (uint)ReadInt32LE(sz, 0);
                    // Deflate cannot grow its input more than 1032 times, so a size field
                    // that asks for more is damage, and nothing is reserved for it.
                    if (isz <= (uint)maxOutput && isz <= (ulong)s.Length * 1032UL) expectedSize = (int)isz;
                    s.Position = save;
                }

                var br = new BitReader(s);
                int id1 = br.ReadByteAligned(), id2 = br.ReadByteAligned(), cm = br.ReadByteAligned(), flg = br.ReadByteAligned();
                if (id1 != 0x1F || id2 != 0x8B || cm != 0x08 || (flg & 0xE0) != 0)
                    ThrowInvalid("Invalid gzip header.");
                for (int i = 0; i < 6; i++) if (br.ReadByteAligned() < 0) ThrowInvalid("Truncated gzip header.");
                if ((flg & 0x04) != 0)
                {
                    int xlen = br.ReadByteAligned() | (br.ReadByteAligned() << 8);
                    for (int i = 0; i < xlen; i++) if (br.ReadByteAligned() < 0) ThrowInvalid("Truncated gzip extra.");
                }
                if ((flg & 0x08) != 0) while (br.ReadByteAligned() > 0) { }
                if ((flg & 0x10) != 0) while (br.ReadByteAligned() > 0) { }
                if ((flg & 0x02) != 0) { br.ReadByteAligned(); br.ReadByteAligned(); }

                byte[] output = new byte[expectedSize >= 0 ? expectedSize : 65536];
                int outPos = 0;

                // Reusable Huffman decode tables (small Gen-0 arrays, zero LOH churn).
                var litFast = new int[1 << FastBits];
                var litCount = new int[16];
                var litSyms = new int[288];
                var distFast = new int[1 << FastBits];
                var distCount = new int[16];
                var distSyms = new int[32];
                var clFast = new int[1 << FastBits];
                var clCount = new int[16];
                var clSyms = new int[19];
                var codeLens = new byte[320];
                var clLens = new byte[19];

                bool finalBlock = false;
                while (!finalBlock)
                {
                    finalBlock = br.ReadBits(1) != 0;
                    int btype = br.ReadBits(2);
                    if (btype == 0)
                    {
                        int blen = br.ReadUInt16Aligned();
                        int nlen = br.ReadUInt16Aligned();
                        if ((blen ^ 0xFFFF) != nlen) ThrowInvalid("Invalid stored deflate block.");
                        EnsureCapacity(ref output, outPos + blen, maxOutput);
                        for (int i = 0; i < blen; i++) output[outPos++] = (byte)br.ReadBits(8);
                    }
                    else if (btype == 1 || btype == 2)
                    {
                        HuffTable litTable, distTable;
                        if (btype == 1)
                        {
                            for (int i = 0; i <= 143; i++) codeLens[i] = 8;
                            for (int i = 144; i <= 255; i++) codeLens[i] = 9;
                            for (int i = 256; i <= 279; i++) codeLens[i] = 7;
                            for (int i = 280; i <= 287; i++) codeLens[i] = 8;
                            for (int i = 288; i < 320; i++) codeLens[i] = 5;
                            litTable = BuildTable(codeLens, 0, 288, litFast, litCount, litSyms);
                            distTable = BuildTable(codeLens, 288, 32, distFast, distCount, distSyms);
                        }
                        else
                        {
                            int hlit = br.ReadBits(5) + 257;
                            int hdist = br.ReadBits(5) + 1;
                            int hclen = br.ReadBits(4) + 4;
                            if (hlit > 286 || hdist > 30) ThrowInvalid("Invalid dynamic Huffman header.");
                            Array.Clear(clLens, 0, 19);
                            for (int i = 0; i < hclen; i++) clLens[CodeLenOrder[i]] = (byte)br.ReadBits(3);
                            HuffTable clTable = BuildTable(clLens, 0, 19, clFast, clCount, clSyms);
                            int total = hlit + hdist;
                            int idx = 0;
                            while (idx < total)
                            {
                                int sym = br.Decode(clTable);
                                if (sym < 16)
                                {
                                    codeLens[idx++] = (byte)sym;
                                }
                                else
                                {
                                    byte val = 0;
                                    int rep;
                                    if (sym == 16)
                                    {
                                        if (idx == 0) ThrowInvalid("Invalid repeat code.");
                                        val = codeLens[idx - 1];
                                        rep = 3 + br.ReadBits(2);
                                    }
                                    else if (sym == 17)
                                    {
                                        rep = 3 + br.ReadBits(3);
                                    }
                                    else
                                    {
                                        rep = 11 + br.ReadBits(7);
                                    }
                                    if (idx + rep > total) ThrowInvalid("Code lengths exceed header.");
                                    for (int j = 0; j < rep; j++) codeLens[idx++] = val;
                                }
                            }
                            litTable = BuildTable(codeLens, 0, hlit, litFast, litCount, litSyms);
                            distTable = BuildTable(codeLens, hlit, hdist, distFast, distCount, distSyms);
                        }

                        // Localize hot bit-buffer state in registers for the inner inflate loop.
                        byte[] inBuf = br.Buf;
                        int inPos = br.Pos, inLen = br.Len;
                        uint bitBuf = br.BitBuf;
                        int bitCount = br.BitCount;
                        int[] lFast = litTable.Fast, dFast = distTable.Fast;

                        while (true)
                        {
                            if (bitCount < 15)
                            {
                                while (bitCount <= 24)
                                {
                                    if (inPos >= inLen)
                                    {
                                        inPos = 0;
                                        inLen = s.Read(inBuf, 0, inBuf.Length);
                                        if (inLen <= 0) { inLen = 0; break; }
                                    }
                                    bitBuf |= (uint)inBuf[inPos++] << bitCount;
                                    bitCount += 8;
                                }
                            }
                            int sym;
                            int entry = lFast[bitBuf & FastMask];
                            if (entry != 0)
                            {
                                int blen = entry & 15;
                                if (blen > bitCount) ThrowInvalid("Unexpected end of Huffman stream.");
                                bitBuf >>= blen;
                                bitCount -= blen;
                                sym = entry >> 4;
                            }
                            else
                            {
                                br.Pos = inPos; br.Len = inLen; br.BitBuf = bitBuf; br.BitCount = bitCount;
                                sym = br.DecodeSlow(litTable);
                                inPos = br.Pos; inLen = br.Len; bitBuf = br.BitBuf; bitCount = br.BitCount;
                            }

                            if (sym < 256)
                            {
                                if (outPos >= output.Length) EnsureCapacity(ref output, outPos + 1, maxOutput);
                                output[outPos++] = (byte)sym;
                            }
                            else if (sym == 256)
                            {
                                break;
                            }
                            else
                            {
                                int li = sym - 257;
                                if (li >= LenBase.Length) ThrowInvalid("Invalid length symbol.");
                                int le = LenExtra[li];
                                int mlen = LenBase[li];
                                if (le > 0)
                                {
                                    if (bitCount < le)
                                    {
                                        while (bitCount < le)
                                        {
                                            if (inPos >= inLen)
                                            {
                                                inPos = 0;
                                                inLen = s.Read(inBuf, 0, inBuf.Length);
                                                if (inLen <= 0) { inLen = 0; ThrowInvalid("Unexpected end of gzip stream."); }
                                            }
                                            bitBuf |= (uint)inBuf[inPos++] << bitCount;
                                            bitCount += 8;
                                        }
                                    }
                                    mlen += (int)(bitBuf & ((1u << le) - 1u));
                                    bitBuf >>= le;
                                    bitCount -= le;
                                }

                                if (bitCount < 15)
                                {
                                    while (bitCount <= 24)
                                    {
                                        if (inPos >= inLen)
                                        {
                                            inPos = 0;
                                            inLen = s.Read(inBuf, 0, inBuf.Length);
                                            if (inLen <= 0) { inLen = 0; break; }
                                        }
                                        bitBuf |= (uint)inBuf[inPos++] << bitCount;
                                        bitCount += 8;
                                    }
                                }
                                int di;
                                int deEntry = dFast[bitBuf & FastMask];
                                if (deEntry != 0)
                                {
                                    int blen = deEntry & 15;
                                    if (blen > bitCount) ThrowInvalid("Unexpected end of Huffman stream.");
                                    bitBuf >>= blen;
                                    bitCount -= blen;
                                    di = deEntry >> 4;
                                }
                                else
                                {
                                    br.Pos = inPos; br.Len = inLen; br.BitBuf = bitBuf; br.BitCount = bitCount;
                                    di = br.DecodeSlow(distTable);
                                    inPos = br.Pos; inLen = br.Len; bitBuf = br.BitBuf; bitCount = br.BitCount;
                                }
                                if (di >= DistBase.Length) ThrowInvalid("Invalid distance symbol.");
                                int de = DistExtra[di];
                                int dist = DistBase[di];
                                if (de > 0)
                                {
                                    while (bitCount < de)
                                    {
                                        if (inPos >= inLen)
                                        {
                                            inPos = 0;
                                            inLen = s.Read(inBuf, 0, inBuf.Length);
                                            if (inLen <= 0) { inLen = 0; ThrowInvalid("Unexpected end of gzip stream."); }
                                        }
                                        bitBuf |= (uint)inBuf[inPos++] << bitCount;
                                        bitCount += 8;
                                    }
                                    dist += (int)(bitBuf & ((1u << de) - 1u));
                                    bitBuf >>= de;
                                    bitCount -= de;
                                }
                                if (dist > outPos) ThrowInvalid("Invalid match distance.");
                                if (outPos + mlen > output.Length) EnsureCapacity(ref output, outPos + mlen, maxOutput);
                                if (dist >= mlen)
                                {
                                    Buffer.BlockCopy(output, outPos - dist, output, outPos, mlen);
                                    outPos += mlen;
                                }
                                else
                                {
                                    int src = outPos - dist;
                                    for (int k = 0; k < mlen; k++) output[outPos++] = output[src + k];
                                }
                            }
                        }
                        br.Pos = inPos; br.Len = inLen; br.BitBuf = bitBuf; br.BitCount = bitCount;
                    }
                    else
                    {
                        ThrowInvalid("Invalid deflate block type.");
                    }
                }

                uint expectedCrc = br.ReadUInt32Aligned();
                uint trailerSize = br.ReadUInt32Aligned();
                if ((uint)outPos != trailerSize) ThrowInvalid("GZip size mismatch.");
                if (ComputeCrc32(output, outPos) != expectedCrc) ThrowInvalid("GZip CRC mismatch.");

                if (outPos != output.Length)
                {
                    var trimmed = new byte[outPos];
                    Buffer.BlockCopy(output, 0, trimmed, 0, outPos);
                    return trimmed;
                }
                return output;
            }

            static void EnsureCapacity(ref byte[] buf, int needed, int maxOutput)
            {
                if (needed <= buf.Length) return;
                if (needed > maxOutput) ThrowInvalid("Decompressed language table exceeds limit.");
                int cap = buf.Length == 0 ? 65536 : buf.Length;
                while (cap < needed)
                {
                    cap = cap > maxOutput / 2 ? maxOutput : cap << 1;
                }
                var next = new byte[cap];
                Buffer.BlockCopy(buf, 0, next, 0, buf.Length);
                buf = next;
            }

            static uint ComputeCrc32(byte[] data, int len)
            {
                uint[] tab = new uint[256];
                for (uint i = 0; i < 256; i++)
                {
                    uint c = i;
                    for (int k = 0; k < 8; k++) c = (c & 1) != 0 ? (0xEDB88320u ^ (c >> 1)) : (c >> 1);
                    tab[i] = c;
                }
                uint crc = 0xFFFFFFFFu;
                for (int i = 0; i < len; i++)
                    crc = tab[(crc ^ data[i]) & 0xFF] ^ (crc >> 8);
                return crc ^ 0xFFFFFFFFu;
            }
        }
    }

    // Tracks what kind of line is being typed. A line is either English with a few Vietnamese
    // words put in, or Vietnamese with some English words put in. Every finished word is
    // evidence for one of the two, older words count less, and the kind of line then sets how
    // likely the next word is to be Vietnamese.
    // Words put into a line of the other language are content words ("test", "phở"), not
    // grammar words ("the", "của"). So a word's score is capped when it is read as put in,
    // which makes one "the" or "của" strong evidence about the line.
    // A two-state chain that only looked at the word before (v0.3.0 to v0.3.3) could not get
    // sure enough of an English sentence: "I like hats" came out as "I like hát".
    // eval\run-tune.cmd searches the numbers on public chat text, English messages, the
    // mixed lines and the trap lines together. eval\run-eval.cmd (method F) has the first search.
    public sealed class LangContext
    {
        public const double DefaultInsertVi = 0.02;  // share of Vietnamese words in an English line
        public const double DefaultInsertEn = 0.2;   // share of English words in a Vietnamese line
        public const double DefaultDecay = 0.9;      // weight kept by a word for each word after it
        public const double DefaultPriorVi = 0.5;    // chance that a new line is a Vietnamese line
        public const double DefaultCap = 4.0;        // highest score of a word put into the other language

        readonly double insVi, keepEn, insEn, keepVi, decay, priorE, priorV, cap; // log10, except decay
        double accE, accV;       // evidence from the words before the last one (log10)
        double lastE, lastV;     // evidence from the last word
        double lastEn, lastVi;   // the last word's own scores
        double lastBonus;        // the pair bonus the last word got with the word before it
        bool has;

        public LangContext() : this(DefaultInsertVi, DefaultInsertEn, DefaultDecay, DefaultPriorVi, DefaultCap) { }

        public LangContext(double insertVi, double insertEn, double decay, double priorVi, double cap)
        {
            this.cap = cap;
            insVi = Math.Log10(insertVi); keepEn = Math.Log10(1 - insertVi);
            insEn = Math.Log10(insertEn); keepVi = Math.Log10(1 - insertEn);
            priorE = Math.Log10(1 - priorVi); priorV = Math.Log10(priorVi);
            this.decay = decay;
        }

        public void Reset() { has = false; accE = accV = 0; }

        // Adds one word. Returns true when the word is more likely Vietnamese.
        // prevVi is set to the re-decided language of the word before, using this word as
        // evidence about the line; it is null when there is no word before.
        public bool Step(double emitEn, double emitVi, out bool? prevVi)
        {
            return Step(emitEn, emitVi, 0, out prevVi);
        }

        // pairBonus is added to the Vietnamese reading of this word and of the word before,
        // when the two form a known Vietnamese pair.
        public bool Step(double emitEn, double emitVi, double pairBonus, out bool? prevVi)
        {
            prevVi = null;
            double wordE = LogAdd(keepEn + emitEn, insVi + Math.Min(emitVi, cap) + pairBonus); // this word, given an English line
            double wordV = LogAdd(keepVi + emitVi + pairBonus, insEn + Math.Min(emitEn, cap)); // this word, given a Vietnamese line
            if (has)
            {
                prevVi = IsVi(priorE + accE + wordE, priorV + accV + wordV, lastEn, lastVi, Math.Max(lastBonus, pairBonus));
                accE = decay * (accE + lastE);
                accV = decay * (accV + lastV);
                double m = Math.Max(accE, accV); // keep the numbers small
                accE -= m;
                accV -= m;
            }
            bool vi = IsVi(priorE + accE, priorV + accV, emitEn, emitVi, pairBonus);
            lastE = wordE;
            lastV = wordV;
            lastEn = emitEn;
            lastVi = emitVi;
            lastBonus = pairBonus;
            has = true;
            return vi;
        }

        // lineE and lineV are the log10 weights of an English and a Vietnamese line.
        bool IsVi(double lineE, double lineV, double emitEn, double emitVi, double bonus)
        {
            return LogAdd(lineE + insVi + Math.Min(emitVi, cap), lineV + keepVi + emitVi) + bonus
                >= LogAdd(lineE + keepEn + emitEn, lineV + insEn + Math.Min(emitEn, cap));
        }

        static double LogAdd(double a, double b)
        {
            double m, diff;
            if (a >= b) { m = a; diff = b - a; }
            else { m = b; diff = a - b; }
            if (diff <= -16.0) return m;
            return m + Math.Log10(1.0 + Math.Pow(10.0, diff));
        }
    }
}
