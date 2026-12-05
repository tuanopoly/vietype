// Vietnamese input engine. Pure functions, no I/O.
// Process(word, key) takes the word currently on screen and one typed key,
// and returns what the word should become.

using System;

namespace Vietype
{
    public enum InputMethod { Telex, Vni }

    public static class Engine
    {
        const byte None = 0, Circ = 1, Breve = 2, Horn = 3, Stroke = 4;

        // 12 vowel rows x 6 tones: none, sac, huyen, hoi, nga, nang.
        public const string Lower =
            "aáàảãạ" + "ăắằẳẵặ" + "âấầẩẫậ" + "eéèẻẽẹ" + "êếềểễệ" + "iíìỉĩị" +
            "oóòỏõọ" + "ôốồổỗộ" + "ơớờởỡợ" + "uúùủũụ" + "ưứừửữự" + "yýỳỷỹỵ";
        public const string Upper =
            "AÁÀẢÃẠ" + "ĂẮẰẲẴẶ" + "ÂẤẦẨẪẬ" + "EÉÈẺẼẸ" + "ÊẾỀỂỄỆ" + "IÍÌỈĨỊ" +
            "OÓÒỎÕỌ" + "ÔỐỒỔỖỘ" + "ƠỚỜỞỠỢ" + "UÚÙỦŨỤ" + "ƯỨỪỬỮỰ" + "YÝỲỶỸỴ";

        static readonly char[] RowBase = { 'a', 'a', 'a', 'e', 'e', 'i', 'o', 'o', 'o', 'u', 'u', 'y' };
        static readonly byte[] RowMod = { None, Breve, Circ, None, Circ, None, None, Circ, Horn, None, Horn, None };

        // Direct lookup for every Vietnamese vowel and đ/Đ (all codepoints < 0x1F00):
        // 0 = other, 1..72 = Lower[info-1], 73..144 = Upper[info-73], 254 = 'đ', 255 = 'Đ'.
        static readonly byte[] CharInfo = BuildCharInfo();

        // Single-letter initials: b c d g h k l m n p q r s t v x z
        const int Init1Mask =
            (1 << ('b' - 'a')) | (1 << ('c' - 'a')) | (1 << ('d' - 'a')) | (1 << ('g' - 'a')) |
            (1 << ('h' - 'a')) | (1 << ('k' - 'a')) | (1 << ('l' - 'a')) | (1 << ('m' - 'a')) |
            (1 << ('n' - 'a')) | (1 << ('p' - 'a')) | (1 << ('q' - 'a')) | (1 << ('r' - 'a')) |
            (1 << ('s' - 'a')) | (1 << ('t' - 'a')) | (1 << ('v' - 'a')) | (1 << ('x' - 'a')) |
            (1 << ('z' - 'a'));

        // Vowel rows encoded 1..12 so 1-3 vowels pack cleanly into 12 bits (no collisions).
        const int R_a = 1, R_aw = 2, R_aa = 3, R_e = 4, R_ee = 5, R_i = 6,
                  R_o = 7, R_oo = 8, R_ow = 9, R_u = 10, R_uw = 11, R_y = 12;

        struct VChar
        {
            public char B;      // base letter, lower case
            public byte Mod;    // None, Circ, Breve, Horn, Stroke
            public byte Tone;   // 0..5
            public bool Up;     // upper case
        }

        [ThreadStatic]
        static VChar[] tlsWork;
        [ThreadStatic]
        static char[] tlsOut;

        static byte[] BuildCharInfo()
        {
            var t = new byte[0x1F00];
            for (int i = 0; i < Lower.Length; i++)
            {
                t[Lower[i]] = (byte)(i + 1);
                t[Upper[i]] = (byte)(i + 73);
            }
            t['đ'] = 254;
            t['Đ'] = 255;
            return t;
        }

        // Composer calls this when it drops a word, so the work buffers hold no typed text.
        internal static void Scrub()
        {
            VChar[] w = tlsWork;
            if (w != null) Array.Clear(w, 0, w.Length);
            char[] o = tlsOut;
            if (o != null) Array.Clear(o, 0, o.Length);
        }

        static VChar[] GetWorkBuffer(int minLen)
        {
            VChar[] buf = tlsWork;
            if (buf == null || buf.Length < minLen)
            {
                int cap = 128;
                while (cap < minLen) cap <<= 1;
                buf = new VChar[cap];
                tlsWork = buf;
            }
            return buf;
        }

        static char[] GetOutBuffer(int minLen)
        {
            char[] buf = tlsOut;
            if (buf == null || buf.Length < minLen)
            {
                int cap = 128;
                while (cap < minLen) cap <<= 1;
                buf = new char[cap];
                tlsOut = buf;
            }
            return buf;
        }

        // Fast helpers for Composer and LangModel.
        internal static bool IsVowelChar(char c)
        {
            if (c < 0x1F00)
            {
                byte info = CharInfo[c];
                return info != 0 && info <= 144;
            }
            return false;
        }

        // Returns 0..11 vowel row for any Vietnamese vowel (upper or lower), or -1 otherwise.
        internal static int VowelRow(char c)
        {
            if (c < 0x1F00)
            {
                byte info = CharInfo[c];
                if (info != 0 && info <= 144)
                    return (info <= 72 ? info - 1 : info - 73) / 6;
            }
            return -1;
        }

