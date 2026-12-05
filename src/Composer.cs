// The word-level typing logic, with no Win32 calls, so tests and eval\Eval.cs can type whole
// sentences through exactly what the app runs. KeyboardHook turns key presses into calls here
// and turns each returned Edit into SendInput events.

using System;
using System.Collections.Generic;

namespace Vietype
{
    // Delete Backspaces characters before the cursor, then type Text. When the edit answers a
    // word-ending key, the hook swallows that key and sends it again after the edit.
    public sealed class Edit
    {
        public int Backspaces;
        public string Text;

        internal static Edit DiffChars(char[] oldBuf, int oldLen, char[] newBuf, int newLen)
        {
            int p = 0;
            int min = oldLen < newLen ? oldLen : newLen;
            while (p < min && oldBuf[p] == newBuf[p]) p++;
            if (p == oldLen && p == newLen) return null;
            return new Edit
            {
                Backspaces = oldLen - p,
                Text = newLen == p ? "" : new string(newBuf, p, newLen - p)
            };
        }

        internal static Edit DiffCharsStr(char[] oldBuf, int oldLen, string newText)
        {
            int p = 0;
            int newLen = newText.Length;
            int min = oldLen < newLen ? oldLen : newLen;
            while (p < min && oldBuf[p] == newText[p]) p++;
            if (p == oldLen && p == newLen) return null;
            return new Edit
            {
                Backspaces = oldLen - p,
                Text = p == 0 ? newText : newText.Substring(p)
            };
        }

        internal static Edit DiffWithSpace(char[] oldBuf, int oldLen, char[] newBuf, int newLen)
        {
            int aLen = oldLen + 1, bLen = newLen + 1;
            int min = aLen < bLen ? aLen : bLen;
            int p = 0;
            while (p < min)
            {
                char ca = p < oldLen ? oldBuf[p] : ' ';
                char cb = p < newLen ? newBuf[p] : ' ';
                if (ca != cb) break;
                p++;
            }
            if (p == aLen && p == bLen) return null;
            int rem = bLen - p;
            var chars = new char[rem];
            for (int i = 0; i < rem; i++)
            {
                int idx = p + i;
                chars[i] = idx < newLen ? newBuf[idx] : ' ';
            }
            return new Edit { Backspaces = aLen - p, Text = new string(chars) };
        }

        internal static Edit DiffPair(
            char[] prevOld, int prevOldLen, char[] curOld, int curOldLen,
            char[] prevNew, int prevNewLen, char[] curNew, int curNewLen)
        {
            int aLen = prevOldLen + 1 + curOldLen;
            int bLen = prevNewLen + 1 + curNewLen;
            int min = aLen < bLen ? aLen : bLen;
            int p = 0;
            while (p < min)
            {
                char ca = p < prevOldLen ? prevOld[p] : (p == prevOldLen ? ' ' : curOld[p - prevOldLen - 1]);
                char cb = p < prevNewLen ? prevNew[p] : (p == prevNewLen ? ' ' : curNew[p - prevNewLen - 1]);
                if (ca != cb) break;
                p++;
            }
            if (p == aLen && p == bLen) return null;
            int rem = bLen - p;
            var chars = new char[rem];
            for (int i = 0; i < rem; i++)
            {
                int idx = p + i;
                chars[i] = idx < prevNewLen ? prevNew[idx] : (idx == prevNewLen ? ' ' : curNew[idx - prevNewLen - 1]);
            }
            return new Edit { Backspaces = aLen - p, Text = new string(chars) };
        }
    }

    public sealed class Composer
    {
        public InputMethod Method = InputMethod.Telex;
        public bool NewStyle;
        public bool AutoDetect = true;          // pick English or Vietnamese at each word end
        public bool ShortcutsEnabled = true;
        public IDictionary<string, string> Shortcuts;
        public volatile LangModel Model;        // null until loaded; then the v0.2 rule applies