        internal static bool HasVowelChars(char[] buf, int len)
        {
            for (int i = 0; i < len; i++)
                if (IsVowelChar(buf[i])) return true;
            return false;
        }

        internal static bool HasMarksChars(char[] buf, int len)
        {
            for (int i = 0; i < len; i++)
                if (buf[i] > 127) return true;
            return false;
        }

        public static string Process(string word, char key, InputMethod method, bool newStyle)
        {
            int p = DigitPrefix(word);
            int n = word.Length - p;
            VChar[] w = GetWorkBuffer(n + 2);
            for (int i = 0; i < n; i++) DecomposeChar(word[p + i], out w[i]);
            StepKey(w, ref n, key, method, newStyle);
            char[] dst = GetOutBuffer(p + n);
            for (int i = 0; i < p; i++) dst[i] = word[i];
            Compose(w, n, dst, p);
            return new string(dst, 0, p + n);
        }

        // The count of digits at the start: 3 in "100củ". A number stuck to the front of a word
        // is not part of the syllable, so the rules below see only what follows it.
        internal static int DigitPrefix(char[] word, int len)
        {
            int p = 0;
            while (p < len && word[p] >= '0' && word[p] <= '9') p++;
            return p;
        }

        static int DigitPrefix(string word)
        {
            int p = 0;
            while (p < word.Length && word[p] >= '0' && word[p] <= '9') p++;
            return p;
        }

        // Single-pass step for Composer.Letter: decomposes once, applies key, checks
        // HasVowel / CanStartVietnamese / HasMarks on the same buffer, and writes the
        // composed characters into outBuf. Returns true when the output equals word + key.
        internal static bool ProcessStep(
            char[] word, int wordLen, char key, InputMethod method, bool newStyle,
            bool checkCanStart, char[] outBuf, out int outLen,
            out bool hasVowel, out bool canStart, out bool hasMarks)
        {
            int p = DigitPrefix(word, wordLen);
            VChar[] w = GetWorkBuffer(wordLen - p + 2);
            Decompose(word, p, wordLen - p, w);
            int n = wordLen - p;
            bool done = StepKey(w, ref n, key, method, newStyle);

            hasVowel = false;
            hasMarks = false;
            canStart = true;
            if (checkCanStart)
            {
                for (int i = 0; i < n; i++)
                {
                    if (IsVowel(w[i].B)) { hasVowel = true; break; }
                }
                if (hasVowel)
                {
                    int vs, ve;
                    canStart = Parse(w, n, out vs, out ve, false, true);
                    if (!canStart)
                    {
                        for (int i = 0; i < n; i++)
                        {
                            if (w[i].Mod != None || w[i].Tone != 0) { hasMarks = true; break; }
                        }
                    }
                }
            }

            for (int i = 0; i < p; i++) outBuf[i] = word[i];
            Compose(w, n, outBuf, p);
            n += p;
            outLen = n;
            if (!done && n == wordLen + 1 && outBuf[wordLen] == key)
            {
                bool same = true;
                for (int i = 0; i < wordLen; i++)
                    if (outBuf[i] != word[i]) { same = false; break; }
                if (same) return true;
            }
            if (n == wordLen + 1 && outBuf[wordLen] == key)
            {
                for (int i = 0; i < wordLen; i++)
                    if (outBuf[i] != word[i]) return false;
                return true;
            }
            return false;
        }

        // Folds raw keys into their Telex/VNI form in a single VChar buffer with no intermediate strings.
        internal static int FoldInto(char[] keys, int keysLen, InputMethod method, bool newStyle, char[] outBuf)
        {
            int p = DigitPrefix(keys, keysLen);
            VChar[] w = GetWorkBuffer(keysLen - p + 2);
            int n = 0;
            for (int i = p; i < keysLen; i++)
                StepKey(w, ref n, keys[i], method, newStyle);
            for (int i = 0; i < p; i++) outBuf[i] = keys[i];
            Compose(w, n, outBuf, p);
            return p + n;
        }

        static bool StepKey(VChar[] w, ref int n, char key, InputMethod method, bool newStyle)
        {
            bool done = method == InputMethod.Telex ? Telex(w, ref n, key, newStyle) : Vni(w, ref n, key, newStyle);
            if (!done)
            {
                w[n++] = Lit(key);
                Normalize(w, n, newStyle);
            }
            return done;
        }

        // True while the word could still grow into a Vietnamese syllable: a known initial,
        // then a known vowel cluster, then a known final. "tô" and "ngh" pass, "tôl" does not.
        // A last letter typed several times also passes: "ơiii", "vậyyy", "lắmmm".
        public static bool CanStartVietnamese(string word)
        {
            if (string.IsNullOrEmpty(word)) return true;
            char[] a = word.ToCharArray();
            return CanStartVietnamese(a, a.Length);
        }

        internal static bool CanStartVietnamese(char[] word, int len)
        {
            int p = DigitPrefix(word, len);
            len -= p;
            if (len == 0) return true;
            VChar[] w = GetWorkBuffer(len);
            Decompose(word, p, len, w);
            int vs, ve;
            return Parse(w, len, out vs, out ve, false, true);
        }

        // True for a word with a vowel that is spelled the way people write in chat: a chat
        // initial or final ("zậy", "khók", "cũg"), a last letter typed several times ("ơiii"),
        // or a syllable the strict check refuses ("mắ", "cíu"). LangModel asks at word end.
        public static bool IsChatSpelling(string word)
        {
            if (string.IsNullOrEmpty(word)) return false;
            char[] a = word.ToCharArray();
            return IsChatSpelling(a, a.Length);
        }

        internal static bool IsChatSpelling(char[] word, int len)
        {
            int p = DigitPrefix(word, len);
            len -= p;
            if (len == 0) return false;
            VChar[] w = GetWorkBuffer(len);
            Decompose(word, p, len, w);
            return IsChatSpellingCore(w, len);
        }

        static bool IsChatSpellingCore(VChar[] w, int n)
        {
            int vs, ve;
            if (!Parse(w, n, out vs, out ve, true, true) || ve == vs) return false;
            int tones = 0;
            for (int i = 0; i < n; i++) if (w[i].Tone != 0) tones++;
            if (tones > 1) return false;
            // "nhaa", "saoo", "hoaa": a last vowel typed twice is drawn out, not "nhâ" or "saô".
            VChar last = w[n - 1];
            if (tones == 0 && last.Mod == Circ && (last.B == 'a' || ve - vs > 1)) return false;
            return true;
        }

        // Stricter Vietnamese syllable check used at word end to restore English words.
        public static bool IsValidVietnamese(string word)
        {
            if (string.IsNullOrEmpty(word)) return false;
            char[] a = word.ToCharArray();
            return IsValidVietnamese(a, a.Length);
        }

        internal static bool IsValidVietnamese(char[] word, int len)
        {
            int p = DigitPrefix(word, len);
            len -= p;
            if (len == 0) return false;
            VChar[] w = GetWorkBuffer(len);
            Decompose(word, p, len, w);
            return IsValidVietnameseCore(w, len);
        }

        static bool IsValidVietnameseCore(VChar[] w, int n)
        {
            int vs, ve;
            if (!Parse(w, n, out vs, out ve, false, false) || ve == vs) return false;

            for (int i = 0; i < vs; i++)
            {
                if (w[i].Tone != 0) return false;
                if (w[i].Mod != None && !(i == 0 && vs == 1 && w[0].B == 'd' && w[0].Mod == Stroke))
                    return false;
            }
            for (int i = ve; i < n; i++)
            {
                if (w[i].Tone != 0 || w[i].Mod != None) return false;
            }

            int tone = 0;
            int toneCount = 0;
            int vKey = 0;
            for (int i = vs; i < ve; i++)
            {
                if (w[i].Tone != 0) { tone = w[i].Tone; toneCount++; }
                int row = VowelRowFor(w[i].B, w[i].Mod);
                if (row < 0) return false;
                vKey = (vKey << 4) | (row + 1);
            }
            if (toneCount > 1) return false;

            // Chat initials are not dictionary Vietnamese.
            if (vs == 1 && (w[0].B == 'z' || w[0].B == 'q')) return false;
            if (vs == 2 && w[0].B == 'd' && w[1].B == 'z') return false;

            int flen = n - ve;
            bool hasFinal = flen > 0;

            // Stopped finals (c, ch, p, t) only take sac (1) or nang (5).
            bool isStopped = (flen == 1 && (w[ve].B == 'c' || w[ve].B == 'p' || w[ve].B == 't')) ||
                             (flen == 2 && w[ve].B == 'c' && w[ve + 1].B == 'h');
            if (isStopped && tone != 1 && tone != 5)
                return false;

            // Initial spelling rules (c/k, g/gh, ng/ngh, gi, qu).
            char fv = w[vs].B;
            if (vs == 1)
            {
                char i0 = w[0].B;
                if (i0 == 'c' && (fv == 'e' || fv == 'i' || fv == 'y')) return false;
                if (i0 == 'g' && (fv == 'e' || fv == 'y')) return false;
            }
            else if (vs == 2)
            {
                char i0 = w[0].B, i1 = w[1].B;
                if (i0 == 'n' && i1 == 'g' && (fv == 'e' || fv == 'i' || fv == 'y')) return false;
                if (i0 == 'g' && i1 == 'h' && fv != 'e' && fv != 'i') return false;
                if (i0 == 'g' && i1 == 'i' && (fv == 'i' || fv == 'y')) return false;
                if (i0 == 'q' && i1 == 'u' && (fv == 'u' || IsDisallowedAfterQu(w, vs, ve - vs))) return false;
            }
            else if (vs == 3)
            {
                // Only 3-letter initial is "ngh".
                if (fv != 'e' && fv != 'i') return false;
            }

            // Allowed vowel clusters and open/closed syllable constraints.
            if (vKey == ((R_o << 4) | R_o))
            {
                if (!((flen == 1 && w[ve].B == 'c') || (flen == 2 && w[ve].B == 'n' && w[ve + 1].B == 'g')))
                    return false;
            }
            else if (IsOpenOrClosedVowel(vKey))
            {
                // Valid with or without a final consonant.
            }
            else if (IsClosedOnlyVowel(vKey))
            {
                if (!hasFinal) return false;
                if (vKey == ((R_y << 4) | R_ee) && vs != 0 && !(vs == 2 && w[0].B == 'q' && w[1].B == 'u'))
                    return false;
            }
            else if (IsOpenOnlyVowel(vKey))
            {
                if (hasFinal) return false;
                if (vKey == ((R_y << 8) | (R_ee << 4) | R_u) && vs != 0) return false;
                if (vKey == ((R_u << 4) | R_ow) &&
                    !((vs == 1 && w[0].B == 'h') ||
                      (vs == 2 && w[1].B == 'h' && (w[0].B == 'k' || w[0].B == 't'))))
                    return false; // huơ, khuơ, thuở
            }
            else
            {
                return false;
            }

            // Palatal finals ch and nh only follow front/unrounded vowel nuclei.
            if (flen == 2 && w[ve + 1].B == 'h' && (w[ve].B == 'c' || w[ve].B == 'n') && !IsPalatalFinalVowel(vKey))
                return false;

            return true;
        }