        // An undo such as "toool" -> "tool" leaves a word without marks on screen. It stays
        // when it is a known English word at least this much more common (log10) than the
        // typed keys: "tool" beats "toool" and "his" beats "hiss", but "off" and "pass" beat
        // "of" and "pas". scratch\probe\Pairs.cs lists every pair in the table.
        const double ShownMargin = 2.5;
        const double AbbreviationVi = 3.0; // "đc", "đt": chat short forms count as Vietnamese
        // Keys with no vowel letter that only "w" turns into a word ("hw", "wc", "wn") count
        // as an English short form at least this much.
        const double AbbreviationEn = 3.0;
        // A word with no vowel and no marks ("k", "ng", "2") says nothing about the line.
        const bool NeutralShortForms = true;
        // Keys with no vowel that end in "dd" ("vdd", "0xdd", "10dd") count as English at
        // least this much, so an English line keeps them and a Vietnamese line or a lone
        // word still gives "gđ" and "10đ".
        const double StrokeEn = 2.0;
        // "memes" gives "mếm" and "tomo" gives "tôm", because the second e or o reaches back
        // over a consonant. People type "meems" for that, so the Vietnamese reading of such
        // keys counts this much less (log10).
        const double SplitPenalty = 2.0;
        const int MaxKeys = 64;            // longer than any word; past it the word is not tracked

        // The word being typed (fixed buffers avoid per-key string allocations).
        char[] wordBuf = new char[MaxKeys + 4];
        int wordLen;
        string wordCache = "";
        readonly char[] rawBuf = new char[MaxKeys + 4];
        int rawLen;
        readonly char[] nextBuf = new char[MaxKeys + 4];
        char[] telexBuf = new char[MaxKeys + 4];

        bool edited;    // Backspace was used inside the word, so raw no longer matches it
        bool forced;    // the user flipped the word to the typed keys; type letters as they are
        bool pinned;    // the user flipped the word back to Vietnamese; keep it that way
        bool literal;   // the word can no longer be Vietnamese; type letters as they are
        bool dropped;   // the word passed MaxKeys: its keys go through and nothing is kept
        bool glued;     // the word started right after a punctuation key, as in "tuoitre.vn"

        // The last finished word, while the cursor is still right after it and one space.
        char[] lastOutBuf = new char[MaxKeys + 4];
        int lastOutLen;
        readonly char[] lastKeysBuf = new char[MaxKeys + 4];
        int lastKeysLen;
        char[] lastTelexBuf = new char[MaxKeys + 4];
        int lastTelexLen;
        int lastTelexViId = -2;
        LangModel lastTelexModel;
        bool lastChoice, lastFixable;
        bool lastLocked; // the user flipped it, or an undo chose it: the next word leaves it alone

        readonly LangContext ctx = new LangContext();

        // Usage counters (roadmap M3): numbers only, never a key or a word. Reset leaves them
        // as they are. The app reads them and adds the difference to the day's numbers.
        public int WordsEnded;  // words that ended on Space, Enter, Tab or a punctuation key
        public int Flips;       // times Shift twice changed a word
        public int Restores;    // times the app put the typed keys back by itself

        internal int WordLength { get { return wordLen; } }

        public string Word
        {
            get
            {
                if (wordCache == null)
                    wordCache = wordLen == 0 ? "" : new string(wordBuf, 0, wordLen);
                return wordCache;
            }
        }

        // Click, arrow key, shortcut or window change: forget everything.
        public void Reset()
        {
            ClearWord();
            ForgetLast();
            glued = false;
            ctx.Reset();
        }

        void ClearWord()
        {
            wordLen = 0;
            wordCache = "";
            rawLen = 0;
            edited = false;
            forced = false;
            pinned = false;
            literal = false;
            dropped = false;
            // The buffers are used again for the next word. Until then they hold no typed text.
            Array.Clear(wordBuf, 0, wordBuf.Length);
            Array.Clear(rawBuf, 0, rawBuf.Length);
            Array.Clear(nextBuf, 0, nextBuf.Length);
            Array.Clear(telexBuf, 0, telexBuf.Length);
            Engine.Scrub();
            LangModel.Scrub();
        }