        static bool IsOpenOrClosedVowel(int k)
        {
            switch (k)
            {
                case R_a: case R_e: case R_ee: case R_i: case R_o: case R_oo:
                case R_ow: case R_u: case R_uw: case R_y:
                case (R_o << 4) | R_a:
                case (R_o << 4) | R_e:
                case (R_u << 4) | R_ee:
                case (R_u << 4) | R_y:
                    return true;
                default: return false;
            }
        }

        static bool IsClosedOnlyVowel(int k)
        {
            switch (k)
            {
                case R_aw: case R_aa:
                case (R_i << 4) | R_ee:
                case (R_o << 4) | R_aw:
                case (R_u << 4) | R_aa:
                case (R_u << 4) | R_oo:
                case (R_uw << 4) | R_ow:
                case (R_y << 4) | R_ee:
                case (R_u << 8) | (R_y << 4) | R_ee:
                    return true;
                default: return false;
            }
        }

        static bool IsOpenOnlyVowel(int k)
        {
            switch (k)
            {
                case (R_a << 4) | R_i:
                case (R_a << 4) | R_o:
                case (R_a << 4) | R_u:
                case (R_aa << 4) | R_u:
                case (R_a << 4) | R_y:
                case (R_aa << 4) | R_y:
                case (R_e << 4) | R_o:
                case (R_ee << 4) | R_u:
                case (R_i << 4) | R_a:
                case (R_i << 4) | R_u:
                case (R_o << 4) | R_i:
                case (R_oo << 4) | R_i:
                case (R_ow << 4) | R_i:
                case (R_u << 4) | R_a:
                case (R_uw << 4) | R_a:
                case (R_u << 4) | R_i:
                case (R_uw << 4) | R_i:
                case (R_u << 4) | R_ow:
                case (R_uw << 4) | R_u:
                case (R_y << 4) | R_u:
                case (R_o << 8) | (R_a << 4) | R_i:
                case (R_o << 8) | (R_a << 4) | R_y:
                case (R_o << 8) | (R_e << 4) | R_o:
                case (R_u << 8) | (R_aa << 4) | R_y:
                case (R_u << 8) | (R_oo << 4) | R_i:
                case (R_uw << 8) | (R_ow << 4) | R_i:
                case (R_uw << 8) | (R_ow << 4) | R_u:
                case (R_u << 8) | (R_y << 4) | R_a:
                case (R_u << 8) | (R_y << 4) | R_u:
                case (R_i << 8) | (R_ee << 4) | R_u:
                case (R_y << 8) | (R_ee << 4) | R_u:
                    return true;
                default: return false;
            }
        }

        static bool IsPalatalFinalVowel(int k)
        {
            switch (k)
            {
                case R_a:
                case (R_o << 4) | R_a:
                case R_ee:
                case (R_u << 4) | R_ee:
                case R_i:
                case R_y:
                case (R_u << 4) | R_y:
                    return true;
                default: return false;
            }
        }

        static bool IsDisallowedAfterQu(VChar[] w, int s, int len)
        {
            if (len == 2)
            {
                int k = (w[s].B << 8) | w[s + 1].B;
                return k == (('o' << 8) | 'a') || k == (('o' << 8) | 'e') || k == (('e' << 8) | 'u');
            }
            if (len == 3)
            {
                int k = (w[s].B << 16) | (w[s + 1].B << 8) | w[s + 2].B;
                return k == (('o' << 16) | ('a' << 8) | 'i') ||
                       k == (('o' << 16) | ('a' << 8) | 'y') ||
                       k == (('o' << 16) | ('e' << 8) | 'o') ||
                       k == (('i' << 16) | ('e' << 8) | 'u') ||
                       k == (('y' << 16) | ('e' << 8) | 'u');
            }
            return false;
        }