        void ForgetLast()
        {
            lastOutLen = 0;
            lastKeysLen = 0;
            lastTelexLen = 0;
            lastTelexViId = -2;
            lastTelexModel = null;
            lastChoice = lastFixable = lastLocked = false;
            Array.Clear(lastOutBuf, 0, lastOutBuf.Length);
            Array.Clear(lastKeysBuf, 0, lastKeysBuf.Length);
            Array.Clear(lastTelexBuf, 0, lastTelexBuf.Length);
            LangModel.Scrub();
        }

        // Returns null when the key should reach the app unchanged.
        public Edit Letter(char ch)
        {
            if (dropped) return null;
            if (rawLen >= MaxKeys)
            {
                // A held key or a game: stop keeping the keys until the word ends.
                ClearWord();
                ForgetLast();
                dropped = true;
                return null;
            }
            rawBuf[rawLen++] = ch;
            if (forced || literal)
            {
                if (wordLen == wordBuf.Length) Grow(ref wordBuf, wordLen + 16);
                wordBuf[wordLen++] = ch;
                wordCache = null;
                return null;
            }
            bool checkCanStart = AutoDetect && !edited && !pinned;
            int nextLen;
            bool hasVowel, canStart, hasMarks;
            bool unchangedAppend = Engine.ProcessStep(
                wordBuf, wordLen, ch, Method, NewStyle, checkCanStart,
                nextBuf, out nextLen, out hasVowel, out canStart, out hasMarks);

            // "tôl" cannot become a Vietnamese syllable, so show "tool" now, not at the space.
            // A word with no vowel yet ("đc", "ng") is left alone.
            if (checkCanStart && hasVowel && !canStart)
            {
                literal = true;
                if (hasMarks)
                {
                    CopyFixed(rawBuf, rawLen, nextBuf);
                    nextLen = rawLen;
                    unchangedAppend = nextLen == wordLen + 1 && nextBuf[wordLen] == ch && EqualPrefix(wordBuf, nextBuf, wordLen);
                    if (!unchangedAppend) Restores++; // "tô" became "tool"
                }
            }

            if (unchangedAppend)
            {
                if (wordLen == wordBuf.Length) Grow(ref wordBuf, wordLen + 16);
                wordBuf[wordLen++] = ch;
                wordCache = null;
                return null;
            }

            Edit e = Edit.DiffChars(wordBuf, wordLen, nextBuf, nextLen);
            Copy(nextBuf, nextLen, ref wordBuf);
            wordLen = nextLen;
            wordCache = null;
            return e;
        }

        // Returns null when Backspace should reach the app unchanged. Returns an edit when the
        // key undid the letter that turned the word back into typed keys: "tool" goes back to
        // "tô", so a slip of the finger can still be fixed into "tôi".
        public Edit Backspace()
        {
            if (wordLen == 0)
            {
                ForgetLast(); // the space after the last word is gone
                return null;
            }
            if (literal && !edited && EqualChars(wordBuf, wordLen, rawBuf, rawLen) && wordLen > 1)
            {
                int keysLen = rawLen - 1;
                int beforeLen = Engine.FoldInto(rawBuf, keysLen, Method, NewStyle, nextBuf);
                if (!Engine.HasVowelChars(nextBuf, beforeLen) || Engine.CanStartVietnamese(nextBuf, beforeLen))
                {
                    Edit e = Edit.DiffChars(wordBuf, wordLen, nextBuf, beforeLen);
                    literal = false;
                    rawLen = keysLen;
                    Copy(nextBuf, beforeLen, ref wordBuf);
                    wordLen = beforeLen;
                    wordCache = null;
                    return e.Backspaces == 1 && e.Text.Length == 0 ? null : e;
                }
                rawLen = keysLen;
                wordLen = keysLen;
                wordCache = null;
                return null;
            }
            wordLen--;
            wordBuf[wordLen] = '\0';
            wordCache = null;
            if (wordLen == 0) ClearWord(); // back right after the last word and its space
            else { edited = true; literal = false; } // what is left can take marks again
            return null;
        }