        static int VowelRowFor(char b, byte mod)
        {
            switch (b)
            {
                case 'a': return mod == None ? 0 : mod == Breve ? 1 : mod == Circ ? 2 : -1;
                case 'e': return mod == None ? 3 : mod == Circ ? 4 : -1;
                case 'i': return mod == None ? 5 : -1;
                case 'o': return mod == None ? 6 : mod == Circ ? 7 : mod == Horn ? 8 : -1;
                case 'u': return mod == None ? 9 : mod == Horn ? 10 : -1;
                case 'y': return mod == None ? 11 : -1;
                default: return -1;
            }
        }

        static bool Telex(VChar[] w, ref int n, char key, bool ns)
        {
            char lk = (key >= 'A' && key <= 'Z') ? (char)(key + 32) : key;
            switch (lk)
            {
                case 's': return ApplyTone(w, ref n, 1, key, ns);
                case 'f': return ApplyTone(w, ref n, 2, key, ns);
                case 'r': return ApplyTone(w, ref n, 3, key, ns);
                case 'x': return ApplyTone(w, ref n, 4, key, ns);
                case 'j': return ApplyTone(w, ref n, 5, key, ns);
                case 'z': return ApplyTone(w, ref n, 0, key, ns);
                case 'a': return ApplyCirc(w, ref n, 'a', key, ns);
                case 'e': return ApplyCirc(w, ref n, 'e', key, ns);
                case 'o': return ApplyCirc(w, ref n, 'o', key, ns);
                case 'w': return ApplyW(w, ref n, key, ns);
                case 'd': return ApplyStroke(w, ref n, key);
            }
            return false;
        }

        static bool Vni(VChar[] w, ref int n, char key, bool ns)
        {
            switch (key)
            {
                case '1': return ApplyTone(w, ref n, 1, key, ns);
                case '2': return ApplyTone(w, ref n, 2, key, ns);
                case '3': return ApplyTone(w, ref n, 3, key, ns);
                case '4': return ApplyTone(w, ref n, 4, key, ns);
                case '5': return ApplyTone(w, ref n, 5, key, ns);
                case '0': return ApplyTone(w, ref n, 0, key, ns);
                case '6': return ApplyCirc(w, ref n, '*', key, ns);
                case '7':
                    {
                        int vs, ve;
                        if (!Parse(w, n, out vs, out ve, false, false) || ve == vs) return false;
                        return ApplyHorn(w, ref n, vs, ve, key, false, ns);
                    }
                case '8': return ApplyBreve(w, ref n, key, ns);
                case '9': return ApplyStroke(w, ref n, key);
            }
            return false;
        }

        // How many more times the last letter must be typed before a tone key reaches back
        // over it. 2 means three of the same letter in all.
        const int DrawnOutMin = 2;

        // Tone 0 removes the tone. Typing the same tone key twice removes the
        // tone and keeps the key as a letter, so "ass" gives "as".
        static bool ApplyTone(VChar[] w, ref int n, byte tone, char key, bool ns)
        {
            int vs, ve;
            int cn = n; // where the word ends for the tone: before an i, u or y typed again
            if (!Parse(w, n, out vs, out ve, true, false) || ve == vs) // "khoks" gives "khók"
            {
                // A last letter typed three times or more: "ruiiif" gives "rùiii" and "lawmmms"
                // gives "lắmmm". The tone goes where it stands in "rùi" and "lắm". Twice is not
                // enough, because English doubles its letters: "apps", "butts", "iris".
                int ce, fe;
                if (!Parse(w, n, out vs, out ve, out ce, out fe, true, true) || ve == vs) return false;
                if (ve - ce + n - fe < DrawnOutMin) return false;
                if (ce < ve) { ve = ce; cn = ce; }
            }
            byte cur = 0;
            for (int i = 0; i < n; i++) if (w[i].Tone != 0) cur = w[i].Tone;
            if (tone == 0)
            {
                if (cur == 0) return false;
                ClearTones(w, n);
                return true;
            }
            ClearTones(w, n);
            if (cur == tone)
            {
                w[n++] = Lit(key);
                return true;
            }
            w[TonePos(w, cn, vs, ve, ns)].Tone = tone;
            return true;
        }

        // target is 'a', 'e' or 'o' for Telex, '*' for any of them (VNI 6).
        static bool ApplyCirc(VChar[] w, ref int n, char target, char key, bool ns)
        {
            int vs, ve;
            if (!Parse(w, n, out vs, out ve, false, false) || ve == vs) return false;
            int idx = -1;
            for (int i = ve - 1; i >= vs; i--)
            {
                char b = w[i].B;
                if (target == '*' ? (b == 'a' || b == 'e' || b == 'o') : b == target) { idx = i; break; }
            }
            if (idx < 0) return false;
            if (w[idx].Mod == Circ)
            {
                w[idx].Mod = None;
                w[n++] = Lit(key);
            }
            else
            {
                w[idx].Mod = Circ;
            }
            Normalize(w, n, ns);
            return true;
        }

        static bool ApplyBreve(VChar[] w, ref int n, char key, bool ns)
        {
            int vs, ve;
            if (!Parse(w, n, out vs, out ve, false, false) || ve == vs) return false;
            int idx = -1;
            for (int i = ve - 1; i >= vs; i--) if (w[i].B == 'a') { idx = i; break; }
            if (idx < 0) return false;
            if (w[idx].Mod == Breve)
            {
                w[idx].Mod = None;
                w[n++] = Lit(key);
            }
            else
            {
                w[idx].Mod = Breve;
            }
            Normalize(w, n, ns);
            return true;
        }