        // sep is ' ' for Space, '\n' for Enter, '\t' for Tab, '.' for a sentence mark
        // (. , ; : ? !), '\'' for the apostrophe and '#' for any other punctuation key.
        // Returns an edit to apply before the ending key is sent again, or null to let the
        // key through unchanged.
        public Edit WordEnd(char sep)
        {
            bool punct = sep == '.' || sep == '#' || sep == '\'';
            bool wasGlued = glued;
            glued = punct && (wordLen > 0 || dropped || glued);
            if (wordLen == 0)
            {
                dropped = false;
                ForgetLast();
                if (sep == '\n' || sep == '\t') ctx.Reset();
                return null;
            }

            char[] telexArr;
            int telexLen;
            if (forced || literal)
            {
                telexLen = Engine.FoldInto(rawBuf, rawLen, Method, NewStyle, telexBuf);
                telexArr = telexBuf;
            }
            else
            {
                telexArr = wordBuf;
                telexLen = wordLen;
            }

            char[] englishArr = rawBuf;
            int englishLen = rawLen;
            char[] outputArr = wordBuf;
            int outputLen = wordLen;
            string outputStr = null; // non-null only for shortcut expansions
            char[] prevNewArr = null;
            int prevNewLen = 0;
            bool hasUndo = false;
            bool choice = false;
            int curTelexViId = -2;
            LangModel model = Model;

            // A shortcut needs a word of its own: not the "vn" of "tuoitre.vn", and not the
            // "Ng" of "Ng@123", which is more likely an address or a password than chat.
            // A word the user flipped to its keys is not a shortcut either.
            string expansion = wasGlued || forced || sep == '#' || sep == '\'' ? null : FindShortcut();
            if (expansion != null)
            {
                outputStr = expansion;
                int lastIdx = expansion.LastIndexOf(' ') + 1;
                telexLen = expansion.Length - lastIdx;
                if (telexBuf.Length < telexLen) Grow(ref telexBuf, telexLen);
                expansion.CopyTo(lastIdx, telexBuf, 0, telexLen);
                telexArr = telexBuf;
                Step(model, telexArr, telexLen, telexArr, telexLen);
            }
            else if (edited || !AutoDetect)
            {
                Step(model, wordBuf, wordLen, wordBuf, wordLen);
            }
            else if (forced)
            {
                bool? ignored;
                ctx.Step(7, LangModel.Invalid, out ignored); // the user said this word is English
            }
            else if (pinned)
            {
                bool? ignored;
                ctx.Step(LangModel.Invalid, 7, out ignored); // the user said this word is Vietnamese
            }
            else if (model == null)
            {
                if (!Engine.IsValidVietnamese(wordBuf, wordLen))
                {
                    outputArr = rawBuf;
                    outputLen = rawLen;
                }
            }
            else
            {
                bool? prevVi;
                if (sep == '\'' && IsNotStem(rawBuf, rawLen))
                {
                    ctx.Step(7, LangModel.Invalid, out prevVi); // "hasn't" is English, not "hán't"
                    outputArr = rawBuf;
                    outputLen = rawLen;
                }
                else if (Engine.HasMarksChars(wordBuf, wordLen) && !Engine.HasVowelChars(wordBuf, wordLen))
                {
                    // "đc", "đt": a chat short form counts as Vietnamese, but an English line
                    // keeps its "ddl" and "dd".
                    bool vi = ctx.Step(Math.Max(StrokeEn, model.EmitEn(rawBuf, rawLen)), Math.Max(AbbreviationVi, model.ViScore(wordBuf, wordLen)), out prevVi);
                    if (vi) { outputArr = wordBuf; outputLen = wordLen; }
                    else { outputArr = rawBuf; outputLen = rawLen; }
                }
                else
                {
                    // An undo left a word without marks on screen. In VNI a doubled digit is
                    // always meant ("a11" shows "a1"); in Telex the more common word wins.
                    if (!EqualChars(wordBuf, wordLen, rawBuf, rawLen) && !Engine.HasMarksChars(wordBuf, wordLen) &&
                        (Method == InputMethod.Vni || PreferShown(model, wordBuf, wordLen, rawBuf, rawLen)))
                    {
                        englishArr = wordBuf;
                        englishLen = wordLen;
                        hasUndo = true;
                    }
                    choice = !EqualChars(englishArr, englishLen, telexArr, telexLen);
                    if (!choice && NeutralShortForms && !Engine.HasVowelChars(englishArr, englishLen))
                    {
                        prevVi = null;
                        outputArr = englishArr;
                        outputLen = englishLen;
                    }
                    else
                    {
                        double en = model.EmitEn(englishArr, englishLen);
                        if (choice && !Engine.HasVowelChars(englishArr, englishLen)) en = Math.Max(en, AbbreviationEn);
                        double viScore = model.EmitVi(telexArr, telexLen, out curTelexViId);
                        if (choice && viScore > LangModel.Invalid && Method == InputMethod.Telex && SplitDouble(rawBuf, rawLen, telexArr, telexLen))
                            viScore -= SplitPenalty;
                        int prevId = lastTelexModel == model ? lastTelexViId : -2;
                        double pair = lastFixable && model.IsPairWithIds(lastTelexBuf, lastTelexLen, ref prevId, telexArr, telexLen, ref curTelexViId)
                            ? LangModel.PairBonus : 0;
                        bool vi = ctx.Step(en, viScore, pair, out prevVi);
                        if (vi) { outputArr = telexArr; outputLen = telexLen; }
                        else { outputArr = englishArr; outputLen = englishLen; }
                    }
                }
                if (prevVi.HasValue && lastFixable && lastChoice && !lastLocked)
                {
                    char[] pArr = prevVi.Value ? lastTelexBuf : lastKeysBuf;
                    int pLen = prevVi.Value ? lastTelexLen : lastKeysLen;
                    if (!EqualChars(pArr, pLen, lastOutBuf, lastOutLen))
                    {
                        prevNewArr = pArr;
                        prevNewLen = pLen;
                    }
                }
            }

            WordsEnded++;
            if (outputStr == null && outputArr == rawBuf && !EqualChars(wordBuf, wordLen, rawBuf, rawLen)) Restores++;
            if (prevNewArr != null && prevNewArr == lastKeysBuf) Restores++; // the word before went back to its keys

            Edit edit;
            if (outputStr != null)
            {
                edit = Edit.DiffCharsStr(wordBuf, wordLen, outputStr);
            }
            else if (prevNewArr != null)
            {
                edit = Edit.DiffPair(lastOutBuf, lastOutLen, wordBuf, wordLen, prevNewArr, prevNewLen, outputArr, outputLen);
            }
            else
            {
                edit = Edit.DiffChars(wordBuf, wordLen, outputArr, outputLen);
            }

            if (sep == ' ')
            {
                if (outputStr != null)
                {
                    if (lastOutBuf.Length < outputStr.Length) Grow(ref lastOutBuf, outputStr.Length);
                    outputStr.CopyTo(0, lastOutBuf, 0, outputStr.Length);
                    lastOutLen = outputStr.Length;
                    Array.Clear(lastOutBuf, lastOutLen, lastOutBuf.Length - lastOutLen);
                }
                else
                {
                    CopyLast(outputArr, outputLen, ref lastOutBuf);
                    lastOutLen = outputLen;
                }
                CopyLastFixed(englishArr, englishLen, lastKeysBuf);
                lastKeysLen = englishLen;
                CopyLast(telexArr, telexLen, ref lastTelexBuf);
                lastTelexLen = telexLen;
                lastTelexViId = curTelexViId;
                lastTelexModel = model;
                lastChoice = expansion == null && !edited && !EqualChars(englishArr, englishLen, telexArr, telexLen);
                lastFixable = true;
                lastLocked = false;
                if (hasUndo && (outputStr != null || !EqualChars(rawBuf, rawLen, outputArr, outputLen)))
                {
                    // Shift twice still reaches the typed keys: "his" <-> "hiss".
                    CopyLastFixed(rawBuf, rawLen, lastKeysBuf);
                    lastKeysLen = rawLen;
                    CopyLast(lastOutBuf, lastOutLen, ref lastTelexBuf);
                    lastTelexLen = lastOutLen;
                    lastTelexViId = -2;
                    lastTelexModel = null;
                    lastChoice = true;
                    lastLocked = true;
                }
            }
            else
            {
                ForgetLast();
            }
            if (sep == '\n' || sep == '\t') ctx.Reset();
            ClearWord();
            return edit;
        }

        // Switches the word being typed, or the last word if the cursor is right after it and
        // its space, between the Telex result and the keys as typed.
        public Edit Flip()
        {
            if (wordLen > 0)
            {
                if (edited) return null;
                // True when the screen shows the typed keys. After an undo ("toool" shows
                // "tool") it does not, and the flip then goes to the keys first.
                bool keys = (forced || literal) && EqualChars(wordBuf, wordLen, rawBuf, rawLen);
                char[] tArr;
                int tLen;
                if (keys)
                {
                    tLen = Engine.FoldInto(rawBuf, rawLen, Method, NewStyle, telexBuf);
                    tArr = telexBuf;
                }
                else
                {
                    tArr = wordBuf;
                    tLen = wordLen;
                }
                if (EqualChars(tArr, tLen, rawBuf, rawLen)) return null;
                char[] targetArr = keys ? tArr : rawBuf;
                int targetLen = keys ? tLen : rawLen;
                Edit e = Edit.DiffChars(wordBuf, wordLen, targetArr, targetLen);
                Copy(targetArr, targetLen, ref wordBuf);
                wordLen = targetLen;
                wordCache = null;
                pinned = keys;     // flipping back from the typed keys pins Vietnamese
                forced = !keys;
                literal = false;
                if (e != null) Flips++;
                return e;
            }
            if (lastFixable && lastChoice)
            {
                bool showKeys = EqualChars(lastOutBuf, lastOutLen, lastTelexBuf, lastTelexLen);
                char[] targetArr = showKeys ? lastKeysBuf : lastTelexBuf;
                int targetLen = showKeys ? lastKeysLen : lastTelexLen;
                Edit e = Edit.DiffWithSpace(lastOutBuf, lastOutLen, targetArr, targetLen);
                CopyLast(targetArr, targetLen, ref lastOutBuf);
                lastOutLen = targetLen;
                lastLocked = true; // the user chose; the next word must not change it back
                if (e != null) Flips++;
                return e;
            }
            return null;
        }