        // Telex w: horn on u/o, breve on a, or a bare "ư" when the word has no vowel yet.
        static bool ApplyW(VChar[] w, ref int n, char key, bool ns)
        {
            int vs, ve;
            if (!Parse(w, n, out vs, out ve, false, false)) return false;
            if (ve == vs)
            {
                for (int i = 0; i < n; i++) if (IsVowel(w[i].B)) return false;
                w[n++] = new VChar { B = 'u', Mod = Horn, Tone = 0, Up = key >= 'A' && key <= 'Z' };
                return true;
            }
            return ApplyHorn(w, ref n, vs, ve, key, true, ns);
        }

        static bool ApplyHorn(VChar[] w, ref int n, int vs, int ve, char key, bool telex, bool ns)
        {
            for (int i = vs; i + 1 < ve; i++)
            {
                if (w[i].B == 'u' && w[i + 1].B == 'o')
                {
                    // At the end of a syllable the horn goes on the "o" alone: thuở, huơ.
                    // Normalize adds the horn on the "u" when a final or a third vowel
                    // follows: thương, người, rượu. A "ư" typed on purpose stays ("wow").
                    bool open = i + 2 == n && w[i].Mod == None;
                    if (w[i + 1].Mod == Horn && (w[i].Mod == Horn || open))
                    {
                        w[i].Mod = None;
                        w[i + 1].Mod = None;
                        w[n++] = Lit(key);
                    }
                    else
                    {
                        w[i].Mod = open ? None : Horn;
                        w[i + 1].Mod = Horn;
                    }
                    Normalize(w, n, ns);
                    return true;
                }
            }

            int idx = -1;
            if (telex && ve - vs >= 2 && w[vs].B == 'o' && w[vs + 1].B == 'a')
            {
                idx = vs + 1; // "oa" + w gives "oă", as in "hoặc"
            }
            else
            {
                for (int i = vs; i < ve; i++)
                {
                    char b = w[i].B;
                    if (b == 'u' || b == 'o' || (telex && b == 'a')) { idx = i; break; }
                }
            }
            if (idx < 0) return false;

            byte mod = w[idx].B == 'a' ? Breve : Horn;
            if (w[idx].Mod == mod)
            {
                if (telex && w[idx].B == 'u' && idx == n - 1 && ve - vs == 1)
                {
                    n--; // "ww" gives "w"
                }
                else
                {
                    w[idx].Mod = None;
                }
                w[n++] = Lit(key);
            }
            else
            {
                w[idx].Mod = mod;
            }
            Normalize(w, n, ns);
            return true;
        }

        // dd (Telex) or d9 (VNI) turns the first d into đ. In a word with no vowel it turns
        // the d just typed into đ, for short forms: "gđ" (gia đình), "VĐV", "10đ".
        static bool ApplyStroke(VChar[] w, ref int n, char key)
        {
            if (n == 0) return false;
            int dIdx = 0;
            int vs, ve;
            // vs is 1 when the initial is "d" alone. In "dz" the d stays as it is.
            if (w[0].B != 'd' || !Parse(w, n, out vs, out ve, false, false) || vs != 1)
            {
                dIdx = n - 1;
                if (w[dIdx].B != 'd') return false;
                for (int i = 0; i < n; i++)
                {
                    if (IsVowel(w[i].B)) return false;
                    if (i < n - 1 && w[i].Mod == Stroke) return false; // one đ in a word: "đcdd"
                }
            }
            if (w[dIdx].Mod == Stroke)
            {
                w[dIdx].Mod = None;
                w[n++] = Lit(key);
            }
            else
            {
                w[dIdx].Mod = Stroke;
            }
            return true;
        }

        // Moves the tone to the right vowel after the word changes, as in hòa -> hoàn.
        static void Normalize(VChar[] w, int n, bool ns)
        {
            int vs, ve;
            // Chat finals count here, so "hoafk" and "hoakf" both give "hoàk".
            if (!Parse(w, n, out vs, out ve, true, false) || ve == vs) return;
            // "uơ" stands only at the end of a syllable. With anything after it, it is "ươ".
            for (int i = vs; i + 1 < ve; i++)
            {
                if (w[i].B == 'u' && w[i].Mod == None && w[i + 1].B == 'o' && w[i + 1].Mod == Horn &&
                    i + 2 < n)
                    w[i].Mod = Horn;
            }
            byte tone = 0;
            for (int i = 0; i < n; i++) if (w[i].Tone != 0) tone = w[i].Tone;
            if (tone == 0) return;
            ClearTones(w, n);
            w[TonePos(w, n, vs, ve, ns)].Tone = tone;
        }