        string FindShortcut()
        {
            if (!ShortcutsEnabled || Shortcuts == null || Shortcuts.Count == 0) return null;
            char[] kBuf = edited ? wordBuf : rawBuf;
            int kLen = edited ? wordLen : rawLen;
            if (kLen == 0) return null;
            string expansion;
            if (Shortcuts.TryGetValue(new string(kBuf, 0, kLen), out expansion) && !string.IsNullOrEmpty(expansion))
                return expansion;
            return null;
        }

        void Step(LangModel model, char[] keys, int keysLen, char[] telex, int telexLen)
        {
            if (model == null) return;
            bool? ignored;
            ctx.Step(model.EmitEn(keys, keysLen), model.EmitVi(telex, telexLen), out ignored);
        }

        // True when the word has â, ê or ô but the keys never held that vowel twice in a row.
        static bool SplitDouble(char[] keys, int keysLen, char[] telex, int telexLen)
        {
            for (int i = 0; i < telexLen; i++)
            {
                int row = Engine.VowelRow(telex[i]);
                char target = row == 2 ? 'a' : row == 4 ? 'e' : row == 7 ? 'o' : '\0';
                if (target != '\0' && !HasDoubleAscii(keys, keysLen, target)) return true;
            }
            return false;
        }

        static bool HasDoubleAscii(char[] keys, int len, char lowerTarget)
        {
            char upperTarget = (char)(lowerTarget - 32);
            for (int i = 0; i + 1 < len; i++)
            {
                char a = keys[i];
                if (a == lowerTarget || a == upperTarget)
                {
                    char b = keys[i + 1];
                    if (b == lowerTarget || b == upperTarget) return true;
                }
            }
            return false;
        }