        static int TonePos(VChar[] w, int n, int vs, int ve, bool ns)
        {
            int lastMod = -1;
            for (int i = vs; i < ve; i++) if (w[i].Mod != None) lastMod = i;
            if (lastMod >= 0) return lastMod;
            int vlen = ve - vs;
            if (vlen == 1) return vs;
            if (ve < n) return ve - 1;        // has a final consonant: hoán, tuyết
            if (vlen >= 3) return vs + 1;     // oái, khuỷu
            if (ns)
            {
                char a = w[vs].B, b = w[vs + 1].B;
                if ((a == 'o' && (b == 'a' || b == 'e')) || (a == 'u' && b == 'y'))
                    return vs + 1;            // hoà, khoẻ, thuý
            }
            return vs;                        // hòa, mùa, kìa
        }

        // Splits the word into initial, vowel cluster [vs, ve) and final.
        // chat also takes the finals and vowel groups of chat spelling. stretched also takes a
        // last letter typed several times: i, u or y at the end of the vowels, or the last
        // consonant.
        static bool Parse(VChar[] w, int n, out int vs, out int ve, bool chat, bool stretched)
        {
            int ce, fe;
            return Parse(w, n, out vs, out ve, out ce, out fe, chat, stretched);
        }

        // ce is the end of the vowels without an i, u or y typed again: 3 in "ruiii".
        // fe is the end of the word without a last consonant typed again: 3 in "lămmm".
        static bool Parse(VChar[] w, int n, out int vs, out int ve, out int ce, out int fe, bool chat, bool stretched)
        {
            vs = ve = ce = 0;
            fe = n;
            for (int j = 0; j < n; j++)
            {
                char b = w[j].B;
                if (b < 'a' || b > 'z') return false;
            }
            int i = 0;
            while (i < n && !IsVowel(w[i].B)) i++;
            if (i < n)
            {
                if (i == 1 && w[0].B == 'q' && w[1].B == 'u') i++;
                // "gi" is no initial before i or y, so "gìii" keeps its tone on the first i.
                else if (i == 1 && w[0].B == 'g' && w[1].B == 'i' && i + 1 < n && IsVowel(w[i + 1].B) &&
                    w[i + 1].B != 'i' && w[i + 1].B != 'y') i++;
            }
            vs = i;
            while (i < n && IsVowel(w[i].B)) i++;
            ve = ce = i;
            for (int j = ve; j < n; j++) if (IsVowel(w[j].B)) return false;
            if (!IsInitial(w, vs)) return false;
            if (ve > vs)
            {
                int clen = ve - vs;
                if (stretched && ve == n)
                {
                    while (clen > 1 && !IsCluster(w, vs, clen, chat) && StretchesVowel(w, vs + clen - 1))
                        clen--;
                }
                if (!IsCluster(w, vs, clen, chat)) return false;
                ce = vs + clen;
                if (clen == 2 && w[vs].B == 'y' && w[vs + 1].B == 'u' &&
                    !(vs == 2 && w[0].B == 'q' && w[1].B == 'u'))
                    return false; // only "quỵu"
            }
            int flen = n - ve;
            if (stretched && ve > vs)
            {
                while (flen > 1 && !IsFinal(w, ve, flen, chat) && StretchesCons(w, ve + flen - 1))
                    flen--;
                fe = ve + flen;
            }
            return IsFinal(w, ve, flen, chat);
        }

        static bool IsInitial(VChar[] w, int len)
        {
            if (len == 0) return true;
            if (len == 1) return (Init1Mask & (1 << (w[0].B - 'a'))) != 0;
            if (len == 2)
            {
                int k = (w[0].B << 8) | w[1].B;
                switch (k)
                {
                    case ('c' << 8) | 'h':
                    case ('d' << 8) | 'z':
                    case ('g' << 8) | 'h':
                    case ('g' << 8) | 'i':
                    case ('k' << 8) | 'h':
                    case ('n' << 8) | 'g':
                    case ('n' << 8) | 'h':
                    case ('p' << 8) | 'h':
                    case ('q' << 8) | 'u':
                    case ('t' << 8) | 'h':
                    case ('t' << 8) | 'r':
                        return true;
                    default: return false;
                }
            }
            return len == 3 && w[0].B == 'n' && w[1].B == 'g' && w[2].B == 'h';
        }

        static bool IsCluster(VChar[] w, int s, int len, bool chat)
        {
            if (len == 1) return true;
            if (len == 2)
            {
                int k = (w[s].B << 8) | w[s + 1].B;
                switch (k)
                {
                    case ('a' << 8) | 'i': case ('a' << 8) | 'o': case ('a' << 8) | 'u': case ('a' << 8) | 'y':
                    case ('e' << 8) | 'o': case ('e' << 8) | 'u': case ('i' << 8) | 'a': case ('i' << 8) | 'e':
                    case ('i' << 8) | 'u': case ('o' << 8) | 'a': case ('o' << 8) | 'e': case ('o' << 8) | 'i':
                    case ('o' << 8) | 'o': case ('u' << 8) | 'a': case ('u' << 8) | 'e': case ('u' << 8) | 'i':
                    case ('u' << 8) | 'o': case ('u' << 8) | 'u': case ('u' << 8) | 'y': case ('y' << 8) | 'e':
                    case ('y' << 8) | 'u':
                        return true;
                    case ('e' << 8) | 'i': case ('e' << 8) | 'y': case ('o' << 8) | 'u': case ('o' << 8) | 'y':
                        return chat;
                    default: return false;
                }
            }
            if (len == 3)
            {
                int k = (w[s].B << 16) | (w[s + 1].B << 8) | w[s + 2].B;
                switch (k)
                {
                    case ('o' << 16) | ('a' << 8) | 'i':
                    case ('o' << 16) | ('a' << 8) | 'y':
                    case ('o' << 16) | ('e' << 8) | 'o':
                    case ('u' << 16) | ('a' << 8) | 'y':
                    case ('u' << 16) | ('o' << 8) | 'i':
                    case ('u' << 16) | ('o' << 8) | 'u':
                    case ('u' << 16) | ('y' << 8) | 'a':
                    case ('u' << 16) | ('y' << 8) | 'e':
                    case ('u' << 16) | ('y' << 8) | 'u':
                    case ('i' << 16) | ('e' << 8) | 'u':
                    case ('y' << 16) | ('e' << 8) | 'u':
                        return true;
                    default: return false;
                }
            }
            return false;
        }