        static bool PreferShown(LangModel m, char[] shown, int shownLen, char[] keys, int keysLen)
        {
            return m.KnowsEn(shown, shownLen) && m.EmitEn(shown, shownLen) - m.EmitEn(keys, keysLen) >= ShownMargin;
        }

        // "hasn't", "didn't": the 18 n't stems before an apostrophe are never a Vietnamese word.
        static bool IsNotStem(char[] buf, int len)
        {
            if (len < 3 || len > 7) return false;
            char last = buf[len - 1];
            if (last != 'n' && last != 'N') return false;
            if (len == 3)
                return EqIgnoreAscii(buf, "isn") || EqIgnoreAscii(buf, "don") ||
                       EqIgnoreAscii(buf, "won") || EqIgnoreAscii(buf, "ain");
            if (len == 4)
                return EqIgnoreAscii(buf, "aren") || EqIgnoreAscii(buf, "wasn") ||
                       EqIgnoreAscii(buf, "hasn") || EqIgnoreAscii(buf, "hadn") ||
                       EqIgnoreAscii(buf, "didn");
            if (len == 5)
                return EqIgnoreAscii(buf, "weren") || EqIgnoreAscii(buf, "haven") ||
                       EqIgnoreAscii(buf, "doesn") || EqIgnoreAscii(buf, "mustn") ||
                       EqIgnoreAscii(buf, "needn");
            if (len == 6)
                return EqIgnoreAscii(buf, "wouldn") || EqIgnoreAscii(buf, "couldn") ||
                       EqIgnoreAscii(buf, "mightn");
            return EqIgnoreAscii(buf, "shouldn");
        }

        static bool EqIgnoreAscii(char[] buf, string lower)
        {
            for (int i = 0; i < lower.Length; i++)
            {
                char c = buf[i];
                if (c >= 'A' && c <= 'Z') c = (char)(c + 32);
                if (c != lower[i]) return false;
            }
            return true;
        }

        static bool EqualChars(char[] a, int aLen, char[] b, int bLen)
        {
            if (aLen != bLen) return false;
            for (int i = 0; i < aLen; i++) if (a[i] != b[i]) return false;
            return true;
        }

        static bool EqualPrefix(char[] a, char[] b, int len)
        {
            for (int i = 0; i < len; i++) if (a[i] != b[i]) return false;
            return true;
        }

        static void CopyFixed(char[] src, int len, char[] dst)
        {
            if (len > 0) Array.Copy(src, 0, dst, 0, len);
        }

        static void Copy(char[] src, int len, ref char[] dst)
        {
            if (dst.Length < len) Grow(ref dst, len);
            if (len > 0) Array.Copy(src, 0, dst, 0, len);
        }

        // For the buffers of the last word: nothing of the word before it stays behind the copy.
        static void CopyLast(char[] src, int len, ref char[] dst)
        {
            Copy(src, len, ref dst);
            Array.Clear(dst, len, dst.Length - len);
        }

        static void CopyLastFixed(char[] src, int len, char[] dst)
        {
            CopyFixed(src, len, dst);
            Array.Clear(dst, len, dst.Length - len);
        }

        static void Grow(ref char[] buf, int minLen)
        {
            int cap = buf.Length;
            while (cap < minLen) cap <<= 1;
            var next = new char[cap];
            Array.Copy(buf, 0, next, 0, buf.Length);
            Array.Clear(buf, 0, buf.Length); // the old array is garbage now; it keeps no text
            buf = next;
        }
    }
}