        static bool IsFinal(VChar[] w, int s, int len, bool chat)
        {
            if (len == 0) return true;
            if (len == 1)
            {
                char c = w[s].B;
                if (c == 'c' || c == 'm' || c == 'n' || c == 'p' || c == 't') return true;
                return chat && (c == 'k' || c == 'g' || c == 'h');
            }
            if (len == 2)
            {
                char a = w[s].B, b = w[s + 1].B;
                if ((a == 'c' && b == 'h') || (a == 'n' && (b == 'g' || b == 'h'))) return true;
                return chat && a == 'n' && b == 'k';
            }
            return false;
        }

        static bool StretchesVowel(VChar[] w, int lastIdx)
        {
            char last = w[lastIdx].B;
            return last == w[lastIdx - 1].B && (last == 'i' || last == 'u' || last == 'y');
        }

        static bool StretchesCons(VChar[] w, int lastIdx)
        {
            char last = w[lastIdx].B;
            return last == w[lastIdx - 1].B &&
                (last == 'c' || last == 'g' || last == 'h' || last == 'k' ||
                 last == 'm' || last == 'n' || last == 'p' || last == 't');
        }

        static void ClearTones(VChar[] w, int n)
        {
            for (int i = 0; i < n; i++) w[i].Tone = 0;
        }

        static bool IsVowel(char b)
        {
            return b == 'a' || b == 'e' || b == 'i' || b == 'o' || b == 'u' || b == 'y';
        }

        static VChar Lit(char key)
        {
            if (key < 128)
            {
                if (key >= 'A' && key <= 'Z')
                    return new VChar { B = (char)(key + 32), Up = true };
                return new VChar { B = key };
            }
            return new VChar { B = char.ToLowerInvariant(key), Up = char.IsUpper(key) };
        }

        static void DecomposeChar(char c, out VChar vc)
        {
            if (c < 0x1F00)
            {
                byte info = CharInfo[c];
                if (info != 0)
                {
                    if (info <= 72)
                    {
                        int idx = info - 1;
                        int row = idx / 6;
                        vc = new VChar { B = RowBase[row], Mod = RowMod[row], Tone = (byte)(idx % 6), Up = false };
                        return;
                    }
                    if (info <= 144)
                    {
                        int idx = info - 73;
                        int row = idx / 6;
                        vc = new VChar { B = RowBase[row], Mod = RowMod[row], Tone = (byte)(idx % 6), Up = true };
                        return;
                    }
                    vc = new VChar { B = 'd', Mod = Stroke, Tone = 0, Up = info == 255 };
                    return;
                }
                if (c < 128)
                {
                    if (c >= 'A' && c <= 'Z') { vc = new VChar { B = (char)(c + 32), Up = true }; return; }
                    vc = new VChar { B = c };
                    return;
                }
            }
            vc = new VChar { B = char.ToLowerInvariant(c), Up = char.IsUpper(c) };
        }

        static void Decompose(char[] word, int start, int n, VChar[] w)
        {
            for (int i = 0; i < n; i++)
                DecomposeChar(word[start + i], out w[i]);
        }

        // Writes the n characters to dst[at .. at+n-1].
        static void Compose(VChar[] w, int n, char[] dst, int at)
        {
            for (int k = 0; k < n; k++)
            {
                int i = k;
                char b = w[i].B;
                byte mod = w[i].Mod;
                byte tone = w[i].Tone;
                bool up = w[i].Up;
                if (mod == None && tone == 0)
                {
                    dst[at + k] = up ? (b >= 'a' && b <= 'z' ? (char)(b - 32) : char.ToUpperInvariant(b)) : b;
                }
                else if (b == 'd' && mod == Stroke)
                {
                    dst[at + k] = up ? 'Đ' : 'đ';
                }
                else
                {
                    int r = VowelRowFor(b, mod);
                    if (r >= 0) dst[at + k] = (up ? Upper : Lower)[r * 6 + tone];
                    else dst[at + k] = up ? (b >= 'a' && b <= 'z' ? (char)(b - 32) : char.ToUpperInvariant(b)) : b;
                }
            }
        }
    }
}
